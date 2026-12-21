//! Sound (Core Audio): volume and mute of the default playback device or microphone, the list of devices with choosing the
//! default one, and the custom volume mixer: every app with a session on ANY active playback device (browser, Spotify,
//! Discord, ...), its own slider, mute, level meter and output choice per app. Apps with their own output setting
//! (Discord) keep it; apps without one (a browser) are routed from here. Routing uses the same undocumented
//! Windows.Media.Internal.AudioPolicyConfig factory Windows' own volume mixer and EarTrumpet use: there is no
//! documented API to move another app's stream, and its interface GUID changed between Windows builds, so the
//! factory is only called when its GUID is one of the known ones below; on an unknown build routing reports
//! unavailable instead of calling into a vtable that may have moved. That factory is only ever called in a
//! helper copy of this exe (`--audio-route`, killed on a timeout), so even a fault in its vtable costs the
//! helper, never this window. Reading (the meter poll, the session enumeration, the device lists, the
//! routing answers) runs on one background worker with a generation; the window and paint only look up
//! the last answer it left. A session that dies mid-enumeration is skipped, never unwrapped.
use std::ptr::null;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    mpsc,
};
use winrust_common::audio::{default_device, dev_id, dev_name};
use windows::{
    Win32::{
        Media::Audio::{DEVICE_STATE_ACTIVE, Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, AudioSessionStateExpired, IAudioClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender},
        System::{
            Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
            WinRT::{RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RoInitialize},
        },
    },
    core::{IInspectable, Interface},
};

pub fn init() {
    unsafe {
        // COM for WASAPI and WinRT for the routing factory, both in this
        // thread's apartment. Either may already be initialized (S_FALSE /
        // RPC_E_CHANGED_MODE): the calls below then run in that apartment.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
    }
}

/// What a volume slider controls.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Out,
    Mic,
    /// One app's sessions on one playback device (pid 0: system sounds; the u64 hashes the device id,
    /// so a row keeps pointing at its own output path even when the default device changes).
    App(u32, u64),
}

thread_local! {
    /// The default endpoints' volume interfaces, kept briefly: a slider drag
    /// sends a move per pointer step, and activating a COM endpoint (or
    /// enumerating every session, for an app) on each one was the drag lag
    /// and a needless trip into the audio service per step. A stale entry
    /// (the default device changed) fails its call, is dropped, and the
    /// next call activates afresh.
    static ENDPOINT_IFACE: std::cell::RefCell<Vec<(bool, IAudioEndpointVolume, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
    static APP_IFACE: std::cell::RefCell<Vec<((u32, u64), Vec<ISimpleAudioVolume>, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
}

const IFACE_TTL: std::time::Duration = std::time::Duration::from_millis(1500);

fn endpoint(mic: bool) -> Option<IAudioEndpointVolume> {
    if let Some(e) = ENDPOINT_IFACE.with_borrow(|c| c.iter().find(|(m, _, at)| *m == mic && at.elapsed() < IFACE_TTL).map(|(_, e, _)| e.clone())) {
        return Some(e);
    }
    let e = unsafe { default_device(mic)?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() }?;
    ENDPOINT_IFACE.with_borrow_mut(|c| {
        c.retain(|(m, _, _)| *m != mic);
        c.push((mic, e.clone(), std::time::Instant::now()));
    });
    Some(e)
}

fn forget_endpoint(mic: bool) {
    ENDPOINT_IFACE.with_borrow_mut(|c| c.retain(|(m, _, _)| *m != mic));
}

/// Makes `id` the default device; the cached endpoint interfaces point at
/// the old default, so they go first.
pub fn set_default(id: &str) -> bool {
    ENDPOINT_IFACE.with_borrow_mut(|c| c.clear());
    winrust_common::audio::set_default(id)
}

// ---- apps ----

fn dev_hash(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

/// Every active playback device: (id hash, device). No friendly name: reading
/// one opens the property store, and the meter poll below runs several times
/// a second while the Sound page is open.
fn render_devices_raw() -> Vec<(u64, IMMDevice)> {
    unsafe {
        let Ok(e) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return vec![] };
        let Ok(col) = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return vec![] };
        (0..col.GetCount().unwrap_or(0)).filter_map(|i| col.Item(i).ok()).filter_map(|d| dev_id(&d).map(|id| (dev_hash(&id), d))).collect()
    }
}

/// Every active playback device with its friendly name. The mixer lists
/// sessions on all of them, so an app Discord sent to the headset and
/// Spotify on the speakers each keep their own row.
fn render_devices() -> Vec<(u64, String, IMMDevice)> {
    render_devices_raw().into_iter().map(|(h, d)| (h, dev_name(&d), d)).collect()
}

fn sessions_on(dev: &IMMDevice) -> Vec<IAudioSessionControl2> {
    unsafe {
        let Some(m) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok() else { return vec![] };
        let Ok(list) = m.GetSessionEnumerator() else { return vec![] };
        (0..list.GetCount().unwrap_or(0)).filter_map(|i| list.GetSession(i).ok()).filter_map(|s| s.cast::<IAudioSessionControl2>().ok()).collect()
    }
}

/// "chrome.exe" -> "chrome": the name of a process from its image path.
fn proc_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        // on failure n is the size the path would need, which can exceed the
        // buffer: slicing by it unchecked panicked (and release builds abort)
        if !ok || n as usize > buf.len() {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        Some(path.rsplit('\\').next().unwrap_or(&path).trim_end_matches(".exe").to_string())
    }
}

