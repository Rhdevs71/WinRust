//! The pet beyond its desktop card: a small pet beside the dock/taskbar,
//! a roaming pet walking the bottom edge of the desktop, its home corner,
//! and snow/rain particles over the desktop. All of it is opt-in through
//! the `pet-*` keys in personal.txt (`pet-dock`, `pet-roam`, `pet-home`,
//! `pet-weather`, written by Settings); off means no window and no timer
//! anywhere. The brain (roam state machine, particle field, dock mood)
//! is pure in `winrust_common::pet`; this module is windows and paint.
//!
//! Windows are layered with per-pixel alpha, drawn in two passes (a white
//! mask for coverage, then the colours) like the island, so the pet's
//! silhouette is the hit area and transparent pixels take no clicks.
//! Fullscreen hides everything and stretches the timer to a second; the
//! pet never leaves the work area of the monitor it is on.

use super::*;
use winrust_common::pet::{
    Accessory, AdaptiveTimer, BreakWatch, DockAction, DockMood, DockSignals, Emotion, FocusConfig, ParticleField, ParticleKind, PetConfig, PetState, Reaction, Roam, RoamBounds, RoamMode, Species, schedule_wants_sleep,
};
use windows_sys::Win32::Graphics::GdiPlus::{GdipDrawLines, GdipSetPenLineJoin, LineJoinRound, PointF};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;

const CLASS: &str = "WinRustPetRoam";
const TIMER: usize = 1;
/// The roaming window's logical size; the pet walks inside it and the
/// window follows, so the drawing never stretches.
// Sized to the bar it walks on, not a second monument: at 190x150 with a
// 0.8 design scale the pet stood ~98 logical px tall behind a ~48 px bar
// and read as a giant in screenshots. 132x104 at 0.55 stands ~67 px,
// tail-to-whiskers ~97 px, clear of the indicators it passes.
const PET_W: i32 = 132;
const PET_H: i32 = 104;
const HOME_W: i32 = 176;
const HOME_H: i32 = 132;

struct RoamWin {
    pet: HWND,
    home: HWND,
    weather: HWND,
    roam: Roam,
    field: Option<ParticleField>,
    field_kind: Option<ParticleKind>,
    last_ms: u64,
    interval: u32,
    hidden_fs: bool,
    drag: Option<(i32, i32, bool)>, // grab offset in the window, moved enough to be a drag
    home_drag: Option<(i32, bool)>, // house grab offset x, moved enough to be a drag
    eat_until_ms: u64,
    saved_ms: u64,
    home_sig: u64,
    restack_ms: u64,
    adaptive: AdaptiveTimer,
    last_cost_ms: u32,
    work: RECT,
    work_ms: u64,
    has_bar: bool,
}

thread_local! {
    static WIN: RefCell<Option<RoamWin>> = const { RefCell::new(None) };
    // (file stamp, value, last stat ms): the files are stat'ed at most
    // four times a second, never per animation frame
    static CFG: RefCell<Option<(Option<(std::time::SystemTime, u64)>, PetConfig, u64)>> = const { RefCell::new(None) };
    static STATE: RefCell<Option<(Option<(std::time::SystemTime, u64)>, PetState, u64)>> = const { RefCell::new(None) };
    static SCOLDING: Cell<bool> = const { Cell::new(false) };
    static DOCK_EAT_UNTIL: Cell<u64> = const { Cell::new(0) };
    static DOCK_PET_UNTIL: Cell<u64> = const { Cell::new(0) };
    static DOCK_RECT: Cell<(i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0)) };
    static FOCUS_CFG: RefCell<Option<(Option<(std::time::SystemTime, u64)>, FocusConfig, u64)>> = const { RefCell::new(None) };
    /// The break reminder: its clock, the overlay window while it is
    /// up, when it was shown and when it gives up on its own.
    static BREAK: RefCell<BreakState> = const { RefCell::new(BreakState { watch: BreakWatch::new(), hwnd: null_mut(), shown_ms: 0, until_ms: 0, break_min: 5 }) };
}

struct BreakState {
    watch: BreakWatch,
    hwnd: HWND,
    shown_ms: u64,
    until_ms: u64,
    break_min: u32,
}

/// The focus watch lives on the desktop card; it reports scolding here so
/// the dock pet can wear the same cross face.
pub(crate) fn note_scolding(on: bool) {
    SCOLDING.set(on);
}

fn stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())))
}

/// The pet-* keys, re-read only when personal.txt itself changed.
fn cfg() -> PetConfig {
    let now = crate::quick::wall_ms();
    if let Some(c) = CFG.with_borrow(|slot| slot.as_ref().filter(|(_, _, at)| now.saturating_sub(*at) < 250).map(|(_, c, _)| c.clone())) {
        return c;
    }
    let path = winrust_common::style::data_file("personal.txt");
    let now_stamp = path.as_ref().and_then(|p| stamp(p));
    CFG.with_borrow_mut(|slot| {
        if let Some((was, cfg, at)) = slot.as_mut() {
            *at = now;
            if *was == now_stamp {
                return cfg.clone();
            }
        }
        let text = path.as_ref().map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
        let cfg = PetConfig::from_personal_text(&text);
        *slot = Some((now_stamp, cfg.clone(), now));
        cfg
    })
}

/// The pet-focus-* keys, cached like `cfg()` (the break tick asks once
/// a second; the file rarely moves).
fn focus_cfg() -> FocusConfig {
    let now = crate::quick::wall_ms();
    if let Some(c) = FOCUS_CFG.with_borrow(|slot| slot.as_ref().filter(|(_, _, at)| now.saturating_sub(*at) < 250).map(|(_, c, _)| c.clone())) {
        return c;
    }
    let path = winrust_common::style::data_file("personal.txt");
    let now_stamp = path.as_ref().and_then(|p| stamp(p));
    FOCUS_CFG.with_borrow_mut(|slot| {
        if let Some((was, cfg, at)) = slot.as_mut() {
            *at = now;
            if *was == now_stamp {
                return cfg.clone();
            }
        }
        let text = path.as_ref().map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
        let cfg = FocusConfig::from_personal_text(&text);
        *slot = Some((now_stamp, cfg.clone(), now));
        cfg
    })
}

fn state_file() -> PathBuf {
    appdata_file("topbar-pet.txt")
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The shared pet state (the desktop card owns the same file): re-read
/// when the file moved, decayed to now either way.
fn state() -> PetState {
    let now = crate::quick::wall_ms();
    let due = STATE.with_borrow(|slot| slot.as_ref().is_none_or(|(_, _, at)| now.saturating_sub(*at) >= 250));
    let path = state_file();
    let now_stamp = if due { stamp(&path) } else { None };
    STATE.with_borrow_mut(|slot| {
        if due {
            let fresh = match slot.as_ref() {
                Some((was, _, _)) if *was == now_stamp => None,
                _ => Some(PetState::from_text(&std::fs::read_to_string(&path).unwrap_or_default())),
            };
            match fresh {
                Some(st) => *slot = Some((now_stamp, st, now)),
                None => {
                    if let Some((_, _, at)) = slot.as_mut() {
                        *at = now;
                    }
                }
            }
        }
        let st = &mut slot.as_mut().unwrap().1;
        st.decay(now_unix());
        *st
    })
}

fn save_state(st: PetState) {
    let path = state_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&path, st.to_text()).is_ok() {
        STATE.with_borrow_mut(|slot| *slot = Some((stamp(&path), st, crate::quick::wall_ms())));
    }
}

/// One care action on the shared state, saved at once.
fn care(f: impl FnOnce(&mut PetState)) -> PetState {
    let mut st = state();
    f(&mut st);
    save_state(st);
    st
}

/// The live signals the bar already has, for the dock pet's face.
fn dock_signals() -> DockSignals {
    let (battery_pct, charging) = BAT.get();
    let music = crate::quick::MEDIA.lock().ok().and_then(|m| m.as_ref().map(|m| m.playing)).unwrap_or(false);
    DockSignals { scolding: SCOLDING.get(), music, battery_pct, charging }
}

// ---------- geometry ----------

/// The work area of the monitor holding `pt` (the primary when the point
/// is on no monitor), so the pet is clamped to one screen at a time.
unsafe fn work_area_at(pt: POINT) -> RECT {
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
    }
}

/// Where the pet may walk on this work area: centre x inside it, feet on
/// its bottom edge (above the bar, which the work area already excludes).
fn bounds_of(work: RECT) -> RoamBounds {
    let half = sc(PET_W) / 2;
    RoamBounds { min_x: (work.left + half) as f32, max_x: (work.right - half).max(work.left + half) as f32, ground_y: work.bottom as f32 }
}

/// The pet's floor on a monitor: the top surface of that monitor's bar,
/// never the work-area bottom alone. A pill/autohide bar reserves
/// nothing, so the work area runs to the screen edge and feet planted
/// there stood behind the pill, body cut by it (screenshot, poin 11c).
/// `reserved` is what the bar already took from the work area, so the
/// floor is the work bottom less the unreserved part of the bar; a
/// monitor without a bar, a top bar and a side bar keep the edge.
fn floor_y(work_bottom: i32, bar_px: i32, gap: i32, reserved: i32, has_bar: bool, bottom_bar: bool) -> i32 {
    if !has_bar || !bottom_bar {
        return work_bottom;
    }
    work_bottom - (bar_px + gap - reserved).max(0)
}

/// Whether the monitor holding `pt` carries one of our bars (the primary
/// always does; another monitor only while its second bar exists).
unsafe fn monitor_has_bar(pt: POINT) -> bool {
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return true;
    }
    mi.dwFlags & 1 != 0 || crate::second::has_bar(crate::mon_id(mon)) // MONITORINFOF_PRIMARY
}

/// What the home drawing depends on, position included: a work-area
/// move (monitor change, bar reserve change) shifts left/top, and the
/// still house must repaint at its new place instead of staying painted
/// where the old work area put it.
fn home_signature(r: RECT, fur: u32, acc: u32, bg: u32, species: Species) -> u64 {
    ((r.right - r.left) as u64 * 1_000_003)
        ^ (r.bottom - r.top) as u64
        ^ (r.left as i64 as u64).wrapping_mul(0x9E37_79B9)
        ^ (r.top as i64 as u64).wrapping_mul(0x85EB_CA6B)
        ^ fur as u64
        ^ (acc as u64) << 17
        ^ (bg as u64) << 33
        ^ (species as u64) << 49
}

/// The home corner: bottom-left of the work area, clear of the edge,
/// unless the user dragged the house along the floor — then its saved
/// left edge, clamped inside the work area so a monitor change or a
/// smaller screen can never strand it off-screen.
fn home_rect_at(work: RECT, home_x: Option<i32>) -> RECT {
    let (w, h) = (sc(HOME_W), sc(HOME_H));
    let left = home_x
        .unwrap_or(work.left + sc(10))
        .clamp(work.left, (work.right - w).max(work.left));
    RECT { left, top: work.bottom - h, right: left + w, bottom: work.bottom }
}

/// Persist the dragged house position: one key replaced in
/// personal.txt, every other line left exactly as it was (the same
/// contract Settings and the desk card write with).
fn persist_home_x(x: i32) {
    use std::io::Write;
    let Some(path) = winrust_common::style::data_file("personal.txt") else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut done = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.split_once('=').map(|(k, _)| k.trim().eq_ignore_ascii_case("pet-home-x")).unwrap_or(false) {
            if !done {
                out.push(format!("pet-home-x={x}"));
                done = true;
            }
        } else {
            out.push(line.to_string());
        }
    }
    if !done {
        out.push(format!("pet-home-x={x}"));
    }
    let body = out.join("\n") + "\n";
    if std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
        f.write_all(body.as_bytes())?;
        f.sync_all()
    }).is_ok() {
        CFG.with_borrow_mut(|slot| *slot = None);
        winrust_common::style::broadcast();
    }
}

/// Base frame interval by what the pet is doing, before the adaptive
/// budget stretches it. Measured run173: 16/33 ms with two GDI+ passes
/// (mask + colour) held topbar at 36% of one core with the pet on, and
/// the adaptive budget never stretched it because one frame still fit
/// its 12 ms budget. 50 ms locomotion (20 fps, gait is distance-driven
/// so feet do not skate) and 100 ms sitting/weather cut that by about
/// two thirds; sleep is lazy. Smoothness past 20 fps is not worth a
/// third of a core for a desktop pet.
fn frame_interval(mode: RoamMode, weather: bool, hidden_fs: bool) -> u32 {
    if hidden_fs {
        1000
    } else if mode.locomoting() || mode == RoamMode::Dragged || mode == RoamMode::Fall || mode.acting() {
        50
    } else if weather {
        100
    } else if mode == RoamMode::Sleep {
        250
    } else {
        100 // sitting: blink, breath, ear and tail still read
    }
}

/// One line to the debugger when the frame budget changes level: proof
/// of cost on the real machine, never a per-frame log.
fn budget_log(level: u8, cost_ms: u32, interval: u32) {
    let msg = wide(&format!("winrust pet frame budget: level {level}, frame {cost_ms} ms, interval {interval} ms\n"));
    unsafe { OutputDebugStringW(msg.as_ptr()) };
}

// ---------- windows ----------

unsafe fn make_window(ex: u32) -> HWND {
    static REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    }
    CreateWindowExW(
        ex,
        wide(CLASS).as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    )
}

/// Which window hosts the one frame timer, by index into
/// [pet, weather, home]: the first that exists. Turning one surface
/// off must hand the timer to a survivor, never leave it dead with the
/// destroyed window while another surface stays on. Pure.
fn timer_host(pet: bool, weather: bool, home: bool) -> Option<usize> {
    [pet, weather, home].into_iter().position(|on| on)
}

/// Creates, shows, hides or destroys the three windows to match the
/// switches. Called from the bar's once-a-second tick (and after a style
/// broadcast); while everything is off it is one cached config read and
/// no window or timer exists.
pub(crate) unsafe fn sync() {
    break_tick(); // the focus break reminder rides the same once-a-second tick
    let c = cfg();
    let want_pet = c.roam_window();
    let want_home = c.enabled && c.home;
    let want_weather = c.weather_window();
    if !want_pet && !want_home && !want_weather {
        if let Some(w) = WIN.with_borrow_mut(|slot| slot.take()) {
            for h in [w.pet, w.home, w.weather] {
                if !h.is_null() {
                    KillTimer(h, TIMER);
                    DestroyWindow(h);
                }
            }
            surf_clear();
        }
        return;
    }
    let mut created = false;
    let mut destroyed = false;
    WIN.with_borrow_mut(|slot| {
        if slot.is_none() {
            let work = work_area_at(POINT { x: 0, y: 0 });
            let start_x = ((work.left + work.right) / 2) as f32;
            *slot = Some(RoamWin {
                pet: null_mut(),
                home: null_mut(),
                weather: null_mut(),
                roam: Roam::new(start_x, crate::quick::wall_ms() | 1),
                field: None,
                field_kind: None,
                last_ms: crate::quick::wall_ms(),
                interval: 0,
                hidden_fs: false,
                drag: None,
                home_drag: None,
                eat_until_ms: 0,
                saved_ms: 0,
                home_sig: 0,
                restack_ms: 0,
                adaptive: AdaptiveTimer::default(),
                last_cost_ms: 0,
                work,
                work_ms: 0,
                has_bar: true,
            });
            created = true;
        }
        let w = slot.as_mut().unwrap();
        let base = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        for (want, slot_h, ex) in [
            (want_pet, &mut w.pet, base),
            (want_home, &mut w.home, base), // clickable: the house drags along the floor
            (want_weather, &mut w.weather, base | WS_EX_TRANSPARENT),
        ] {
            if want && slot_h.is_null() {
                *slot_h = make_window(ex);
                created = true;
            } else if !want && !slot_h.is_null() {
                KillTimer(*slot_h, TIMER);
                DestroyWindow(*slot_h);
                *slot_h = null_mut();
                destroyed = true;
            }
        }
    });
    if created || destroyed {
        // a destroyed window may have hosted the frame timer: a forced
        // frame re-hosts it on a survivor (frame() picks timer_host),
        // so switching roam off never freezes weather/home, and the
        // reverse. Off for everything took the early return above:
        // no window, no timer.
        WIN.with_borrow_mut(|slot| {
            if let Some(w) = slot.as_mut() {
                w.interval = 0; // force SetTimer on the (new) host
            }
        });
        frame(true);
    }
}

