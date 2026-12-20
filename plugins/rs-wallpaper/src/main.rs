//! rs-wallpaper: video wallpapers behind the desktop icons, one window per display inside the desktop's "WorkerW" (the
//! place Wallpaper Engine uses; rust-explorer's desktop has it too). rust-settings writes what to play; the player follows
//! the file and exits once nothing is chosen.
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
use winrust_common::live_wallpaper::{self, Display, Live, displays, fill_crop};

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
fn sync(surfaces: &mut Vec<Surface>, live: &Live) -> bool {
    let want: Vec<(Display, String)> = displays().into_iter().filter_map(|d| live.video_for(&d.key).map(|v| (d.clone(), v.to_string()))).collect();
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
use winrust_common::live_wallpaper::{Kind, Particle, audio_bars, clock_lines, kind_of, next_pick, seed_particles, should_pause, step_particles};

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
fn effective(live: &Live, rotation: &mut Rotation) -> Live {
    let mut out = live.clone();
    if !live.playlist {
        rotation.clear();
        return out;
    }
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    for d in displays() {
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

struct Overlay {
    hwnd: HWND,
    display: Display,
    particles: Vec<Particle>,
}

thread_local! {
    static OVERLAY_LIVE: std::cell::RefCell<Live> = std::cell::RefCell::new(Live::default());
    static OVERLAY_T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let (wpx, hpx) = (rect.right, rect.bottom);
        // double buffer: one BitBlt, no flicker over the video
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, wpx.max(1), hpx.max(1));
        let old_bmp = SelectObject(mem, bmp as _);
        let key = CreateSolidBrush(0x00FF00FF); // magenta colour key = transparent
        FillRect(mem, &rect, key);
        DeleteObject(key as _);
        OVERLAY_LIVE.with(|cell| {
            let live = cell.borrow();
            let t = OVERLAY_T.get();
            if live.particles > 0 {
                if let Some(ps2) = OVERLAY_PARTICLES.with(|p| p.borrow().iter().find(|(h, _)| *h as usize == hwnd as usize).map(|(_, v)| v.clone())) {
                    let (mut ox, mut oy) = (0.0f32, 0.0f32);
                    if live.parallax {
                        let (mut cur, mut wr) = (POINT { x: 0, y: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 });
                        GetCursorPos(&mut cur);
                        GetWindowRect(hwnd, &mut wr); // screen coords: a second display does not start at 0
                        ox = (((cur.x - wr.left) as f32 / wpx.max(1) as f32) - 0.5).clamp(-0.5, 0.5) * 24.0;
                        oy = (((cur.y - wr.top) as f32 / hpx.max(1) as f32) - 0.5).clamp(-0.5, 0.5) * 16.0;
                    }
                    for p in &ps2 {
                        let (x, y, s) = ((p.x + ox) as i32, (p.y + oy) as i32, p.size as i32);
                        let (brush, pen) = match live.particles {
                            3 => (CreateSolidBrush(0x0032A852), CreatePen(PS_SOLID, 1, 0x0032A852)),
                            2 => {
                                let a = ((p.phase.sin() * 0.5 + 0.5) * 200.0 + 55.0) as u32;
                                (CreateSolidBrush(a << 16 | a << 8 | a), CreatePen(PS_SOLID, 1, a << 16 | a << 8 | a))
                            }
                            _ => (CreateSolidBrush(0x00FFFFFF), CreatePen(PS_SOLID, 1, 0x00FFFFFF)),
                        };
                        let (ob, op) = (SelectObject(mem, brush as _), SelectObject(mem, pen as _));
                        Ellipse(mem, x - s, y - s, x + s, y + s);
                        SelectObject(mem, ob);
                        SelectObject(mem, op);
                        DeleteObject(brush as _);
                        DeleteObject(pen as _);
                    }
                    let _ = t;
                }
            }
            if live.audio_react {
                if let Ok(bars) = BARS.lock() {
                    let brush = CreateSolidBrush(0x0066CCFF) // COLORREF is 0x00BBGGRR: amber;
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
                use windows_sys::Win32::System::SystemInformation::GetLocalTime;
                let mut st: windows_sys::Win32::System::SystemInformation::SYSTEMTIME = std::mem::zeroed();
                GetLocalTime(&mut st);
                let (time, date) = clock_lines(st.wHour as u32, st.wMinute as u32, st.wDay as u32, st.wMonth as u32, st.wYear as u32);
                SetBkMode(mem, TRANSPARENT as i32);
                for (text, size, y) in [(&time, 72, hpx - 150), (&date, 32, hpx - 70)] {
                    let font = CreateFontW(size, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, wide("Segoe UI").as_ptr());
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
                    DeleteObject(font as _);
                }
            }
        });
        BitBlt(dc, 0, 0, wpx, hpx, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
        0
    }
}

thread_local! {
    static OVERLAY_PARTICLES: std::cell::RefCell<Vec<(HWND, Vec<Particle>)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Makes overlay windows match the displays while any layer is on. ~15 fps tick, only then.
fn sync_overlays(overlays: &mut Vec<Overlay>, live: &Live) {
    if !live.overlay_on() {
        for o in overlays.drain(..) {
            unsafe { DestroyWindow(o.hwnd) };
        }
        OVERLAY_PARTICLES.with(|p| p.borrow_mut().clear());
        return;
    }
    let want = displays();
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
                        let seed = (l as u64) << 32 | (t as u32 as u64) | 1;
                        overlays.push(Overlay { hwnd, particles: seed_particles((r - l) as f32, (b - t) as f32, seed), display: d });
                    }
                }
            }
        }
    }
    OVERLAY_LIVE.with(|c| *c.borrow_mut() = live.clone());
    OVERLAY_PARTICLES.with(|p| *p.borrow_mut() = overlays.iter().map(|o| (o.hwnd, o.particles.clone())).collect());
    for o in overlays.iter() {
        unsafe { SetWindowPos(o.hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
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
                        audio_bars(&samples, &mut bars);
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
        let (mut live, mut stamp) = (Live::load(), modified());
        SetTimer(null_mut(), 0, 500, None);
        SetTimer(null_mut(), 1, 66, None); // overlay layers only; idle when they are off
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
                    if !live.active() {
                        break;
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
                    let now_live = effective(&live, &mut rotation);
                    if sync(&mut surfaces, &now_live) || edited {
                        apply_all(&surfaces, &now_live);
                    }
                    sync_overlays(&mut overlays, &live);
                    let front = covering();
                    let game = winrust_common::eco::game_on();
                    let (locked, off) = (LOCKED.load(Ordering::Relaxed), DISPLAY_OFF.load(Ordering::Relaxed));
                    for s in &surfaces {
                        s.pause(should_pause(live.pause, game || front.iter().any(|&w| covers(w, s.display.rect)), locked, off));
                    }
                    OVERLAY_HIDDEN.store(locked || off || (live.pause && !overlays.is_empty() && overlays.iter().all(|o| front.iter().any(|&w| covers(w, o.display.rect)))), Ordering::Relaxed);
                }
                WM_LOADED if m.hwnd.is_null() => apply_all(&surfaces, &effective(&live, &mut rotation)),
                WM_TIMER if m.hwnd.is_null() && m.wParam == 1 => {
                    // overlay tick: skipped entirely while locked/off/covered, so a hidden desktop costs nothing
                    // clock alone needs one repaint a minute, not fifteen a second
                    let clock_only = live.clock && live.particles == 0 && !live.audio_react;
                    let minute = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 60).unwrap_or(0);
                    let due = !clock_only || minute != last_minute;
                    if due {
                        last_minute = minute;
                    }
                    if live.overlay_on() && due && !OVERLAY_HIDDEN.load(Ordering::Relaxed) {
                        OVERLAY_T.set(OVERLAY_T.get() + 0.066);
                        let t = OVERLAY_T.get();
                        for o in overlays.iter_mut() {
                            let (l, tp, r, b) = o.display.rect;
                            if live.particles > 0 {
                                step_particles(&mut o.particles, live.particles, (r - l) as f32, (b - tp) as f32, 0.066, t);
                            }
                            InvalidateRect(o.hwnd, null(), 0);
                        }
                        OVERLAY_PARTICLES.with(|p| *p.borrow_mut() = overlays.iter().map(|o| (o.hwnd, o.particles.clone())).collect());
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
