//! rs-wallpaper: video wallpapers behind the desktop icons, one window per display inside the desktop's "WorkerW" (the
//! place Wallpaper Engine uses; rust-explorer's desktop has it too). rust-settings writes what to play; the player follows
//! the file and exits once nothing is chosen. The live-wallpaper maker's scenes (`wallpaper-maker.txt`) play through the
//! same surfaces: video assignments on the media engine, the drawn scenes (gradient, particles, clock, image,
//! folder, slideshow, lyrics) and animated GIFs (frame-decoded by GDI+, timed by each frame's own delay) on the
//! overlay window, all under the maker's pause rules and fps cap. Maker off and
//! nothing chosen in the video file: the player exits, so off costs no window and no timer.
#![windows_subsystem = "windows"]

use std::{ptr::null, ptr::null_mut, time::SystemTime};
use windows::Win32::{Media::MediaFoundation::*, System::Com::*};
use windows_core::{BSTR, Interface, implement};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, POINT, RECT},
    Graphics::{Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute}, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::{CreateMutexW, GetCurrentThreadId}},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
#[macro_use]
extern crate winrust_common;
use winrust_common::live_wallpaper::{self, Assign, Display, Env, Live, Maker, Paused, Perf, Scene, displays, fill_crop};

/// The video's size is known: the crop can be set.
const WM_LOADED: u32 = WM_APP + 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[implement(IMFMediaEngineNotify)]
struct Notify(u32);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, p1: usize, p2: u32) -> windows_core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
            unsafe { PostThreadMessageW(self.0, WM_LOADED, 0, 0) };
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            eprintln!("playback error {p1} {p2:#x}");
        }
        Ok(())
    }
}

/// The window behind the desktop icons, asking the desktop to make it first.
fn host() -> Option<HWND> {
    unsafe {
        let (progman, worker) = (wide("Progman"), wide("WorkerW"));
        let p = FindWindowW(progman.as_ptr(), null());
        if p.is_null() {
            return None;
        }
        SendMessageTimeoutW(p, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 1000, null_mut());
        // rust-explorer's desktop and Windows 11 24H2: a child of Progman
        // shortcut: only tried on rust-explorer's desktop; Explorer's layered Progman may need a layered window here
        let child = FindWindowExW(p, null_mut(), worker.as_ptr(), null());
        if !child.is_null() {
            return Some(child);
        }
        // older Explorer: the top-level WorkerW after the one that holds the icons
        unsafe extern "system" fn find(w: HWND, out: LPARAM) -> i32 {
            unsafe {
                let view = wide("SHELLDLL_DefView");
                if FindWindowExW(w, null_mut(), view.as_ptr(), null()).is_null() {
                    return 1;
                }
                *(out as *mut HWND) = FindWindowExW(null_mut(), w, wide("WorkerW").as_ptr(), null());
                0
            }
        }
        let mut found: HWND = null_mut();
        EnumWindows(Some(find), &mut found as *mut _ as LPARAM);
        Some(found).filter(|h| !h.is_null())
    }
}

/// What hides the desktop: the screen of every maximized window (it stops above a bar, yet the wallpaper is all but gone)
/// and the rectangle of a fullscreen window in front.
fn covering() -> Vec<(i32, i32, i32, i32)> {
    fn shown(w: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as _, 4);
            IsWindowVisible(w) != 0 && IsIconic(w) == 0 && cloaked == 0
        }
    }
    unsafe extern "system" fn maximized(w: HWND, out: LPARAM) -> i32 {
        unsafe {
            if IsZoomed(w) != 0 && shown(w) {
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                    let r = mi.rcMonitor;
                    (*(out as *mut Vec<(i32, i32, i32, i32)>)).push((r.left, r.top, r.right, r.bottom));
                }
            }
            1
        }
    }
    let mut v: Vec<(i32, i32, i32, i32)> = vec![];
    unsafe {
        EnumWindows(Some(maximized), &mut v as *mut _ as LPARAM);
        let w = GetForegroundWindow();
        let mut name = [0u16; 64];
        let n = GetClassNameW(w, name.as_mut_ptr(), 64).max(0) as usize;
        // the desktop itself covers every screen
        let desktop = ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&String::from_utf16_lossy(&name[..n]).as_str());
        let mut r: RECT = std::mem::zeroed();
        if !desktop && shown(w) && GetWindowRect(w, &mut r) != 0 {
            v.push((r.left, r.top, r.right, r.bottom));
        }
    }
    v
}

fn covers(w: (i32, i32, i32, i32), d: (i32, i32, i32, i32)) -> bool {
    w.0 <= d.0 && w.1 <= d.1 && w.2 >= d.2 && w.3 >= d.3
}

struct Surface {
    hwnd: HWND,
    display: Display,
    video: String,
    engine: IMFMediaEngine,
}

impl Surface {
    fn new(host: HWND, display: Display, video: String) -> windows_core::Result<Surface> {
        let (l, t, r, b) = display.rect;
        unsafe {
            let mut at = POINT { x: l, y: t };
            ScreenToClient(host, &mut at);
            let class = wide("WinRustWallpaper");
            let hwnd = CreateWindowExW(0, class.as_ptr(), null(), WS_CHILD | WS_VISIBLE, at.x, at.y, r - l, b - t, host, null_mut(), GetModuleHandleW(null()), null());
            if hwnd.is_null() {
                return Err(windows_core::Error::from_thread());
            }
            let made = (|| {
                let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let mut attrs = None;
                MFCreateAttributes(&mut attrs, 2)?;
                let attrs: IMFAttributes = attrs.ok_or_else(windows_core::Error::empty)?;
                let notify: IMFMediaEngineNotify = Notify(GetCurrentThreadId()).into();
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd as usize as u64)?;
                let engine = factory.CreateInstance(0, &attrs)?;
                engine.SetLoop(true)?;
                engine.SetAutoPlay(true)?;
                engine.SetSource(&BSTR::from(video.as_str()))?;
                Ok::<_, windows_core::Error>(engine)
            })();
            match made {
                Ok(engine) => Ok(Surface { hwnd, display, video, engine }),
                Err(e) => {
                    DestroyWindow(hwnd);
                    Err(e)
                }
            }
        }
    }

    /// `sound`: the same video on two displays must be heard once.
    fn apply(&self, live: &Live, sound: bool) {
        let e = &self.engine;
        let rate = live.speed as f64 / 100.0;
        unsafe {
            let _ = e.SetMuted(!sound || live.volume == 0);
            let _ = e.SetVolume(live.volume as f64 / 100.0);
            let _ = e.SetDefaultPlaybackRate(rate);
            let _ = e.SetPlaybackRate(rate);
            let (mut vw, mut vh) = (0u32, 0u32);
            if e.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)).is_err() || vw == 0 || vh == 0 {
                return; // not loaded yet: WM_LOADED brings us back
            }
            let (l, t, r, b) = self.display.rect;
            let (x, y, w, h) = if live.fit { (0, 0, vw as i32, vh as i32) } else { fill_crop(vw as i32, vh as i32, r - l, b - t) };
            let src = MFVideoNormalizedRect { left: x as f32 / vw as f32, top: y as f32 / vh as f32, right: (x + w) as f32 / vw as f32, bottom: (y + h) as f32 / vh as f32 };
            let dst = windows::Win32::Foundation::RECT { left: 0, top: 0, right: r - l, bottom: b - t };
            if let Ok(ex) = e.cast::<IMFMediaEngineEx>() {
                let _ = ex.UpdateVideoStream(Some(&src), Some(&dst), Some(&MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 }));
            }
        }
    }

    /// Asks the engine, not a flag of ours: autoplay starts a video that was paused before it had loaded.
    fn pause(&self, on: bool) {
        unsafe {
            if self.engine.IsPaused().as_bool() != on {
                let _ = if on { self.engine.Pause() } else { self.engine.Play() };
            }
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            DestroyWindow(self.hwnd); // fails harmlessly when the desktop took it along
        }
    }
}

fn modified() -> Option<SystemTime> {
    std::fs::metadata(live_wallpaper::file()?).and_then(|m| m.modified()).ok()
}

/// Makes the windows match the settings and the displays. true = something was made or removed.
fn sync(surfaces: &mut Vec<Surface>, live: &Live, displays: &[Display]) -> bool {
    let want: Vec<(Display, String)> = displays.iter().cloned().filter_map(|d| live.video_for(&d.key).map(|v| (d.clone(), v.to_string()))).collect();
    let before = surfaces.len();
    surfaces.retain(|s| unsafe { IsWindow(s.hwnd) != 0 } && want.iter().any(|(d, v)| *d == s.display && *v == s.video));
    let mut changed = surfaces.len() != before;
    let missing: Vec<_> = want.into_iter().filter(|(d, _)| !surfaces.iter().any(|s| s.display == *d)).collect();
    if missing.is_empty() {
        return changed;
    }
    let Some(host) = host() else { return changed };
    for (d, v) in missing {
        match Surface::new(host, d, v) {
            Ok(s) => {
                surfaces.push(s);
                changed = true;
            }
            Err(e) => eprintln!("player: {e}"),
        }
    }
    changed
}

