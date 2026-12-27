//! Sound (Core Audio): volume and mute of the default playback device or microphone, the list of devices with choosing the
//! default one, and the custom volume mixer: every app with a session on ANY active playback device (browser, Spotify,
//! Discord, ...), its own slider, mute, level meter and output choice per app, plus every app that ever had a session
//! (remembered by exe name in `%APPDATA%\WinRust\settings-sound.txt`, the same line-file style as settings-nav.txt):
//! a silent app keeps its row so its output (and microphone, for apps seen using one) can be preset while it is
//! running but not playing — the persisted-endpoint call needs a live pid, so a closed app's row says to open it
//! first instead of pretending. Its volume slider stays disabled without a session: there is no session volume
//! interface to set, and inventing one would be a fake switch. Apps with their own output setting
//! (Discord) keep it; apps without one (a browser) are routed from here. Routing uses the same undocumented
//! Windows.Media.Internal.AudioPolicyConfig factory Windows' own volume mixer and EarTrumpet use: there is no
//! documented API to move another app's stream, and its interface GUID changed between Windows builds, so the
//! factory is only called when its GUID is one of the known ones below (19041's pre-21H2 GUID included;
//! AudioSes.dll's own activation is asked first on every build, since the WinRT activation lookup is
//! what refuses there); on an unknown build routing reports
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
        Media::Audio::{DEVICE_STATE_ACTIVE, Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, AudioSessionStateActive, AudioSessionStateExpired, IAudioClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eCapture, eRender},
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

/// The routing helper's apartment: multithreaded, the way SoundSwitch and
/// EarTrumpet activate AudioPolicyConfig. Safe here and only here: the
/// helper is a fresh process whose main thread owns no window and pumps
/// no messages, so nothing needs an STA; the window itself keeps `init`.
/// If an apartment is already set (the unit tests call the helper entry
/// in-process) the calls refuse with RPC_E_CHANGED_MODE and that existing
/// apartment is used instead of failing.
fn init_helper() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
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

/// Every active device of one flow: (id hash, device). No friendly name:
/// reading one opens the property store, and the meter poll below runs
/// several times a second while the Sound page is open.
fn devices_raw(mic: bool) -> Vec<(u64, IMMDevice)> {
    unsafe {
        let Ok(e) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return vec![] };
        let Ok(col) = e.EnumAudioEndpoints(if mic { eCapture } else { eRender }, DEVICE_STATE_ACTIVE) else { return vec![] };
        (0..col.GetCount().unwrap_or(0)).filter_map(|i| col.Item(i).ok()).filter_map(|d| dev_id(&d).map(|id| (dev_hash(&id), d))).collect()
    }
}

fn render_devices_raw() -> Vec<(u64, IMMDevice)> {
    devices_raw(false)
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

/// The image file name of a process ("chrome.exe"), from its image path.
/// The exe name is an app's identity in the remembered-apps list below: a
/// pid dies with the session, the exe name is what a later silent row (and
/// the running-process lookup that presets it) matches on.
fn proc_exe(pid: u32) -> Option<String> {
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
        Some(path.rsplit('\\').next().unwrap_or(&path).to_string())
    }
}

/// "chrome.exe" -> "chrome": the display name of an exe file.
fn exe_stem(exe: &str) -> &str {
    let lower = exe.to_lowercase();
    if lower.ends_with(".exe") { &exe[..exe.len() - 4] } else { exe }
}

/// One mixer row: an app's sessions on one output device, or a remembered
/// app with no session right now (`session` false, `dev` 0, no slider or
/// mute: only its output/microphone preset, and only while it is running —
/// `pid` 0 means it is not even running, so nothing can be preset yet).
#[derive(Clone, PartialEq)]
pub struct AppSess {
    /// Representative pid (the lowest of `pids`); rows, sliders and pickers
    /// key on it, the merged group behind it is `pids`.
    pub pid: u32,
    /// Every pid merged into this row: one exe can hold sessions from many
    /// processes (a browser), and they are one app on one device, not one
    /// row per process. Volume, mute and routing act on all of them.
    pub pids: Vec<u32>,
    pub dev: u64,
    pub name: String,
    /// Image file name ("chrome.exe"); "" for system sounds or an app whose
    /// process would not say. The remembered-apps identity.
    pub exe: String,
    pub device: String,
    pub muted: Option<bool>,
    /// A session is actively playing right now (the row says so).
    pub live: bool,
    /// The app has a session on `dev` (false: a remembered, silent row).
    pub session: bool,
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
    /// The persisted microphone per app pid (None: follows the default).
    pub routed_mic: Vec<(u32, Option<String>)>,
    /// Apps seen using a microphone (representative pid, name, every merged
    /// pid of that exe), live or remembered and
    /// running: the per-app microphone rows. A closed app is absent: the
    /// persisted-endpoint call needs a live pid, like the output preset.
    pub mic_apps: Vec<(u32, String, Vec<u32>)>,
    pub out_name: String,
    pub in_name: String,
    /// The default output's mix format as text, "" when Windows would not say.
    pub format: String,
}

static STATE: Mutex<SoundState> = Mutex::new(SoundState { known: false, apps: vec![], routing: false, routing_reason: String::new(), outputs: vec![], inputs: vec![], routed: vec![], routed_mic: vec![], mic_apps: vec![], out_name: String::new(), in_name: String::new(), format: String::new() });

