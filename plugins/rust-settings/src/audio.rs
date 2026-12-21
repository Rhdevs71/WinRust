//! Sound (Core Audio): volume and mute of the default playback device or microphone, the list of devices with choosing the
//! default one, and the custom volume mixer: every app with a session on ANY active playback device (browser, Spotify,
//! Discord, ...), its own slider, mute, level meter and output choice per app. Apps with their own output setting
//! (Discord) keep it; apps without one (a browser) are routed from here. Routing uses the same undocumented
//! Windows.Media.Internal.AudioPolicyConfig factory Windows' own volume mixer and EarTrumpet use: there is no
//! documented API to move another app's stream, and its interface GUID changed between Windows builds, so the
//! factory is only called when its GUID is one of the known ones below; on an unknown build routing reports
//! unavailable instead of calling into a vtable that may have moved. All calls come from the UI thread (`init` COM).
use std::ptr::null;
pub use winrust_common::audio::{default_name, devices, set_default};
use winrust_common::audio::{default_device, dev_id, dev_name};
use windows::{
    Win32::{
        Media::Audio::{DEVICE_STATE_ACTIVE, Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender},
        System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx},
    },
    core::Interface,
};

pub fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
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

fn endpoint(mic: bool) -> Option<IAudioEndpointVolume> {
    unsafe { default_device(mic)?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() }
}

// ---- apps ----

fn dev_hash(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

/// Every active playback device: (id hash, friendly name, device). The mixer lists sessions on all of
/// them, so an app Discord sent to the headset and Spotify on the speakers each keep their own row.
fn render_devices() -> Vec<(u64, String, IMMDevice)> {
    unsafe {
        let Ok(e) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return vec![] };
        let Ok(col) = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return vec![] };
        (0..col.GetCount().unwrap_or(0))
            .filter_map(|i| col.Item(i).ok())
            .filter_map(|d| dev_id(&d).map(|id| (dev_hash(&id), dev_name(&d), d)))
            .collect()
    }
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
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        ok.then(|| path.rsplit('\\').next().unwrap_or(&path).trim_end_matches(".exe").to_string())
    }
}

/// One mixer row: an app's sessions on one output device.
pub struct AppSess {
    pub pid: u32,
    pub dev: u64,
    pub name: String,
    pub device: String,
    pub muted: Option<bool>,
}

/// The apps with an audio session on any active playback device, one entry per (process, device),
/// grouped by device then name. Expired sessions (the app already closed) are skipped.
pub fn apps() -> Vec<AppSess> {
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
    render_devices()
        .into_iter()
        .filter(|(h, _, _)| *h == dev)
        .flat_map(|(_, _, d)| sessions_on(&d))
        .filter(|s| {
            let sys = unsafe { s.IsSystemSoundsSession() }.0 == 0;
            if pid == 0 { sys } else { !sys && unsafe { s.GetProcessId() }.ok() == Some(pid) }
        })
        .collect()
}

fn app_volumes(pid: u32, dev: u64) -> Vec<ISimpleAudioVolume> {
    app_sessions(pid, dev).into_iter().filter_map(|s| s.cast::<ISimpleAudioVolume>().ok()).collect()
}

pub fn app_muted(pid: u32, dev: u64) -> Option<bool> {
    app_volumes(pid, dev).first().and_then(|v| unsafe { v.GetMute() }.ok()).map(|m| m.as_bool())
}

pub fn set_app_mute(pid: u32, dev: u64, m: bool) {
    for v in app_volumes(pid, dev) {
        let _ = unsafe { v.SetMute(m, null()) };
    }
}

thread_local! { static PEAK_CACHE: std::cell::RefCell<Vec<((u32, u64), f32, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) } }

/// The loudest current peak (0.0..=1.0) of an app's sessions on one device, for the meter bar.
/// Paint asks every frame while the Sound page is open; answers are kept for 120 ms and the meter
/// timer repaints at that rate only on that page, so a closed mixer costs nothing.
pub fn peak(pid: u32, dev: u64) -> f32 {
    if let Some(v) = PEAK_CACHE.with_borrow(|c| c.iter().find(|(k, _, at)| *k == (pid, dev) && at.elapsed() < std::time::Duration::from_millis(120)).map(|&(_, v, _)| v)) {
        return v;
    }
    let v = app_sessions(pid, dev)
        .iter()
        .filter_map(|s| s.cast::<IAudioMeterInformation>().ok())
        .filter_map(|m| unsafe { m.GetPeakValue() }.ok())
        .fold(0.0f32, f32::max)
        .clamp(0.0, 1.0);
    PEAK_CACHE.with_borrow_mut(|c| {
        c.retain(|(k, _, _)| *k != (pid, dev));
        c.push(((pid, dev), v, std::time::Instant::now()));
    });
    v
}

thread_local! { static ENDPOINT_PEAK_CACHE: std::cell::RefCell<Vec<(bool, f32, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) } }

fn endpoint_peak(mic: bool) -> f32 {
    if let Some(v) = ENDPOINT_PEAK_CACHE.with_borrow(|c| c.iter().find(|(m, _, at)| *m == mic && at.elapsed() < std::time::Duration::from_millis(120)).map(|&(_, v, _)| v)) {
        return v;
    }
    let v = unsafe {
        default_device(mic)
            .and_then(|d| d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok())
            .and_then(|m| m.GetPeakValue().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0)
    };
    ENDPOINT_PEAK_CACHE.with_borrow_mut(|c| {
        c.retain(|(m, _, _)| *m != mic);
        c.push((mic, v, std::time::Instant::now()));
    });
    v
}