fn apply_all(surfaces: &[Surface], live: &Live) {
    for (i, s) in surfaces.iter().enumerate() {
        s.apply(live, !surfaces[..i].iter().any(|o| o.video == s.video));
    }
}

// ---- Fase 3: playlist rotation, event-based power saving, overlay layers ----

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use winrust_common::live_wallpaper::{Kind, Particle, audio_bars, clock_lines, dirty_union, kind_of, next_pick, overlay_dirty, seed_particles, should_pause, step_particles};

static LOCKED: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
static BARS: Mutex<[f32; 24]> = Mutex::new([0.0; 24]);
static AUDIO_STOP: AtomicBool = AtomicBool::new(false);
/// Every overlay display is covered (computed on the 500 ms tick, read by the 66 ms overlay tick).
static OVERLAY_HIDDEN: AtomicBool = AtomicBool::new(false);

const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
/// GUID_CONSOLE_DISPLAY_STATE: Data DWORD 0 = off, 1 = on, 2 = dimmed.
const DISPLAY_STATE_GUID: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

/// Session lock / display power arrive as events: no polling for either.
unsafe extern "system" fn msg_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_WTSSESSION_CHANGE => match w as u32 {
                7 | 6 => LOCKED.store(true, Ordering::Relaxed), // WTS_SESSION_LOCK / LOGOFF
                8 | 5 => LOCKED.store(false, Ordering::Relaxed), // UNLOCK / LOGON
                _ => {}
            },
            WM_POWERBROADCAST if w == PBT_POWERSETTINGCHANGE && l != 0 => {
                // POWERBROADCAST_SETTING { GUID, DataLength, Data[] }
                let data = (l as *const u8).add(size_of::<windows_sys::core::GUID>() + 4) as *const u32;
                DISPLAY_OFF.store(*data == 0, Ordering::Relaxed);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

fn watch_events() {
    use windows_sys::Win32::System::{Power::RegisterPowerSettingNotification, RemoteDesktop::WTSRegisterSessionNotification};
    unsafe {
        let class = wide("WinRustWallpaperMsg");
        let wc = WNDCLASSW { lpfnWndProc: Some(msg_proc), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null());
        if !hwnd.is_null() {
            WTSRegisterSessionNotification(hwnd, 0); // NOTIFY_FOR_THIS_SESSION
            RegisterPowerSettingNotification(hwnd, &DISPLAY_STATE_GUID, 0); // DEVICE_NOTIFY_WINDOW_HANDLE
        }
    }
}

/// Per-display rotation state: (monitor key, current index, when it started).
type Rotation = Vec<(String, usize, Instant)>;

/// The settings with the playlist's current pick written in as each display's video.
fn effective(live: &Live, rotation: &mut Rotation, displays: &[Display]) -> Live {
    let mut out = live.clone();
    if !live.playlist {
        rotation.clear();
        return out;
    }
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    for d in displays {
        let queue = live.queue_for(&d.key);
        if queue.is_empty() {
            continue;
        }
        let pos = match rotation.iter().position(|(k, _, _)| k.eq_ignore_ascii_case(&d.key)) {
            Some(p) => p,
            None => {
                let start = if live.shuffle { (seed % queue.len() as u64) as usize } else { 0 };
                rotation.push((d.key.clone(), start, Instant::now()));
                rotation.len() - 1
            }
        };
        let (_, idx, since) = &mut rotation[pos];
        if *idx >= queue.len() {
            *idx = 0;
        }
        if since.elapsed().as_secs() >= live.interval_min as u64 * 60 {
            *idx = next_pick(queue.len(), *idx, live.shuffle, seed ^ *idx as u64).unwrap_or(0);
            *since = Instant::now();
        }
        let pick = queue[*idx];
        // a picture in the rotation shows no video surface (the desktop picture + overlay carry it)
        out.set_video(Some(&d.key), if kind_of(pick) == Kind::Image { "" } else { pick });
    }
    out
}

// ---- the maker: per-display scenes over the same surfaces ----

/// What one display's maker scene paints on the overlay window. `image` is
/// the resolved picture for the image/folder/slideshow scenes ("" for the
/// drawn ones); a video/gif assignment never lands here, it plays on the
/// media-engine surface instead.
#[derive(Clone, PartialEq, Debug)]
struct ScenePaint {
    assign: Assign,
    image: String,
    key: String, // the display's monitor key: pause state is per display
}

thread_local! {
    static SCENES: std::cell::RefCell<Vec<(HWND, ScenePaint)>> = const { std::cell::RefCell::new(vec![]) };
    static LRC_CACHE: std::cell::RefCell<Option<(String, Option<live_wallpaper::Lrc>)>> = const { std::cell::RefCell::new(None) };
}

/// The frame interval now armed on the overlay timer, 0 = no timer exists.
static OVERLAY_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The last measured CPU share (tenths of a percent of one core), for the
/// maker's budget check between perf writes.
static LAST_CPU_X10: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn maker_modified() -> Option<SystemTime> {
    std::fs::metadata(live_wallpaper::maker_file()?).and_then(|m| m.modified()).ok()
}

/// AC and battery charge for the maker's pause rule. No battery (255) is
/// "on AC" for this purpose: a desktop is never battery-paused.
fn power_env() -> (bool, i32) {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return (true, -1);
    }
    let pct = if st.BatteryLifePercent > 100 { -1 } else { st.BatteryLifePercent as i32 };
    (st.ACLineStatus != 0 || pct < 0, pct)
}

fn env_for(fullscreen: bool) -> Env {
    let (on_ac, battery_pct) = power_env();
    Env {
        fullscreen,
        locked: LOCKED.load(Ordering::Relaxed),
        display_off: DISPLAY_OFF.load(Ordering::Relaxed),
        on_ac,
        battery_pct,
    }
}

/// The file a folder scene shows now: its pictures and videos in name
/// order, one step per playlist interval (a stable hash walk when shuffled,
/// so every display agrees without shared state).
fn folder_pick(dir: &str, interval_min: u32, shuffle: bool) -> Option<String> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let step = secs / (interval_min.max(1) as u64 * 60);
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(String, u64, bool, Option<String>)>> = const { std::cell::RefCell::new(None) };
    }
    if let Some(hit) = CACHE.with(|c| match &*c.borrow() {
        Some((d, at, sh, pick)) if d == dir && *at == step && *sh == shuffle => Some(pick.clone()),
        _ => None,
    }) {
        return hit;
    }
    let pick = folder_pick_uncached(dir, step, shuffle);
    CACHE.with(|c| *c.borrow_mut() = Some((dir.to_string(), step, shuffle, pick.clone())));
    pick
}

fn folder_pick_uncached(dir: &str, step: u64, shuffle: bool) -> Option<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_file() && kind_of(&p.to_string_lossy()) != Kind::Other)
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|f| f.to_lowercase());
    files.truncate(500);
    if files.is_empty() {
        return None;
    }
    let idx = if shuffle {
        let mut x = step.wrapping_mul(0x9E37_79B1_85EB_CA87);
        x ^= x >> 29;
        (x % files.len() as u64) as usize
    } else {
        (step % files.len() as u64) as usize
    };
    files.into_iter().nth(idx)
}

/// One display's maker assignment resolved: (video for the media surface,
/// scene for the overlay). Exactly one of them is set, or neither for a
/// display the maker leaves alone (scene None) or an empty source.
fn resolve_scene(maker: &Maker, live: &Live, display: &Display) -> (Option<String>, Option<ScenePaint>) {
    let assign = maker.assign_for(&display.key).clone();
    let paint = |image: String| Some(ScenePaint { assign: assign.clone(), image, key: display.key.clone() });
    match assign.scene {
        Scene::None => (None, None),
        Scene::Video => (Some(assign.source.clone()).filter(|v| !v.is_empty()), None),
        // a GIF is frame-decoded on the overlay (per-frame delays, pause
        // rules, fps cap), never handed to the media engine as a "video"
        Scene::Gif => (None, paint(assign.source.clone())),
        Scene::Image => (None, paint(assign.source.clone())),
        Scene::Folder => match folder_pick(&assign.source, live.interval_min, live.shuffle) {
            Some(file) if kind_of(&file) == Kind::Video => (Some(file), None),
            Some(file) if kind_of(&file) == Kind::Gif => (None, Some(ScenePaint {
                assign: Assign { scene: Scene::Gif, source: file.clone(), variant: 0 },
                image: file,
                key: display.key.clone(),
            })),
            Some(file) => (None, paint(file)),
            None => (None, None),
        },
        Scene::Slideshow => {
            let images = live_wallpaper::slideshow_images(std::path::Path::new(&assign.source));
            let show = live_wallpaper::Slideshow { folder: assign.source.clone(), interval_secs: live.interval_min.max(1) * 60, shuffle: live.shuffle };
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            (None, paint(show.pick(&images, secs).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()))
        }
        Scene::Gradient | Scene::Particles | Scene::Clock | Scene::Lyrics => (None, paint(String::new())),
    }
}