/// One mixer row: an app's sessions on one output device.
#[derive(Clone, PartialEq)]
pub struct AppSess {
    pub pid: u32,
    pub dev: u64,
    pub name: String,
    pub device: String,
    pub muted: Option<bool>,
}

/// Everything the Sound page shows, as the background worker last read it.
/// The page builds its rows from this and paint looks sliders/meters up in
/// the snapshot below; neither enumerates sessions or calls the routing
/// factory. `known` is false until the first read lands.
#[derive(Clone, Default, PartialEq)]
pub struct SoundState {
    pub known: bool,
    pub apps: Vec<AppSess>,
    pub routing: bool,
    /// (device id, name, is default) of the active outputs and inputs.
    pub outputs: Vec<(String, String, bool)>,
    pub inputs: Vec<(String, String, bool)>,
    /// The persisted output per app pid (None: follows the default).
    pub routed: Vec<(u32, Option<String>)>,
    pub out_name: String,
    pub in_name: String,
    /// The default output's mix format as text, "" when Windows would not say.
    pub format: String,
}

static STATE: Mutex<SoundState> = Mutex::new(SoundState { known: false, apps: vec![], routing: false, outputs: vec![], inputs: vec![], routed: vec![], out_name: String::new(), in_name: String::new(), format: String::new() });

