//! Sound (Core Audio): volume and mute of the default playback device or microphone, the list of devices with choosing the
//! default one, and the custom volume mixer: every app with a session on ANY active playback device (browser, Spotify,
//! Discord, ...), its own slider, mute, level meter and output choice per app. Apps with their own output setting
//! (Discord) keep it; apps without one (a browser) are routed from here. Routing uses the same undocumented
//! Windows.Media.Internal.AudioPolicyConfig factory Windows' own volume mixer and EarTrumpet use: there is no
//! documented API to move another app's stream, and its interface GUID changed between Windows builds, so the
//! factory is only called when its GUID is one of the known ones below (19041's pre-21H2 GUID included,
//! asked for directly: asking for IInspectable is refused there); on an unknown build routing reports
//! unavailable with the reason instead of calling into a vtable that may have moved. That factory is only ever called in a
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
    /// Why routing is unavailable (a code rows.rs turns into words); "" when it works.
    pub routing_reason: String,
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

static STATE: Mutex<SoundState> = Mutex::new(SoundState { known: false, apps: vec![], routing: false, routing_reason: String::new(), outputs: vec![], inputs: vec![], routed: vec![], out_name: String::new(), in_name: String::new(), format: String::new() });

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
        (state.routing, state.routing_reason) = routing_probe();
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

/// The AudioPolicyConfig factory interface GUIDs seen in the wild:
/// 2a59116d = Windows 10 before 21H2 (the owner's build 19041 included),
/// ab3d4648 = 21H2 / Windows 11, 32aa8e18 = Windows 10.0.16299. The vtable
/// layout (Set at slot 25, Get at 26) is the same for all three; only the
/// IID changed. A factory that proves none of these is never called.
const POLICY_GUIDS: [GUID; 3] = [
    GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324),
    GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258),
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

/// Why routing cannot be called, as a short code the page turns into words.
/// "unknown-guid": the factory answered but with an interface we do not
/// know; "factory-missing": no activation path produced the factory at all.
type RouteErr = &'static str;

/// RoGetActivationFactory from combase.dll (System32 only), loaded at run
/// time like AudioSes below: a `#[link(name = "combase")]` import needs
/// combase.lib on the linker's search path, which the CI toolchain does
/// not provide (LNK1181), while every other WinRT call here goes through
/// the windows crate and needs no import library.
unsafe fn ro_get_activation_factory(class: &HSTRING, iid: &GUID, factory: &mut *mut c_void) -> HRESULT {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    unsafe {
        let dll: Vec<u16> = "combase.dll\0".encode_utf16().collect();
        let module = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return HRESULT::from_win32(126); // ERROR_MOD_NOT_FOUND
        }
        let Some(proc) = GetProcAddress(module, c"RoGetActivationFactory".as_ptr() as *const u8) else {
            return HRESULT::from_win32(127); // ERROR_PROC_NOT_FOUND
        };
        let get: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(proc);
        get(std::mem::transmute_copy(class), iid, factory)
    }
}

/// QueryInterface on a factory pointer for one known GUID.
unsafe fn qi_known(this: *mut c_void, guid: &GUID) -> Option<*mut c_void> {
    unsafe {
        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = slot(this, 0);
        let mut out = std::ptr::null_mut();
        (qi(this, guid, &mut out).is_ok() && !out.is_null()).then_some(out)
    }
}

/// The known GUIDs an IInspectable factory reports, if it reports any.
/// IInspectable::GetIids is vtable slot 3 of the IInspectable vtable;
/// asking through an IUnknown pointer instead would call through whatever
/// follows its three slots.
unsafe fn reported_known(this: *mut c_void) -> Option<GUID> {
    unsafe {
        let get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT = slot(this, 3);
        let (mut count, mut iids) = (0u32, std::ptr::null_mut::<GUID>());
        let ok = get_iids(this, &mut count, &mut iids).is_ok() && !iids.is_null() && count <= 64;
        let found = ok.then(|| (0..count as usize).map(|i| *iids.add(i)).find(|g| POLICY_GUIDS.contains(g))).flatten();
        if !iids.is_null() {
            windows::Win32::System::Com::CoTaskMemFree(Some(iids.cast()));
        }
        found
    }
}