/// Explicit z-order after a bar is (re)created, placed or revealed:
/// the roaming pet above every bar, never left behind the pill by
/// birth order (poin 11d7). Only the pet is raised — the weather sheet
/// and home keep their order, so this never lifts a full-screen
/// transparent sheet over the island or a flyout. Cheap and rare
/// (placement, reveal, once a second from `frame`), never per frame.
pub(crate) unsafe fn restack() {
    WIN.with_borrow(|slot| {
        if let Some(w) = slot.as_ref() {
            // home first, pet last: birth order put the house over the
            // pet at its own door (pet tertutup rumah); the weather
            // sheet is never raised here (full-screen, over the island)
            for h in [w.home, w.pet] {
                if !h.is_null() && IsWindowVisible(h) != 0 {
                    SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    });
}

/// The break reminder, once a second from `sync`: inside a running
/// focus session (the schedule, or a timed session) every
/// `pet-focus-break-every` minutes the big pet blocks the screen and
/// orders a break. Outside the schedule, with the pet or focus off, or
/// over a fullscreen app, it does not exist — no window, no disturb.
/// The overlay dismisses on click (after a beat, so the click that was
/// already landing does not eat it) or on its own after 90 seconds.
unsafe fn break_tick() {
    let now = crate::quick::wall_ms();
    let c = cfg();
    let focus = focus_cfg();
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let active = c.enabled && focus.active_at(now_unix(), t.wHour * 60 + t.wMinute);
    let fs = quns_fullscreen() || FULLSCREEN.load(Relaxed);
    let mut fire = false;
    let mut close = null_mut();
    BREAK.with_borrow_mut(|b| {
        if !b.hwnd.is_null() && (!active || fs || now >= b.until_ms) {
            close = b.hwnd;
            b.hwnd = null_mut();
        }
        if !fs {
            // over fullscreen the clock waits: the break fires when
            // the screen is back, still inside the schedule
            fire = b.watch.observe(now, active, focus.break_every_min);
        } else if !active {
            b.watch.observe(now, false, focus.break_every_min);
        }
        if fire {
            b.break_min = focus.break_min;
        }
    });
    if !close.is_null() {
        KillTimer(close, TIMER);
        DestroyWindow(close);
    }
    if fire {
        break_show(now);
    }
}

unsafe fn break_show(now: u64) {
    if !BREAK.with_borrow(|b| b.hwnd).is_null() {
        return; // one overlay at a time, never a leaked second window
    }
    static REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(break_proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: wide("WinRustPetBreak").as_ptr(), ..zeroed() });
    }
    let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        wide("WinRustPetBreak").as_ptr(),
        null(),
        WS_POPUP | WS_VISIBLE,
        0,
        0,
        cx,
        cy,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    BREAK.with_borrow_mut(|b| {
        b.hwnd = hwnd;
        b.shown_ms = now;
        b.until_ms = now + 90_000;
    });
    SetTimer(hwnd, TIMER, 100, None); // stamp animation, not a frame rate
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn break_close() {
    let hwnd = BREAK.with_borrow_mut(|b| {
        let h = b.hwnd;
        b.hwnd = null_mut();
        h
    });
    if !hwnd.is_null() {
        KillTimer(hwnd, TIMER);
        DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn break_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let now = crate::quick::wall_ms();
            if now >= BREAK.with_borrow(|b| b.until_ms) {
                break_close();
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            // a click dismisses it, but not the click already in
            // flight when it appeared
            if crate::quick::wall_ms().saturating_sub(BREAK.with_borrow(|b| b.shown_ms)) > 2_500 {
                break_close();
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            break_paint(dc, hwnd);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// The big pet, centre screen, angry, with its order in a bubble: the
/// same side painter at five times the roaming size, so cat and dog
/// both block the screen in their own anatomy.
unsafe fn break_paint(dc: HDC, hwnd: HWND) {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let (w, h) = (cr.right, cr.bottom);
    let c = cfg();
    let st = state();
    let now = crate::quick::wall_ms();
    let break_min = BREAK.with_borrow(|b| b.break_min);
    fill(dc, cr, mix(pal().bg, rgb(0, 0, 0), 0.62), 0);
    // speech bubble over the pet
    let bw = (w * 3 / 5).min(sc(760));
    let bubble = RECT { left: (w - bw) / 2, right: (w + bw) / 2, top: h / 8, bottom: h / 8 + sc(150) };
    fill(dc, bubble, pal().bg, sc(28));
    poly(dc, &[(w / 2 - sc(22), bubble.bottom - sc(4)), (w / 2 + sc(22), bubble.bottom - sc(4)), (w / 2, bubble.bottom + sc(34))], pal().bg);
    let title = tf!(
        "Стоп! Перерыв {break_min} мин.",
        "Stop! Break time: {break_min} min.",
        ja: "ストップ！{break_min} 分休憩。",
        pt: "Pare! Pausa de {break_min} min.",
        zh: "停！休息 {break_min} 分钟。",
        cs: "Stop! Přestávka {break_min} min.",
        es: "¡Alto! Descanso de {break_min} min.",
        de: "Stopp! {break_min} Min. Pause.",
        fr: "Stop ! Pause de {break_min} min.",
        tr: "Dur! {break_min} dk mola.",
        tw: "停！休息 {break_min} 分鐘。",
        ko: "멈춰요! {break_min}분 쉬어요.",
        id: "Berhenti! Istirahat {break_min} menit."
    );
    let sub = t!(
        "Встань, потянись, посмотри вдаль. Клик — закрыть.",
        "Stand up, stretch, look far away. Click to dismiss.",
        ja: "立って伸びをして、遠くを見て。クリックで閉じる。",
        pt: "Levante, alongue, olhe longe. Clique para fechar.",
        zh: "站起来伸展，看看远处。点击关闭。",
        cs: "Vstaň, protáhni se, podívej se do dálky. Klikni pro zavření.",
        es: "Levántate, estírate, mira a lo lejos. Clic para cerrar.",
        de: "Aufstehen, strecken, in die Ferne schauen. Klicken zum Schließen.",
        fr: "Lève-toi, étire-toi, regarde au loin. Clique pour fermer.",
        tr: "Kalk, gerin, uzağa bak. Kapatmak için tıkla.",
        tw: "站起來伸展，看看遠處。點擊關閉。",
        ko: "일어나서 기지개 켜고 멀리 봐요. 클릭하면 닫혀요.",
        id: "Berdiri, regangkan badan, lihat jauh. Klik untuk menutup."
    );
    let face = wide(ui_face());
    let big = CreateFontW(-sc(38).max(20), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
    let old = SelectObject(dc, big);
    text(dc, &title, RECT { top: bubble.top + sc(14), bottom: bubble.top + sc(76), ..bubble }, pal().text, DT_CENTER);
    SelectObject(dc, old);
    DeleteObject(big);
    let small = CreateFontW(-sc(19).max(12), 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
    let old = SelectObject(dc, small);
    text(dc, sub, RECT { top: bubble.top + sc(82), bottom: bubble.bottom - sc(10), ..bubble }, pal().dim, DT_CENTER);
    SelectObject(dc, old);
    DeleteObject(small);
    // the pet itself, huge, sitting and cross; a stamp every beat
    let k = (h as f32 / 340.0).min(w as f32 / 460.0);
    let ground = h - sc(36);
    gfx_begin(dc);
    draw_pet_side(dc, &c, &st, RoamMode::Sit, 1, 1.0, 0.0, 0.0, 0.0, w / 2, ground, k, now, (0.0, 0.0), false, false, Ink::of(&c), Emotion::Angry);
    gfx_end();
}

/// One frame: advance the brain, place the windows, paint what shows.
/// The timer calls this; `sync` calls it once after creating a window so
/// nothing ever shows as a 1x1 dot.
unsafe fn frame(force: bool) {
    let c = cfg();
    if !c.enabled {
        sync();
        return;
    }
    let now = crate::quick::wall_ms();
    // fullscreen (game, F11 video, presentation): hide and slow down.
    // The bar's own fullscreen verdict counts too: QUNS alone missed
    // F11 video, and the pet kept animating over it at full rate.
    let fs = quns_fullscreen() || FULLSCREEN.load(Relaxed);
    if fs && !force {
        // honest hidden: no state/config/weather reads, no brain step,
        // one 1 s timer watching for the way out
        let mut host = null_mut();
        WIN.with_borrow_mut(|slot| {
            if let Some(w) = slot.as_mut() {
                w.hidden_fs = true;
                w.last_ms = now;
                for h in [w.pet, w.home, w.weather] {
                    if !h.is_null() {
                        ShowWindow(h, SW_HIDE);
                    }
                }
                let hosts = [w.pet, w.weather, w.home];
                host = timer_host(!w.pet.is_null(), !w.weather.is_null(), !w.home.is_null()).map_or(null_mut(), |i| hosts[i]);
                if w.interval != 1000 {
                    w.interval = 1000;
                } else {
                    host = null_mut();
                }
            }
        });
        if !host.is_null() {
            SetTimer(host, TIMER, 1000, None);
        }
        return;
    }
    let st = state();
    // the local clock moves the tired threshold: asleep through the
    // night, a nap window after lunch, up and about in the day.
    // Exhaustion (energy < 30) and a hand-set sleep still win in
    // every phase; a click/food/play wakes it for a grace window
    // inside the roam brain.
    let mut lt: SYSTEMTIME = zeroed();
    GetLocalTime(&mut lt);
    let tired = st.asleep || st.needs.energy < 30.0 || schedule_wants_sleep(lt.wHour * 60 + lt.wMinute, st.needs.energy);
    let mut paint: [(HWND, i32, i32, i32, i32, u8); 3] = [(null_mut(), 0, 0, 0, 0, 0); 3];
    let mut paint_n = 0usize;
    WIN.with_borrow_mut(|slot| {
        let Some(w) = slot.as_mut() else { return };
        let dt = now.saturating_sub(w.last_ms);
        w.last_ms = now;
        w.hidden_fs = fs;
        // the monitor the pet is on now (its own centre, so a drag onto
        // the next screen re-homes the walk span there); re-asked once a
        // second, not per frame: monitors do not move at 60 fps
        if force || now.saturating_sub(w.work_ms) >= 1000 {
            w.work = work_area_at(POINT { x: w.roam.x as i32, y: 0 });
            w.has_bar = monitor_has_bar(POINT { x: w.roam.x as i32, y: w.work.bottom - 1 });
            w.work_ms = now;
        }
        let work = w.work;
        // feet on the bar's top surface (see floor_y), home on the same
        // floor; the weather sheet keeps the whole work area
        let floor = RECT { bottom: floor_y(work.bottom, bar_h(), dock_gap(), reserve_strip(bar_h()), w.has_bar, !vert() && !at_top()), ..work };
        let work = floor;
        let bounds = bounds_of(work);
        let home_r = home_rect_at(work, c.home_x);
        // target the doorway centre (design x 64 of 176), not the house
        // centre: the pet slept 24 units right of its own door, half
        // behind the wall/window side
        let home = if c.home { Some((home_r.left + sc(64)) as f32) } else { None };
        w.roam.set_context(c.species, st.needs);
        if c.chase_cursor && !w.pet.is_null() && !fs {
            // opt-in chase: one GetCursorPos on the frame that already
            // runs — no mouse hook, no extra timer, cursor untouched.
            // A parked or high pointer never engages (see observe_cursor).
            let mut pt: POINT = zeroed();
            if GetCursorPos(&mut pt) != 0 {
                w.roam.observe_cursor(now, pt.x as f32, pt.y as f32, bounds, tired);
            }
        }
        if c.roam || c.chase_cursor {
            w.roam.step(now, dt, bounds, tired, home);
        } else if c.home {
            // no roaming: the pet lives at home, sitting or asleep there
            if let Some(hx) = home {
                w.roam.x = bounds.clamp_x(hx);
            }
            w.roam.step(now, dt, bounds, tired, home);
            if w.roam.mode == RoamMode::Walk || w.roam.mode == RoamMode::ReturnHome {
                w.roam.mode = if tired { RoamMode::Sleep } else { RoamMode::Sit };
            }
        }
        // falling asleep at home is written back; waking is the decay's
        // job. Weather-only has no pet on screen: a stale Sleep mode
        // from an earlier roam must not write the pet asleep.
        if (c.roam || c.chase_cursor || c.home) && w.roam.mode == RoamMode::Sleep && !st.asleep && st.needs.energy < 30.0 && now.saturating_sub(w.saved_ms) > 5_000 {
            w.saved_ms = now;
            care(|s| s.asleep = true);
        }
        // weather: manual, or the real code (fetched only while auto is on)
        let kind = if c.weather == winrust_common::pet::WeatherFx::Auto {
            let place = crate::personal_ui::cfg().weather_place;
            if !place.trim().is_empty() {
                crate::weather::ensure_fresh(place.trim());
            }
            winrust_common::pet::resolve_weather_fx(c.weather, crate::weather::current().map(|(w, _)| w.code))
        } else {
            winrust_common::pet::resolve_weather_fx(c.weather, None)
        };
        if kind != w.field_kind {
            w.field_kind = kind;
            w.field = kind.map(|k| ParticleField::new(k, work.right - work.left, work.bottom - work.top));
        }
        if let Some(field) = w.field.as_mut() {
            if !fs {
                field.step(now, dt, work.right - work.left, work.bottom - work.top);
            }
        }
        // timer cadence follows the pet; the timer lives on whichever
        // window exists, and dies with it
        let hosts = [w.pet, w.weather, w.home];
        let host = timer_host(!w.pet.is_null(), !w.weather.is_null(), !w.home.is_null()).map_or(null_mut(), |i| hosts[i]);
        let (interval, level_changed) = w.adaptive.interval(frame_interval(w.roam.mode, kind.is_some(), fs), w.last_cost_ms);
        if level_changed {
            budget_log(w.adaptive.level, w.last_cost_ms, interval);
        }
        if !host.is_null() && (force || interval != w.interval) {
            w.interval = interval;
            SetTimer(host, TIMER, interval, None);
        }
        if fs {
            for h in [w.pet, w.home, w.weather] {
                if !h.is_null() {
                    ShowWindow(h, SW_HIDE);
                }
            }
            return;
        }
        if !w.weather.is_null() {
            if kind.is_some() {
                paint[paint_n] = (w.weather, work.left, work.top, work.right - work.left, work.bottom - work.top, 2);
                paint_n += 1;
            } else {
                ShowWindow(w.weather, SW_HIDE);
            }
        }
        // the home corner is a still drawing: repaint on creation, on a
        // forced frame (theme/config change) and every two seconds, not
        // at the pet's frame rate
        // the home is a still: repaint only when what it draws changed
        // (size, species, fur, theme colours), not every two seconds
        let home_sig = {
            let ink = Ink::of(&c);
            home_signature(home_r, ink.fur, ink.acc, ink.bg, c.species)
        };
        if !w.home.is_null() && w.home_drag.is_none() && (force || home_sig != w.home_sig) {
            w.home_sig = home_sig;
            paint[paint_n] = (w.home, home_r.left, home_r.top, home_r.right - home_r.left, home_r.bottom - home_r.top, 1);
            paint_n += 1;
        }
        if !w.pet.is_null() && w.roam.mode != RoamMode::Dragged {
            // while dragged the window follows the hand (mouse-move
            // presents it); the timer painting it back on the floor
            // mid-drag was the pet snapping out of the user's grip.
            // Falling, the window rides fall_y above the floor.
            let (pw, ph) = (sc(PET_W), sc(PET_H));
            let x = (w.roam.x as i32 - pw / 2).clamp(work.left, (work.right - pw).max(work.left));
            paint[paint_n] = (w.pet, x, work.bottom - ph - w.roam.fall_y() as i32, pw, ph, 0);
            paint_n += 1;
        }
    });
    let t0 = crate::quick::wall_ms();
    for &(hwnd, x, y, wdt, hgt, which) in &paint[..paint_n] {
        present(hwnd, x, y, wdt, hgt, which, &c, &st, now);
    }
    // a bar revealed since the last frame raised itself over the pet;
    // put the pet back on top, at most once a second (placement and
    // reveal restack at once; per-frame would fight flyouts/island)
    let due = WIN.with_borrow_mut(|slot| match slot.as_mut() {
        Some(w) if !fs && now.saturating_sub(w.restack_ms) >= 1000 => { w.restack_ms = now; true }
        _ => false,
    });
    if due {
        restack();
    }
    let cost = crate::quick::wall_ms().saturating_sub(t0) as u32;
    WIN.with_borrow_mut(|slot| {
        if let Some(w) = slot.as_mut() {
            w.last_cost_ms = cost;
        }
    });
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            frame(false);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            WIN.with_borrow_mut(|slot| {
                if let Some(w) = slot.as_mut() {
                    if w.pet == hwnd {
                        w.drag = Some((x, y, false));
                    } else if w.home == hwnd {
                        w.home_drag = Some((x, false));
                    }
                }
            });
            SetCapture(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let mut moved = false;
            let mut home_moved = false;
            WIN.with_borrow_mut(|slot| {
                if let Some(w) = slot.as_mut() {
                    if w.home == hwnd {
                        if let Some((gx, was)) = w.home_drag {
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            // along the floor only: the house slides, it
                            // never floats; clamped inside this monitor
                            let work = work_area_at(pt);
                            let floor = floor_y(work.bottom, bar_h(), dock_gap(), reserve_strip(bar_h()), monitor_has_bar(POINT { x: pt.x, y: work.bottom - 1 }), !vert() && !at_top());
                            let nx = (pt.x - gx).clamp(work.left, (work.right - sc(HOME_W)).max(work.left));
                            if was || (nx - wr.left).abs() > sc(6) {
                                w.home_drag = Some((gx, true));
                                home_moved = true;
                                SetWindowPos(hwnd, null_mut(), nx, floor - sc(HOME_H), 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
                            }
                        }
                    } else if w.pet == hwnd {
                        if let Some((gx, gy, was)) = w.drag {
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            let (nx, ny) = (pt.x - gx, pt.y - gy);
                            if was || (nx - wr.left).abs() + (ny - wr.top).abs() > sc(6) {
                                w.drag = Some((gx, gy, true));
                                moved = true;
                                let work = work_area_at(pt);
                                let bounds = bounds_of(work);
                                w.roam.drag_to((nx + sc(PET_W) / 2) as f32, bounds);
                                // the window follows the hand; the feet
                                // land back on the bottom edge on release
                                SetWindowPos(hwnd, null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
                            }
                        }
                    }
                }
            });
            if moved || home_moved {
                let c = cfg();
                let mut wr: RECT = zeroed();
                GetWindowRect(hwnd, &mut wr);
                present(hwnd, wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, if home_moved { 1 } else { 0 }, &c, &state(), crate::quick::wall_ms());
            }
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let now = crate::quick::wall_ms();
            // house dropped: remember where it stands; a plain click on
            // the house does nothing (it is not the pet)
            let home_drop = WIN.with_borrow_mut(|slot| {
                let mut drop = None;
                if let Some(w) = slot.as_mut() {
                    if w.home == hwnd {
                        if let Some((_, true)) = w.home_drag.take() {
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            drop = Some(wr.left);
                        } else {
                            w.home_drag = None;
                        }
                    }
                }
                drop
            });
            if let Some(x) = home_drop {
                persist_home_x(x);
                frame(true);
                return 0;
            }
            if WIN.with_borrow(|slot| slot.as_ref().map(|w| w.home == hwnd).unwrap_or(false)) {
                return 0;
            }
            let was_drag = WIN.with_borrow_mut(|slot| {
                let mut was = false;
                if let Some(w) = slot.as_mut() {
                    if w.pet == hwnd {
                        was = w.drag.map(|d| d.2).unwrap_or(false);
                        w.drag = None;
                        if was {
                            // dropped from wherever the hand left it:
                            // feet (window bottom less the paint pad)
                            // above this monitor's floor is the fall
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            let centre = POINT { x: (wr.left + wr.right) / 2, y: (wr.top + wr.bottom) / 2 };
                            let work = work_area_at(centre);
                            let floor = floor_y(work.bottom, bar_h(), dock_gap(), reserve_strip(bar_h()), monitor_has_bar(POINT { x: centre.x, y: work.bottom - 1 }), !vert() && !at_top());
                            let height = ((floor - (wr.bottom - sc(8))).max(0) as f32).min((work.bottom - work.top) as f32);
                            w.roam.release_from(now, height);
                        } else {
                            w.roam.pet(now);
                        }
                    }
                }
                was
            });
            if !was_drag {
                // a click is a petting; a sleeping pet wakes to it
                care(|s| {
                    if s.asleep {
                        s.asleep = false;
                    }
                    s.pet();
                });
            }
            frame(true);
            0
        }
        WM_RBUTTONUP => {
            if WIN.with_borrow(|slot| slot.as_ref().map(|w| w.home == hwnd).unwrap_or(false)) {
                return 0; // the house is furniture, not the pet
            }
            // right-click feeds the first dish of its own menu
            let c = cfg();
            let food = winrust_common::pet::food_menu(c.species)[0];
            care(|s| s.feed(food));
            WIN.with_borrow_mut(|slot| {
                if let Some(w) = slot.as_mut() {
                    w.eat_until_ms = crate::quick::wall_ms() + 2_400;
                    w.roam.react(Reaction::Fed, crate::quick::wall_ms());
                }
            });
            frame(true);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------- paint ----------

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// The colours one drawing uses; the mask pass replaces them all with
/// white, so the same shapes give the coverage. Every colour the
/// painter touches must be a field here: a hardcoded rgb() in the mask
/// pass reads as partial coverage and punches a translucent hole.
#[derive(Clone, Copy)]
struct Ink {
    fur: u32,
    dark: u32,
    light: u32,
    belly: u32,
    line: u32, // outline: the fur darkened toward brown-black
    ink: u32,
    pink: u32,
    acc: u32,
    bg: u32,
    dim: u32,
    iris: u32,     // amber for the cat, dark brown for the dog
    nose: u32,     // pink-red for the cat, near-black for the dog
    red: u32,      // bow, collar, hearts
    gold: u32,     // collar bell
    food: u32,     // dinner in the bowl
    white: u32,    // eye highlights, paw sign
    glass: u32,    // the house window
    dirt: u32,     // grubby patches
    acc_dark: u32, // accent darkened (house outlines)
    acc_light: u32,
    door: u32,     // inside the house doorway
    snow: u32,
    rain: u32,
}

impl Ink {
    fn of(c: &PetConfig) -> Ink {
        let (r, g, b) = c.fur.rgb();
        let fur = rgb(r, g, b);
        Ink {
            fur,
            dark: mix(fur, rgb(0, 0, 0), 0.30),
            light: mix(fur, rgb(255, 255, 255), 0.42),
            belly: mix(fur, rgb(255, 255, 255), 0.66),
            line: mix(fur, rgb(40, 24, 16), 0.45),
            ink: if r as u32 + g as u32 + b as u32 > 420 { rgb(43, 36, 32) } else { rgb(245, 240, 235) },
            pink: rgb(244, 150, 165),
            // house palette is fixed (Riko default): theme accent/bg
            // repainted the house a new colour on every theme switch
            acc: rgb(196, 106, 72),
            bg: rgb(250, 240, 224),
            dim: pal().dim,
            iris: if c.species == Species::Cat { rgb(214, 154, 44) } else { rgb(40, 28, 22) },
            nose: if c.species == Species::Cat { rgb(232, 110, 130) } else { rgb(52, 40, 36) },
            red: rgb(236, 72, 110),
            gold: rgb(245, 190, 60),
            food: rgb(196, 132, 74),
            white: rgb(255, 255, 255),
            glass: rgb(190, 220, 240),
            dirt: mix(fur, rgb(96, 78, 58), 0.55),
            acc_dark: mix(rgb(196, 106, 72), rgb(0, 0, 0), 0.3),
            acc_light: mix(rgb(196, 106, 72), rgb(255, 255, 255), 0.4),
            door: rgb(74, 52, 40),
            snow: rgb(250, 252, 255),
            rain: rgb(150, 190, 235),
        }
    }
}


thread_local! {
    /// The current pass's GDI+ graphics. Creating one per shape (and per
    /// tube segment) was the painter's biggest per-frame cost; a pass
    /// creates exactly one and every primitive borrows it.
    static GFX: Cell<*mut GpGraphics> = const { Cell::new(null_mut()) };
}

unsafe fn gfx_begin(dc: HDC) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GFX.set(g);
    }
}
unsafe fn gfx_end() {
    let g = GFX.replace(null_mut());
    if !g.is_null() {
        GdipDeleteGraphics(g);
    }
}
/// Run `f` with the pass graphics, making a temporary one only when a
/// caller paints outside a pass (the dock pet on the bar's DC).
unsafe fn with_gfx(dc: HDC, f: impl FnOnce(*mut GpGraphics)) {
    let g = GFX.get();
    if !g.is_null() {
        f(g);
    } else {
        gfx_begin(dc);
        let g = GFX.get();
        if !g.is_null() {
            f(g);
        }
        gfx_end();
    }
}
thread_local! {
    /// Brushes/pens by colour (and width): creating+deleting one per
    /// shape was a per-frame allocation storm (~100 shapes a frame).
    /// Cached for the thread's life, capped; callers must NOT delete.
    static BRUSHES: std::cell::RefCell<Vec<(u32, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    static PENS: std::cell::RefCell<Vec<((u32, u32), usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}
unsafe fn brush(c: u32) -> *mut GpSolidFill {
    BRUSHES.with_borrow_mut(|v| {
        if let Some(&(_, p)) = v.iter().find(|&&(k, _)| k == c) {
            return p as *mut GpSolidFill;
        }
        let mut br: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(argb(c), &mut br);
        if !br.is_null() {
            // evict the oldest at the cap: an uncached brush the caller
            // must not delete leaked one GDI+ object per new colour
            // per frame once theme colours filled the cache
            if v.len() >= 64 {
                let (_, old) = v.remove(0);
                GdipDeleteBrush(old as *mut GpBrush);
            }
            v.push((c, br as usize));
        }
        br
    })
}
unsafe fn pen(c: u32, w: f32) -> *mut GpPen {
    let key = (c, (w.max(1.0) * 4.0) as u32);
    PENS.with_borrow_mut(|v| {
        if let Some(&(_, p)) = v.iter().find(|&&(k, _)| k == key) {
            return p as *mut GpPen;
        }
        let mut pen: *mut GpPen = null_mut();
        if GdipCreatePen1(argb(c), key.1 as f32 / 4.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            if v.len() >= 96 {
                let (_, old) = v.remove(0);
                GdipDeletePen(old as *mut GpPen);
            }
            v.push((key, pen as usize));
            pen
        } else {
            null_mut()
        }
    })
}

unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    with_gfx(dc, |g| {
        let br = brush(c);
        if !br.is_null() {
            GdipFillEllipse(g, br as *mut GpBrush, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        }
    });
}

unsafe fn disc(dc: HDC, cx: i32, cy: i32, r: i32, c: u32) {
    if r > 0 {
        oval(dc, RECT { left: cx - r, top: cy - r, right: cx + r, bottom: cy + r }, c);
    }
}

unsafe fn seg(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, w: i32) {
    with_gfx(dc, |g| {
        let pen = pen(c, w as f32);
        if !pen.is_null() {
            GdipDrawLine(g, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
        }
    });
}

unsafe fn arc(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, from: f32, sweep: f32, c: u32, w: i32) {
    if rx <= 0 || ry <= 0 {
        return;
    }
    with_gfx(dc, |g| {
        let pen = pen(c, w as f32);
        if !pen.is_null() {
            GdipDrawArc(g, pen, (cx - rx) as f32, (cy - ry) as f32, (rx * 2) as f32, (ry * 2) as f32, from, sweep);
        }
    });
}

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    // GDI+ fill, not GDI Polygon: the single colour pass relies on the
    // alpha channel GDI+ writes, and GDI writes alpha 0 (invisible pet)
    let f: Vec<Pt> = pts.iter().map(|&(x, y)| (x as f32, y as f32)).collect();
    shape(dc, &f, c);
}

unsafe fn heart(dc: HDC, x: i32, y: i32, r: i32, c: u32) {
    disc(dc, x - r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    disc(dc, x + r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    poly(dc, &[(x - r, y - r / 4), (x + r, y - r / 4), (x, y + r)], c);
}

// ---------- the pet painter (side view) ----------
//
// The same anatomy as the desktop card's front view, in profile: a
// tapered body on four two-segment legs, neck into a head with a real
// muzzle (the cat's small wedge and whiskers, the dog's long snout and
// floppy ear), a tail that curves instead of sticking, and an outline in
// darkened fur so the parts read at dock size too. Coordinates are
// design units: x forward from the body's centre, y up from the ground;
// `Frame` mirrors them for the facing and scales them to the surface
// (roaming window, dock slot, home corner). Mock renders this geometry
// was tuned against: winrust-work/pet-mock/mock_pet.py.

type Pt = (f32, f32);

#[derive(Clone, Copy)]
struct Frame {
    cx: f32,
    ground: f32,
    k: f32,
    f: f32, // facing: 1 right, -1 left
}

impl Frame {
    fn x(&self, v: f32) -> f32 {
        self.cx + self.f * v * self.k
    }
    fn y(&self, v: f32) -> f32 {
        self.ground - v * self.k
    }
    fn p(&self, dx: f32, up: f32) -> Pt {
        (self.x(dx), self.y(up))
    }
    fn w(&self, v: f32) -> f32 {
        (v * self.k).max(1.0)
    }
}

fn bez2(a: Pt, b: Pt, c: Pt) -> Vec<Pt> {
    (0..=8).map(|i| { let t = i as f32 / 8.0; let u = 1.0 - t;
        (u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0, u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1) }).collect()
}

fn bez3(a: Pt, b: Pt, c: Pt, d: Pt) -> Vec<Pt> {
    (0..=12).map(|i| { let t = i as f32 / 12.0; let u = 1.0 - t;
        (u * u * u * a.0 + 3.0 * u * u * t * b.0 + 3.0 * u * t * t * c.0 + t * t * t * d.0,
         u * u * u * a.1 + 3.0 * u * u * t * b.1 + 3.0 * u * t * t * c.1 + t * t * t * d.1) }).collect()
}

fn join(segs: Vec<Vec<Pt>>) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for seg in segs {
        out.extend(if out.is_empty() { &seg[..] } else { &seg[1..] });
    }
    out
}

/// A filled polygon, antialiased (the GDI `poly` is not, and ears showed it).
unsafe fn shape(dc: HDC, pts: &[Pt], c: u32) {
    if pts.len() < 3 {
        return;
    }
    with_gfx(dc, |g| {
        let mut buf = [PointF { X: 0.0, Y: 0.0 }; 48];
        let n = pts.len().min(buf.len());
        for (dst, &(x, y)) in buf.iter_mut().zip(pts) {
            *dst = PointF { X: x, Y: y };
        }
        let br = brush(c);
        if !br.is_null() {
            windows_sys::Win32::Graphics::GdiPlus::GdipFillPolygon(g, br as *mut GpBrush, buf.as_ptr(), n as i32, FillModeAlternate);
        }
    });
}

/// A round-capped, round-jointed thick line through sampled curve points.
unsafe fn tube(dc: HDC, pts: &[Pt], c: u32, w: f32) {
    if pts.is_empty() {
        return;
    }
    with_gfx(dc, |g| {
        let pen = pen(c, w);
        if pen.is_null() {
            return;
        }
        GdipSetPenLineJoin(pen, LineJoinRound);
        let mut buf = [PointF { X: 0.0, Y: 0.0 }; 48];
        let n = pts.len().min(buf.len());
        for (dst, &(x, y)) in buf.iter_mut().zip(pts) {
            *dst = PointF { X: x, Y: y };
        }
        if n == 1 {
            GdipDrawLine(g, pen, buf[0].X, buf[0].Y, buf[0].X, buf[0].Y);
        } else {
            GdipDrawLines(g, pen, buf.as_ptr(), n as i32);
        }
    });
}

unsafe fn ell(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, c: u32) {
    oval(dc, RECT { left: (cx - rx).round() as i32, top: (cy - ry).round() as i32, right: (cx + rx).round() as i32, bottom: (cy + ry).round() as i32 }, c);
}

unsafe fn ell_o(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, c: u32, line: u32, ow: f32) {
    ell(dc, cx, cy, rx, ry, c);
    arc(dc, cx.round() as i32, cy.round() as i32, rx.round() as i32, ry.round() as i32, 0.0, 360.0, line, (ow.round() as i32).max(1));
}

/// A rotated ellipse (the dog's floppy ear, splayed paws) as a polygon.
unsafe fn rell(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, deg: f32, c: u32, line: u32, ow: f32) {
    let a = deg.to_radians();
    let pts: Vec<Pt> = (0..28).map(|i| {
        let t = i as f32 / 28.0 * std::f32::consts::TAU;
        let (x, y) = (rx * t.cos(), ry * t.sin());
        (cx + x * a.cos() - y * a.sin(), cy + x * a.sin() + y * a.cos())
    }).collect();
    shape(dc, &pts, c);
    let mut closed = pts;
    closed.push(closed[0]);
    tube(dc, &closed, line, ow);
}

unsafe fn shape_o(dc: HDC, pts: &[Pt], c: u32, line: u32, ow: f32) {
    shape(dc, pts, c);
    if pts.len() >= 2 && pts.len() < 48 {
        let mut buf = [(0.0f32, 0.0f32); 48];
        buf[..pts.len()].copy_from_slice(pts);
        buf[pts.len()] = pts[0];
        tube(dc, &buf[..pts.len() + 1], line, ow);
    }
}

/// One two-segment leg: hip, knee, paw. `swing`/`lift` are the walk
/// cycle's stride and foot lift in design units; standing is 0/0.
unsafe fn leg(dc: HDC, fr: &Frame, ink: Ink, hip: Pt, swing: f32, lift: f32, thick: f32, col: u32) {
    let paw = (hip.0 + swing, lift);
    // front knee bends forward, hind hock bends back: one +3 for both
    // read as knees on backwards legs in every walking frame
    let bend = if hip.0 >= 0.0 { 3.0 } else { -4.5 };
    let knee = (hip.0 + swing * 0.45 + bend, hip.1 - 17.0 + lift * 0.4);
    tube(dc, &[fr.p(hip.0, hip.1), fr.p(knee.0, knee.1)], col, fr.w(thick));
    tube(dc, &[fr.p(knee.0, knee.1), fr.p(paw.0, paw.1 + 4.0)], col, fr.w(thick - 2.5));
    // paw sole exactly on the ground line (centre lift+4, radius 4):
    // centre lift+2 sank every standing paw 2 units under the floor
    ell_o(dc, fr.x(paw.0 + 3.0), fr.y(paw.1 + 4.0), 7.5 * fr.k, 4.0 * fr.k, ink.light, ink.line, fr.w(1.2));
}

/// The mouth in profile at (mx, my): smile, frown with a fang, flat
/// annoyed line, sulky pout, hungry little o.
unsafe fn mouth_side(dc: HDC, fr: &Frame, ink: Ink, mx: f32, my: f32, emotion: Emotion) {
    let k = fr.k;
    match emotion {
        Emotion::Angry => {
            arc(dc, fr.x(mx).round() as i32, fr.y(my - 6.0).round() as i32, (5.5 * k).round() as i32, (4.5 * k).round() as i32, 200.0, 140.0, ink.ink, (fr.w(2.0)).round() as i32);
            shape(dc, &[fr.p(mx + 2.0, my - 2.0), fr.p(mx + 6.0, my - 2.0), fr.p(mx + 4.0, my - 8.0)], ink.white);
        }
        Emotion::Annoyed => tube(dc, &[fr.p(mx - 5.0, my - 3.0), fr.p(mx + 5.0, my - 3.0)], ink.ink, fr.w(2.0)),
        Emotion::Sulky => arc(dc, fr.x(mx).round() as i32, fr.y(my - 7.0).round() as i32, (4.0 * k).round() as i32, (3.5 * k).round() as i32, 200.0, 140.0, ink.ink, (fr.w(1.8)).round() as i32),
        Emotion::Hungry => ell_o(dc, fr.x(mx), fr.y(my - 4.0), 3.2 * k, 4.0 * k, ink.door, ink.line, fr.w(1.0)),
        _ => arc(dc, fr.x(mx).round() as i32, fr.y(my).round() as i32, (5.0 * k).round() as i32, (4.0 * k).round() as i32, 20.0, 140.0, ink.ink, (fr.w(1.8)).round() as i32),
    }
}

/// The head in profile at design (hx, hy): ears, skull, muzzle or snout,
/// one eye. `shut` squeezes the eye closed (stretch, petted). Emotion
/// moves the ears (flat when angry/annoyed, drooping when sulky), the
/// lid and brow, the pupil and the mouth — same read, species' anatomy.
#[allow(clippy::too_many_arguments)]
unsafe fn head_side(dc: HDC, fr: &Frame, ink: Ink, species: Species, hx: f32, hy: f32, blink: f32, shut: bool, look: (f32, f32), twitch: f32, emotion: Emotion) {
    let k = fr.k;
    let cat = species == Species::Cat;
    // how far the ears fold down/back for this emotion
    let ear_drop = match emotion {
        Emotion::Angry => 16.0,
        Emotion::Annoyed => 9.0,
        Emotion::Sulky => 12.0,
        Emotion::Sleepy => 6.0,
        _ => 0.0,
    };
    if cat {
        // far ear darker behind, near ear tall with a pink inside; the
        // near ear flicks with the twitch
        shape_o(dc, &[fr.p(hx - 16.0, hy + 12.0 - ear_drop * 0.4), fr.p(hx - 4.0, hy + 17.0 - ear_drop * 0.4), fr.p(hx - 13.0 - ear_drop * 0.8, hy + 36.0 - ear_drop)], ink.dark, ink.line, fr.w(1.6));
        ell_o(dc, fr.x(hx), fr.y(hy), 23.0 * k, 20.0 * k, ink.fur, ink.line, fr.w(1.6));
        let tw = twitch * 3.0;
        shape_o(dc, &[fr.p(hx - 12.0, hy + 13.0 - tw - ear_drop * 0.4), fr.p(hx + 6.0, hy + 18.0 - tw - ear_drop * 0.4), fr.p(hx - 4.0 - ear_drop * 0.8, hy + 40.0 - tw - ear_drop)], ink.fur, ink.line, fr.w(1.6));
        if ear_drop < 12.0 {
            shape(dc, &[fr.p(hx - 7.0, hy + 17.0 - tw - ear_drop * 0.4), fr.p(hx + 2.0, hy + 19.0 - tw - ear_drop * 0.4), fr.p(hx - 4.0 - ear_drop * 0.8, hy + 33.0 - tw - ear_drop)], ink.pink);
        }
        for (i, dx) in [-1.0f32, 6.0, 13.0].into_iter().enumerate() {
            tube(dc, &[fr.p(hx + dx, hy + 17.0 - i as f32 * 2.0), fr.p(hx + dx + 1.0, hy + 11.0 - i as f32 * 2.0)], ink.dark, fr.w(3.2));
        }
        // small muzzle wedge, pink nose, whiskers fanning forward
        let muzzle = join(vec![
            bez2(fr.p(hx + 12.0, hy + 5.0), fr.p(hx + 25.0, hy + 1.0), fr.p(hx + 26.0, hy - 6.0)),
            bez2(fr.p(hx + 26.0, hy - 6.0), fr.p(hx + 19.0, hy - 12.0), fr.p(hx + 8.0, hy - 13.0)),
        ]);
        shape_o(dc, &muzzle, ink.belly, ink.line, fr.w(1.2));
        shape(dc, &[fr.p(hx + 22.0, hy - 2.0), fr.p(hx + 28.0, hy - 4.0), fr.p(hx + 22.0, hy - 8.0)], ink.nose);
        mouth_side(dc, fr, ink, hx + 19.0, hy - 8.0, emotion);
        for dy in [-4.0f32, 0.0, 4.0] {
            tube(dc, &bez2(fr.p(hx + 20.0, hy - 7.0 - dy * 0.4), fr.p(hx + 34.0, hy - 6.0 - dy), fr.p(hx + 46.0, hy - 4.0 - dy * 1.6)), mix(ink.ink, ink.fur, 0.35), fr.w(1.6));
        }
    } else {
        ell_o(dc, fr.x(hx), fr.y(hy), 23.0 * k, 21.0 * k, ink.fur, ink.line, fr.w(1.6));
        ell(dc, fr.x(hx + 13.0), fr.y(hy + 8.0), 12.0 * k, 13.0 * k, ink.dark); // eye patch
        // long snout, big nose at the tip
        let snout = join(vec![
            bez2(fr.p(hx + 10.0, hy + 8.0), fr.p(hx + 34.0, hy + 6.0), fr.p(hx + 36.0, hy - 4.0)),
            bez2(fr.p(hx + 36.0, hy - 4.0), fr.p(hx + 30.0, hy - 13.0), fr.p(hx + 12.0, hy - 14.0)),
        ]);
        shape_o(dc, &snout, ink.belly, ink.line, fr.w(1.2));
        ell(dc, fr.x(hx + 33.0), fr.y(hy + 2.0), 7.5 * k, 6.0 * k, ink.nose);
        ell(dc, fr.x(hx + 30.5), fr.y(hy + 4.5), 2.4 * k, 1.8 * k, ink.white);
        mouth_side(dc, fr, ink, hx + 24.0, hy - 8.0, emotion);
        if emotion == Emotion::Happy {
            // tongue out over the smile
            ell_o(dc, fr.x(hx + 26.0), fr.y(hy - 15.0), 5.0 * k, 7.0 * k, ink.pink, ink.line, fr.w(1.0));
        }
        // the floppy ear hangs over the cheek, swinging a little as it
        // walks; pinned back angry, drooping low sulky, perked happy
        let (ear_x, ear_y, ear_deg) = match emotion {
            Emotion::Angry => (hx - 14.0, hy + 3.0, 36.0),
            Emotion::Annoyed => (hx - 11.0, hy - 5.0, 20.0),
            Emotion::Sulky => (hx - 11.0, hy - 9.0, 16.0),
            Emotion::Happy => (hx - 8.0, hy + 1.0, 5.0),
            _ => (hx - 9.0, hy - 3.0, 12.0 + twitch * 6.0),
        };
        rell(dc, fr.x(ear_x), fr.y(ear_y), 11.0 * k, 25.0 * k, fr.f * ear_deg, ink.dark, ink.line, fr.w(1.6));
        ell(dc, fr.x(hx + 8.0), fr.y(hy + 18.0), 4.0 * k, 2.6 * k, ink.belly); // brow dot
    }
    // the one visible eye
    let (ex, ey) = (hx + if cat { 9.0 } else { 8.0 }, hy + if cat { 4.0 } else { 7.0 });
    if shut {
        arc(dc, fr.x(ex).round() as i32, fr.y(ey).round() as i32, (6.0 * k).round() as i32, (5.0 * k).round() as i32, 200.0, 140.0, ink.ink, (fr.w(2.4)).round() as i32);
    } else if blink > 0.85 {
        arc(dc, fr.x(ex).round() as i32, fr.y(ey + 2.0).round() as i32, (6.0 * k).round() as i32, (4.5 * k).round() as i32, 20.0, 140.0, ink.ink, (fr.w(2.4)).round() as i32);
    } else {
        // the lid carries the emotion: narrowed angry, half-mast
        // annoyed/sleepy, wide hungry
        let lid = match emotion {
            Emotion::Angry => 0.55,
            Emotion::Annoyed => 0.5,
            Emotion::Sulky => 0.72,
            Emotion::Sleepy => 0.45,
            Emotion::Hungry => 1.12,
            _ => 1.0,
        };
        let (erx, ery) = if cat { (6.0, (7.5 * (1.0 - blink) + 0.7) * lid) } else { (5.2, (6.0 * (1.0 - blink) + 0.7) * lid) };
        // sulky looks away and down, angry stares forward: the pupil
        // stops following the pointer until the mood lifts
        let look = match emotion {
            Emotion::Sulky => (-0.85, -0.55),
            Emotion::Angry => (0.65, 0.0),
            Emotion::Annoyed => (0.0, -0.45),
            _ => look,
        };
        let iris = ink.iris;
        ell_o(dc, fr.x(ex), fr.y(ey), erx * k, ery * k, iris, ink.line, fr.w(1.3));
        if cat {
            ell(dc, fr.x(ex + 1.0 + look.0 * 1.5), fr.y(ey - look.1 * 1.5), 1.7 * k, ery * 0.78 * k, ink.ink);
        } else {
            ell(dc, fr.x(ex + look.0 * 1.8), fr.y(ey - look.1 * 1.8), 2.2 * k, 2.2 * k, ink.ink);
        }
        ell(dc, fr.x(ex + 2.4), fr.y(ey + 3.0), 1.4 * k, 1.4 * k, ink.white);
        // the brow: slashing down-forward angry, flat annoyed,
        // slanting up-forward (sad) sulky
        match emotion {
            Emotion::Angry => tube(dc, &[fr.p(ex - 8.0, ey + 12.0), fr.p(ex + 7.0, ey + 6.0)], ink.ink, fr.w(3.6)),
            Emotion::Annoyed => tube(dc, &[fr.p(ex - 7.0, ey + 9.0), fr.p(ex + 7.0, ey + 9.0)], ink.ink, fr.w(3.0)),
            Emotion::Sulky => tube(dc, &[fr.p(ex - 7.0, ey + 7.0), fr.p(ex + 7.0, ey + 12.0)], ink.ink, fr.w(3.0)),
            _ => {}
        }
    }
}

/// Bow, collar, scarf or glasses in profile, from the head centre.
unsafe fn accessory_side(dc: HDC, fr: &Frame, ink: Ink, kind: Accessory, hx: f32, hy: f32) {
    let k = fr.k;
    match kind {
        Accessory::None => {}
        Accessory::Bow => {
            let (bx, by) = (hx - 2.0, hy + 34.0);
            shape_o(dc, &[fr.p(bx, by), fr.p(bx - 14.0, by + 8.0), fr.p(bx - 14.0, by - 8.0)], ink.red, ink.line, fr.w(1.2));
            shape_o(dc, &[fr.p(bx, by), fr.p(bx + 14.0, by + 8.0), fr.p(bx + 14.0, by - 8.0)], ink.red, ink.line, fr.w(1.2));
            ell(dc, fr.x(bx), fr.y(by), 4.5 * k, 4.5 * k, ink.red);
        }
        Accessory::Collar => {
            tube(dc, &bez2(fr.p(hx - 16.0, hy - 8.0), fr.p(hx - 4.0, hy - 24.0), fr.p(hx + 14.0, hy - 18.0)), ink.red, fr.w(6.0));
            ell(dc, fr.x(hx + 2.0), fr.y(hy - 24.0), 5.0 * k, 5.0 * k, ink.gold);
        }
        Accessory::Scarf => {
            ell_o(dc, fr.x(hx - 2.0), fr.y(hy - 20.0), 20.0 * k, 8.0 * k, ink.acc, ink.line, fr.w(1.2));
            shape_o(dc, &[fr.p(hx - 16.0, hy - 24.0), fr.p(hx - 4.0, hy - 24.0), fr.p(hx - 4.0, hy - 46.0), fr.p(hx - 16.0, hy - 46.0)], ink.acc, ink.line, fr.w(1.2));
        }
        Accessory::Glasses => {
            arc(dc, fr.x(hx + 9.0).round() as i32, fr.y(hy + 5.0).round() as i32, (11.0 * k).round() as i32, (11.0 * k).round() as i32, 0.0, 360.0, ink.ink, (fr.w(2.6)).round() as i32);
            tube(dc, &[fr.p(hx - 2.0, hy + 10.0), fr.p(hx - 14.0, hy + 12.0)], ink.ink, fr.w(2.6));
        }
    }
}

/// One roll leg in profile: hip, knee, paw as two outlined segments
/// (dark tube under, fur over, so it reads against the belly), the paw
/// ellipse centred on the segment's end so it overlaps the leg instead
/// of floating beside it.
unsafe fn roll_leg_side(dc: HDC, fr: &Frame, ink: Ink, hip: Pt, knee: Pt, paw: Pt, col: u32) {
    for (from, to, thick) in [(hip, knee, 11.0f32), (knee, paw, 9.0)] {
        tube(dc, &[fr.p(from.0, from.1), fr.p(to.0, to.1)], ink.line, fr.w(thick + 2.6));
        tube(dc, &[fr.p(from.0, from.1), fr.p(to.0, to.1)], col, fr.w(thick));
    }
    ell_o(dc, fr.x(paw.0 + 2.0), fr.y(paw.1 + 2.0), 8.5 * fr.k, 6.0 * fr.k, ink.light, ink.line, fr.w(1.3));
    for dx in [-3.0f32, 2.0] {
        tube(dc, &[fr.p(paw.0 + 2.0 + dx, paw.1 + 7.0), fr.p(paw.0 + 2.0 + dx, paw.1 + 2.0)], ink.line, fr.w(1.4));
    }
}

/// The pet from the side, centred at `cx` with feet on `ground`, drawn
/// at scale `k` (1.0 = the design's ~175x122 units). `look` is the pupil
/// pull toward the pointer, -1..=1 each way.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_pet_side(dc: HDC, c: &PetConfig, st: &PetState, mode: RoamMode, facing: i32, turn: f32, gait: f32, amount: f32, progress: f32, cx: i32, ground: i32, k: f32, now: u64, look: (f32, f32), petted: bool, eating: bool, ink: Ink, emotion: Emotion) {
    let cat = c.species == Species::Cat;
    let breath = winrust_common::pet::breath(now, mode == RoamMode::Sleep);
    // the tail tells it too: still and low sulky, stiff trembling
    // angry, thumping annoyed, wide happy
    let sway = winrust_common::pet::tail_sway(now, c.species, st.needs.happiness, mode == RoamMode::Sleep)
        * match emotion {
            Emotion::Sulky => 0.22,
            Emotion::Angry => 0.3,
            Emotion::Annoyed => 0.55,
            Emotion::Happy => 1.45,
            _ => 1.0,
        };
    let blink = winrust_common::pet::blink_amount(now);
    let twitch = winrust_common::pet::ear_twitch(now);
    let tilt = winrust_common::pet::head_tilt(now);
    let walking = matches!(mode, RoamMode::Walk | RoamMode::ReturnHome | RoamMode::ChaseCursor);
    // gait phase comes from distance travelled, so legs never skate or
    // step when the timer jitters; act amount/progress are the eased
    // envelope the brain computed, so poses grow and settle
    let phase = gait;
    let (a, pr) = (amount, progress);
    let tsec = now as f32 / 1000.0;
    let leap = if mode == RoamMode::Pounce { (pr * std::f32::consts::PI).sin() * 36.0 } else { 0.0 };
    let crouch = match mode {
        RoamMode::Play => a * 5.0 + (tsec * 9.0).sin().abs() * 2.0 * a,
        RoamMode::Pounce => a * 7.0 * (1.0 - (pr * std::f32::consts::PI).sin()),
        // the squash: amount already carries the impact (present
        // scales it), so a hard drop flattens deeper than a put-down
        RoamMode::Land => a * 9.0,
        RoamMode::ChaseTail => (tsec * 10.0).sin().abs() * 3.0 * a,
        // chasing: low hunting crouch, ready to bat
        RoamMode::ChaseCursor => 3.5 + (tsec * 11.0).sin().abs() * 1.5,
        _ => 0.0,
    };
    let shake_x = if mode == RoamMode::Shake {
        (tsec * 46.0).sin() * 4.5 * a * (1.0 - pr * 0.5)
    } else if emotion == Emotion::Angry && mode == RoamMode::Sit {
        (tsec * 30.0).sin() * 1.2 // trembling with it, sitting still
    } else {
        0.0
    };
    let wiggle_x = if matches!(mode, RoamMode::Play | RoamMode::Pounce) { (tsec * 13.0).sin() * 2.0 * a } else if mode == RoamMode::ChaseCursor { (tsec * 15.0).sin() * 1.6 } else { 0.0 };
    let bob = if walking { phase.sin().abs() * 2.5 } else if eating { (tsec * 6.0).sin().abs() * 2.0 } else { 0.0 };
    // eased turn: the body squashes through the flip instead of mirroring
    let f = if turn.abs() < 0.35 { 0.35 * facing as f32 } else { turn };
    let fr = Frame { cx: cx as f32 + (shake_x + wiggle_x) * k, ground: ground as f32 - (bob + leap - crouch) * k, k, f };
    // acts share the sit/stand anatomy and differ by posture, paws and
    // props, all scaled by the envelope so they blend in and out
    let base = match mode {
        RoamMode::Groom | RoamMode::Yawn | RoamMode::Look | RoamMode::Beg => RoamMode::Sit,
        RoamMode::Play | RoamMode::Pounce | RoamMode::ChaseTail | RoamMode::Sniff | RoamMode::Shake | RoamMode::Land | RoamMode::Fall => RoamMode::Walk,
        m => m,
    };
    // soft shadow on the ground (not while dragged or falling through
    // the air: the ground is below the window then, and a shadow glued
    // to the feet would float with the pet)
    if mode != RoamMode::Dragged && mode != RoamMode::Fall {
        ell(dc, cx as f32, ground as f32 - 2.0 * k, 62.0 * k, 7.0 * k, mix(ink.bg, ink.dim, 0.35));
    }

    match base {
        RoamMode::Sleep => {
            // curled into a comma, head on its paws at the front, tail
            // wrapped round, breath slow and deep
            let rise = breath * 2.0;
            ell_o(dc, fr.x(0.0), fr.y(27.0 + rise * 0.4), 63.0 * k, (30.0 + rise * 0.4) * k, ink.fur, ink.line, fr.w(1.6));
            if cat {
                // the same tabby bars the walking pose wears, all the
                // way round the curl — three sparse bars read as fur
                // missing from the rest of the body
                for i in 0..5 {
                    let dx = 26.0 - i as f32 * 20.0;
                    tube(dc, &bez2(fr.p(dx, 55.0 - i as f32 * 2.0 + rise), fr.p(dx - 5.0, 44.0), fr.p(dx - 3.0, 35.0)), ink.dark, fr.w(4.5));
                }
            } else {
                ell(dc, fr.x(-26.0), fr.y(40.0), 15.0 * k, 12.0 * k, ink.dark);
            }
            arc(dc, fr.x(-34.0).round() as i32, fr.y(30.0).round() as i32, (26.0 * k).round() as i32, (24.0 * k).round() as i32, 110.0, 170.0, ink.line, (fr.w(1.8)).round() as i32);
            let pts = join(vec![
                bez3(fr.p(-56.0, 20.0), fr.p(-62.0, 4.0), fr.p(-30.0, 2.0), fr.p(6.0, 4.0)),
                bez3(fr.p(6.0, 4.0), fr.p(34.0, 5.0), fr.p(52.0, 10.0), fr.p(56.0, 20.0)),
            ]);
            tube(dc, &pts, ink.line, fr.w(14.5));
            tube(dc, &pts, ink.fur, fr.w(12.0));
            if cat {
                for t in [0.3f32, 0.5, 0.7, 0.88] {
                    let (rx, ry) = pts[(t * (pts.len() - 1) as f32) as usize];
                    tube(dc, &[(rx - k, ry - 6.0 * k), (rx + k, ry + 5.0 * k)], ink.dark, fr.w(4.0));
                }
            }
            ell_o(dc, fr.x(22.0), fr.y(8.0), 20.0 * k, 7.0 * k, ink.light, ink.line, fr.w(1.6));
            if cat {
                // bands on the tucked front paw, like the tail rings
                for dx in [12.0f32, 24.0] {
                    tube(dc, &[fr.p(dx, 14.0), fr.p(dx + 2.0, 3.0)], ink.dark, fr.w(3.6));
                }
            }
            let (hx, hy) = (40.0, 30.0 + rise * 0.5);
            if cat {
                shape_o(dc, &[fr.p(hx - 6.0, hy + 18.0), fr.p(hx - 20.0, hy + 14.0), fr.p(hx - 14.0, hy + 32.0)], ink.dark, ink.line, fr.w(1.6));
                shape_o(dc, &[fr.p(hx + 20.0, hy + 12.0), fr.p(hx + 2.0, hy + 18.0), fr.p(hx + 16.0, hy + 38.0)], ink.fur, ink.line, fr.w(1.6));
                shape(dc, &[fr.p(hx + 15.0, hy + 16.0), fr.p(hx + 5.0, hy + 19.0), fr.p(hx + 14.0, hy + 31.0)], ink.pink);
            }
            ell_o(dc, fr.x(hx), fr.y(hy), 27.0 * k, 22.0 * k, ink.fur, ink.line, fr.w(1.6));
            if cat {
                // forehead bars: the sleeping head wore none, so it
                // read as a different, plainer animal than the walker
                for dx in [-8.0f32, 0.0, 8.0] {
                    tube(dc, &[fr.p(hx + dx, hy + 20.0), fr.p(hx + dx + 1.0, hy + 12.0)], ink.dark, fr.w(3.4));
                }
                ell(dc, fr.x(hx + 20.0), fr.y(hy - 8.0), 9.0 * k, 6.5 * k, ink.belly);
                shape(dc, &[fr.p(hx + 27.0, hy - 4.0), fr.p(hx + 19.0, hy - 4.0), fr.p(hx + 23.0, hy - 10.0)], ink.nose);
                for dy in [-3.0f32, 1.0] {
                    tube(dc, &bez2(fr.p(hx + 18.0, hy - 9.0 - dy), fr.p(hx + 32.0, hy - 9.0 - dy * 1.6), fr.p(hx + 44.0, hy - 8.0 - dy * 2.2)), mix(ink.ink, ink.fur, 0.35), fr.w(1.5));
                }
            } else {
                rell(dc, fr.x(hx + 14.0), fr.y(hy + 2.0), 11.0 * k, 24.0 * k, fr.f * 14.0, ink.dark, ink.line, fr.w(1.6));
                ell_o(dc, fr.x(hx + 20.0), fr.y(hy - 8.0), 14.0 * k, 9.0 * k, ink.belly, ink.line, fr.w(1.2));
                ell(dc, fr.x(hx + 32.0), fr.y(hy - 5.0), 6.5 * k, 5.5 * k, ink.nose);
            }
            arc(dc, fr.x(hx + 8.0).round() as i32, fr.y(hy + 2.0).round() as i32, (7.0 * k).round() as i32, (5.5 * k).round() as i32, 15.0, 150.0, ink.ink, (fr.w(2.4)).round() as i32);
            accessory_side(dc, &fr, ink, c.accessory, hx, hy);
            for i in 0..3u64 {
                let t = (tsec / 2.1 + i as f32 / 3.0) % 1.0;
                let (zx, zy, zs) = (fr.x(hx + 6.0 + t * 30.0), fr.y(hy + 44.0 + t * 42.0), (5.0 + t * 7.5) * k);
                let col = mix(ink.dim, ink.bg, t * 0.85);
                seg(dc, (zx - zs) as i32, (zy - zs) as i32, (zx + zs) as i32, (zy - zs) as i32, col, (fr.w(2.6)).round() as i32);
                seg(dc, (zx + zs) as i32, (zy - zs) as i32, (zx - zs) as i32, (zy + zs) as i32, col, (fr.w(2.6)).round() as i32);
                seg(dc, (zx - zs) as i32, (zy + zs) as i32, (zx + zs) as i32, (zy + zs) as i32, col, (fr.w(2.6)).round() as i32);
            }
        }
        RoamMode::Stretch => {
            // front down, rump up, tail high, eyes squeezed shut
            let tail = bez3(fr.p(-44.0, 62.0), fr.p(-70.0, 78.0), fr.p(-76.0 + sway * 6.0, 108.0), fr.p(-60.0 + sway * 9.0, 122.0));
            tube(dc, &tail, ink.line, fr.w(13.5));
            tube(dc, &tail, if cat { ink.fur } else { ink.dark }, fr.w(11.0));
            if cat {
                for t in [0.5f32, 0.72, 0.9] {
                    let (rx, ry) = tail[(t * (tail.len() - 1) as f32) as usize];
                    tube(dc, &[(rx - 5.0 * k, ry - 2.0 * k), (rx + 5.0 * k, ry + 2.0 * k)], ink.dark, fr.w(3.6));
                }
            }
            leg(dc, &fr, ink, (-34.0, 40.0), 0.0, 0.0, 13.0, ink.dark);
            let body = join(vec![
                bez3(fr.p(-50.0, 66.0), fr.p(-44.0, 82.0), fr.p(-10.0, 76.0), fr.p(22.0, 56.0)),
                bez3(fr.p(22.0, 56.0), fr.p(44.0, 44.0), fr.p(46.0, 30.0), fr.p(30.0, 24.0)),
                bez3(fr.p(30.0, 24.0), fr.p(-6.0, 20.0), fr.p(-38.0, 30.0), fr.p(-48.0, 48.0)),
                bez3(fr.p(-48.0, 48.0), fr.p(-52.0, 56.0), fr.p(-52.0, 62.0), fr.p(-50.0, 66.0)),
            ]);
            shape_o(dc, &body, ink.fur, ink.line, fr.w(1.6));
            if cat {
                // tabby bars down the sloped back, following the
                // stretch: this pose wore none at all, so the fur
                // looked shaved off between tail and head
                for (dx, top) in [(-38.0f32, 74.0f32), (-18.0, 72.0), (2.0, 64.0), (20.0, 54.0)] {
                    tube(dc, &bez2(fr.p(dx, top), fr.p(dx - 3.0, top - 8.0), fr.p(dx - 1.0, top - 15.0)), ink.dark, fr.w(4.2));
                }
            } else {
                ell(dc, fr.x(-24.0), fr.y(56.0), 14.0 * k, 11.0 * k, ink.dark);
            }
            leg(dc, &fr, ink, (-40.0, 40.0), 0.0, 0.0, 13.0, ink.fur);
            for (dy, col) in [(7.0f32, ink.dark), (0.0, ink.fur)] {
                tube(dc, &[fr.p(30.0, 30.0 - dy), fr.p(62.0, 9.0 - dy * 0.4)], col, fr.w(11.0));
                ell_o(dc, fr.x(68.0), fr.y(6.0 - dy * 0.4), 10.0 * k, 5.0 * k, ink.light, ink.line, fr.w(1.2));
            }
            if cat {
                // bands on the reaching front leg and the planted hind
                tube(dc, &[fr.p(44.0, 24.0), fr.p(48.0, 13.0)], ink.dark, fr.w(3.8));
                tube(dc, &[fr.p(-46.0, 24.0), fr.p(-35.0, 22.0)], ink.dark, fr.w(3.8));
            }
            head_side(dc, &fr, ink, c.species, 48.0, 48.0, blink, true, look, twitch, emotion);
            accessory_side(dc, &fr, ink, c.accessory, 48.0, 48.0);
        }
        RoamMode::Roll => {
            // on its back: belly up, paws paddling the air, tail thumping
            // the ground; the envelope rolls it over and back
            let wrig = (tsec * 7.0).sin() * 4.0 * a;
            let pts = join(vec![
                bez3(fr.p(-48.0, 14.0), fr.p(-58.0, 2.0), fr.p(-24.0, 1.0), fr.p(10.0, 3.0)),
                bez3(fr.p(10.0, 3.0), fr.p(34.0, 4.0), fr.p(44.0, 8.0 + sway * 6.0), fr.p(42.0, 16.0 + sway * 7.0)),
            ]);
            tube(dc, &pts, ink.line, fr.w(14.0));
            tube(dc, &pts, if cat { ink.fur } else { ink.dark }, fr.w(11.5));
            // four legs up, in diagonal pairs (far hind + near front
            // paddle together, the other pair against them), each two
            // outlined segments ending in an overlapping paw; the
            // envelope lifts them from the ground into the air and
            // settles them back, never a pop. Far pair first, behind
            // the belly; near pair after it, in front.
            let roll_leg = |hip: Pt, front: bool, phase: f32, col: u32| {
                let pad = (tsec * 8.0 + phase).sin() * 6.0 * a;
                let paw = (hip.0 + pad + if front { 7.0 } else { -7.0 } * a, 10.0 + 44.0 * a + (tsec * 8.0 + phase).cos() * 3.0 * a);
                let knee = ((hip.0 + paw.0) / 2.0 + if front { 8.0 } else { -8.0 } * a, (hip.1 + paw.1) / 2.0);
                roll_leg_side(dc, &fr, ink, hip, knee, paw, col);
            };
            roll_leg((-34.0, 28.0), false, 0.0, ink.dark); // far hind
            roll_leg((20.0, 32.0), true, std::f32::consts::PI, ink.dark); // far front
            ell_o(dc, fr.x(-4.0 + wrig * 0.4), fr.y(24.0), 54.0 * k, 24.0 * k, ink.fur, ink.line, fr.w(1.6));
            ell(dc, fr.x(-2.0 + wrig * 0.4), fr.y(30.0 + breath * 1.2), 36.0 * k, 16.0 * k, ink.belly);
            if cat {
                for i in 0..3 {
                    let dx = -34.0 + i as f32 * 22.0;
                    tube(dc, &bez2(fr.p(dx, 42.0), fr.p(dx + 3.0, 34.0), fr.p(dx + 2.0, 27.0)), ink.dark, fr.w(4.0));
                }
            } else {
                ell(dc, fr.x(-30.0), fr.y(34.0), 13.0 * k, 10.0 * k, ink.dark);
            }
            roll_leg((-20.0, 30.0), false, std::f32::consts::PI, ink.fur); // near hind
            roll_leg((32.0, 28.0), true, 0.0, ink.fur); // near front
            let (hx, hy) = (44.0, 26.0 + wrig * 0.5);
            head_side(dc, &fr, ink, c.species, hx, hy, blink, a > 0.6, look, twitch, if emotion == Emotion::Content { Emotion::Happy } else { emotion });
            accessory_side(dc, &fr, ink, c.accessory, hx, hy);
        }
        RoamMode::Sit => {
            // sitting in profile: haunch down, chest up, front leg
            // vertical, tail wrapped round the paws, tip flicking
            let pts = join(vec![
                bez3(fr.p(-40.0, 18.0), fr.p(-52.0, 4.0), fr.p(-20.0, 2.0), fr.p(16.0, 3.0)),
                bez3(fr.p(16.0, 3.0), fr.p(34.0, 4.0), fr.p(42.0, 10.0 + sway * 5.0), fr.p(40.0, 18.0 + sway * 6.0)),
            ]);
            tube(dc, &pts, ink.line, fr.w(14.0));
            tube(dc, &pts, if cat { ink.fur } else { ink.dark }, fr.w(11.5));
            if cat {
                for t in [0.5f32, 0.68, 0.86] {
                    let (rx, ry) = pts[(t * (pts.len() - 1) as f32) as usize];
                    tube(dc, &[(rx - k, ry - 6.0 * k), (rx + k, ry + 5.0 * k)], ink.dark, fr.w(3.8));
                }
            }
            ell_o(dc, fr.x(-16.0), fr.y(30.0), 36.0 * k, 30.0 * k, ink.fur, ink.line, fr.w(1.6));
            let chest = join(vec![
                bez3(fr.p(-34.0, 52.0), fr.p(-12.0, 76.0), fr.p(14.0, 84.0), fr.p(30.0, 76.0)),
                bez3(fr.p(30.0, 76.0), fr.p(40.0, 52.0), fr.p(38.0, 26.0), fr.p(26.0, 10.0)),
                bez3(fr.p(26.0, 10.0), fr.p(2.0, 4.0), fr.p(-28.0, 8.0), fr.p(-40.0, 26.0)),
                bez3(fr.p(-40.0, 26.0), fr.p(-44.0, 40.0), fr.p(-40.0, 48.0), fr.p(-34.0, 52.0)),
            ]);
            shape_o(dc, &chest, ink.fur, ink.line, fr.w(1.6));
            ell(dc, fr.x(16.0), fr.y(40.0 + breath * 1.0), 15.0 * k, 26.0 * k, ink.belly);
            if cat {
                for i in 0..3 {
                    let up = 66.0 - i as f32 * 14.0;
                    tube(dc, &bez2(fr.p(-26.0 + i as f32 * 3.0, up), fr.p(-18.0 + i as f32 * 3.0, up - 4.0), fr.p(-11.0 + i as f32 * 3.0, up - 4.0)), ink.dark, fr.w(4.0));
                }
            } else {
                ell(dc, fr.x(-22.0), fr.y(46.0), 13.0 * k, 11.0 * k, ink.dark);
            }
            rell(dc, fr.x(-2.0), fr.y(7.0), 17.0 * k, 7.0 * k, fr.f * 8.0, ink.light, ink.line, fr.w(1.6));
            // Groom/Beg raise the front paws themselves; drawing the
            // sitting front leg under them gave Beg three front legs
            if !matches!(mode, RoamMode::Groom | RoamMode::Beg) {
                // angry stamps the front paw; sulky tucks it back
                let stamp = if emotion == Emotion::Angry && mode == RoamMode::Sit { (tsec * 9.0).sin().abs() * 9.0 } else { 0.0 };
                let paw_x = if emotion == Emotion::Sulky { 19.0 } else { 26.0 };
                tube(dc, &[fr.p(24.0, 46.0), fr.p(paw_x - 2.0, 10.0 + stamp)], ink.fur, fr.w(13.0));
                tube(dc, &[fr.p(paw_x - 8.5, 40.0), fr.p(paw_x - 8.5, 12.0 + stamp)], ink.line, fr.w(1.8));
                tube(dc, &[fr.p(paw_x + 4.5, 40.0), fr.p(paw_x + 4.5, 12.0 + stamp)], ink.line, fr.w(1.8));
                ell_o(dc, fr.x(paw_x), fr.y(6.0 + stamp), 10.5 * k, 6.0 * k, ink.light, ink.line, fr.w(1.6));
            } else if mode == RoamMode::Groom {
                // the far front leg stays planted while the near paw licks
                tube(dc, &[fr.p(17.0, 42.0), fr.p(17.0, 10.0)], ink.dark, fr.w(11.0));
                ell_o(dc, fr.x(19.0), fr.y(6.0), 9.5 * k, 5.5 * k, ink.light, ink.line, fr.w(1.2));
            }
            let groom_bob = if mode == RoamMode::Groom { (tsec * 5.2).sin() * 3.0 * a } else { 0.0 };
            let (hx, hy) = match mode {
                RoamMode::Groom => (26.0 - 4.0 * a, 92.0 - 7.0 * a + groom_bob),
                RoamMode::Yawn => (26.0 + 3.0 * a, 92.0 + 5.0 * a),
                RoamMode::Look => (26.0 + tilt * 7.0 * a + 3.0, 92.0 + 3.0 * a + breath * 1.2),
                RoamMode::Beg => (26.0, 92.0 + 8.0 * a + (tsec * 6.0).sin() * 1.5 * a),
                // sulky turns the head away and down; angry leans in
                _ if emotion == Emotion::Sulky => (17.0 + tilt * 2.0, 85.0 + breath * 1.2),
                _ if emotion == Emotion::Angry => (31.0, 94.0 + breath * 1.2),
                _ if emotion == Emotion::Annoyed => (24.0 + tilt * 3.0, 89.0 + breath * 1.2),
                _ => (26.0 + tilt * 3.0, 92.0 + breath * 1.2),
            };
            let shut = petted || mode == RoamMode::Yawn && a > 0.5 || mode == RoamMode::Groom && a > 0.7;
            head_side(dc, &fr, ink, c.species, hx, hy, blink, shut, look, if mode == RoamMode::Look { twitch.max(a * 0.7) } else { twitch }, emotion);
            accessory_side(dc, &fr, ink, c.accessory, hx, hy);
            match mode {
                RoamMode::Groom => {
                    // near paw raised to the face, licking in rhythm
                    let lick = (tsec * 5.2).sin() * 4.0 * a;
                    tube(dc, &[fr.p(24.0, 42.0), fr.p(34.0, 66.0 + lick)], ink.fur, fr.w(11.0));
                    ell_o(dc, fr.x(37.0), fr.y(72.0 + lick), 8.5 * k, 6.0 * k, ink.light, ink.line, fr.w(1.2));
                    // tongue flicks out to meet the paw
                    if a > 0.4 {
                        ell(dc, fr.x(hx + 22.0), fr.y(hy - 12.0 + lick * 0.5), 5.0 * k * a, 3.0 * k * a, ink.pink);
                    }
                }
                RoamMode::Beg => {
                    // both front paws up, paddling hopefully
                    for (i, dx) in [14.0f32, 30.0].into_iter().enumerate() {
                        let pad = (tsec * 7.0 + i as f32 * 2.2).sin() * 5.0 * a;
                        tube(dc, &[fr.p(dx, 44.0), fr.p(dx + 4.0, 68.0 + pad)], ink.fur, fr.w(10.5));
                        ell_o(dc, fr.x(dx + 6.0), fr.y(72.0 + pad), 8.0 * k, 5.5 * k, ink.light, ink.line, fr.w(1.2));
                    }
                }
                RoamMode::Yawn => {
                    // mouth opens wide, tongue curled, then closes
                    let open = a;
                    ell_o(dc, fr.x(hx + 20.0), fr.y(hy - 12.0), 8.0 * k * open, 10.0 * k * open, ink.door, ink.line, fr.w(1.2));
                    ell(dc, fr.x(hx + 20.0), fr.y(hy - 16.0), 5.0 * k * open, 4.0 * k * open, ink.pink);
                }
                _ => {}
            }
            if eating {
                bowl(dc, &fr, ink, 52.0);
            }
            if petted {
                hearts(dc, &fr, ink, hx, hy, now);
            }
        }
        _ => {
            // walking (or dragged, legs dangling): tapered body, neck,
            // four legs in diagonal pairs, tail curving up behind
            // sulky/annoyed tail hangs low; angry tail stands stiff
            // and puffed; falling, it streams up behind
            let tail_drop = match emotion {
                Emotion::Sulky => 38.0,
                Emotion::Annoyed => 20.0,
                Emotion::Angry => -6.0,
                _ => 0.0,
            } + if mode == RoamMode::Fall { -14.0 } else { 0.0 };
            let tail = if cat {
                bez3(fr.p(-42.0, 56.0), fr.p(-70.0, 62.0 - tail_drop * 0.5), fr.p(-80.0, 96.0 - tail_drop), fr.p(-64.0 + sway * 8.0, 114.0 - tail_drop))
            } else {
                bez3(fr.p(-44.0, 58.0), fr.p(-66.0, 74.0 - tail_drop * 0.5), fr.p(-62.0 + sway * 12.0, 96.0 - tail_drop), fr.p(-48.0 + sway * 16.0, 102.0 - tail_drop))
            };
            let puff = if emotion == Emotion::Angry { 3.5 } else { 0.0 };
            tube(dc, &tail, ink.line, fr.w(13.5 + puff));
            tube(dc, &tail, if cat { ink.fur } else { ink.dark }, fr.w(11.0 + puff));
            if cat {
                for t in [0.45f32, 0.65, 0.85] {
                    let (rx, ry) = tail[(t * (tail.len() - 1) as f32) as usize];
                    tube(dc, &[(rx - 5.0 * k, ry - 2.0 * k), (rx + 5.0 * k, ry + 2.0 * k)], ink.dark, fr.w(3.6));
                }
            }
            let stride = |ph: f32| -> (f32, f32) {
                if walking {
                    (ph.sin() * 17.0, ph.cos().max(0.0) * 9.0)
                } else if mode == RoamMode::Dragged {
                    ((tsec * 5.5 + ph).sin() * 6.0, 7.0)
                } else if mode == RoamMode::ChaseTail {
                    let p = tsec * 11.0 + ph;
                    (p.sin() * 13.0 * a, p.cos().max(0.0) * 8.0 * a)
                } else if mode == RoamMode::Pounce {
                    // tucked under in the leap, reaching at the ends
                    let reach = (pr * std::f32::consts::PI).cos() * 14.0;
                    (reach, 6.0 * (pr * std::f32::consts::PI).sin())
                } else if mode == RoamMode::Play {
                    let p = tsec * 8.0 + ph;
                    (p.sin() * 8.0 * a, p.cos().max(0.0) * 6.0 * a)
                } else {
                    (0.0, 0.0)
                }
            };
            let (s1, l1) = stride(phase + std::f32::consts::PI);
            let (s2, l2) = stride(phase);
            // falling: all four legs reach and splay for the floor,
            // paddling; landing: splayed by the squash envelope
            let paddle = (tsec * 11.0).sin() * 4.0;
            let (ff, fh, nf, nh) = if mode == RoamMode::Fall {
                ((12.0 + paddle, 2.0), (-12.0 - paddle, 2.0), (16.0 - paddle, 0.0), (-16.0 + paddle, 0.0))
            } else if mode == RoamMode::Land {
                ((9.0 * a, 0.0), (-9.0 * a, 0.0), (12.0 * a, 0.0), (-12.0 * a, 0.0))
            } else {
                ((s1, l1), (s2, l2), (s2, l2), (s1, l1))
            };
            leg(dc, &fr, ink, (26.0, 36.0), ff.0, ff.1, 11.0, ink.dark); // far front
            leg(dc, &fr, ink, (-30.0, 36.0), fh.0, fh.1, 12.0, ink.dark); // far hind
            let body = join(vec![
                bez3(fr.p(-46.0, 52.0), fr.p(-48.0, 70.0), fr.p(-20.0, 74.0), fr.p(8.0, 72.0)),
                bez3(fr.p(8.0, 72.0), fr.p(38.0, 70.0), fr.p(48.0, 58.0), fr.p(46.0, 44.0)),
                bez3(fr.p(46.0, 44.0), fr.p(44.0, 30.0), fr.p(20.0, 27.0), fr.p(-6.0, 28.0)),
                bez3(fr.p(-6.0, 28.0), fr.p(-34.0, 29.0), fr.p(-45.0, 38.0), fr.p(-46.0, 52.0)),
            ]);
            shape_o(dc, &body, ink.fur, ink.line, fr.w(1.6));
            ell(dc, fr.x(16.0), fr.y(36.0), 22.0 * k, 8.5 * k, ink.light);
            if cat {
                for i in 0..4 {
                    let dx = -30.0 + i as f32 * 17.0;
                    tube(dc, &bez2(fr.p(dx, 71.0 - (i as f32 - 1.5).abs() * 2.0), fr.p(dx + 2.0, 62.0), fr.p(dx + 1.0, 55.0)), ink.dark, fr.w(4.0));
                }
            } else {
                ell(dc, fr.x(-18.0), fr.y(54.0), 13.0 * k, 10.0 * k, ink.dark);
            }
            if st.needs.cleanliness < 35.0 {
                let dirt = ink.dirt;
                ell(dc, fr.x(-8.0), fr.y(44.0), 6.0 * k, 5.0 * k, dirt);
                ell(dc, fr.x(24.0), fr.y(60.0), 5.0 * k, 4.0 * k, dirt);
            }
            if mode != RoamMode::Play {
                leg(dc, &fr, ink, (32.0, 36.0), nf.0, nf.1, 12.0, ink.fur); // near front (Play reaches with it below)
            }
            leg(dc, &fr, ink, (-36.0, 36.0), nh.0, nh.1, 13.0, ink.fur); // near hind
            // neck into the head; eating lowers it to the bowl
            let (hx, hy) = match mode {
                RoamMode::Sniff => (58.0, 71.0 - 38.0 * a + (tsec * 9.0).sin() * 2.0 * a),
                RoamMode::ChaseTail => (50.0 - 34.0 * a, 71.0 - 10.0 * a),
                RoamMode::Play => (50.0 + 4.0 * a, 71.0 - 8.0 * a + (tsec * 8.0).sin() * 2.0 * a),
                RoamMode::Pounce => (52.0, 71.0 - 6.0 * a + (pr * std::f32::consts::PI).sin() * 4.0),
                RoamMode::Shake => (50.0 + (tsec * 46.0 + 1.2).sin() * 5.0 * a, 71.0),
                RoamMode::Land => (50.0, 71.0 - 9.0 * a),
                RoamMode::Fall => (54.0, 76.0),
                _ if emotion == Emotion::Sulky => (43.0 + tilt * 2.0, 63.0 + breath * 0.8),
                _ if emotion == Emotion::Angry => (54.0, 73.0 + breath * 0.8),
                _ => (50.0 + tilt * 2.0, (if cat { 71.0 } else { 73.0 }) + breath * 0.8 - if eating { 16.0 + (tsec * 6.0).sin() * 3.0 } else { 0.0 }),
            };
            shape(dc, &[fr.p(30.0, 68.0), fr.p(hx - 6.0, hy + 14.0), fr.p(hx - 8.0, hy - 16.0), fr.p(34.0, 34.0)], ink.fur);
            head_side(dc, &fr, ink, c.species, hx, hy, blink, petted, look, if walking { phase.sin().abs() * 0.4 } else if mode == RoamMode::Shake { a } else { twitch }, if mode == RoamMode::Fall { Emotion::Annoyed } else { emotion });
            accessory_side(dc, &fr, ink, c.accessory, hx, hy);
            if mode == RoamMode::Play {
                // the toy: yarn ball for the cat, plain ball for the dog,
                // batted back and forth in front of the paws
                let bat = (tsec * 4.0).sin() * 10.0 * a;
                let (tx, ty) = (72.0 + bat, 10.0 + (tsec * 8.0).sin().abs() * 6.0 * a);
                ell_o(dc, fr.x(tx), fr.y(ty), 11.0 * k, 11.0 * k, ink.red, ink.line, fr.w(1.4));
                if cat {
                    arc(dc, fr.x(tx).round() as i32, fr.y(ty).round() as i32, (8.0 * k).round() as i32, (5.0 * k).round() as i32, 20.0, 300.0, ink.line, (fr.w(1.6)).round() as i32);
                    arc(dc, fr.x(tx).round() as i32, fr.y(ty).round() as i32, (5.0 * k).round() as i32, (8.0 * k).round() as i32, 200.0, 300.0, ink.line, (fr.w(1.6)).round() as i32);
                    tube(dc, &bez2(fr.p(tx - 10.0, ty - 6.0), fr.p(tx - 26.0, ty - 10.0), fr.p(tx - 38.0, 2.0)), ink.red, fr.w(2.2));
                } else {
                    arc(dc, fr.x(tx).round() as i32, fr.y(ty).round() as i32, (11.0 * k).round() as i32, (11.0 * k).round() as i32, 300.0, 120.0, ink.white, (fr.w(3.0)).round() as i32);
                }
                // near paw reaches for it
                tube(dc, &[fr.p(34.0, 30.0), fr.p(58.0 + bat * 0.6, 16.0)], ink.fur, fr.w(10.5));
                ell_o(dc, fr.x(62.0 + bat * 0.6), fr.y(14.0), 8.0 * k, 5.5 * k, ink.light, ink.line, fr.w(1.2));
            }
            if eating {
                bowl(dc, &fr, ink, 66.0);
            }
            if petted {
                hearts(dc, &fr, ink, hx, hy, now);
            }
        }
    }
}

/// The food bowl at design x `bx`, dinner in it.
unsafe fn bowl(dc: HDC, fr: &Frame, ink: Ink, bx: f32) {
    shape_o(dc, &[fr.p(bx - 17.0, 13.0), fr.p(bx + 17.0, 13.0), fr.p(bx + 11.0, 0.0), fr.p(bx - 11.0, 0.0)], ink.acc, ink.line, fr.w(1.4));
    ell_o(dc, fr.x(bx), fr.y(14.0), 17.0 * fr.k, 5.5 * fr.k, ink.food, ink.line, fr.w(1.2));
}

/// Hearts rising over the head while it is being stroked.
unsafe fn hearts(dc: HDC, fr: &Frame, ink: Ink, hx: f32, hy: f32, now: u64) {
    for i in 0..3u64 {
        let t = (now as f32 / 1350.0 + i as f32 / 3.0) % 1.0;
        heart(dc, fr.x(hx - 18.0 + i as f32 * 18.0 + (t * 6.0).sin() * 2.0).round() as i32, fr.y(hy + 36.0 + t * 36.0).round() as i32, ((8.0 - t * 4.5) * fr.k).round() as i32, mix(ink.red, ink.bg, t * 0.7));
    }
}

/// The home corner: a small house the pet actually fits through, with a
/// rug, a round window, a paw sign and its bowl beside the door. Sized
/// to the pet (door 56 tall against the roaming pet's ~58 body), not a
/// second desktop monument. Vector only, theme colours.
unsafe fn draw_home(dc: HDC, c: &PetConfig, w: i32, h: i32, ink: Ink) {
    let k = w as f32 / 176.0;
    let fr = Frame { cx: w as f32 / 2.0 - 6.0 * k, ground: h as f32 - 6.0 * k, k, f: 1.0 };
    let line = ink.acc_dark;
    ell(dc, fr.x(0.0), fr.y(4.0), 80.0 * k, 10.0 * k, mix(ink.acc, ink.bg, 0.72)); // rug
    // house body and roof; its corner is the shared glass radius plus the
    // house's own extra
    let house_rad = ((6.0 + i18n::style::glass_tokens().radius as f32) * k).round() as i32;
    fill(dc, RECT { left: fr.x(-58.0).round() as i32, right: fr.x(40.0).round() as i32, top: fr.y(72.0).round() as i32, bottom: fr.y(0.0).round() as i32 }, mix(ink.bg, ink.acc, 0.18), house_rad);
    shape_o(dc, &[fr.p(-66.0, 70.0), fr.p(48.0, 70.0), fr.p(-9.0, 104.0)], ink.acc, line, fr.w(2.0));
    fill(dc, RECT { left: fr.x(22.0).round() as i32, right: fr.x(36.0).round() as i32, top: fr.y(102.0).round() as i32, bottom: fr.y(78.0).round() as i32 }, mix(ink.bg, ink.acc, 0.35), (3.0 * k).round() as i32); // chimney
    // arched doorway the pet sleeps in, dark inside with a cushion
    let door = join(vec![
        bez2(fr.p(-36.0, 0.0), fr.p(-36.0, 40.0), fr.p(-18.0, 56.0)),
        bez2(fr.p(-18.0, 56.0), fr.p(0.0, 40.0), fr.p(0.0, 0.0)),
    ]);
    shape_o(dc, &door, ink.door, line, fr.w(2.0));
    ell(dc, fr.x(-18.0), fr.y(5.0), 17.0 * k, 6.0 * k, ink.acc_light);
    // round window with a cross frame
    ell_o(dc, fr.x(20.0), fr.y(44.0), 11.0 * k, 11.0 * k, ink.glass, line, fr.w(2.0));
    tube(dc, &[fr.p(9.0, 44.0), fr.p(31.0, 44.0)], line, fr.w(2.0));
    tube(dc, &[fr.p(20.0, 55.0), fr.p(20.0, 33.0)], line, fr.w(2.0));
    // a paw print over the door: pad and toes, drawn not typed
    ell(dc, fr.x(-18.0), fr.y(66.0), 6.0 * k, 5.0 * k, ink.white);
    for (dx, dy) in [(-9.0f32, 4.0f32), (-3.0, 7.0), (3.0, 7.0), (9.0, 4.0)] {
        ell(dc, fr.x(-18.0 + dx), fr.y(66.0 + dy), 2.6 * k, 3.2 * k, ink.white);
    }
    // food bowl beside the house, fuller for a dog's bigger dinner
    let bx = if c.species == Species::Dog { 64.0 } else { 60.0 };
    bowl(dc, &fr, ink, bx);
}

unsafe fn draw_weather(dc: HDC, field: &ParticleField, ink: Ink) {
    match field.kind {
        ParticleKind::Snow => {
            let col = ink.snow;
            for p in &field.parts {
                disc(dc, p.x as i32, p.y as i32, (p.size * display_scale()) as i32, col);
            }
        }
        ParticleKind::Rain => {
            let col = ink.rain;
            for p in &field.parts {
                let len = p.size * display_scale();
                seg(dc, p.x as i32, p.y as i32, (p.x - len * 0.18) as i32, (p.y + len) as i32, col, sc(2).max(1));
            }
        }
    }
}

/// A cached offscreen surface for one layered window: DC, DIB and mask
/// buffer are made once per size and reused every frame. Recreating
/// them per frame (plus a fresh mask Vec) was pure allocator/GDI churn
/// at animation cadence; the weather surface is full-screen, worst of all.
struct Surf {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
    dirty: (i32, i32, i32, i32), // last weather bbox painted, cleared next frame instead of the whole sheet
}

thread_local! {
    static SURF: RefCell<[Option<Surf>; 3]> = const { RefCell::new([None, None, None]) };
}

unsafe fn surf_free(s: &mut Surf) {
    SelectObject(s.dc, s.old);
    DeleteObject(s.bmp);
    DeleteDC(s.dc);
    s.dc = null_mut();
    s.bmp = null_mut();
    s.bits = null_mut();
}

/// Drop every cached surface (all pet windows destroyed: off means off,
/// including the full-screen weather DIB).
unsafe fn surf_clear() {
    SURF.with_borrow_mut(|slots| {
        for slot in slots.iter_mut() {
            if let Some(mut s) = slot.take() {
                surf_free(&mut s);
            }
        }
    });
}

/// Draws one window's content (`which`: 0 pet, 1 home, 2 weather) into a
/// layered window at (x, y): mask pass for coverage, colour pass, then
/// premultiplied alpha to UpdateLayeredWindow. Both passes share one
/// GDI+ graphics each and draw into the cached surface.
unsafe fn present(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, which: u8, c: &PetConfig, st: &PetState, now: u64) {
    if hwnd.is_null() || w <= 0 || h <= 0 {
        return;
    }
    // CPU attribution per component (perf-log): pet vs weather vs home
    let _perf = crate::perf::span(if which == 2 { winrust_common::perf::Surface::Weather } else { winrust_common::perf::Surface::Pet });
    let (mode, facing, turn, gait, amount, progress, petted, eating) = WIN.with_borrow(|slot| match slot.as_ref() {
        Some(win) => (
            win.roam.mode,
            win.roam.facing,
            win.roam.turn(),
            win.roam.gait(),
            // a landing's envelope carries its impact, so the squash
            // depth in the painter is the drop's, not a constant
            win.roam.act_amount(now) * if win.roam.mode == RoamMode::Land { win.roam.land_impact() } else { 1.0 },
            win.roam.act_progress(now),
            win.roam.petted(now),
            now < win.eat_until_ms,
        ),
        None => (RoamMode::Sit, 1, 1.0, 0.0, 0.0, 0.0, false, false),
    });
    let look = if which == 0 && c.eyes_follow {
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        winrust_common::pet::eye_offset(pt.x - (x + w / 2), pt.y - (y + h / 3))
    } else {
        (0.0, 0.0)
    };
    let draw = |dc: HDC, ink: Ink| match which {
        1 => draw_home(dc, c, w, h, ink),
        2 => WIN.with_borrow(|slot| {
            if let Some(field) = slot.as_ref().and_then(|win| win.field.as_ref()) {
                draw_weather(dc, field, ink);
            }
        }),
        _ => {
            // design scale from the window itself: ~67 logical px tall
            // in the 132x104 window, whatever scale made the window
            let k = h as f32 / PET_H as f32 * 0.55;
            draw_pet_side(dc, c, st, mode, facing, turn, gait, amount, progress, w / 2, h - sc(8), k, now, look, petted, eating, ink, winrust_common::pet::emotion(st, SCOLDING.get(), petted));
        }
    };
    let screen = GetDC(null_mut());
    SURF.with_borrow_mut(|slots| {
        let slot = &mut slots[(which % 3) as usize];
        let stale = slot.as_ref().is_none_or(|s| s.w != w || s.h != h || s.dc.is_null());
        if stale {
            if let Some(mut old) = slot.take() {
                surf_free(&mut old);
            }
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                return;
            }
            let old = SelectObject(dc, bmp);
            *slot = Some(Surf { dc, bmp, old, bits: bits as *mut u32, w, h, dirty: (0, 0, 0, 0) });
        }
        let s = slot.as_mut().unwrap();
        let px = std::slice::from_raw_parts_mut(s.bits, (w * h) as usize);
        if which == 2 {
            // weather: opaque dots/streaks on nothing. One colour pass
            // and alpha from the ink itself — the mask pass plus two
            // full-screen pixel loops at 30 fps was the pet system's
            // biggest CPU line (poin 10), for a sheet of snow.
            // clear only last frame's particle bbox, not 2M pixels
            let (pl, pt, pr, pb) = s.dirty;
            for yy in pt.clamp(0, h)..pb.clamp(0, h) {
                px[(yy * w + pl.clamp(0, w)) as usize..(yy * w + pr.clamp(0, w)) as usize].fill(0);
            }
            gfx_begin(s.dc);
            draw(s.dc, Ink::of(c));
            gfx_end();
            // alpha only inside the particles' bounding box: scanning
            // the whole 1920x1080 sheet per frame was ~2M pixels of
            // pure CPU for a few hundred flakes (poin 10 attribution)
            let dirty = WIN.with_borrow(|slot| {
                slot.as_ref().and_then(|win| win.field.as_ref()).map(|f| {
                    let scale = display_scale();
                    let (mut l, mut t, mut r, mut b) = (w, h, 0i32, 0i32);
                    for p in &f.parts {
                        let rad = (p.size * scale).ceil() as i32 + 3;
                        let len = if f.kind == ParticleKind::Rain { rad } else { 0 };
                        l = l.min(p.x as i32 - rad);
                        t = t.min(p.y as i32 - rad);
                        r = r.max(p.x as i32 + rad);
                        b = b.max(p.y as i32 + rad + len);
                    }
                    (l.clamp(0, w), t.clamp(0, h), r.clamp(0, w), b.clamp(0, h))
                })
            });
            s.dirty = dirty.unwrap_or((0, 0, 0, 0));
            if let Some((l, t, r, b)) = dirty {
                for yy in t..b {
                    for p in &mut px[(yy * w + l) as usize..(yy * w + r) as usize] {
                        if *p & 0x00FF_FFFF != 0 {
                            *p |= 0xFF00_0000;
                        }
                    }
                }
            }
        } else {
            // one colour pass: GDI+ antialiasing writes coverage into
            // the alpha channel over the cleared DIB, so the old mask
            // pass (the whole pet drawn twice per frame) is gone; the
            // loop only premultiplies rgb by that alpha for ULW. A
            // pixel GDI+ left opaque-but-uncovered cannot occur: every
            // primitive is GDI+ now (poly included).
            px.fill(0);
            gfx_begin(s.dc);
            draw(s.dc, Ink::of(c));
            gfx_end();
            for p in px.iter_mut() {
                let a = *p >> 24;
                if a == 0 {
                    *p = 0;
                } else if a < 255 {
                    let (r, g, b) = (((*p >> 16) & 255) * a / 255, ((*p >> 8) & 255) * a / 255, (*p & 255) * a / 255);
                    *p = a << 24 | r << 16 | g << 8 | b;
                }
            }
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (dst, size, src) = (POINT { x, y }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        UpdateLayeredWindow(hwnd, screen, &dst, &size, s.dc, &src, 0, &blend, ULW_ALPHA);
    });
    // NOZORDER: born topmost, but re-raising every frame put the pet
    // (and the full-screen weather sheet) over the island's activities
    SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER);
    ReleaseDC(null_mut(), screen);
}

// ---------- the dock pet ----------

/// Width the bar should reserve for the dock pet, 0 while it is off.
pub(crate) fn dock_pet_width() -> i32 {
    let c = cfg();
    // one pet (Riko default, ACC): while the roaming/home pet is up the
    // dock slot stays empty — two copies of the same animal, one in the
    // bar and one walking over it, read as a bug in every screenshot
    if c.enabled && c.dock && !c.roam_window() {
        sc(64) // poin 11d4: the slot reserves the whole silhouette, never over the indicators
    } else {
        0
    }
}

/// A click on the dock pet: wake it, feed it when hungry, else pet it.
/// Returns true when the click was the pet's.
pub(crate) fn dock_click() -> bool {
    let c = cfg();
    if !c.enabled || !c.dock || c.roam_window() {
        return false;
    }
    let now = crate::quick::wall_ms();
    match winrust_common::pet::dock_click_action(&state()) {
        DockAction::Wake => {
            care(|s| {
                s.asleep = false;
                s.pet();
            });
            DOCK_PET_UNTIL.set(now + 1_600);
        }
        DockAction::Feed => {
            let food = winrust_common::pet::food_menu(c.species)[0];
            care(|s| s.feed(food));
            DOCK_EAT_UNTIL.set(now + 2_400);
        }
        DockAction::Pet => {
            care(|s| s.pet());
            DOCK_PET_UNTIL.set(now + 1_600);
        }
    }
    true
}

/// The small pet beside the dock/taskbar icons, drawn into `r` on the
/// bar's own DC. Reacts to focus scolding, music and a low battery
/// through the pure dock mood; eyes follow the pointer when allowed.
pub(crate) fn dock_click_at(x: i32, y: i32) -> bool {
    if vert() || dock_pet_width() == 0 {
        return false; // not painted there: no stale rect from a horizontal bar
    }
    let (l, t, r, b) = DOCK_RECT.get();
    r > l && x >= l && x < r && y >= t && y < b && dock_click()
}

pub(crate) unsafe fn paint_dock_pet(dc: HDC, r: RECT, now: u64) {
    DOCK_RECT.set((r.left, r.top, r.right, r.bottom));
    let c = cfg();
    if !c.enabled || !c.dock || c.roam_window() {
        return;
    }
    let st = state();
    let mood = winrust_common::pet::dock_mood(&st, dock_signals());
    let ink = Ink::of(&c);
    let cx = (r.left + r.right) / 2;
    let ground = r.bottom - sc(3);
    // fit the whole animal (tail to whiskers, ear tip to paw) in the slot
    let k = ((r.right - r.left) as f32 / 178.0).min((r.bottom - r.top) as f32 / 124.0);
    let u = ((k * 30.0) as i32).max(sc(6));
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let look = if c.eyes_follow {
        winrust_common::pet::eye_offset(pt.x - cx, pt.y - (r.top + r.bottom) / 2)
    } else {
        (0.0, 0.0)
    };
    // the dock pet runs the same repertoire as the roaming one, from
    // the pure front_act cycle; mood still wins (sleep, dance, scold)
    let reactions = winrust_common::pet::Reactions {
        eat_until_ms: DOCK_EAT_UNTIL.get(),
        petted_until_ms: DOCK_PET_UNTIL.get(),
        play_until_ms: 0,
        angry_until_ms: 0,
    };
    let (act, progress) = winrust_common::pet::front_act(now, c.species, st.asleep, st.needs.energy < 30.0, reactions);
    let (mode, amount) = match mood {
        DockMood::Sleep => (RoamMode::Sleep, 0.0),
        DockMood::Dance => (RoamMode::Play, 1.0),
        DockMood::Angry | DockMood::LowBattery | DockMood::Hungry => (RoamMode::Sit, 0.0),
        _ => {
            let m = match act {
                winrust_common::pet::Act::Groom => RoamMode::Groom,
                winrust_common::pet::Act::Yawn => RoamMode::Yawn,
                winrust_common::pet::Act::Play => RoamMode::Play,
                winrust_common::pet::Act::Roll => RoamMode::Roll,
                winrust_common::pet::Act::Look => RoamMode::Look,
                winrust_common::pet::Act::Sniff => RoamMode::Sniff,
                winrust_common::pet::Act::Beg => RoamMode::Beg,
                winrust_common::pet::Act::Shake => RoamMode::Shake,
                winrust_common::pet::Act::Stretch => RoamMode::Stretch,
                _ => RoamMode::Sit,
            };
            (m, winrust_common::pet::envelope(progress, 0.22))
        }
    };
    let facing = if look.0 < -0.15 { -1 } else { 1 };
    // eased turn toward the pointer side, kept between paints
    thread_local! { static DOCK_TURN: Cell<f32> = const { Cell::new(1.0) }; }
    let turn = DOCK_TURN.with(|t| {
        let v = t.get() + (facing as f32 - t.get()) * 0.18;
        t.set(if (facing as f32 - v).abs() < 0.02 { facing as f32 } else { v });
        t.get()
    });
    let gait = now as f32 / 1000.0 * 6.0;
    // the dock face is the same emotion read as everywhere else; the
    // dock mood's own signals (scold, hunger, battery, music) win first
    let emotion = match mood {
        DockMood::Angry => Emotion::Angry,
        DockMood::Hungry => Emotion::Hungry,
        DockMood::LowBattery => Emotion::Annoyed,
        DockMood::Sleep => Emotion::Sleepy,
        DockMood::Dance | DockMood::Happy => Emotion::Happy,
        DockMood::Idle => winrust_common::pet::emotion(&st, false, now < DOCK_PET_UNTIL.get()),
    };
    gfx_begin(dc);
    draw_pet_side(dc, &c, &st, mode, facing, turn, gait, amount, progress, cx, ground, k, now, look, now < DOCK_PET_UNTIL.get(), now < DOCK_EAT_UNTIL.get(), ink, emotion);
    // the mood's little sign, vector only
    match mood {
        DockMood::Angry => {
            let (vx, vy) = (cx + u + u / 2, r.top + u / 2);
            for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                arc(dc, vx + dx * u / 4, vy + dy * u / 4, u / 4, u / 4, 0.0, 360.0, rgb(232, 72, 72), (u / 8).max(2));
            }
        }
        DockMood::Dance => {
            // two notes bouncing with the music: head disc and stem
            for i in 0..2u64 {
                let bounce = ((now as f32 / 320.0 + i as f32 * 0.5) * std::f32::consts::PI).sin().abs();
                let (nx, ny) = (cx + u + i as i32 * u / 2, r.top + u - (bounce * (u / 2) as f32) as i32);
                disc(dc, nx, ny, (u / 4).max(2), ink.acc);
                seg(dc, nx + u / 4, ny, nx + u / 4, ny - u, ink.acc, (u / 8).max(2));
                seg(dc, nx + u / 4, ny - u, nx + u / 2, ny - u + u / 4, ink.acc, (u / 8).max(2));
            }
        }
        DockMood::LowBattery => {
            // a small battery outline, nearly empty, in warning red
            let (bw, bh) = (u + u / 2, u * 2 / 3);
            let (bx, by) = (cx + u, r.top + u / 3);
            arc(dc, bx + bw / 2, by + bh / 2, bw / 2, bh / 2, 0.0, 360.0, ink.dim, (u / 9).max(1));
            fill(dc, RECT { left: bx + 2, right: bx + bw / 5, top: by + 2, bottom: by + bh - 2 }, rgb(232, 72, 72), i18n::style::glass_tokens().border_width as i32 * 2);
        }
        DockMood::Hungry => {
            // a thought of dinner: fish for a cat, bone for a dog
            let (tx, ty) = (cx + u + u / 3, r.top + u / 2);
            if c.species == Species::Cat {
                oval(dc, RECT { left: tx - u / 2, right: tx + u / 2, top: ty - u / 4, bottom: ty + u / 4 }, rgb(110, 170, 220));
                poly(dc, &[(tx + u / 3, ty), (tx + u * 2 / 3, ty - u / 3), (tx + u * 2 / 3, ty + u / 3)], rgb(110, 170, 220));
                disc(dc, tx - u / 4, ty - u / 9, (u / 10).max(1), rgb(255, 255, 255));
            } else {
                seg(dc, tx - u / 3, ty + u / 4, tx + u / 3, ty - u / 4, rgb(240, 230, 210), (u / 4).max(2));
                disc(dc, tx - u / 3, ty + u / 9, (u / 6).max(2), rgb(240, 230, 210));
                disc(dc, tx - u / 3, ty + u / 3, (u / 6).max(2), rgb(240, 230, 210));
                disc(dc, tx + u / 3, ty - u / 3, (u / 6).max(2), rgb(240, 230, 210));
                disc(dc, tx + u / 3, ty - u / 9, (u / 6).max(2), rgb(240, 230, 210));
            }
        }
        _ => {}
    }
    gfx_end();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_interval_slows_down_and_fullscreen_crawls() {
        assert_eq!(frame_interval(RoamMode::Walk, false, false), 50);
        assert_eq!(frame_interval(RoamMode::Pounce, false, false), 50);
        assert_eq!(frame_interval(RoamMode::Groom, false, false), 50);
        assert_eq!(frame_interval(RoamMode::Sit, true, false), 100);
        assert_eq!(frame_interval(RoamMode::Sit, false, false), 100);
        assert_eq!(frame_interval(RoamMode::Sleep, false, false), 250);
        assert_eq!(frame_interval(RoamMode::Fall, false, false), 50, "gravity needs the moving rate");
        assert_eq!(frame_interval(RoamMode::Walk, true, true), 1000);
    }

    #[test]
    fn timer_host_hands_over_when_a_surface_goes_off() {
        assert_eq!(timer_host(true, true, true), Some(0));
        assert_eq!(timer_host(false, true, true), Some(1), "roam off: weather hosts, home still ticks");
        assert_eq!(timer_host(false, false, true), Some(2), "weather off: home hosts");
        assert_eq!(timer_host(true, false, false), Some(0));
        assert_eq!(timer_host(false, false, false), None, "all off: no timer anywhere");
    }

    #[test]
    fn feet_stand_on_the_bar_not_behind_it() {
        // pill/autohide reserve nothing: work runs to the edge (1080),
        // the floor is the pill's top (1080 - 48 - 8)
        assert_eq!(floor_y(1080, 48, 8, 0, true, true), 1024);
        // a strip reserves its height: work already ends at the bar top
        assert_eq!(floor_y(1032, 48, 0, 48, true, true), 1032);
        // mac dock keeps shelf+gap reserved
        assert_eq!(floor_y(1024, 48, 8, 56, true, true), 1024);
        // no bar on this monitor, top bar, side bar: the edge itself
        assert_eq!(floor_y(1080, 48, 8, 0, false, true), 1080);
        assert_eq!(floor_y(1080, 48, 8, 0, true, false), 1080);
    }

    #[test]
    fn bounds_and_home_stay_inside_the_work_area() {
        let work = RECT { left: 1920, top: 0, right: 3840, bottom: 1040 };
        let b = bounds_of(work);
        assert!(b.min_x >= 1920.0 && b.max_x <= 3840.0 && b.ground_y == 1040.0);
        assert_eq!(b.clamp_x(0.0), b.min_x);
        assert_eq!(b.clamp_x(9999.0), b.max_x);
        let home = home_rect_at(work, None);
        assert!(home.left >= work.left && home.right <= work.right && home.bottom == work.bottom);
        // a dragged house stands where it was dropped, clamped inside
        assert_eq!(home_rect_at(work, Some(2600)).left, 2600);
        assert_eq!(home_rect_at(work, Some(-500)).left, work.left);
        let far = home_rect_at(work, Some(99999));
        assert!(far.right <= work.right && far.bottom == work.bottom);
    }

    #[test]
    fn home_signature_moves_with_the_house() {
        let r = RECT { left: 10, top: 900, right: 186, bottom: 1032 };
        let sig = home_signature(r, 1, 2, 3, Species::Cat);
        assert_eq!(sig, home_signature(r, 1, 2, 3, Species::Cat));
        // same size, new place (monitor/reserve change): must repaint
        assert_ne!(sig, home_signature(RECT { left: 1930, right: 2106, ..r }, 1, 2, 3, Species::Cat));
        assert_ne!(sig, home_signature(RECT { top: 844, bottom: 976, ..r }, 1, 2, 3, Species::Cat));
        assert_ne!(sig, home_signature(r, 9, 2, 3, Species::Cat));
        assert_ne!(sig, home_signature(r, 1, 2, 3, Species::Dog));
    }
}