pub fn state() -> SoundState {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

fn apps_inner() -> Vec<AppSess> {
    let mut out: Vec<AppSess> = vec![];
    for (dev, device, d) in render_devices() {
        for s in sessions_on(&d) {
            // AudioSessionStateExpired == 2: the stream is gone, Windows' own mixer hides it too
            if unsafe { s.GetState() }.map(|st| st == AudioSessionStateExpired).unwrap_or(false) {
                continue;
            }
            let pid = unsafe { s.GetProcessId() }.unwrap_or(0);
            let system = unsafe { s.IsSystemSoundsSession() }.0 == 0; // S_OK: it is the system sounds session
            let pid = if system { 0 } else { pid };
            if out.iter().any(|o| o.pid == pid && o.dev == dev) {
                continue;
            }
            let name = if pid == 0 { t!("Системные звуки", "System sounds", ja: "システム サウンド", pt: "Sons do sistema", zh: "系统声音", es: "Sonidos del sistema", de: "Systemklänge", fr: "Sons système", tr: "Sistem sesleri", tw: "系統音效", cs: "Systémové zvuky", ko: "시스템 소리").to_string() } else { proc_name(pid).unwrap_or_else(|| t!("Приложение", "App", ja: "アプリ", pt: "App", zh: "应用", cs: "Aplikace", es: "App", de: "App", fr: "App", tr: "Uygulama", tw: "應用程式", ko: "앱").to_string()) };
            let muted = s.cast::<ISimpleAudioVolume>().ok().and_then(|v| unsafe { v.GetMute() }.ok()).map(|m| m.as_bool());
            out.push(AppSess { pid, dev, name, device: device.clone(), muted });
        }
    }
    out.sort_by(|a, b| a.device.to_lowercase().cmp(&b.device.to_lowercase()).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

fn app_sessions(pid: u32, dev: u64) -> Vec<IAudioSessionControl2> {
    render_devices_raw()
        .into_iter()
        .filter(|(h, _)| *h == dev)
        .flat_map(|(_, d)| sessions_on(&d))
        .filter(|s| {
            let sys = unsafe { s.IsSystemSoundsSession() }.0 == 0;
            if pid == 0 { sys } else { !sys && unsafe { s.GetProcessId() }.ok() == Some(pid) }
        })
        .collect()
}

/// One app's session volume interfaces, kept briefly (see ENDPOINT_IFACE):
/// a drag or a mute click reuses them instead of enumerating every device
/// and session again per pointer step.
fn app_volumes(pid: u32, dev: u64) -> Vec<ISimpleAudioVolume> {
    if let Some(v) = APP_IFACE.with_borrow(|c| c.iter().find(|(k, _, at)| *k == (pid, dev) && at.elapsed() < IFACE_TTL).map(|(_, v, _)| v.clone())) {
        return v;
    }
    let v: Vec<ISimpleAudioVolume> = app_sessions(pid, dev).into_iter().filter_map(|s| s.cast::<ISimpleAudioVolume>().ok()).collect();
    APP_IFACE.with_borrow_mut(|c| {
        c.retain(|(k, _, _)| *k != (pid, dev));
        c.push(((pid, dev), v.clone(), std::time::Instant::now()));
    });
    v
}

pub fn app_muted(pid: u32, dev: u64) -> Option<bool> {
    state().apps.iter().find(|a| a.pid == pid && a.dev == dev).and_then(|a| a.muted)
}

pub fn set_app_mute(pid: u32, dev: u64, m: bool) {
    if let Ok(mut s) = STATE.lock() {
        for a in s.apps.iter_mut().filter(|a| a.pid == pid && a.dev == dev) {
            a.muted = Some(m);
        }
    }
    for v in app_volumes(pid, dev) {
        let _ = unsafe { v.SetMute(m, null()) };
    }
}

// ---- the mixer snapshot paint reads, and the worker that fills it ----

/// Every slider value and meter level of the Sound page, read in one
/// enumeration by the background worker. Paint asking COM for each row (or
/// the meter timer enumerating sessions on the window thread, where an
/// apartment call can pump messages and stack with clicks and the 4 s
/// refresh) was the Sound page freeze and a crash candidate.
#[derive(Clone, Default)]
struct Snap {
    out: Option<f32>,
    mic: Option<f32>,
    out_muted: Option<bool>,
    mic_muted: Option<bool>,
    out_peak: f32,
    mic_peak: f32,
    /// ((pid, device hash), volume, peak) per app row.
    apps: Vec<((u32, u64), Option<f32>, f32)>,
}

static SNAP: Mutex<Snap> = Mutex::new(Snap { out: None, mic: None, out_muted: None, mic_muted: None, out_peak: 0.0, mic_peak: 0.0, apps: vec![] });

fn snap() -> Snap {
    SNAP.lock().map(|s| s.clone()).unwrap_or_default()
}

/// One enumeration of sliders and meters. Background worker only; a session
/// that vanished since the list was read fails its calls and is skipped.
fn read_snap() -> Snap {
    let mut snap = Snap::default();
    for (mic, vol, muted, peak) in [(false, &mut snap.out, &mut snap.out_muted, &mut snap.out_peak), (true, &mut snap.mic, &mut snap.mic_muted, &mut snap.mic_peak)] {
        if let Some(d) = default_device(mic) {
            if let Ok(e) = unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                *vol = unsafe { e.GetMasterVolumeLevelScalar() }.ok();
                *muted = unsafe { e.GetMute() }.ok().map(|m| m.as_bool());
            }
            *peak = unsafe { d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok().and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0).clamp(0.0, 1.0) };
        }
    }
    for (dev, d) in render_devices_raw() {
        for s in sessions_on(&d) {
            if unsafe { s.GetState() }.map(|st| st == AudioSessionStateExpired).unwrap_or(true) {
                continue; // expired, or gone while we were looking
            }
            let pid = unsafe { s.GetProcessId() }.unwrap_or(0);
            let pid = if unsafe { s.IsSystemSoundsSession() }.0 == 0 { 0 } else { pid };
            let vol = s.cast::<ISimpleAudioVolume>().ok().and_then(|v| unsafe { v.GetMasterVolume() }.ok());
            let peak = s.cast::<IAudioMeterInformation>().ok().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0).clamp(0.0, 1.0);
            match snap.apps.iter_mut().find(|(k, _, _)| *k == (pid, dev)) {
                Some((_, v, p)) => {
                    if v.is_none() {
                        *v = vol;
                    }
                    *p = p.max(peak);
                }
                None => snap.apps.push(((pid, dev), vol, peak)),
            }
        }
    }
    snap
}