/// The current level for any mixer row: main output, microphone, or one app.
pub fn peak_src(src: Src) -> f32 {
    match src {
        Src::Out => endpoint_peak(false),
        Src::Mic => endpoint_peak(true),
        Src::App(pid, dev) => peak(pid, dev),
    }
}

// ---- volume and mute ----

// Paint asks for every slider on every frame (a hover animation repaints at the display's rate)
// and each answer activates a COM endpoint — for an app it enumerates every session — so
// answers are kept for 200 ms.
thread_local! { static VOL_CACHE: std::cell::RefCell<Vec<(Src, Option<f32>, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) } }

/// 0.0..=1.0; None when there is no such device (or app).
pub fn volume(src: Src) -> Option<f32> {
    if let Some(v) = VOL_CACHE.with_borrow(|c| c.iter().find(|(s, _, at)| *s == src && at.elapsed() < std::time::Duration::from_millis(200)).map(|&(_, v, _)| v)) {
        return v;
    }
    let v = unsafe {
        match src {
            Src::Out | Src::Mic => endpoint(src == Src::Mic).and_then(|e| e.GetMasterVolumeLevelScalar().ok()),
            Src::App(pid, dev) => app_volumes(pid, dev).first().and_then(|a| a.GetMasterVolume().ok()),
        }
    };
    VOL_CACHE.with_borrow_mut(|c| {
        c.retain(|(s, _, _)| *s != src);
        c.push((src, v, std::time::Instant::now()));
    });
    v
}

pub fn set_volume(src: Src, v: f32) {
    let v = v.clamp(0.0, 1.0);
    VOL_CACHE.with_borrow_mut(|c| {
        c.retain(|(s, _, _)| *s != src);
        c.push((src, Some(v), std::time::Instant::now())); // the slider follows the hand, not the cache's age
    });
    unsafe {
        match src {
            Src::Out | Src::Mic => {
                if let Some(e) = endpoint(src == Src::Mic) {
                    let _ = e.SetMasterVolumeLevelScalar(v, null());
                }
            }
            Src::App(pid, dev) => app_volumes(pid, dev).iter().for_each(|a| drop(a.SetMasterVolume(v, null()))),
        }
    }
}

pub fn muted(mic: bool) -> Option<bool> {
    unsafe { Some(endpoint(mic)?.GetMute().ok()?.as_bool()) }
}

pub fn set_mute(mic: bool, m: bool) {
    if let Some(e) = endpoint(mic) {
        let _ = unsafe { e.SetMute(m, null()) };
    }
}

// ---- per-app output routing (undocumented AudioPolicyConfig, GUID-validated) ----

use std::ffi::c_void;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown};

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

/// The validated AudioPolicyConfig factory (caller releases), or None when this Windows build's
/// factory is unknown or absent: routing is then unavailable, never guessed.
fn policy_factory() -> Option<*mut c_void> {
    unsafe {
        let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        let factory = windows::Win32::System::WinRT::RoGetActivationFactory::<IUnknown>(&name).ok()?;
        let this = factory.as_raw();
        // IInspectable::GetIids is vtable slot 3; the policy interface is the last IID it reports
        let get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT = slot(this, 3);
        let (mut count, mut iids) = (0u32, std::ptr::null_mut::<GUID>());
        if get_iids(this, &mut count, &mut iids).is_err() || count == 0 || iids.is_null() {
            return None;
        }
        let guid = *iids.add(count as usize - 1);
        windows::Win32::System::Com::CoTaskMemFree(Some(iids.cast()));
        if !POLICY_GUIDS.contains(&guid) {
            return None;
        }
        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = slot(this, 0);
        let mut out = std::ptr::null_mut();
        if qi(this, &guid, &mut out).is_err() || out.is_null() {
            return None;
        }
        Some(out) // `factory` drops here, releasing the activation reference; `out` holds its own
    }
}

/// True when per-app routing can be called safely on this Windows build.
pub fn routing_available() -> bool {
    match policy_factory() {
        Some(f) => {
            unsafe { release(f) };
            true
        }
        None => false,
    }
}

/// The output device id Windows persisted for this app, if any (None: it follows the default,
/// or routing is unavailable on this build).
pub fn app_output(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let f = policy_factory()?;
    let out = unsafe {
        // GetPersistedDefaultAudioEndpoint: vtable slot 26 (pid, flow eRender=0, role eConsole=0, &HSTRING)
        let get: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT = slot(f, 26);
        let mut hs: *mut c_void = std::ptr::null_mut();
        let ok = get(f, pid, 0, 0, &mut hs).is_ok() && !hs.is_null();
        // taking ownership of the returned HSTRING frees it on drop
        ok.then(|| std::mem::transmute::<*mut c_void, HSTRING>(hs).to_string()).filter(|s| !s.is_empty())
    };
    unsafe { release(f) };
    out
}

/// Routes one app to an output device id (empty id: back to the system default). Windows persists
/// the choice per app and rebinds its stream; some apps only move on their next playback. False when
/// routing is unavailable or Windows refused (e.g. the app has no audio session right now).
pub fn set_app_output(pid: u32, device_id: &str) -> bool {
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