/// The media session's answer for the lyrics scene: (title, artist,
/// position ms, length ms, playing, when read). Read on a worker, at most
/// one at a time; the paint extrapolates a playing track from `when`.
static MEDIA_CACHE: Mutex<Option<(String, String, i64, i64, bool, Instant)>> = Mutex::new(None);
/// The local `.lrc` found for the playing track by title/artist in the
/// Music folders (bounded scan, cached index), resolved on the media
/// worker so the paint never scans: ("artist|title", parsed or honest
/// None). A miss is retried when the track changes or after a minute.
static LYRICS_FOUND: Mutex<Option<(String, Option<live_wallpaper::Lrc>, Instant)>> = Mutex::new(None);

fn read_media_cache() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("wallpaper-media".into()).spawn(|| {
        use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        static MANAGER: Mutex<Option<Manager>> = Mutex::new(None);
        let read = (|| {
            let manager = {
                let mut kept = MANAGER.lock().ok()?;
                if kept.as_ref().is_none_or(|m| m.GetSessions().is_err()) {
                    *kept = Manager::RequestAsync().and_then(|a| a.join()).ok();
                }
                kept.clone()?
            };
            let session = manager.GetCurrentSession().ok()?;
            let props = session.TryGetMediaPropertiesAsync().and_then(|a| a.join()).ok()?;
            let playing = session.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|v| v == Status::Playing);
            let (pos, len) = session
                .GetTimelineProperties()
                .ok()
                .and_then(|t| {
                    let (start, end) = (t.StartTime().ok()?.Duration, t.EndTime().ok()?.Duration);
                    Some(((t.Position().ok()?.Duration - start).clamp(0, (end - start).max(0)) / 10_000, (end - start).max(0) / 10_000))
                })
                .unwrap_or((0, 0));
            Some((
                props.Title().map(|t| t.to_string()).unwrap_or_default(),
                props.Artist().map(|t| t.to_string()).unwrap_or_default(),
                pos,
                len,
                playing,
                Instant::now(),
            ))
        })();
        // beyond a configured .lrc path: the track's own local lyrics,
        // searched by the session's title/artist (never fetched)
        if let Some((title, artist, ..)) = &read {
            if !title.trim().is_empty() {
                let key = format!("{artist}|{title}");
                let stale = LYRICS_FOUND
                    .lock()
                    .map(|slot| slot.as_ref().is_none_or(|(k, found, at)| *k != key || (found.is_none() && at.elapsed().as_secs() >= 60)))
                    .unwrap_or(false);
                if stale {
                    static INDEX: Mutex<Option<winrust_common::media_extras::LyricsIndex>> = Mutex::new(None);
                    let found = INDEX
                        .lock()
                        .ok()
                        .and_then(|mut index| {
                            let index = index.get_or_insert_with(Default::default);
                            winrust_common::media_extras::lyrics_text(index, artist, title)
                        })
                        .map(|(_, text)| live_wallpaper::Lrc::parse(&text))
                        .filter(|lrc| lrc.has_lyrics());
                    if let Ok(mut slot) = LYRICS_FOUND.lock() {
                        *slot = Some((key, found, Instant::now()));
                    }
                }
            }
        }
        if let Ok(mut cache) = MEDIA_CACHE.lock() {
            *cache = read;
        }
        BUSY.store(false, Ordering::Relaxed);
    });
    if spawned.is_err() {
        BUSY.store(false, Ordering::Relaxed);
    }
}

struct Overlay {
    hwnd: HWND,
    display: Display,
}