/// The default output's mix format ("48000 Hz ..."), read in the worker.
fn mix_format() -> String {
    let Some(d) = default_device(false) else { return String::new() };
    let Ok(client) = (unsafe { d.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else { return String::new() };
    let Ok(fmt) = (unsafe { client.GetMixFormat() }) else { return String::new() };
    if fmt.is_null() {
        return String::new();
    }
    let (rate, channels, bits) = unsafe { ((*fmt).nSamplesPerSec, (*fmt).nChannels, (*fmt).wBitsPerSample) };
    unsafe { CoTaskMemFree(Some(fmt.cast())) };
    if rate == 0 {
        return String::new();
    }
    tf!("{} Гц · {} кан. · {} бит", "{} Hz · {} ch · {} bit", ja: "{} Hz · {} ch · {} bit", pt: "{} Hz · {} canais · {} bits", zh: "{} Hz · {} 声道 · {} 位", es: "{} Hz · {} canales · {} bits", de: "{} Hz · {} Kanäle · {} Bit", fr: "{} Hz · {} canaux · {} bits", tr: "{} Hz · {} kanal · {} bit", tw: "{} Hz · {} 聲道 · {} 位元", cs: "{} Hz · {} kanálů · {} bitů", ko: "{} Hz · {}채널 · {}비트", rate, channels, bits)
}

static WORKER: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);
static GEN: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
static LAST_START: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static LAST_FULL: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Asks the worker to read the Sound page again. The meter timer calls this
/// every 150 ms while the page is open; a read already running, or one that
/// started under 120 ms ago, makes a plain call a no-op. `force` (the page
/// opened, a route changed) always reads, and a forced call during a read
/// replaces its result: the older generation is dropped, never shown.
pub fn refresh_async(force: bool) {
    if !force {
        if BUSY.load(Relaxed) {
            return;
        }
        if LAST_START.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(120))) {
            return;
        }
    } else {
        GEN.fetch_add(1, Relaxed);
    }
    let sent = WORKER.lock().ok().map(|mut w| {
        if w.is_none() {
            let (tx, rx) = mpsc::channel::<bool>();
            // Builder, not spawn: a refused thread must cost the meters, not the process
            if std::thread::Builder::new().name("sound-read".into()).spawn(move || worker(rx)).is_ok() {
                *w = Some(tx);
            }
        }
        let ok = w.as_ref().is_some_and(|tx| tx.send(force).is_ok());
        if !ok {
            *w = None; // a dead worker is started again by the next call
        }
        ok
    });
    let _ = sent;
}