/// The validated AudioPolicyConfig factory (caller releases).
///
/// Three activation paths, in order, all inside the helper process:
/// 1. RoGetActivationFactory asking for each known factory IID directly.
///    This is the path EarTrumpet/SoundSwitch use, and the one that works
///    on build 19041: asking for IInspectable instead (the old code) is
///    refused there, which read as "not available on this PC" even though
///    the 19041 GUID (2a59116d, pre-21H2) was already in the known list.
/// 2. AudioSes.dll's own DllGetActivationFactory, bypassing the WinRT
///    activation lookup, then GetIids validation + QueryInterface.
/// 3. RoGetActivationFactory as IInspectable, GetIids validation + QI.
/// Only a factory that proves a known GUID is ever called through.
fn policy_factory() -> Result<*mut c_void, RouteErr> {
    let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
    let mut unknown = false;
    unsafe {
        // 1. each known IID directly
        for guid in &POLICY_GUIDS {
            let mut out = std::ptr::null_mut();
            let hr = ro_get_activation_factory(&name, guid, &mut out);
            if hr.is_ok() && !out.is_null() {
                return Ok(out);
            }
        }
        // 2. AudioSes.dll DllGetActivationFactory
        if let Some(factory) = audioses_factory(&name) {
            match reported_known(factory) {
                Some(guid) => {
                    let out = qi_known(factory, &guid);
                    release(factory);
                    if let Some(out) = out {
                        return Ok(out);
                    }
                }
                None => {
                    unknown = true;
                    release(factory);
                }
            }
        }
        // 3. activation as IInspectable
        if let Ok(factory) = windows::Win32::System::WinRT::RoGetActivationFactory::<IInspectable>(&name) {
            let this = factory.as_raw();
            match reported_known(this) {
                Some(guid) => {
                    if let Some(out) = qi_known(this, &guid) {
                        return Ok(out); // `factory` drops here; `out` holds its own reference
                    }
                }
                None => unknown = true,
            }
        }
    }
    Err(if unknown { "unknown-guid" } else { "factory-missing" })
}

/// The factory from AudioSes.dll itself (System32 only), as a raw
/// IInspectable pointer the caller releases, or None when the DLL or its
/// export is absent.
unsafe fn audioses_factory(name: &HSTRING) -> Option<*mut c_void> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    unsafe {
        let dll: Vec<u16> = "AudioSes.dll\0".encode_utf16().collect();
        let module = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return None;
        }
        let proc = GetProcAddress(module, c"DllGetActivationFactory".as_ptr() as *const u8)?;
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(proc);
        let mut out = std::ptr::null_mut();
        (get(std::mem::transmute_copy(name), &mut out).is_ok() && !out.is_null()).then_some(out)
    }
}