pub fn state() -> SoundState {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

fn apps_inner() -> Vec<AppSess> {
    let mut out: Vec<AppSess> = vec![];
    for (dev, device, d) in render_devices() {
        for s in sessions_on(&d) {
            // AudioSessionStateExpired == 2: the stream is gone, Windows' own mixer hides it too
            let state = unsafe { s.GetState() }.ok();
            if state == Some(AudioSessionStateExpired) {
                continue;
            }
            let pid = unsafe { s.GetProcessId() }.unwrap_or(0);
            let system = unsafe { s.IsSystemSoundsSession() }.0 == 0; // S_OK: it is the system sounds session
            let pid = if system { 0 } else { pid };
            if out.iter().any(|o| o.pid == pid && o.dev == dev) {
                continue; // same process, second session on this device
            }
            let exe = if pid == 0 { String::new() } else { proc_exe(pid).unwrap_or_default() };
            let name = if pid == 0 {
                t!("Системные звуки", "System sounds", ja: "システム サウンド", pt: "Sons do sistema", zh: "系统声音", es: "Sonidos del sistema", de: "Systemklänge", fr: "Sons système", tr: "Sistem sesleri", tw: "系統音效", cs: "Systémové zvuky", ko: "시스템 소리").to_string()
            } else if exe.is_empty() {
                t!("Приложение", "App", ja: "アプリ", pt: "App", zh: "应用", cs: "Aplikace", es: "App", de: "App", fr: "App", tr: "Uygulama", tw: "應用程式", ko: "앱").to_string()
            } else {
                exe_stem(&exe).to_string()
            };
            let muted = s.cast::<ISimpleAudioVolume>().ok().and_then(|v| unsafe { v.GetMute() }.ok()).map(|m| m.as_bool());
            out.push(AppSess { pid, pids: vec![pid], dev, name, exe, device: device.clone(), muted, live: state == Some(AudioSessionStateActive), session: true });
        }
    }
    let mut out = group_apps(out);
    out.sort_by(|a, b| a.device.to_lowercase().cmp(&b.device.to_lowercase()).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Merges duplicate rows of one app on one device: same exe (any case) and
/// same device hash become one row carrying every pid, so a browser with a
/// session per tab process is one mixer row whose slider, mute and output
/// choice move all of them. Rows with no exe identity (system sounds aside,
/// pid 0) are never merged: two unknown apps are not one app. The merged
/// row is live when any session is, and muted only when every session that
/// answered is muted (a mixed group reads as on, and muting it mutes all).
fn group_apps(rows: Vec<AppSess>) -> Vec<AppSess> {
    let mut out: Vec<AppSess> = vec![];
    for row in rows {
        let key = (!row.exe.is_empty() || row.pid == 0).then(|| (row.exe.to_lowercase(), row.dev));
        match key.and_then(|k| out.iter_mut().find(|o| o.dev == k.1 && o.exe.to_lowercase() == k.0)) {
            Some(group) => {
                group.pids.extend(row.pids);
                group.pids.sort_unstable();
                group.pids.dedup();
                group.pid = group.pids.iter().copied().filter(|&pid| pid != 0).min().unwrap_or(0);
                group.live |= row.live;
                group.muted = match (group.muted, row.muted) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    _ => None,
                };
            }
            None => out.push(row),
        }
    }
    out
}

/// Apps with a live microphone session: (pid, exe, name), one per pid.
/// Full reads only: it enumerates every capture device, and the meter poll
/// does not need it several times a second.
fn mic_apps_inner() -> Vec<(u32, String, String)> {
    let mut out: Vec<(u32, String, String)> = vec![];
    for (_, d) in devices_raw(true) {
        for s in sessions_on(&d) {
            if unsafe { s.GetState() }.map(|st| st == AudioSessionStateExpired).unwrap_or(false) {
                continue;
            }
            if unsafe { s.IsSystemSoundsSession() }.0 == 0 {
                continue;
            }
            let pid = unsafe { s.GetProcessId() }.unwrap_or(0);
            if pid == 0 || out.iter().any(|(p, _, _)| *p == pid) {
                continue;
            }
            let exe = proc_exe(pid).unwrap_or_default();
            if exe.is_empty() {
                continue;
            }
            out.push((pid, exe.clone(), exe_stem(&exe).to_string()));
        }
    }
    out
}

// ---- remembered apps: silent rows that can still be preset ----

/// One remembered app: it had a session once, so it keeps a row (and its
/// output/microphone preset) while silent. `mic`: seen using a microphone.
#[derive(Clone, PartialEq, Debug)]
struct KnownApp {
    exe: String, // lower case file name, the identity
    name: String,
    mic: bool,
}

const KNOWN_CAP: usize = 24;

fn known_file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\settings-sound.txt"))
}

/// "exe\tname\tmic" lines, the settings-nav.txt line-file style. Anything
/// malformed is skipped, never trusted: the file is the user's own, but a
/// hand edit must not turn into a row with a path or a control character.
fn parse_known(text: &str) -> Vec<KnownApp> {
    let mut out: Vec<KnownApp> = vec![];
    for line in text.lines().take(KNOWN_CAP * 2) {
        let mut parts = line.split('\t');
        let (Some(exe), Some(name)) = (parts.next(), parts.next()) else { continue };
        let exe = exe.trim().to_lowercase();
        let name = name.trim();
        if exe.len() > 64 || !exe.ends_with(".exe") || exe_stem(&exe).is_empty() || exe.contains(['\\', '/', '\t']) || name.is_empty() || name.chars().count() > 64 {
            continue;
        }
        if out.iter().any(|k| k.exe == exe) {
            continue;
        }
        out.push(KnownApp { exe, name: name.to_string(), mic: parts.next().is_some_and(|m| m.trim() == "1") });
        if out.len() >= KNOWN_CAP {
            break;
        }
    }
    out
}

fn serialize_known(known: &[KnownApp]) -> String {
    known.iter().map(|k| format!("{}\t{}\t{}\n", k.exe, k.name, k.mic as u8)).collect()
}

/// Folds apps seen with a session into the remembered list; true when it
/// changed (and so is worth writing). The microphone flag only ever turns
/// on: an app that used a mic once keeps its microphone row.
fn merge_known(known: &mut Vec<KnownApp>, seen: &[(String, String, bool)]) -> bool {
    let mut changed = false;
    for (exe, name, mic) in seen {
        let exe = exe.to_lowercase();
        if exe.is_empty() || !exe.ends_with(".exe") {
            continue;
        }
        match known.iter_mut().find(|k| k.exe == exe) {
            Some(k) => {
                if *mic && !k.mic {
                    k.mic = true;
                    changed = true;
                }
                if !name.is_empty() && k.name != *name {
                    k.name = name.clone();
                    changed = true;
                }
            }
            None => {
                known.push(KnownApp { exe, name: name.clone(), mic: *mic });
                changed = true;
            }
        }
    }
    while known.len() > KNOWN_CAP {
        known.remove(0); // the longest-remembered goes first
        changed = true;
    }
    changed
}

static KNOWN: Mutex<Option<Vec<KnownApp>>> = Mutex::new(None);

/// The remembered apps, read from disk once; `remember` keeps the cache and
/// the file in step. Worker thread only (file IO off the window).
fn known_apps() -> Vec<KnownApp> {
    if let Ok(mut slot) = KNOWN.lock() {
        if slot.is_none() {
            *slot = Some(
                known_file()
                    .and_then(|p| {
                        use std::io::Read;
                        if std::fs::metadata(&p).map_or(true, |m| !m.is_file() || m.len() > 64 * 1024) {
                            return None;
                        }
                        let mut text = String::new();
                        std::fs::File::open(p).ok()?.take(64 * 1024).read_to_string(&mut text).ok()?;
                        Some(parse_known(&text))
                    })
                    .unwrap_or_default(),
            );
        }
        return slot.clone().unwrap_or_default();
    }
    vec![]
}

fn remember_apps(seen: &[(String, String, bool)]) {
    use std::io::Write;
    let mut known = known_apps();
    if !merge_known(&mut known, seen) {
        return;
    }
    if let Ok(mut slot) = KNOWN.lock() {
        *slot = Some(known.clone());
    }
    // atomic like settings-nav.txt: a crash mid-write must not truncate it
    let Some(path) = known_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(serialize_known(&known).as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The running pid of each wanted exe (lower case names), lowest pid first:
/// for a multi-process app (a browser) the earliest process is the main
/// one, and the persisted endpoint Windows stores is keyed by the app, so
/// presetting through it is what the next session inherits. Full reads only.
fn running_pids(wanted: &[String]) -> Vec<(String, u32)> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{Diagnostics::ToolHelp::*, Threading::GetCurrentProcessId},
    };
    if wanted.is_empty() {
        return vec![];
    }
    let mut out: Vec<(String, u32)> = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return vec![];
        }
        let own = GetCurrentProcessId();
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let exe = String::from_utf16_lossy(&e.szExeFile).trim_end_matches('\0').to_lowercase();
            if e.th32ProcessID > 4 && e.th32ProcessID != own && wanted.contains(&exe) {
                match out.iter_mut().find(|(x, _)| *x == exe) {
                    Some((_, pid)) => *pid = (*pid).min(e.th32ProcessID),
                    None => out.push((exe, e.th32ProcessID)),
                }
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

/// Remembered apps with no session right now, as silent mixer rows after
/// the live ones. `running` gives each its preset pid (0: not running).
fn silent_rows(known: &[KnownApp], live_exes: &[String], running: &[(String, u32)]) -> Vec<AppSess> {
    let mut rows: Vec<AppSess> = known
        .iter()
        .filter(|k| !live_exes.contains(&k.exe))
        .map(|k| AppSess {
            pid: running.iter().find(|(x, _)| *x == k.exe).map_or(0, |&(_, pid)| pid),
            pids: running.iter().find(|(x, _)| *x == k.exe).map_or_else(Vec::new, |&(_, pid)| vec![pid]),
            dev: 0,
            name: k.name.clone(),
            exe: k.exe.clone(),
            device: String::new(),
            muted: None,
            live: false,
            session: false,
        })
        .collect();
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    rows
}

/// Every pid behind one mixer row (its merged group), or just the pid
/// itself when the row is gone from the last read.
fn group_pids(pid: u32, dev: u64) -> Vec<u32> {
    state()
        .apps
        .iter()
        .find(|a| a.dev == dev && (a.pid == pid || a.pids.contains(&pid)))
        .map(|a| if a.pids.is_empty() { vec![a.pid] } else { a.pids.clone() })
        .unwrap_or_else(|| vec![pid])
}

fn app_sessions(pid: u32, dev: u64) -> Vec<IAudioSessionControl2> {
    let pids = group_pids(pid, dev);
    render_devices_raw()
        .into_iter()
        .filter(|(h, _)| *h == dev)
        .flat_map(|(_, d)| sessions_on(&d))
        .filter(|s| {
            let sys = unsafe { s.IsSystemSoundsSession() }.0 == 0;
            if pid == 0 { sys } else { !sys && unsafe { s.GetProcessId() }.ok().is_some_and(|p| pids.contains(&p)) }
        })
        .collect()
}

/// One app's session volume interfaces, kept briefly (see ENDPOINT_IFACE):
/// a drag or a mute click reuses them instead of enumerating every device
/// and session again per pointer step.
fn app_volumes(pid: u32, dev: u64) -> Vec<ISimpleAudioVolume> {
    if dev == 0 {
        return vec![]; // a remembered, silent row: no session, nothing to set
    }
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
    if dev == 0 {
        return; // a remembered, silent row has no session to mute
    }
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
/// lists, names, format, routing answers and the remembered/silent rows at
/// most every 4 s (they cost helper processes and a process snapshot), kept
/// from the last read in between. A forced read (the page opened, the retry
/// button, a route just changed) also re-probes routing instead of trusting
/// the minute-old cached answer: opening the page is the user asking again.
fn read_all(force: bool) -> (Snap, SoundState) {
    let snap = read_snap();
    let mut apps = apps_inner();
    let full = force || LAST_FULL.lock().is_ok_and(|at| at.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(4)));
    let mut state = state();
    state.known = true;
    if full {
        if let Ok(mut at) = LAST_FULL.lock() {
            *at = Some(std::time::Instant::now());
        }
        let mic_live = mic_apps_inner();
        // every app with a session now is remembered for when it goes silent
        let mut seen: Vec<(String, String, bool)> = apps.iter().filter(|a| a.pid != 0 && !a.exe.is_empty()).map(|a| (a.exe.clone(), a.name.clone(), false)).collect();
        seen.extend(mic_live.iter().map(|(_, exe, name)| (exe.clone(), name.clone(), true)));
        remember_apps(&seen);
        let known = known_apps();
        let live_exes: Vec<String> = seen.iter().map(|(exe, _, _)| exe.to_lowercase()).collect();
        let mic_exes: Vec<String> = mic_live.iter().map(|(_, exe, _)| exe.to_lowercase()).collect();
        // running pids are wanted for silent rows, and for remembered
        // microphone apps whose mic is quiet right now (even while the app
        // itself is playing sound: its mic preset still needs a pid)
        let wanted: Vec<String> = known.iter().filter(|k| !live_exes.contains(&k.exe) || (k.mic && !mic_exes.contains(&k.exe))).map(|k| k.exe.clone()).collect();
        let running = running_pids(&wanted);
        apps.extend(silent_rows(&known, &live_exes, &running));
        // microphone rows: using one now, or remembered for it and running
        // one microphone row per exe, every pid of it merged (routing a
        // browser's microphone must move all its processes, not one tab)
        let mut mic_by_exe: Vec<(String, u32, String, Vec<u32>)> = vec![];
        for (pid, exe, name) in &mic_live {
            let key = exe.to_lowercase();
            match mic_by_exe.iter_mut().find(|(k, _, _, _)| *k == key) {
                Some((_, rep, _, pids)) => {
                    if !pids.contains(pid) {
                        pids.push(*pid);
                        pids.sort_unstable();
                    }
                    *rep = (*rep).min(*pid);
                }
                None => mic_by_exe.push((key, *pid, name.clone(), vec![*pid])),
            }
        }
        let mut mic_apps: Vec<(u32, String, Vec<u32>)> = mic_by_exe.into_iter().map(|(_, pid, name, pids)| (pid, name, pids)).collect();
        for k in known.iter().filter(|k| k.mic && !mic_exes.contains(&k.exe)) {
            let pid = running.iter().find(|(x, _)| *x == k.exe).map(|&(_, pid)| pid).or_else(|| apps.iter().find(|a| a.exe.to_lowercase() == k.exe && a.pid != 0).map(|a| a.pid));
            if let Some(pid) = pid {
                if !mic_apps.iter().any(|(p, _, pids)| *p == pid || pids.contains(&pid)) {
                    // a remembered app playing sound now carries its whole group
                    let pids = apps.iter().find(|a| a.exe.to_lowercase() == k.exe).map_or_else(|| vec![pid], |a| a.pids.clone());
                    mic_apps.push((pid, k.name.clone(), pids));
                }
            }
        }
        mic_apps.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        state.mic_apps = mic_apps;
        let list = |mic: bool| winrust_common::audio::devices(mic).into_iter().map(|d| (d.id, d.name, d.default)).collect::<Vec<_>>();
        state.outputs = list(false);
        state.inputs = list(true);
        state.out_name = state.outputs.iter().find(|d| d.2).map_or_else(|| "\u{2014}".into(), |d| d.1.clone());
        state.in_name = state.inputs.iter().find(|d| d.2).map_or_else(|| "\u{2014}".into(), |d| d.1.clone());
        state.format = mix_format();
        (state.routing, state.routing_reason) = routing_probe(force);
        (state.routed, state.routed_mic) = if state.routing {
            let mut pids: Vec<u32> = apps.iter().map(|a| a.pid).chain(state.mic_apps.iter().map(|(pid, _, _)| *pid)).filter(|&pid| pid != 0).collect();
            pids.sort_unstable();
            pids.dedup();
            // one helper per app answers both flows ("output\nmicrophone")
            let answers: Vec<(u32, Option<String>, Option<String>)> = pids
                .into_iter()
                .map(|pid| {
                    let answer = route_helper(&["get", &pid.to_string()]).unwrap_or_default();
                    let mut lines = answer.lines();
                    let out = lines.next().map(str::trim).filter(|id| !id.is_empty()).map(str::to_string);
                    let mic = lines.next().map(str::trim).filter(|id| !id.is_empty()).map(str::to_string);
                    (pid, out, mic)
                })
                .collect();
            (answers.iter().map(|(pid, out, _)| (*pid, out.clone())).collect(), answers.into_iter().map(|(pid, _, mic)| (pid, mic)).collect())
        } else {
            (vec![], vec![])
        };
    } else {
        // meter reads keep the last silent rows, minus any app that just
        // came back with a session of its own
        let live_exes: Vec<String> = apps.iter().map(|a| a.exe.to_lowercase()).collect();
        let silent: Vec<AppSess> = state.apps.iter().filter(|a| !a.session && !live_exes.contains(&a.exe)).cloned().collect();
        apps.extend(silent);
    }
    state.apps = apps;
    (snap, state)
}

/// The current level for any mixer row: main output, microphone, or one app.
/// The last snapshot only; paint never calls COM.
pub fn peak_src(src: Src) -> f32 {
    let s = snap();
    match src {
        Src::Out => s.out_peak,
        Src::Mic => s.mic_peak,
        // a merged row peaks at its loudest process
        Src::App(pid, dev) => {
            let pids = group_pids(pid, dev);
            s.apps.iter().filter(|(k, _, _)| k.1 == dev && pids.contains(&k.0)).map(|&(_, _, p)| p).fold(0.0, f32::max)
        }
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
        Src::App(pid, dev) => {
            let pids = group_pids(pid, dev);
            s.apps.iter().filter(|(k, _, _)| k.1 == dev && pids.contains(&k.0)).find_map(|&(_, v, _)| v)
        }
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
            let pids = group_pids(pid, dev);
            for (_, vol, _) in s.apps.iter_mut().filter(|(k, _, _)| k.1 == dev && pids.contains(&k.0)) {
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

/// Why routing cannot be called: a short code the page turns into words,
/// then the HRESULT each activation path answered, so a failure on a real
/// PC is diagnosable from the row itself instead of a shrug. Shape:
/// "factory-missing:audioses=0x80040154;roget-ab3d4648=0x80040154;...".
/// "unknown-guid": the factory answered but with an interface we do not
/// know; "factory-missing": no activation path produced the factory at all.
type RouteErr = String;

fn hr_text(hr: HRESULT) -> String {
    format!("0x{:08X}", hr.0 as u32)
}

unsafe fn add_ref(this: *mut c_void) {
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { slot(this, 1) };
    unsafe { f(this) };
}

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
        // HSTRING audit: the class name is an input handle the callee
        // borrows, never consumes; `class` stays owned by the caller and
        // is freed by its drop, so copying the handle bits is exact.
        get(std::mem::transmute_copy(class), iid, factory)
    }
}

/// QueryInterface on a factory pointer for one known GUID; the HRESULT is
/// kept for the probe diagnostics instead of being flattened to None.
unsafe fn qi_known(this: *mut c_void, guid: &GUID) -> Result<*mut c_void, HRESULT> {
    unsafe {
        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = slot(this, 0);
        let mut out = std::ptr::null_mut();
        let hr = qi(this, guid, &mut out);
        if hr.is_ok() && !out.is_null() { Ok(out) } else if hr.is_ok() { Err(HRESULT(0x8000_4003u32 as i32)) } else { Err(hr) } // E_POINTER: success with no pointer is not success
    }
}

/// The known GUID an IInspectable factory reports, if any, with the
/// GetIids HRESULT and reported count for diagnostics.
/// IInspectable::GetIids is vtable slot 3 of the IInspectable vtable;
/// asking through an IUnknown pointer instead would call through whatever
/// follows its three slots.
unsafe fn reported_known(this: *mut c_void) -> (Option<GUID>, HRESULT, u32) {
    unsafe {
        let get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT = slot(this, 3);
        let (mut count, mut iids) = (0u32, std::ptr::null_mut::<GUID>());
        let hr = get_iids(this, &mut count, &mut iids);
        let ok = hr.is_ok() && !iids.is_null() && count <= 64;
        let found = ok.then(|| (0..count as usize).map(|i| *iids.add(i)).find(|g| POLICY_GUIDS.contains(g))).flatten();
        if !iids.is_null() {
            windows::Win32::System::Com::CoTaskMemFree(Some(iids.cast()));
        }
        (found, hr, count)
    }
}

/// Validates an IInspectable factory pointer (borrowed; the caller keeps
/// its own reference and the returned pointer carries a new one).
/// GetIids must name a known GUID. When it does but QueryInterface for
/// that very GUID is refused (the pre-21H2 behaviour this page kept
/// hitting), the pointer itself is used and slots 25/26 are called
/// directly: the object has already proved which interface it is, the
/// vtable layout for the known GUIDs is the same, the call runs only in
/// the helper, and a set is read back before it counts as success.
/// When GetIids names nothing known, QueryInterface for each known GUID
/// is still tried before giving up: it is safe, and a success there is
/// the same proof.
unsafe fn validated_factory(this: *mut c_void, source: &str, notes: &mut Vec<String>, unknown: &mut bool) -> Option<*mut c_void> {
    unsafe {
        let (known, hr, count) = reported_known(this);
        notes.push(format!("{source}-getiids={}({count})", hr_text(hr)));
        if let Some(guid) = known {
            return match qi_known(this, &guid) {
                Ok(out) => Some(out),
                Err(hr) => {
                    notes.push(format!("{source}-qi-{:08x}={} direct-slot", guid.data1, hr_text(hr)));
                    add_ref(this);
                    Some(this)
                }
            };
        }
        if hr.is_ok() && count > 0 {
            *unknown = true; // it answered, with an interface we do not know
        }
        for guid in &POLICY_GUIDS {
            match qi_known(this, guid) {
                Ok(out) => return Some(out),
                Err(hr) => notes.push(format!("{source}-qi-{:08x}={}", guid.data1, hr_text(hr))),
            }
        }
        None
    }
}

/// The validated AudioPolicyConfig factory (caller releases).
///
/// Three activation paths, in order, all inside the helper process:
/// 1. AudioSes.dll's own DllGetActivationFactory, bypassing the WinRT
///    activation lookup, then GetIids validation + QueryInterface (or the
///    direct-slot fallback above). First on every build, pre-21H2
///    included: it is the DLL that implements the class, so it cannot be
///    refused by the activation lookup the way RoGetActivationFactory is
///    on build 19041, and asking it first costs nothing where RoGet works.
/// 2. RoGetActivationFactory asking for each known factory IID directly
///    (the EarTrumpet/SoundSwitch path).
/// 3. RoGetActivationFactory as IInspectable, GetIids validation + QI.
/// Only a factory that proves a known GUID is ever called through, and
/// every refusal's HRESULT rides along in the error for the probe row.
fn policy_factory() -> Result<*mut c_void, RouteErr> {
    let name = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
    let (mut unknown, mut notes) = (false, Vec::new());
    unsafe {
        // 1. AudioSes.dll DllGetActivationFactory
        match audioses_factory(&name) {
            Ok(factory) => {
                let out = validated_factory(factory, "audioses", &mut notes, &mut unknown);
                release(factory);
                if let Some(out) = out {
                    return Ok(out);
                }
            }
            Err(hr) => notes.push(format!("audioses={}", hr_text(hr))),
        }
        // 2. each known IID directly
        for guid in &POLICY_GUIDS {
            let mut out = std::ptr::null_mut();
            let hr = ro_get_activation_factory(&name, guid, &mut out);
            if hr.is_ok() && !out.is_null() {
                return Ok(out);
            }
            notes.push(format!("roget-{:08x}={}", guid.data1, hr_text(hr)));
        }
        // 3. activation as IInspectable
        match windows::Win32::System::WinRT::RoGetActivationFactory::<IInspectable>(&name) {
            Ok(factory) => {
                if let Some(out) = validated_factory(factory.as_raw(), "roget-inspectable", &mut notes, &mut unknown) {
                    return Ok(out); // `factory` drops here; `out` holds its own reference
                }
            }
            Err(e) => notes.push(format!("roget-inspectable={}", hr_text(e.code()))),
        }
    }
    Err(format!("{}:{}", if unknown { "unknown-guid" } else { "factory-missing" }, notes.join(";")))
}

/// The factory from AudioSes.dll itself (System32 only), as a raw
/// IInspectable pointer the caller releases, or the HRESULT that refused.
unsafe fn audioses_factory(name: &HSTRING) -> Result<*mut c_void, HRESULT> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    unsafe {
        let dll: Vec<u16> = "AudioSes.dll\0".encode_utf16().collect();
        let module = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return Err(HRESULT::from_win32(126)); // ERROR_MOD_NOT_FOUND
        }
        let Some(proc) = GetProcAddress(module, c"DllGetActivationFactory".as_ptr() as *const u8) else {
            return Err(HRESULT::from_win32(127)); // ERROR_PROC_NOT_FOUND
        };
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(proc);
        // same borrowed-HSTRING contract as RoGetActivationFactory above
        let mut out = std::ptr::null_mut();
        let hr = get(std::mem::transmute_copy(name), &mut out);
        if hr.is_ok() && !out.is_null() { Ok(out) } else if hr.is_ok() { Err(HRESULT(0x8000_4003u32 as i32)) } else { Err(hr) }
    }
}

/// The persisted form of an endpoint id, which is what
/// SetPersistedDefaultAudioEndpoint expects and Get returns: the raw
/// MMDevice id ("{0.0.0.00000000}.{guid}") wrapped as a device-interface
/// path, with the render or capture interface class as its tail. Handing
/// over the raw id (the old code) is refused or ignored, so routing looked
/// unavailable even where the factory answered.
fn wrap_device(id: &str, mic: bool) -> String {
    if id.is_empty() || id.starts_with(r"\\?\") {
        id.to_string()
    } else if mic {
        format!(r"\\?\SWD#MMDEVAPI#{id}#{{2eef81be-33fa-4800-9670-1cd474972c3f}}")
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

/// Every role a per-app route is set for: eConsole, eMultimedia and
/// eCommunications. Leaving communications out (the old code) meant a
/// voice app could keep talking through the old device while its other
/// sounds moved; Windows' own mixer sets all three.
const ROUTE_ROLES: [i32; 3] = [0, 1, 2];

/// The device id Windows persisted for this app on one flow and role, as a
/// raw MMDevice id (None: it follows the default, or routing is
/// unavailable). Helper process only.
fn app_endpoint(pid: u32, mic: bool, role: i32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let f = policy_factory().ok()?;
    let out = unsafe {
        // GetPersistedDefaultAudioEndpoint: vtable slot 26 (pid, flow eRender=0/eCapture=1, role, &HSTRING)
        let get: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT = slot(f, 26);
        let mut hs: *mut c_void = std::ptr::null_mut();
        let ok = get(f, pid, mic as i32, role, &mut hs).is_ok();
        // taking ownership of the returned HSTRING frees it on drop, on the
        // failure path too (a failed call may still have filled it in)
        let text = (!hs.is_null()).then(|| std::mem::transmute::<*mut c_void, HSTRING>(hs).to_string());
        ok.then_some(text).flatten().map(|s| unwrap_device(&s)).filter(|s| !s.is_empty())
    };
    unsafe { release(f) };
    out
}

/// Routes one app to a device id on one flow (empty id: back to the system
/// default), for every role. Windows persists the choice per app and
/// rebinds its stream; some apps only move on their next playback. The
/// choice is read back on every role before success is reported — that
/// read-back is also what keeps the microphone preset honest on a build
/// whose factory takes the call but does not persist a capture route:
/// it reports failure instead of showing a switch that did nothing.
/// Helper process only.
fn set_app_endpoint(pid: u32, device_id: &str, mic: bool) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(f) = policy_factory() else { return false };
    let ok = unsafe {
        // SetPersistedDefaultAudioEndpoint: vtable slot 25 (pid, flow, role, HSTRING device id)
        let set: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT = slot(f, 25);
        // borrowed by each role call (the factory copies what it persists);
        // `hs` drops once, after all three, freeing the one handle
        let hs = HSTRING::from(wrap_device(device_id, mic));
        ROUTE_ROLES.iter().all(|&role| set(f, pid, mic as i32, role, std::mem::transmute_copy(&hs)).is_ok())
    };
    unsafe { release(f) };
    // read back: a call Windows accepted but did not persist is not success
    ok && ROUTE_ROLES.iter().all(|&role| app_endpoint(pid, mic, role).as_deref().unwrap_or("") == device_id)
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
/// a minute on the worker's own full reads. A forced read (page opened,
/// retry pressed) always asks again. A dead helper is "not available".
fn routing_probe(force: bool) -> (bool, String) {
    if !force {
        if let Ok(c) = ROUTING_CACHE.lock() {
            if let Some((answer, at)) = &*c {
                if at.elapsed() < std::time::Duration::from_secs(60) {
                    return answer.clone();
                }
            }
        }
    }
    // Each way the helper can fail is its own honest reason: never
    // answering (fault/hang in the undocumented factory), answering with
    // nothing at all, and answering something unrecognisable are three
    // different Windows behaviours and must not collapse into one code.
    let answer = match route_helper(&["probe"]).as_deref() {
        Some("ok") => (true, String::new()),
        Some("") => (false, "helper-empty".to_string()),
        Some(other) => match other.strip_prefix("no:") {
            Some("") => (false, "helper-empty".to_string()),
            Some(code) => (false, code.to_string()),
            None => (false, format!("helper-bad:{}", other.chars().take(80).collect::<String>())),
        },
        None => (false, "helper-dead".to_string()),
    };
    if let Ok(mut c) = ROUTING_CACHE.lock() {
        *c = Some((answer.clone(), std::time::Instant::now()));
    }
    answer
}

/// Routes one app from the window: the helper does the undocumented call in
/// the background, the outcome is reported honestly, and the page re-reads.
/// Routes one app from the window (output, or microphone when `mic`): the
/// helper does the undocumented call in the background, the outcome is
/// reported honestly, and the page re-reads.
pub fn set_app_route_async(pid: u32, device_id: String, mic: bool) {
    // a merged row routes every process of the app, not only the
    // representative pid the picker carries
    let st = state();
    // every device row of the same exe too: its processes may differ per device
    let exe = st.apps.iter().find(|a| a.pid == pid || a.pids.contains(&pid)).map(|a| a.exe.to_lowercase()).filter(|e| !e.is_empty());
    let mut pids: Vec<u32> = st
        .apps
        .iter()
        .filter(|a| a.pid == pid || a.pids.contains(&pid) || exe.as_deref().is_some_and(|e| a.exe.to_lowercase() == e))
        .flat_map(|a| a.pids.clone())
        .collect();
    pids.extend(st.mic_apps.iter().filter(|(rep, _, group)| *rep == pid || group.contains(&pid)).flat_map(|(_, _, group)| group.clone()));
    if pids.is_empty() {
        pids.push(pid);
    }
    pids.sort_unstable();
    pids.dedup();
    std::thread::spawn(move || {
        // every pid is attempted even when one refuses; success needs all
        let ok = pids.iter().fold(true, |ok, pid| route_helper(&[if mic { "set-mic" } else { "set" }, &pid.to_string(), &device_id]).is_some_and(|answer| answer == "ok") && ok);
        if !ok {
            crate::note(if mic {
                t!("Не удалось изменить микрофон этого приложения: Windows не сохранила выбор. Включите в нём микрофон и попробуйте ещё раз.", "Could not change this app's microphone: Windows did not keep the choice. Start using the microphone in it, then try again.", ja: "このアプリのマイクを変更できませんでした。Windows が選択を保持しませんでした。アプリでマイクを使い始めてから、もう一度お試しください。", pt: "Não foi possível mudar o microfone deste app: o Windows não manteve a escolha. Comece a usar o microfone nele e tente de novo.", zh: "无法更改此应用的麦克风：Windows 没有保留该选择。请先在应用中使用麦克风，然后重试。", es: "No se pudo cambiar el micrófono de esta app: Windows no conservó la elección. Empieza a usar el micrófono en ella y vuelve a intentarlo.", de: "Das Mikrofon dieser App konnte nicht geändert werden: Windows hat die Auswahl nicht behalten. Nutzen Sie darin das Mikrofon und versuchen Sie es erneut.", fr: "Impossible de changer le microphone de cette app : Windows n’a pas gardé le choix. Utilisez le microphone dedans, puis réessayez.", tr: "Bu uygulamanın mikrofonu değiştirilemedi: Windows seçimi korumadı. Uygulamada mikrofonu kullanmaya başlayıp yeniden deneyin.", tw: "無法變更此應用程式的麥克風：Windows 沒有保留該選擇。請先在其中使用麥克風，再試一次。", cs: "Nepodařilo se změnit mikrofon této aplikace: Windows volbu neuchovaly. Začněte v ní mikrofon používat a zkuste to znovu.", ko: "이 앱의 마이크를 바꾸지 못했습니다. Windows가 선택을 유지하지 않았습니다. 앱에서 마이크를 사용한 뒤 다시 시도하세요.").to_string()
            } else {
                t!("Не удалось изменить, где играет это приложение. Включите в нём звук и попробуйте ещё раз.", "Could not change where this app plays. Start playing sound in it, then try again.", ja: "このアプリの再生先を変更できませんでした。アプリで音を再生してから、もう一度お試しください。", pt: "Não foi possível mudar onde este app toca. Comece a tocar som nele e tente de novo.", zh: "无法更改此应用的播放位置。请先在应用中播放声音，然后重试。", es: "No se pudo cambiar dónde suena esta app. Reproduce sonido en ella y vuelve a intentarlo.", de: "Der Wiedergabeort dieser App konnte nicht geändert werden. Starten Sie darin Ton und versuchen Sie es erneut.", fr: "Impossible de changer où cette app joue. Lancez du son dedans, puis réessayez.", tr: "Bu uygulamanın nerede çalacağı değiştirilemedi. Uygulamada ses başlatıp yeniden deneyin.", tw: "無法變更此應用程式的播放位置。請先在其中播放聲音，再試一次。", cs: "Nepodařilo se změnit, kde tato aplikace hraje. Spusťte v ní zvuk a zkuste to znovu.", ko: "이 앱이 재생되는 위치를 바꾸지 못했습니다. 앱에서 소리를 재생한 뒤 다시 시도하세요.").to_string()
            });
        }
        refresh_async(true);
    });
}

/// The helper itself (`rust-settings.exe --audio-route probe|get <pid>|set <pid> <device-id>|set-mic <pid> <device-id>`):
/// the only place the undocumented factory is called. `get` prints two
/// lines, the persisted output then the persisted microphone (either may
/// be empty: the app follows the default there).
pub fn run_route_helper(args: &[String]) -> i32 {
    init_helper();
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
                println!("{}", app_endpoint(pid, false, 0).unwrap_or_default());
                println!("{}", app_endpoint(pid, true, 0).unwrap_or_default());
                0
            }
            Err(_) => 2,
        },
        [cmd, pid, id] if cmd == "set" || cmd == "set-mic" => match pid.parse::<u32>() {
            Ok(pid) => {
                // "-" is the empty id (back to the default) on a command line
                println!("{}", if set_app_endpoint(pid, if id == "-" { "" } else { id }, cmd == "set-mic") { "ok" } else { "no" });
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
        let wrapped = wrap_device(raw, false);
        assert_eq!(wrapped, r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{12345678-1234-1234-1234-123456789abc}#{e6327cad-dcec-4949-ae8a-991e976a79d2}");
        assert_eq!(unwrap_device(&wrapped), raw);
        // the microphone flow wraps with the capture interface class
        let mic = wrap_device(raw, true);
        assert_eq!(mic, r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{12345678-1234-1234-1234-123456789abc}#{2eef81be-33fa-4800-9670-1cd474972c3f}");
        assert_eq!(unwrap_device(&mic), raw);
        assert_eq!(wrap_device("", false), "");
        assert_eq!(wrap_device(&wrapped, false), wrapped); // already persisted form
        assert_eq!(unwrap_device(raw), raw);
    }

    #[test]
    fn routing_sets_every_role_including_communications() {
        assert_eq!(ROUTE_ROLES, [0, 1, 2]); // eConsole, eMultimedia, eCommunications
    }

    #[test]
    fn remembered_apps_parse_merge_and_round_trip() {
        let known = parse_known("chrome.exe\tchrome\t0\nDiscord.exe\tDiscord\t1\nnot-an-exe\tnope\t0\nC:\\evil\\x.exe\tx\t0\nchrome.exe\tdupe\t1\n");
        assert_eq!(known.len(), 2);
        assert_eq!(known[0].exe, "chrome.exe");
        assert!(known[1].mic);
        assert_eq!(parse_known(&serialize_known(&known)), known);
        // seeing an app again only turns its microphone flag on; a new app appends
        let mut known = known;
        assert!(!merge_known(&mut known, &[("chrome.exe".into(), "chrome".into(), false)]));
        assert!(merge_known(&mut known, &[("chrome.exe".into(), "chrome".into(), true), ("Spotify.exe".into(), "Spotify".into(), false)]));
        assert!(known[0].mic);
        assert_eq!(known[2].exe, "spotify.exe");
        // the list is capped, longest-remembered first out
        let seen: Vec<(String, String, bool)> = (0..KNOWN_CAP + 5).map(|i| (format!("app{i}.exe"), format!("app{i}"), false)).collect();
        assert!(merge_known(&mut known, &seen));
        assert_eq!(known.len(), KNOWN_CAP);
    }

    #[test]
    fn silent_rows_skip_live_apps_and_carry_the_running_pid() {
        let known = parse_known("chrome.exe\tchrome\t0\nspotify.exe\tSpotify\t0\ndiscord.exe\tDiscord\t1\n");
        let rows = silent_rows(&known, &["chrome.exe".to_string()], &[("spotify.exe".to_string(), 4242)]);
        assert_eq!(rows.len(), 2);
        let spotify = rows.iter().find(|r| r.exe == "spotify.exe").unwrap();
        assert_eq!(spotify.pid, 4242); // running but silent: presettable
        assert!(!spotify.session && !spotify.live && spotify.muted.is_none());
        let discord = rows.iter().find(|r| r.exe == "discord.exe").unwrap();
        assert_eq!(discord.pid, 0); // not running: the row says to open it first
    }

    #[test]
    fn duplicate_app_rows_group_by_exe_and_device() {
        let row = |pid: u32, exe: &str, dev: u64, muted: Option<bool>, live: bool| AppSess {
            pid,
            pids: vec![pid],
            dev,
            name: exe_stem(exe).to_string(),
            exe: exe.to_string(),
            device: String::new(),
            muted,
            live,
            session: true,
        };
        let grouped = group_apps(vec![
            row(30, "chrome.exe", 7, Some(true), false),
            row(10, "Chrome.exe", 7, Some(false), true),
            row(20, "chrome.exe", 8, Some(true), false), // other device: own row
            row(40, "spotify.exe", 7, Some(true), false),
            row(50, "", 7, None, false), // no identity: never merged
            row(60, "", 7, None, false),
        ]);
        assert_eq!(grouped.len(), 5);
        let chrome = grouped.iter().find(|a| a.exe == "chrome.exe" && a.dev == 7).unwrap();
        assert_eq!(chrome.pid, 10); // lowest pid represents the group
        assert_eq!(chrome.pids, [10, 30]);
        assert!(chrome.live); // any live session makes the row live
        assert_eq!(chrome.muted, Some(false)); // mixed reads as on
    }

    #[test]
    fn hresult_diagnostics_are_exact_hex() {
        assert_eq!(hr_text(HRESULT(0x8004_0154u32 as i32)), "0x80040154");
        assert_eq!(hr_text(HRESULT(0)), "0x00000000");
    }

    #[test]
    fn route_helper_refuses_bad_arguments() {
        assert_eq!(run_route_helper(&[]), 2);
        assert_eq!(run_route_helper(&["get".into(), "x".into()]), 2);
        assert_eq!(run_route_helper(&["set".into(), "1".into()]), 2);
        assert_eq!(run_route_helper(&["set-mic".into(), "1".into()]), 2);
    }
}