fn worker(rx: mpsc::Receiver<bool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    while let Ok(mut force) = rx.recv() {
        // calls that queued up while reading coalesce into one more read
        while let Ok(next) = rx.try_recv() {
            force |= next;
        }
        let generation = GEN.load(Relaxed);
        BUSY.store(true, Relaxed);
        if let Ok(mut at) = LAST_START.lock() {
            *at = Some(std::time::Instant::now());
        }
        // a panic in a read must not kill the worker (release aborts, so the
        // reads themselves stay panic-free; this only helps dev builds)
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_all(force)));
        BUSY.store(false, Relaxed);
        let Ok((snap, fresh)) = read else { continue };
        if GEN.load(Relaxed) != generation {
            continue; // a forced read replaced this one while it ran
        }
        let rows_changed = state() != fresh;
        if let Ok(mut slot) = SNAP.lock() {
            *slot = snap;
        }
        if let Ok(mut slot) = STATE.lock() {
            *slot = fresh;
        }
        let hwnd = crate::MAIN.load(Relaxed) as windows_sys::Win32::Foundation::HWND;
        if !hwnd.is_null() {
            // wp: the rows themselves changed (an app came or went, a mute
            // flipped), not just the meter levels
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd, crate::WM_SOUND, rows_changed as usize, 0) };
        }
    }
}

/// One full read: sliders/meters and the app list every time; the device
/// lists, names, format and routing answers at most every 4 s (they cost a
/// helper process each), kept from the last read in between.
fn read_all(force: bool) -> (Snap, SoundState) {
    let snap = read_snap();
    let apps = apps_inner();
    let full = force || LAST_FULL.lock().is_ok_and(|at| at.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(4)));
    let mut state = state();
    state.known = true;
    state.apps = apps;
    if full {
        if let Ok(mut at) = LAST_FULL.lock() {
            *at = Some(std::time::Instant::now());
        }
        let list = |mic: bool| winrust_common::audio::devices(mic).into_iter().map(|d| (d.id, d.name, d.default)).collect::<Vec<_>>();
        state.outputs = list(false);
        state.inputs = list(true);
        state.out_name = state.outputs.iter().find(|d| d.2).map_or_else(|| "\u{2014}".into(), |d| d.1.clone());
        state.in_name = state.inputs.iter().find(|d| d.2).map_or_else(|| "\u{2014}".into(), |d| d.1.clone());
        state.format = mix_format();
        state.routing = routing_probe();
        state.routed = if state.routing {
            let mut pids: Vec<u32> = state.apps.iter().map(|a| a.pid).filter(|&pid| pid != 0).collect();
            pids.sort_unstable();
            pids.dedup();
            pids.into_iter().map(|pid| (pid, route_helper(&["get", &pid.to_string()]).filter(|id| !id.is_empty()))).collect()
        } else {
            vec![]
        };
    }
    (snap, state)
}

/// The current level for any mixer row: main output, microphone, or one app.
/// The last snapshot only; paint never calls COM.
pub fn peak_src(src: Src) -> f32 {
    let s = snap();
    match src {
        Src::Out => s.out_peak,
        Src::Mic => s.mic_peak,
        Src::App(pid, dev) => s.apps.iter().find(|(k, _, _)| *k == (pid, dev)).map_or(0.0, |&(_, _, p)| p),
    }
}

// ---- volume and mute ----

/// 0.0..=1.0 from the last snapshot; None when there is no such device (or
/// app), or before the first read. Paint never calls COM.
pub fn volume(src: Src) -> Option<f32> {
    let s = snap();
    match src {
        Src::Out => s.out,
        Src::Mic => s.mic,
        Src::App(pid, dev) => s.apps.iter().find(|(k, _, _)| *k == (pid, dev)).and_then(|&(_, v, _)| v),
    }
}