/// The persisted form of a render endpoint id, which is what
/// SetPersistedDefaultAudioEndpoint expects and Get returns: the raw
/// MMDevice id ("{0.0.0.00000000}.{guid}") wrapped as a device-interface
/// path. Handing over the raw id (the old code) is refused or ignored, so
/// routing looked unavailable even where the factory answered.
fn wrap_device(id: &str) -> String {
    if id.is_empty() || id.starts_with(r"\\?\") {
        id.to_string()
    } else {
        format!(r"\\?\SWD#MMDEVAPI#{id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
    }
}

/// A persisted endpoint id back to the raw MMDevice id the device list uses.
fn unwrap_device(id: &str) -> String {
    let body = id.strip_prefix(r"\\?\SWD#MMDEVAPI#").unwrap_or(id);
    for suffix in ["#{e6327cad-dcec-4949-ae8a-991e976a79d2}", "#{2eef81be-33fa-4800-9670-1cd474972c3f}"] {
        if let Some(raw) = body.strip_suffix(suffix) {
            return raw.to_string();
        }
    }
    body.to_string()
}

/// Ok when per-app routing can be called safely on this Windows build.
/// Helper process only; the window reads `state().routing`.
fn routing_available() -> Result<(), RouteErr> {
    let f = policy_factory()?;
    unsafe { release(f) };
    Ok(())
}

/// The output device id Windows persisted for this app, as a raw MMDevice
/// id (None: it follows the default, or routing is unavailable).
/// Helper process only.
fn app_output(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let f = policy_factory().ok()?;
    let out = unsafe {
        // GetPersistedDefaultAudioEndpoint: vtable slot 26 (pid, flow eRender=0, role eConsole=0, &HSTRING)
        let get: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT = slot(f, 26);
        let mut hs: *mut c_void = std::ptr::null_mut();
        let ok = get(f, pid, 0, 0, &mut hs).is_ok();
        // taking ownership of the returned HSTRING frees it on drop, on the
        // failure path too (a failed call may still have filled it in)
        let text = (!hs.is_null()).then(|| std::mem::transmute::<*mut c_void, HSTRING>(hs).to_string());
        ok.then_some(text).flatten().map(|s| unwrap_device(&s)).filter(|s| !s.is_empty())
    };
    unsafe { release(f) };
    out
}

/// Routes one app to an output device id (empty id: back to the system
/// default). Windows persists the choice per app and rebinds its stream;
/// some apps only move on their next playback. The choice is read back
/// before success is reported. Helper process only.
fn set_app_output(pid: u32, device_id: &str) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(f) = policy_factory() else { return false };
    let ok = unsafe {
        // SetPersistedDefaultAudioEndpoint: vtable slot 25 (pid, flow, role, HSTRING device id)
        let set: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT = slot(f, 25);
        let hs = HSTRING::from(wrap_device(device_id));
        // console + multimedia roles, like Windows' own mixer; communications stays the app's business
        [0, 1].iter().all(|&role| set(f, pid, 0, role, std::mem::transmute_copy(&hs)).is_ok())
    };
    unsafe { release(f) };
    // read back: a call Windows accepted but did not persist is not success
    ok && app_output(pid).as_deref().unwrap_or("") == device_id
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

static ROUTING_CACHE: Mutex<Option<((bool, String), std::time::Instant)>> = Mutex::new(None);

/// Whether routing answers on this build, asked of the helper at most once
/// a minute (the worker's full read). A dead helper is "not available".
fn routing_probe() -> (bool, String) {
    if let Ok(c) = ROUTING_CACHE.lock() {
        if let Some((answer, at)) = &*c {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return answer.clone();
            }
        }
    }
    // a helper that never answers (fault/hang in the undocumented factory)
    // is its own honest reason, not the same as an unknown GUID
    let answer = match route_helper(&["probe"]).as_deref() {
        Some("ok") => (true, String::new()),
        Some(other) => (false, other.strip_prefix("no:").unwrap_or("factory-missing").to_string()),
        None => (false, "helper-dead".to_string()),
    };
    if let Ok(mut c) = ROUTING_CACHE.lock() {
        *c = Some((answer.clone(), std::time::Instant::now()));
    }
    answer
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
            match routing_available() {
                Ok(()) => println!("ok"),
                Err(code) => println!("no:{code}"),
            }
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
    fn device_ids_wrap_and_unwrap() {
        let raw = "{0.0.0.00000000}.{12345678-1234-1234-1234-123456789abc}";
        let wrapped = wrap_device(raw);
        assert_eq!(wrapped, r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{12345678-1234-1234-1234-123456789abc}#{e6327cad-dcec-4949-ae8a-991e976a79d2}");
        assert_eq!(unwrap_device(&wrapped), raw);
        assert_eq!(wrap_device(""), "");
        assert_eq!(wrap_device(&wrapped), wrapped); // already persisted form
        assert_eq!(unwrap_device(raw), raw);
    }

    #[test]
    fn route_helper_refuses_bad_arguments() {
        assert_eq!(run_route_helper(&[]), 2);
        assert_eq!(run_route_helper(&["get".into(), "x".into()]), 2);
        assert_eq!(run_route_helper(&["set".into(), "1".into()]), 2);
    }
}