thread_local! {
    static OVERLAY_LIVE: std::cell::RefCell<Live> = std::cell::RefCell::new(Live::default());
    static OVERLAY_T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

thread_local! {
    /// Per-overlay back buffers (hwnd, mem DC, bitmap, w, h): created once per size, not per
    /// paint — a full-screen bitmap allocation at 15 fps was the overlay's biggest cost.
    static BACKBUFFERS: std::cell::RefCell<Vec<(HWND, HDC, HBITMAP, i32, i32)>> = const { std::cell::RefCell::new(vec![]) };
    /// The clock fonts, made once (they were created and deleted on every paint).
    static CLOCK_FONTS: std::cell::Cell<(isize, isize)> = const { std::cell::Cell::new((0, 0)) };
    /// The previous frame's dirty rectangle per overlay, so trails are repainted too.
    static PREV_DIRTY: std::cell::RefCell<Vec<(HWND, Option<(i32, i32, i32, i32)>)>> = const { std::cell::RefCell::new(vec![]) };
}


/// 0xRRGGBB (the maker's colours) as a COLORREF (0x00BBGGRR).
fn cref(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 255) as f32, ((b >> sh) & 255) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// The overlay particles of one window, drawn in `kind`'s colours (1 snow,
/// 2 stars, 3 leaves). One brush/pen per colour in use.
unsafe fn draw_particles(mem: HDC, hwnd: HWND, kind: u8, parallax: bool, dirty: RECT, wpx: i32, hpx: i32) {
    unsafe {
    OVERLAY_PARTICLES.with(|p| {
        let p = p.borrow();
        if let Some((_, ps2)) = p.iter().find(|(h, _)| std::ptr::eq(*h, hwnd)) {
            let (mut ox, mut oy) = (0.0f32, 0.0f32);
            if parallax {
                let (mut cur, mut wr) = (POINT { x: 0, y: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 });
                GetCursorPos(&mut cur);
                GetWindowRect(hwnd, &mut wr); // screen coords: a second display does not start at 0
                ox = (((cur.x - wr.left) as f32 / wpx.max(1) as f32) - 0.5).clamp(-0.5, 0.5) * 24.0;
                oy = (((cur.y - wr.top) as f32 / hpx.max(1) as f32) - 0.5).clamp(-0.5, 0.5) * 16.0;
            }
            let fixed = match kind {
                3 => 0x0032A852,
                _ => 0x00FFFFFF,
            };
            let mut brushes: Vec<(u32, HBRUSH, HPEN)> = vec![];
            for part in ps2 {
                let (x, y, sz) = ((part.x + ox) as i32, (part.y + oy) as i32, part.size as i32);
                if x + sz < dirty.left || x - sz > dirty.right || y + sz < dirty.top || y - sz > dirty.bottom {
                    continue;
                }
                let c = if kind == 2 {
                    let a = (((part.phase.sin() * 0.5 + 0.5) * 7.0) as u32) * 28 + 55;
                    a << 16 | a << 8 | a
                } else {
                    fixed
                };
                let (brush, pen) = match brushes.iter().find(|(k, ..)| *k == c) {
                    Some((_, b, pen)) => (*b, *pen),
                    None => {
                        let pair = (CreateSolidBrush(c), CreatePen(PS_SOLID, 1, c));
                        brushes.push((c, pair.0, pair.1));
                        pair
                    }
                };
                let (ob, op) = (SelectObject(mem, brush as _), SelectObject(mem, pen as _));
                Ellipse(mem, x - sz, y - sz, x + sz, y + sz);
                SelectObject(mem, ob);
                SelectObject(mem, op);
            }
            for (_, b, pen) in brushes {
                DeleteObject(b as _);
                DeleteObject(pen as _);
            }
        }
    });
    }
}

/// The time/date layer in the bottom-right corner, with its shadow.
unsafe fn draw_clock(mem: HDC, wpx: i32, hpx: i32) {
    unsafe {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
    GetLocalTime(&mut st);
    let (time, date) = clock_lines(st.wHour as u32, st.wMinute as u32, st.wDay as u32, st.wMonth as u32, st.wYear as u32);
    SetBkMode(mem, TRANSPARENT as i32);
    let (big, small) = CLOCK_FONTS.with(|c| {
        let (mut a, mut b) = c.get();
        if a == 0 {
            a = CreateFontW(72, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, wide("Segoe UI").as_ptr()) as isize;
            b = CreateFontW(32, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, wide("Segoe UI").as_ptr()) as isize;
            c.set((a, b));
        }
        (a, b)
    });
    for (text, font, size, y) in [(&time, big, 72, hpx - 150), (&date, small, 32, hpx - 70)] {
        let old = SelectObject(mem, font as _);
        let wide_text = wide(text);
        let mut tr = RECT { left: 0, top: y, right: wpx - 40, bottom: y + size + 10 };
        SetTextColor(mem, 0x00000000);
        let mut shadow = tr;
        shadow.left += 2;
        shadow.top += 2;
        shadow.right += 2;
        DrawTextW(mem, wide_text.as_ptr(), -1, &mut shadow, DT_RIGHT | DT_SINGLELINE);
        SetTextColor(mem, 0x00FFFFFF);
        DrawTextW(mem, wide_text.as_ptr(), -1, &mut tr, DT_RIGHT | DT_SINGLELINE);
        SelectObject(mem, old);
    }
    }
}

unsafe fn draw_centered(mem: HDC, text: &str, r: RECT, px: i32, weight: i32, color: u32) {
    unsafe {
    let font = CreateFontW(-px.max(1), 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 0, 0, wide("Segoe UI").as_ptr());
    let old = SelectObject(mem, font as _);
    SetBkMode(mem, TRANSPARENT as i32);
    let wide_text = wide(text);
    let mut shadow = r;
    shadow.left += 2;
    shadow.top += 2;
    shadow.right += 2;
    shadow.bottom += 2;
    SetTextColor(mem, 0x00000000);
    DrawTextW(mem, wide_text.as_ptr(), -1, &mut shadow, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    let mut tr = r;
    SetTextColor(mem, color);
    DrawTextW(mem, wide_text.as_ptr(), -1, &mut tr, DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    SelectObject(mem, old);
    DeleteObject(font as _);
    }
}

// ---- animated GIF wallpaper: GDI+ decodes the frames, media_extras times them ----

/// Displays whose GIF is paused right now (fullscreen/lock/battery rules,
/// decided on the housekeeping tick), and the fps cap in force. The paint
/// only advances a GIF's clock while its display is not in this list, so a
/// paused GIF resumes where it stopped instead of jumping.
static GIF_PAUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static GIF_FPS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(30);
/// Per display: (monitor key, ms until the frame changes, finished, when
/// painted). The housekeeping tick arms the frame timer from this instead
/// of polling at the fps cap through a slow frame's whole delay.
static GIF_WAKE: Mutex<Vec<(String, u32, bool, Instant)>> = Mutex::new(Vec::new());

fn gif_paused(key: &str) -> bool {
    GIF_PAUSED.lock().map(|v| v.iter().any(|k| k.eq_ignore_ascii_case(key))).unwrap_or(false)
}

/// True when this display's GIF frame is due a repaint (or never painted).
fn gif_due(key: &str) -> bool {
    if gif_paused(key) {
        return false;
    }
    GIF_WAKE
        .lock()
        .map(|v| {
            v.iter()
                .find(|(k, ..)| k.eq_ignore_ascii_case(key))
                .is_none_or(|(_, wake, finished, at)| !finished && at.elapsed().as_millis() as u64 + 2 >= u64::from(*wake))
        })
        .unwrap_or(true)
}

/// The timer interval this display's GIF needs: its next frame change,
/// never faster than the fps cap; 0 = paused or finished, no timer.
fn gif_wake_ms(key: &str, fps: u8) -> u32 {
    if gif_paused(key) {
        return 0;
    }
    let cap_ms = 1000u32.div_ceil(u32::from(fps.clamp(1, 60)));
    GIF_WAKE
        .lock()
        .ok()
        .and_then(|v| v.iter().find(|(k, ..)| k.eq_ignore_ascii_case(key)).map(|(_, wake, finished, at)| {
            if *finished {
                0
            } else {
                (*wake).saturating_sub(at.elapsed().as_millis() as u32).max(cap_ms)
            }
        }))
        .unwrap_or(cap_ms)
}

struct GifState {
    path: String,
    img: usize, // *mut GpImage, owned; disposed on replace/cleanup
    timing: winrust_common::media_extras::GifTiming,
    elapsed_ms: u64, // running time only: paused spans never enter
    last: Option<Instant>,
    frame: usize,
}

thread_local! {
    static GIFS: std::cell::RefCell<Vec<(HWND, GifState)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Drops GIF decoders whose overlay is gone (or all, when the player
/// turns off): a decoded animation must not outlive its window.
fn gif_cleanup(live: &[HWND]) {
    use windows_sys::Win32::Graphics::GdiPlus::GdipDisposeImage;
    GIFS.with(|g| {
        g.borrow_mut().retain(|(h, state)| {
            let keep = live.iter().any(|x| std::ptr::eq(*x, *h));
            if !keep && state.img != 0 {
                unsafe { GdipDisposeImage(state.img as _) };
            }
            keep
        });
    });
}

/// Loads a GIF bounded (file, canvas and frame count capped before decode
/// work): the image plus its own per-frame delays and loop count, read
/// from the file's property items. None = not a usable GIF; the desktop
/// shows through, honestly, and no timer is armed for it.
unsafe fn gif_load(path: &str) -> Option<(usize, winrust_common::media_extras::GifTiming)> {
    use windows_sys::Win32::Graphics::GdiPlus::{
        GdipDisposeImage, GdipGetImageHeight, GdipGetImageWidth, GdipGetPropertyItem, GdipGetPropertyItemSize,
        GdipImageGetFrameCount, GdipLoadImageFromFile, GpImage, PropertyItem,
    };
    unsafe {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > 64 * 1024 * 1024 {
            return None;
        }
        let mut img: *mut GpImage = null_mut();
        if GdipLoadImageFromFile(wide(path).as_ptr(), &mut img) != 0 || img.is_null() {
            return None;
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        GdipGetImageWidth(img, &mut iw);
        GdipGetImageHeight(img, &mut ih);
        // FrameDimensionTime, the dimension an animated GIF's frames live in
        let dimension = windows_sys::core::GUID::from_u128(0x6aedbd6d_3fb5_418a_83a6_7f45229dc872);
        let mut frames = 0u32;
        GdipImageGetFrameCount(img, &dimension, &mut frames);
        if iw == 0 || ih == 0 || u64::from(iw) * u64::from(ih) > 3840 * 2160 || frames == 0 || frames > 1000 {
            GdipDisposeImage(img);
            return None;
        }
        // PropertyTagFrameDelay (0x5100): one u32 of hundredths per frame;
        // PropertyTagLoopCount (0x5101): one u16, 0 = forever
        let property = |id: u32| -> Vec<u8> {
            let mut size = 0u32;
            if GdipGetPropertyItemSize(img, id, &mut size) != 0 || size == 0 || size > 64 * 1024 {
                return Vec::new();
            }
            let mut buf = vec![0u8; size as usize];
            if GdipGetPropertyItem(img, id, size, buf.as_mut_ptr() as *mut PropertyItem) != 0 {
                return Vec::new();
            }
            let item = &*(buf.as_ptr() as *const PropertyItem);
            if item.value.is_null() || (item.value as usize).saturating_sub(buf.as_ptr() as usize) + item.length as usize > size as usize {
                return Vec::new();
            }
            std::slice::from_raw_parts(item.value as *const u8, item.length as usize).to_vec()
        };
        let delays: Vec<u32> = property(0x5100).as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let loops = property(0x5101).first_chunk::<2>().map(|c| u32::from(u16::from_le_bytes(*c)));
        let timing = winrust_common::media_extras::GifTiming::from_property(&delays, frames as usize, loops);
        Some((img as usize, timing))
    }
}

/// Paints the GIF frame due now, cover-cropped like a still picture. The
/// clock advances only while the display is unpaused; the wake for the
/// next frame is published for the housekeeping tick's timer.
unsafe fn paint_gif(mem: HDC, hwnd: HWND, scene: &ScenePaint, wpx: i32, hpx: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::{
        GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight,
        GdipGetImageWidth, GdipImageSelectActiveFrame, GdipSetInterpolationMode, GpGraphics, GpImage,
        InterpolationModeHighQualityBicubic,
    };
    unsafe {
        if scene.image.is_empty() {
            return;
        }
        let fps = GIF_FPS.load(Ordering::Relaxed);
        let paused = gif_paused(&scene.key);
        GIFS.with(|g| {
            let mut g = g.borrow_mut();
            let at = g.iter().position(|(h, _)| std::ptr::eq(*h, hwnd));
            let fresh = match at {
                Some(i) if g[i].1.path == scene.image => i,
                _ => {
                    if let Some(i) = at {
                        let old = g.remove(i);
                        if old.1.img != 0 {
                            GdipDisposeImage(old.1.img as _);
                        }
                    }
                    let Some((img, timing)) = gif_load(&scene.image) else {
                        // not a usable GIF: remember the miss as a still, so
                        // the timer stops instead of retrying every frame
                        if let Ok(mut wake) = GIF_WAKE.lock() {
                            wake.retain(|(k, ..)| !k.eq_ignore_ascii_case(&scene.key));
                            wake.push((scene.key.clone(), 0, true, Instant::now()));
                        }
                        return;
                    };
                    g.push((hwnd, GifState { path: scene.image.clone(), img, timing, elapsed_ms: 0, last: None, frame: usize::MAX }));
                    g.len() - 1
                }
            };
            let state = &mut g[fresh].1;
            let now = Instant::now();
            if !paused {
                if let Some(last) = state.last {
                    state.elapsed_ms += now.duration_since(last).as_millis() as u64;
                }
                state.last = Some(now);
            } else {
                state.last = None; // the paused span never enters the clock
            }
            let (frame, finished) = state.timing.frame_at(state.elapsed_ms, fps);
            let img = state.img as *mut GpImage;
            if frame != state.frame {
                let dimension = windows_sys::core::GUID::from_u128(0x6aedbd6d_3fb5_418a_83a6_7f45229dc872);
                GdipImageSelectActiveFrame(img, &dimension, frame as u32);
                state.frame = frame;
            }
            let wake = if paused || finished { 0 } else { state.timing.wake_ms(state.elapsed_ms, fps) };
            if let Ok(mut slot) = GIF_WAKE.lock() {
                slot.retain(|(k, ..)| !k.eq_ignore_ascii_case(&scene.key));
                slot.push((scene.key.clone(), wake, finished, now));
            }
            let (mut iw, mut ih) = (0u32, 0u32);
            GdipGetImageWidth(img, &mut iw);
            GdipGetImageHeight(img, &mut ih);
            let mut graphics: *mut GpGraphics = null_mut();
            if iw > 0 && ih > 0 && GdipCreateFromHDC(mem, &mut graphics) == 0 && !graphics.is_null() {
                GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
                let scale = (wpx as f32 / iw as f32).max(hpx as f32 / ih as f32);
                let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
                GdipDrawImageRectI(graphics, img, ((wpx as f32 - dw) / 2.0) as i32, ((hpx as f32 - dh) / 2.0) as i32, dw as i32, dh as i32);
                GdipDeleteGraphics(graphics);
            }
        });
    }
}

/// The maker's scene for this overlay window, under the video file's own
/// layers. Gradient and image fill the display; particles, clock and
/// lyrics draw over the transparent key, so the still wallpaper (or a
/// video under them) stays visible around them.
unsafe fn paint_scene(mem: HDC, hwnd: HWND, dirty: RECT, wpx: i32, hpx: i32) {
    unsafe {
    let Some(scene) = SCENES.with(|c| c.borrow().iter().find(|(h, _)| std::ptr::eq(*h, hwnd)).map(|(_, s)| s.clone())) else {
        return;
    };
    match scene.assign.scene {
        Scene::Gradient => {
            // the breathing gradient, in horizontal bands over the dirty rect
            let t = OVERLAY_T.get();
            let (top, bottom) = live_wallpaper::gradient_at(scene.assign.variant, t);
            let bands = 48;
            for i in 0..bands {
                let y0 = hpx * i / bands;
                let y1 = hpx * (i + 1) / bands;
                if y1 < dirty.top || y0 > dirty.bottom {
                    continue;
                }
                let c = cref(mix_rgb(top, bottom, i as f32 / (bands - 1) as f32));
                let brush = CreateSolidBrush(c);
                FillRect(mem, &RECT { left: dirty.left, right: dirty.right, top: y0.max(dirty.top), bottom: y1.min(dirty.bottom) }, brush);
                DeleteObject(brush as _);
            }
        }
        Scene::Image | Scene::Folder | Scene::Slideshow => {
            if scene.image.is_empty() {
                return; // no picture resolved: the desktop shows through, honestly
            }
            use windows_sys::Win32::Graphics::GdiPlus::{
                GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight, GdipGetImageWidth,
                GdipLoadImageFromFile, GdipSetInterpolationMode, GpGraphics, GpImage, InterpolationModeHighQualityBicubic,
            };
            let mut img: *mut GpImage = null_mut();
            if GdipLoadImageFromFile(wide(&scene.image).as_ptr(), &mut img) != 0 || img.is_null() {
                return;
            }
            let (mut iw, mut ih) = (0u32, 0u32);
            GdipGetImageWidth(img, &mut iw);
            GdipGetImageHeight(img, &mut ih);
            let mut g: *mut GpGraphics = null_mut();
            if iw > 0 && ih > 0 && GdipCreateFromHDC(mem, &mut g) == 0 && !g.is_null() {
                GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                // cover the display, cropping the longer side, never stretching
                let scale = (wpx as f32 / iw as f32).max(hpx as f32 / ih as f32);
                let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
                GdipDrawImageRectI(g, img, ((wpx as f32 - dw) / 2.0) as i32, ((hpx as f32 - dh) / 2.0) as i32, dw as i32, dh as i32);
                GdipDeleteGraphics(g);
            }
            GdipDisposeImage(img);
        }
        Scene::Particles => {
            let kind = scene.assign.variant.clamp(1, 3);
            draw_particles(mem, hwnd, kind, false, dirty, wpx, hpx);
        }
        Scene::Clock => draw_clock(mem, wpx, hpx),
        Scene::Lyrics => {
            // the words are the assignment's own: a .lrc path, or the text
            // itself. Synced to the media session's position; no words or
            // no track is said plainly, never invented.
            let source = scene.assign.source.clone();
            let (title, artist, pos) = match MEDIA_CACHE.lock().ok().and_then(|c| c.clone()) {
                Some((title, artist, pos, len, playing, at)) => {
                    let pos = if playing { pos + at.elapsed().as_millis() as i64 } else { pos };
                    (title, artist, pos.clamp(0, len.max(0)).max(0) as u32)
                }
                None => (String::new(), String::new(), 0),
            };
            // a configured .lrc path or pasted text wins; an empty source
            // (or a path that is gone) falls back to the track's own local
            // .lrc, found by title/artist in the Music folders on the media
            // worker. No file anywhere: the honest empty state below.
            let configured = LRC_CACHE.with(|c| {
                let mut slot = c.borrow_mut();
                if slot.as_ref().map(|(src, _)| src.as_str()) != Some(source.as_str()) {
                    let parsed = if source.trim().is_empty() {
                        None
                    } else if source.to_lowercase().ends_with(".lrc") {
                        winrust_common::media_extras::read_bounded(std::path::Path::new(&source), winrust_common::media_extras::LYRICS_MAX_BYTES)
                            .map(|t| live_wallpaper::Lrc::parse(&t))
                            .filter(|l| l.has_lyrics())
                    } else {
                        Some(live_wallpaper::Lrc::parse(&source)).filter(|l| l.has_lyrics())
                    };
                    *slot = Some((source.clone(), parsed));
                }
                slot.as_ref().and_then(|(_, l)| l.clone())
            });
            let lrc = match configured {
                Some(lrc) => lrc,
                None => {
                    let key = format!("{artist}|{title}");
                    LYRICS_FOUND
                        .lock()
                        .ok()
                        .and_then(|slot| slot.as_ref().filter(|(k, ..)| *k == key).and_then(|(_, found, _)| found.clone()))
                        .unwrap_or_default()
                }
            };
            let cy = hpx / 2;
            match lrc.at(pos) {
                live_wallpaper::LyricView::None => {
                    if !title.is_empty() {
                        draw_centered(mem, &title, RECT { left: 40, right: wpx - 40, top: cy - 70, bottom: cy - 10 }, 36, 600, 0x00FFFFFF);
                    }
                    draw_centered(
                        mem,
                        t!("Файла текста (.lrc) нет в папках музыки", "No lyrics file (.lrc) in your Music folders", ja: "ミュージックフォルダに歌詞ファイル (.lrc) がありません", pt: "Sem arquivo de letra (.lrc) nas pastas de música", zh: "音乐文件夹中没有歌词文件 (.lrc)", cs: "Ve složkách hudby není soubor s textem (.lrc)", es: "No hay archivo de letra (.lrc) en tus carpetas de música", de: "Keine Textdatei (.lrc) in den Musikordnern", fr: "Aucun fichier de paroles (.lrc) dans vos dossiers musique", tr: "Müzik klasörlerinde söz dosyası (.lrc) yok", tw: "音樂資料夾中沒有歌詞檔案 (.lrc)", ko: "음악 폴더에 가사 파일 (.lrc)이 없습니다"),
                        RECT { left: 40, right: wpx - 40, top: cy, bottom: cy + 50 },
                        26,
                        400,
                        0x00C8C8C8,
                    );
                }
                live_wallpaper::LyricView::Plain(lines) => {
                    let step = 44;
                    let top = cy - step * lines.len().min(8) as i32 / 2;
                    for (i, text) in lines.iter().take(8).enumerate() {
                        draw_centered(mem, text, RECT { left: 40, right: wpx - 40, top: top + i as i32 * step, bottom: top + (i as i32 + 1) * step }, 30, 400, 0x00FFFFFF);
                    }
                }
                live_wallpaper::LyricView::BeforeFirst { next, .. } => {
                    draw_centered(mem, next, RECT { left: 40, right: wpx - 40, top: cy - 60, bottom: cy + 20 }, 48, 600, 0x00969696);
                }
                live_wallpaper::LyricView::Line { current, next, progress, .. } => {
                    if current.is_empty() {
                        for i in -1..=1 {
                            let brush = CreateSolidBrush(0x00C8C8C8);
                            let pen = CreatePen(PS_SOLID, 1, 0x00C8C8C8);
                            let (ob, op) = (SelectObject(mem, brush as _), SelectObject(mem, pen as _));
                            Ellipse(mem, wpx / 2 + i * 28 - 6, cy - 6, wpx / 2 + i * 28 + 6, cy + 6);
                            SelectObject(mem, ob);
                            SelectObject(mem, op);
                            DeleteObject(brush as _);
                            DeleteObject(pen as _);
                        }
                    } else {
                        draw_centered(mem, current, RECT { left: 40, right: wpx - 40, top: cy - 70, bottom: cy + 10 }, 52, 600, 0x00FFFFFF);
                    }
                    if let Some(next) = next {
                        if !next.is_empty() {
                            draw_centered(mem, next, RECT { left: 40, right: wpx - 40, top: cy + 16, bottom: cy + 66 }, 30, 400, 0x00A8A8A8);
                        }
                    }
                    // the line's progress as a quiet bar under the words
                    let (bw, x0, y0) = ((wpx / 3).max(120), wpx / 2 - (wpx / 3).max(120) / 2, cy + 84);
                    let track = CreateSolidBrush(0x00505050);
                    FillRect(mem, &RECT { left: x0, right: x0 + bw, top: y0, bottom: y0 + 4 }, track);
                    DeleteObject(track as _);
                    let fill = CreateSolidBrush(0x00FFFFFF);
                    FillRect(mem, &RECT { left: x0, right: x0 + (bw as f32 * progress.clamp(0.0, 1.0)) as i32, top: y0, bottom: y0 + 4 }, fill);
                    DeleteObject(fill as _);
                }
            }
        }
        Scene::Gif => paint_gif(mem, hwnd, &scene, wpx, hpx),
        Scene::None | Scene::Video => {}
    }
    }
}

/// Paints only `ps.rcPaint` (the dirty union the tick invalidated) into the cached back
/// buffer and blits just that rectangle: a clock-only overlay touches its corner, particles
/// touch their bounds, never the whole screen. Brushes are made once per paint, not per
/// particle (90 create/delete pairs a frame before), and the paint is timed into PERF.
unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let started = Instant::now();
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let (wpx, hpx) = (rect.right, rect.bottom);
        let dirty = ps.rcPaint;
        let mem = BACKBUFFERS.with(|cell| {
            let mut v = cell.borrow_mut();
            if let Some(e) = v.iter().find(|(h, ..)| std::ptr::eq(*h, hwnd)) {
                if e.3 == wpx && e.4 == hpx {
                    return e.1;
                }
            }
            v.retain(|(h, dc2, bmp, ..)| {
                if std::ptr::eq(*h, hwnd) {
                    DeleteObject(*bmp as _);
                    DeleteDC(*dc2);
                    false
                } else {
                    true
                }
            });
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, wpx.max(1), hpx.max(1));
            SelectObject(mem, bmp as _);
            v.push((hwnd, mem, bmp, wpx, hpx));
            mem
        });
        let key = CreateSolidBrush(0x00FF00FF); // magenta colour key = transparent
        FillRect(mem, &dirty, key);
        DeleteObject(key as _);
        paint_scene(mem, hwnd, dirty, wpx, hpx);
        OVERLAY_LIVE.with(|cell| {
            let live = cell.borrow();
            if live.particles > 0 {
                draw_particles(mem, hwnd, live.particles, live.parallax, dirty, wpx, hpx);
            }
            if live.audio_react {
                if let Ok(bars) = BARS.lock() {
                    let brush = CreateSolidBrush(0x0066CCFF); // COLORREF is 0x00BBGGRR: amber
                    let bw = (wpx / 48).max(4);
                    for (i, b) in bars.iter().enumerate() {
                        let bh = (*b * hpx as f32 * 0.18) as i32;
                        let r = RECT { left: 24 + i as i32 * (bw + 4), top: hpx - 24 - bh, right: 24 + i as i32 * (bw + 4) + bw, bottom: hpx - 24 };
                        FillRect(mem, &r, brush);
                    }
                    DeleteObject(brush as _);
                }
            }
            if live.clock {
                draw_clock(mem, wpx, hpx);
            }
        });
        BitBlt(dc, dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top, mem, dirty.left, dirty.top, SRCCOPY);
        EndPaint(hwnd, &ps);
        if let Ok(mut perf) = PERF.lock() {
            perf.note_paint(started.elapsed().as_micros() as u64);
        }
        0
    }
}

static PERF: Mutex<Perf> = Mutex::new(Perf { ticks: 0, paused_ticks: 0, frames: 0, paint_us: 0, paint_max_us: 0, surfaces: 0, overlay: false });

thread_local! {
    static OVERLAY_PARTICLES: std::cell::RefCell<Vec<(HWND, Vec<Particle>)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Makes overlay windows match the displays while any layer or maker scene
/// is on: the video file's layers want every display, a maker scene only
/// its own. Nothing on: every overlay window goes, and with it the timer.
fn sync_overlays(overlays: &mut Vec<Overlay>, live: &Live, displays: &[Display], scenes: &[(Display, ScenePaint)]) {
    if !live.overlay_on() && scenes.is_empty() {
        for o in overlays.drain(..) {
            unsafe { DestroyWindow(o.hwnd) };
        }
        OVERLAY_PARTICLES.with(|p| p.borrow_mut().clear());
        PREV_DIRTY.with(|p| p.borrow_mut().clear());
        BACKBUFFERS.with(|p| {
            for (_, dc, bmp, ..) in p.borrow_mut().drain(..) {
                unsafe {
                    DeleteObject(bmp as _);
                    DeleteDC(dc);
                }
            }
        });
        SCENES.with(|c| c.borrow_mut().clear());
        gif_cleanup(&[]);
        return;
    }
    let want: Vec<Display> = if live.overlay_on() {
        displays.to_vec()
    } else {
        scenes.iter().map(|(d, _)| d.clone()).collect()
    };
    overlays.retain(|o| {
        let keep = unsafe { IsWindow(o.hwnd) != 0 } && want.contains(&o.display);
        if !keep {
            unsafe { DestroyWindow(o.hwnd) };
        }
        keep
    });
    let missing: Vec<_> = want.into_iter().filter(|d| !overlays.iter().any(|o| o.display == *d)).collect();
    if !missing.is_empty() {
        if let Some(host) = host() {
            unsafe {
                let class = wide("WinRustWallpaperOverlay");
                let wc = WNDCLASSW { lpfnWndProc: Some(overlay_proc), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                RegisterClassW(&wc);
                for d in missing {
                    let (l, t, r, b) = d.rect;
                    let mut at = POINT { x: l, y: t };
                    ScreenToClient(host, &mut at);
                    let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_CHILD | WS_VISIBLE, at.x, at.y, r - l, b - t, host, null_mut(), GetModuleHandleW(null()), null());
                    if !hwnd.is_null() {
                        SetLayeredWindowAttributes(hwnd, 0x00FF00FF, 0, LWA_COLORKEY);
                        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        let seed = (l as u64) << 32 | (t as u32 as u64) | 1;
                        OVERLAY_PARTICLES.with(|p| p.borrow_mut().push((hwnd, seed_particles((r - l) as f32, (b - t) as f32, seed))));
                        overlays.push(Overlay { hwnd, display: d });
                    }
                }
            }
        }
    }
    OVERLAY_LIVE.with(|c| *c.borrow_mut() = live.clone());
    // the maker scenes by window; a changed scene (a new picture, another
    // gradient) repaints its whole display once, a still scene never again
    SCENES.with(|c| {
        let mut map = c.borrow_mut();
        for o in overlays.iter() {
            let want = scenes.iter().find(|(d, _)| *d == o.display).map(|(_, s)| s.clone());
            let at = map.iter().position(|(h, _)| std::ptr::eq(*h, o.hwnd));
            match (at, want) {
                (Some(i), Some(scene)) => {
                    if map[i].1 != scene {
                        map[i].1 = scene;
                        unsafe { InvalidateRect(o.hwnd, null(), 0) };
                    }
                }
                (Some(i), None) => {
                    map.remove(i);
                    unsafe { InvalidateRect(o.hwnd, null(), 0) };
                }
                (None, Some(scene)) => {
                    map.push((o.hwnd, scene));
                    unsafe { InvalidateRect(o.hwnd, null(), 0) };
                }
                (None, None) => {}
            }
        }
        let live_hwnds: Vec<HWND> = overlays.iter().map(|o| o.hwnd).collect();
        map.retain(|(h, _)| live_hwnds.iter().any(|x| std::ptr::eq(*x, *h)));
    });
    // particles live in OVERLAY_PARTICLES and are stepped there: no clone of every particle
    // on every housekeeping tick, and no SetWindowPos(HWND_TOP) churn twice a second
    let live_hwnds: Vec<HWND> = overlays.iter().map(|o| o.hwnd).collect();
    gif_cleanup(&live_hwnds);
    OVERLAY_PARTICLES.with(|p| p.borrow_mut().retain(|(h, _)| live_hwnds.iter().any(|x| std::ptr::eq(*x, *h))));
    PREV_DIRTY.with(|p| p.borrow_mut().retain(|(h, _)| live_hwnds.iter().any(|x| std::ptr::eq(*x, *h))));
    BACKBUFFERS.with(|p| {
        p.borrow_mut().retain(|(h, dc, bmp, ..)| {
            let keep = live_hwnds.iter().any(|x| std::ptr::eq(*x, *h));
            if !keep {
                unsafe {
                    DeleteObject(*bmp as _);
                    DeleteDC(*dc);
                }
            }
            keep
        })
    });
}

/// WASAPI loopback of the default playback device. Off unless the user turned it on; samples never leave the process.
fn audio_thread() {
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        let run = (|| -> windows_core::Result<()> {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let (channels, bits) = ((*format).nChannels.max(1) as usize, (*format).wBitsPerSample);
            if bits != 32 {
                CoTaskMemFree(Some(format as _));
                return Ok(()); // not float samples: no visualizer rather than garbage bars
            }
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, format, None);
            CoTaskMemFree(Some(format as _));
            init?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            let mut samples: Vec<f32> = Vec::with_capacity(8192);
            while !AUDIO_STOP.load(Ordering::Relaxed) {
                samples.clear();
                loop {
                    let packet = capture.GetNextPacketSize()?;
                    if packet == 0 {
                        break;
                    }
                    let (mut data, mut frames, mut flags) = (null_mut::<u8>(), 0u32, 0u32);
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    if flags & 2 == 0 && !data.is_null() {
                        // AUDCLNT_BUFFERFLAGS_SILENT unset: interleaved float, first channel is enough for bars
                        let all = std::slice::from_raw_parts(data as *const f32, frames as usize * channels);
                        samples.extend(all.iter().step_by(channels).copied());
                    }
                    capture.ReleaseBuffer(frames)?;
                }
                if let Ok(mut bars) = BARS.lock() {
                    if samples.is_empty() {
                        bars.iter_mut().for_each(|b| *b *= 0.85);
                    } else {
                        audio_bars(&samples, &mut *bars);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
            let _ = client.Stop();
            Ok(())
        })();
        if let Err(e) = run {
            eprintln!("audio visualizer: {e}");
        }
    }
}

/// This process's CPU time (kernel + user, ms) and working set (KB): GetProcessTimes and
/// GetProcessMemoryInfo, the documented counters Task Manager shows.
fn process_cost() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    unsafe {
        let (mut c, mut e, mut k, mut u) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
        let cpu_ms = if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) != 0 {
            let n = |f: &windows_sys::Win32::Foundation::FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) / 10_000;
            n(&k) + n(&u)
        } else {
            0
        };
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ws_kb = if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 { (pmc.WorkingSetSize / 1024) as u64 } else { 0 };
        (cpu_ms, ws_kb)
    }
}

/// This process's GPU share: the PDH "GPU Engine" counter Task Manager reads, filtered to
/// our own pid and summed per engine (the busiest engine wins). -1 when unavailable.
fn own_gpu_pct() -> i32 {
    use windows_sys::Win32::System::Performance::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    static QUERY: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    let &Some((query, counter)) = QUERY.get_or_init(|| unsafe {
        let (mut q, mut c) = (null_mut(), null_mut());
        let path = wide(r"\GPU Engine(*)\Utilization Percentage");
        (PdhOpenQueryW(null(), 0, &mut q) == 0 && PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) == 0).then_some((q as usize, c as usize))
    }) else {
        return -1;
    };
    unsafe {
        if PdhCollectQueryData(query as _) != 0 {
            return -1;
        }
        let (mut size, mut count) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, null_mut()) != PDH_MORE_DATA || size == 0 {
            return -1;
        }
        let mut buf = vec![0u64; size as usize / 8 + 8];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
            return -1;
        }
        let mine = format!("pid_{}_", GetCurrentProcessId());
        let mut engines: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for i in 0..count as usize {
            let it = &*items.add(i);
            if it.szName.is_null() || it.FmtValue.CStatus != 0 {
                continue;
            }
            let n = (0..).take_while(|&k| *it.szName.add(k) != 0).count();
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n));
            if let Some(rest) = name.strip_prefix(&mine) {
                *engines.entry(rest.to_string()).or_insert(0.0) += it.FmtValue.Anonymous.doubleValue;
            }
        }
        engines.into_values().fold(0.0, f64::max).clamp(0.0, 100.0).round() as i32
    }
}