pub fn set_volume(src: Src, v: f32) {
    let v = v.clamp(0.0, 1.0);
    // the slider follows the hand at once; the next worker read confirms it
    if let Ok(mut s) = SNAP.lock() {
        match src {
        Src::Out => s.out = Some(v),
        Src::Mic => s.mic = Some(v),
        Src::App(pid, dev) => {
            if let Some((_, vol, _)) = s.apps.iter_mut().find(|(k, _, _)| *k == (pid, dev)) {
                *vol = Some(v);
            }
        }
        }
    }
    unsafe {
        match src {
            Src::Out | Src::Mic => {
                let mic = src == Src::Mic;
                if let Some(e) = endpoint(mic) {
                    if e.SetMasterVolumeLevelScalar(v, null()).is_err() {
                        forget_endpoint(mic); // the default device moved: activate afresh next time
                    }
                }
            }
            Src::App(pid, dev) => app_volumes(pid, dev).iter().for_each(|a| drop(a.SetMasterVolume(v, null()))),
        }
    }
}

/// From the last worker read; the switch flips it in place below.
pub fn muted(mic: bool) -> Option<bool> {
    let s = snap();
    if mic { s.mic_muted } else { s.out_muted }
}

pub fn set_mute(mic: bool, m: bool) {
    if let Ok(mut s) = SNAP.lock() {
        if mic {
            s.mic_muted = Some(m);
        } else {
            s.out_muted = Some(m);
        }
    }
    if let Some(e) = endpoint(mic) {
        if unsafe { e.SetMute(m, null()) }.is_err() {
            forget_endpoint(mic);
        }
    }
}

// ---- per-app output routing (undocumented AudioPolicyConfig, GUID-validated) ----

use std::ffi::c_void;
use windows::core::{GUID, HRESULT, HSTRING};

/// The AudioPolicyConfig factory interface GUIDs seen in the wild (pre-21H1, 21H1/Win11, Win10 16299).
/// A factory whose last IInspectable IID is none of these is never called: its vtable may differ.
const POLICY_GUIDS: [GUID; 3] = [
    GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258),
    GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324),
    GUID::from_u128(0x32aa8e18_6496_4e24_9f94_b800e7eccc45),
];

type Vtbl = *const *const c_void;
unsafe fn slot<T>(this: *mut c_void, n: usize) -> T {
    unsafe { std::mem::transmute_copy(&*(*(this as Vtbl)).add(n)) }
}
unsafe fn release(this: *mut c_void) {
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { slot(this, 2) };
    unsafe { f(this) };
}

/// The factory interface this Windows build proved to have (None: none of
/// the known ones), and when that was read. Only the `--audio-route` helper
/// asks; the answer is kept for a minute inside that one call.
static POLICY_GUID: Mutex<Option<(Option<GUID>, std::time::Instant)>> = Mutex::new(None);
static POLICY_BUSY: AtomicBool = AtomicBool::new(false);

/// Which known factory interface this build has, if any. The factory is
/// asked as IInspectable: asking through the IUnknown pointer instead
/// reads vtable slot 3 of a vtable that may have only the three IUnknown
/// slots, which is a call through whatever pointer follows it — the
/// Sound page crash. Every reported IID is checked, not just the last:
/// the order GetIids reports them in is not promised.
fn policy_guid() -> Option<GUID> {
    if let Ok(c) = POLICY_GUID.lock() {
        if let Some((guid, at)) = *c {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return guid;
            }
        }
    }
    if POLICY_BUSY.swap(true, Relaxed) {
        return POLICY_GUID.lock().ok().and_then(|c| *c).and_then(|(guid, _)| guid);
    }
    let guid = unsafe {
        let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        windows::Win32::System::WinRT::RoGetActivationFactory::<IInspectable>(&name).ok().and_then(|factory| {
            let this = factory.as_raw();
            // IInspectable::GetIids is vtable slot 3 of the IInspectable vtable
            let get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT = slot(this, 3);
            let (mut count, mut iids) = (0u32, std::ptr::null_mut::<GUID>());
            let ok = get_iids(this, &mut count, &mut iids).is_ok() && !iids.is_null() && count <= 64;
            let found = ok.then(|| (0..count as usize).map(|i| *iids.add(i)).find(|g| POLICY_GUIDS.contains(g))).flatten();
            if !iids.is_null() {
                windows::Win32::System::Com::CoTaskMemFree(Some(iids.cast()));
            }
            found
        })
    };
    POLICY_BUSY.store(false, Relaxed);
    if let Ok(mut c) = POLICY_GUID.lock() {
        *c = Some((guid, std::time::Instant::now()));
    }
    guid
}

/// The validated AudioPolicyConfig factory (caller releases), or None when this Windows build's
/// factory is unknown or absent: routing is then unavailable, never guessed.
fn policy_factory() -> Option<*mut c_void> {
    let guid = policy_guid()?;
    unsafe {
        let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        let factory = windows::Win32::System::WinRT::RoGetActivationFactory::<IInspectable>(&name).ok()?;
        let this = factory.as_raw();
        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = slot(this, 0);
        let mut out = std::ptr::null_mut();
        if qi(this, &guid, &mut out).is_err() || out.is_null() {
            return None;
        }
        Some(out) // `factory` drops here, releasing the activation reference; `out` holds its own
    }
}

/// True when per-app routing can be called safely on this Windows build.
/// Helper process only; the window reads `state().routing`.
fn routing_available() -> bool {
    policy_guid().is_some()
}

/// The output device id Windows persisted for this app, if any (None: it follows the default,
/// or routing is unavailable on this build). Helper process only.
fn app_output(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let f = policy_factory()?;
    let out = unsafe {
        // GetPersistedDefaultAudioEndpoint: vtable slot 26 (pid, flow eRender=0, role eConsole=0, &HSTRING)
        let get: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT = slot(f, 26);
        let mut hs: *mut c_void = std::ptr::null_mut();
        let ok = get(f, pid, 0, 0, &mut hs).is_ok();
        // taking ownership of the returned HSTRING frees it on drop, on the
        // failure path too (a failed call may still have filled it in)
        let text = (!hs.is_null()).then(|| std::mem::transmute::<*mut c_void, HSTRING>(hs).to_string());
        ok.then_some(text).flatten().filter(|s| !s.is_empty())
    };
    unsafe { release(f) };
    out
}

/// Routes one app to an output device id (empty id: back to the system default). Windows persists
/// the choice per app and rebinds its stream; some apps only move on their next playback. False when
/// routing is unavailable or Windows refused (e.g. the app has no audio session right now).
/// Helper process only.
fn set_app_output(pid: u32, device_id: &str) -> bool {
    if pid == 0 {
        return false;
    }
    let Some(f) = policy_factory() else { return false };
    let ok = unsafe {
        // SetPersistedDefaultAudioEndpoint: vtable slot 25 (pid, flow, role, HSTRING device id)
        let set: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT = slot(f, 25);
        let hs = HSTRING::from(device_id);
        // console + multimedia roles, like Windows' own mixer; communications stays the app's business
        [0, 1].iter().all(|&role| set(f, pid, 0, role, std::mem::transmute_copy(&hs)).is_ok())
    };
    unsafe { release(f) };
    ok
}

// ---- the routing helper process ----