/// Writes wallpaper-perf.txt beside the settings: the measured cost on this machine, so the
/// settings page (and the owner) reads numbers, not claims. `since` is the previous sample
/// (instant, cpu_ms) for the interval CPU share.
fn write_perf(since: &mut Option<(Instant, u64)>) {
    let (cpu_ms, ws_kb) = process_cost();
    let now = Instant::now();
    let cpu_pct = match *since {
        Some((at, was)) if now > at => (cpu_ms.saturating_sub(was) as f64) * 100.0 / now.duration_since(at).as_millis().max(1) as f64,
        _ => 0.0,
    };
    *since = Some((now, cpu_ms));
    LAST_CPU_X10.store((cpu_pct * 10.0).max(0.0) as u64, Ordering::Relaxed);
    if let (Ok(perf), Some(file)) = (PERF.lock(), live_wallpaper::file()) {
        let _ = std::fs::write(file.with_file_name("wallpaper-perf.txt"), perf.text(cpu_ms, cpu_pct, own_gpu_pct(), ws_kb));
    }
}

fn main() -> windows_core::Result<()> {
    unsafe {
        let name = wide(r"Local\WinRustWallpaper");
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // the running one follows the settings file
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let class = wide("WinRustWallpaper");
        let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), hbrBackground: GetStockObject(BLACK_BRUSH) as _, ..std::mem::zeroed() };
        RegisterClassW(&wc);

        watch_events();
        let mut surfaces = vec![];
        let mut overlays: Vec<Overlay> = vec![];
        let mut rotation: Rotation = vec![];
        let mut audio: Option<std::thread::JoinHandle<()>> = None;
        let mut last_minute = u64::MAX;
        let mut perf_since: Option<(Instant, u64)> = None;
        let (mut live, mut stamp) = (Live::load(), modified());
        let (mut maker, mut maker_stamp) = (Maker::load(), maker_modified());
        let mut overlay_ms = 0u32; // the frame timer now armed; 0 = none exists
        let mut accent_written: Option<u32> = None;
        SetTimer(null_mut(), 0, 500, None);
        // the frame timer (1) is armed by the housekeeping tick only while
        // a layer or scene actually moves, at its own capped interval
        let mut m: MSG = std::mem::zeroed();
        // one pass before the first tick
        PostThreadMessageW(GetCurrentThreadId(), WM_TIMER, 0, 0);
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            match m.message {
                WM_TIMER if m.hwnd.is_null() && m.wParam == 0 => {
                    let now = modified();
                    let edited = now != stamp;
                    if edited {
                        (live, stamp) = (Live::load(), now);
                    }
                    let maker_now = maker_modified();
                    if maker_now != maker_stamp {
                        (maker, maker_stamp) = (Maker::load(), maker_now);
                    }
                    if !live.active() && !maker.active() {
                        break; // off is off: no window, no timer, no process
                    }
                    // audio reaction follows its toggle exactly; off = the thread is stopped, nothing is captured
                    if live.audio_react && audio.is_none() {
                        AUDIO_STOP.store(false, Ordering::Relaxed);
                        audio = Some(std::thread::spawn(audio_thread));
                    } else if !live.audio_react && audio.is_some() {
                        AUDIO_STOP.store(true, Ordering::Relaxed);
                        if let Some(h) = audio.take() {
                            let _ = h.join();
                        }
                    }
                    // one EnumDisplayMonitors per tick, shared by rotation, surfaces and overlays
                    // (it ran three times before, twice a second)
                    let displays = displays();
                    let mut now_live = effective(&live, &mut rotation, &displays);
                    // the maker owns its displays while it is on: a video
                    // assignment plays on the media surface, every other scene
                    // (animated GIFs included) paints on the overlay, and a
                    // display assigned None (or an empty source) shows no
                    // video at all
                    let mut scenes: Vec<(Display, ScenePaint)> = vec![];
                    if maker.active() {
                        for d in &displays {
                            let (video, scene) = resolve_scene(&maker, &live, d);
                            now_live.set_video(Some(&d.key), video.as_deref().unwrap_or(""));
                            if let Some(scene) = scene {
                                scenes.push((d.clone(), scene));
                            }
                        }
                        if scenes.iter().any(|(_, s)| s.assign.scene == Scene::Lyrics) {
                            read_media_cache();
                        }
                        // the shell accent follows a gradient scene's foot colour
                        if maker.accent_follow {
                            if let Some((_, scene)) = scenes.iter().find(|(_, s)| s.assign.scene == Scene::Gradient) {
                                let bottom = live_wallpaper::GRADIENTS[scene.assign.variant as usize % live_wallpaper::GRADIENTS.len()].1;
                                if accent_written != Some(bottom) {
                                    accent_written = Some(bottom);
                                    winrust_common::style::set_custom_color(4, Some(cref(bottom)));
                                }
                            }
                        }
                    }
                    if !maker.active() {
                        for d in &displays {
                            if let Some(file) = now_live.video_for(&d.key).map(str::to_string) {
                                if kind_of(&file) == Kind::Gif {
                                    now_live.set_video(Some(&d.key), "");
                                    scenes.push((d.clone(), ScenePaint {
                                        assign: Assign { scene: Scene::Gif, source: file.clone(), variant: 0 },
                                        image: file,
                                        key: d.key.clone(),
                                    }));
                                }
                            }
                        }
                    }
                    if sync(&mut surfaces, &now_live, &displays) || edited {
                        apply_all(&surfaces, &now_live);
                    }
                    sync_overlays(&mut overlays, &live, &displays, &scenes);
                    let (locked, off) = (LOCKED.load(Ordering::Relaxed), DISPLAY_OFF.load(Ordering::Relaxed));
                    // locked or display off: everything pauses on the event alone, so the
                    // EnumWindows covering scan and the game check are skipped entirely
                    let (front, game) = if locked || off { (vec![], false) } else { (covering(), winrust_common::eco::game_on()) };
                    let covered = |rect: (i32, i32, i32, i32)| game || front.iter().any(|&w| covers(w, rect));
                    let mut all_paused = !surfaces.is_empty() || !scenes.is_empty();
                    for s in &surfaces {
                        // a maker video obeys the maker's pause rules
                        // (fullscreen/lock/battery); the file's own videos
                        // keep the file's pause switch
                        let pause = if maker.active() {
                            maker.paused(env_for(covered(s.display.rect))) != Paused::Running
                        } else {
                            should_pause(live.pause, covered(s.display.rect), locked, off)
                        };
                        all_paused &= pause;
                        s.pause(pause);
                    }
                    // a scene's pause: the maker's rules while it owns the
                    // displays (fullscreen/lock/battery), else the file's
                    // own switch for a GIF (lock/display-off always)
                    let scene_paused = |d: &Display, scene: &ScenePaint| {
                        if maker.active() {
                            maker.paused(env_for(covered(d.rect))) != Paused::Running
                                // covered under the file's own pause switch:
                                // not painted, so its clock must not run on
                                || (scene.assign.scene == Scene::Gif && live.pause && covered(d.rect))
                        } else {
                            scene.assign.scene == Scene::Gif && should_pause(live.pause, covered(d.rect), locked, off)
                        }
                    };
                    if let Ok(mut paused) = GIF_PAUSED.lock() {
                        *paused = scenes
                            .iter()
                            .filter(|(d, scene)| scene.assign.scene == Scene::Gif && scene_paused(d, scene))
                            .map(|(d, _)| d.key.clone())
                            .collect();
                    }
                    let gif_fps = if maker.active() {
                        let fps = maker.fps_cap.clamp(5, 60);
                        if maker.pause_battery && !env_for(false).on_ac { (fps / 2).max(5) } else { fps }
                    } else {
                        30 // the file's own GIFs: a calm cap, no config to read
                    };
                    GIF_FPS.store(gif_fps, Ordering::Relaxed);
                    if scenes.is_empty() {
                        all_paused = all_paused && !surfaces.is_empty();
                    } else {
                        all_paused &= scenes.iter().all(|(d, scene)| scene_paused(d, scene));
                    }
                    let overlay_pause = live.pause || (maker.active() && maker.pause_fullscreen);
                    OVERLAY_HIDDEN.store(locked || off || (overlay_pause && !overlays.is_empty() && overlays.iter().all(|o| front.iter().any(|&w| covers(w, o.display.rect)))), Ordering::Relaxed);
                    // the frame timer: the fastest wake anything visible
                    // needs, and no timer at all while everything is still,
                    // paused or hidden. The maker's fps cap is its timer;
                    // over its measured budget the interval doubles.
                    let mut want_ms = 0u32;
                    let mut consider = |ms: u32| {
                        if ms > 0 && (want_ms == 0 || ms < want_ms) {
                            want_ms = ms;
                        }
                    };
                    if live.overlay_on() && !OVERLAY_HIDDEN.load(Ordering::Relaxed) {
                        consider(if live.particles > 0 || live.audio_react { 66 } else { 1000 });
                    }
                    if maker.active() {
                        let (_, ws_kb) = process_cost();
                        let over = PERF.lock().map(|perf| maker.over_budget(&perf, LAST_CPU_X10.load(Ordering::Relaxed) as f64 / 10.0, ws_kb)).unwrap_or(false);
                        for (d, scene) in &scenes {
                            // a still picture is painted on sync and rotated
                            // by the housekeeping tick: no frame timer for it.
                            // A GIF wakes at its next frame change (its own
                            // delays under the fps cap), not at the cap
                            // through a slow frame's whole delay.
                            let ms = match scene.assign.scene {
                                Scene::Image | Scene::Folder | Scene::Slideshow => 0,
                                Scene::Gif => gif_wake_ms(&d.key, gif_fps),
                                _ => maker.timer_ms(&d.key, env_for(covered(d.rect))),
                            };
                            consider(if over { ms.saturating_mul(2) } else { ms });
                        }
                    }
                    if !maker.active() && !OVERLAY_HIDDEN.load(Ordering::Relaxed) {
                        for (d, scene) in &scenes {
                            if scene.assign.scene == Scene::Gif {
                                consider(gif_wake_ms(&d.key, gif_fps));
                            }
                        }
                    }
                    if want_ms != overlay_ms {
                        overlay_ms = want_ms;
                        OVERLAY_MS.store(want_ms, Ordering::Relaxed);
                        if want_ms > 0 {
                            SetTimer(null_mut(), 1, want_ms, None);
                        } else {
                            KillTimer(null_mut(), 1);
                        }
                    }
                    if let Ok(mut perf) = PERF.lock() {
                        perf.ticks += 1;
                        perf.paused_ticks += u64::from(all_paused);
                        perf.surfaces = surfaces.len() + scenes.len();
                        perf.overlay = live.overlay_on() || !scenes.is_empty();
                        if perf.ticks % 20 == 0 {
                            drop(perf);
                            write_perf(&mut perf_since); // every ~10 s: measured CPU/GPU/paint
                        }
                    }
                }
                WM_LOADED if m.hwnd.is_null() => apply_all(&surfaces, &effective(&live, &mut rotation, &displays())),
                WM_TIMER if m.hwnd.is_null() && m.wParam == 1 => {
                    // overlay tick: skipped entirely while locked/off/covered, so a hidden desktop costs nothing
                    // clock alone needs one repaint a minute, not fifteen a second
                    let clock_only = live.clock && live.particles == 0 && !live.audio_react;
                    let minute = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 60).unwrap_or(0);
                    let live_due = !clock_only || minute != last_minute;
                    if live_due {
                        last_minute = minute;
                    }
                    let has_scene = SCENES.with(|c| !c.borrow().is_empty());
                    if (live.overlay_on() || has_scene) && !OVERLAY_HIDDEN.load(Ordering::Relaxed) {
                        let dt = (OVERLAY_MS.load(Ordering::Relaxed).max(1) as f32 / 1000.0).clamp(0.001, 1.0);
                        OVERLAY_T.set(OVERLAY_T.get() + dt);
                        let t = OVERLAY_T.get();
                        for o in overlays.iter() {
                            let (l, tp, r, b) = o.display.rect;
                            let (wpx, hpx) = (r - l, b - tp);
                            // step in place in the map the painter reads: no particle clone a frame.
                            // The scene decides its own dirty rect: gradient and
                            // lyrics repaint whole, particles their bounds, the
                            // clock its corner, a still picture nothing at all.
                            let scene = SCENES.with(|c| c.borrow().iter().find(|(h, _)| std::ptr::eq(*h, o.hwnd)).map(|(_, s)| s.clone()));
                            let particle_kind = if live.particles > 0 {
                                live.particles
                            } else {
                                match &scene {
                                    Some(s) if s.assign.scene == Scene::Particles => s.assign.variant.clamp(1, 3),
                                    _ => 0,
                                }
                            };
                            let mut dirty = OVERLAY_PARTICLES.with(|p| {
                                let mut p = p.borrow_mut();
                                let ps = p.iter_mut().find(|(h, _)| std::ptr::eq(*h, o.hwnd)).map(|(_, v)| v);
                                match ps {
                                    Some(ps) if particle_kind > 0 => {
                                        step_particles(ps, particle_kind, wpx as f32, hpx as f32, dt, t);
                                        if live.overlay_on() && live_due {
                                            overlay_dirty(ps, live.audio_react, live.clock, wpx, hpx)
                                        } else {
                                            overlay_dirty(ps, false, false, wpx, hpx)
                                        }
                                    }
                                    _ if live.overlay_on() && live_due => overlay_dirty(&[], live.audio_react, live.clock, wpx, hpx),
                                    _ => None,
                                }
                            });
                            if let Some(s) = &scene {
                                let scene_dirty = match s.assign.scene {
                                    Scene::Gradient | Scene::Lyrics => Some((0, 0, wpx, hpx)),
                                    Scene::Clock => overlay_dirty(&[], false, true, wpx, hpx),
                                    Scene::Particles => dirty,
                                    // a GIF repaints whole, but only when a
                                    // frame is due: paused and finished GIFs
                                    // cost no repaint at all
                                    Scene::Gif if gif_due(&s.key) => Some((0, 0, wpx, hpx)),
                                    _ => None, // a still picture was painted on sync
                                };
                                dirty = dirty_union(dirty, scene_dirty);
                            }
                            // repaint this frame's bounds plus the last frame's (trails), nothing else
                            let prev = PREV_DIRTY.with(|p| {
                                let mut p = p.borrow_mut();
                                match p.iter_mut().find(|(h, _)| std::ptr::eq(*h, o.hwnd)) {
                                    Some(e) => std::mem::replace(&mut e.1, dirty),
                                    None => {
                                        p.push((o.hwnd, dirty));
                                        None
                                    }
                                }
                            });
                            if let Some((x0, y0, x1, y1)) = dirty_union(prev, dirty) {
                                let rc = RECT { left: x0, top: y0, right: x1, bottom: y1 };
                                InvalidateRect(o.hwnd, &rc, 0);
                            }
                        }
                    }
                }
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        AUDIO_STOP.store(true, Ordering::Relaxed);
        if let Some(h) = audio.take() {
            let _ = h.join();
        }
        drop(overlays);
        drop(surfaces);
        MFShutdown()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_window_over_the_whole_display_pauses_it() {
        let screen = (0, 0, 1920, 1080);
        assert!(super::covers((0, 0, 1920, 1080), screen));
        assert!(super::covers((-8, -8, 1928, 1088), screen));
        assert!(!super::covers((0, 0, 1920, 1032), screen)); // short of the screen: maximized windows count by their screen (see covering)
        assert!(!super::covers((1920, 0, 3840, 1080), screen));
    }
}