/// Runs one routing question in a helper copy of this exe and returns its
/// one line of stdout. A helper that hangs is killed after 3 s and one that
/// faults in the undocumented vtable simply never answers: both read as
/// "not available", and this window stays alive either way.
fn route_helper(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().ok()?;
    let mut child = std::process::Command::new(exe)
        .arg("--audio-route")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        let _ = tx.send(text);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(text) => {
            let _ = child.wait();
            Some(text.trim().to_string())
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

static ROUTING_CACHE: Mutex<Option<(bool, std::time::Instant)>> = Mutex::new(None);

/// Whether routing answers on this build, asked of the helper at most once
/// a minute (the worker's full read). A dead helper is "not available".
fn routing_probe() -> bool {
    if let Ok(c) = ROUTING_CACHE.lock() {
        if let Some((ok, at)) = *c {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return ok;
            }
        }
    }
    let ok = route_helper(&["probe"]).is_some_and(|answer| answer == "ok");
    if let Ok(mut c) = ROUTING_CACHE.lock() {
        *c = Some((ok, std::time::Instant::now()));
    }
    ok
}

/// Routes one app from the window: the helper does the undocumented call in
/// the background, the outcome is reported honestly, and the page re-reads.
pub fn set_app_output_async(pid: u32, device_id: String) {
    std::thread::spawn(move || {
        let ok = route_helper(&["set", &pid.to_string(), &device_id]).is_some_and(|answer| answer == "ok");
        if !ok {
            crate::note(t!("Не удалось изменить, где играет это приложение. Включите в нём звук и попробуйте ещё раз.", "Could not change where this app plays. Start playing sound in it, then try again.", ja: "このアプリの再生先を変更できませんでした。アプリで音を再生してから、もう一度お試しください。", pt: "Não foi possível mudar onde este app toca. Comece a tocar som nele e tente de novo.", zh: "无法更改此应用的播放位置。请先在应用中播放声音，然后重试。", es: "No se pudo cambiar dónde suena esta app. Reproduce sonido en ella y vuelve a intentarlo.", de: "Der Wiedergabeort dieser App konnte nicht geändert werden. Starten Sie darin Ton und versuchen Sie es erneut.", fr: "Impossible de changer où cette app joue. Lancez du son dedans, puis réessayez.", tr: "Bu uygulamanın nerede çalacağı değiştirilemedi. Uygulamada ses başlatıp yeniden deneyin.", tw: "無法變更此應用程式的播放位置。請先在其中播放聲音，再試一次。", cs: "Nepodařilo se změnit, kde tato aplikace hraje. Spusťte v ní zvuk a zkuste to znovu.", ko: "이 앱이 재생되는 위치를 바꾸지 못했습니다. 앱에서 소리를 재생한 뒤 다시 시도하세요.").to_string());
        }
        refresh_async(true);
    });
}

/// The helper itself (`rust-settings.exe --audio-route probe|get <pid>|set <pid> <device-id>`):
/// the only place the undocumented factory is called. Prints one line.
pub fn run_route_helper(args: &[String]) -> i32 {
    init();
    match args {
        [cmd] if cmd == "probe" => {
            println!("{}", if routing_available() { "ok" } else { "no" });
            0
        }
        [cmd, pid] if cmd == "get" => match pid.parse::<u32>() {
            Ok(pid) => {
                println!("{}", app_output(pid).unwrap_or_default());
                0
            }
            Err(_) => 2,
        },
        [cmd, pid, id] if cmd == "set" => match pid.parse::<u32>() {
            Ok(pid) => {
                // "-" is the empty id (back to the default) on a command line
                println!("{}", if set_app_output(pid, if id == "-" { "" } else { id }) { "ok" } else { "no" });
                0
            }
            Err(_) => 2,
        },
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_starts_unknown_and_snapshot_lookups_are_empty() {
        assert!(!SoundState::default().known);
        assert_eq!(volume(Src::Out), None);
        assert_eq!(peak_src(Src::App(1, 2)), 0.0);
    }

    #[test]
    fn route_helper_refuses_bad_arguments() {
        assert_eq!(run_route_helper(&[]), 2);
        assert_eq!(run_route_helper(&["get".into(), "x".into()]), 2);
        assert_eq!(run_route_helper(&["set".into(), "1".into()]), 2);
    }
}
