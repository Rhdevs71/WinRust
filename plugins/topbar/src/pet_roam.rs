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
    Accessory, AdaptiveTimer, DockAction, DockMood, DockSignals, ParticleField, ParticleKind, PetConfig, PetState, Reaction, Roam, RoamBounds, RoamMode, Species,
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

/// The home corner: bottom-left of the work area, clear of the edge.
fn home_rect(work: RECT) -> RECT {
    let (w, h) = (sc(HOME_W), sc(HOME_H));
    RECT { left: work.left + sc(10), top: work.bottom - h, right: work.left + sc(10) + w, bottom: work.bottom }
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
    } else if mode.locomoting() || mode == RoamMode::Dragged || mode.acting() {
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
            (want_home, &mut w.home, base | WS_EX_TRANSPARENT),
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
    let tired = st.asleep || st.needs.energy < 30.0;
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
        let home_r = home_rect(work);
        // target the doorway centre (design x 64 of 176), not the house
        // centre: the pet slept 24 units right of its own door, half
        // behind the wall/window side
        let home = if c.home { Some((home_r.left + sc(64)) as f32) } else { None };
        w.roam.set_context(c.species, st.needs);
        if c.roam {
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
        if (c.roam || c.home) && w.roam.mode == RoamMode::Sleep && !st.asleep && now.saturating_sub(w.saved_ms) > 5_000 {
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
            ((home_r.right - home_r.left) as u64 * 1_000_003) ^ (home_r.bottom - home_r.top) as u64 ^ ink.fur as u64 ^ (ink.acc as u64) << 17 ^ (ink.bg as u64) << 33 ^ (c.species as u64) << 49
        };
        if !w.home.is_null() && (force || home_sig != w.home_sig) {
            w.home_sig = home_sig;
            paint[paint_n] = (w.home, home_r.left, home_r.top, home_r.right - home_r.left, home_r.bottom - home_r.top, 1);
            paint_n += 1;
        }
        if !w.pet.is_null() {
            let (pw, ph) = (sc(PET_W), sc(PET_H));
            let x = (w.roam.x as i32 - pw / 2).clamp(work.left, (work.right - pw).max(work.left));
            paint[paint_n] = (w.pet, x, work.bottom - ph, pw, ph, 0);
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
            WIN.with_borrow_mut(|slot| {
                if let Some(w) = slot.as_mut() {
                    if w.pet == hwnd {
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
            if moved {
                let c = cfg();
                let mut wr: RECT = zeroed();
                GetWindowRect(hwnd, &mut wr);
                present(hwnd, wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, 0, &c, &state(), crate::quick::wall_ms());
            }
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let now = crate::quick::wall_ms();
            let was_drag = WIN.with_borrow_mut(|slot| {
                let mut was = false;
                if let Some(w) = slot.as_mut() {
                    if w.pet == hwnd {
                        was = w.drag.map(|d| d.2).unwrap_or(false);
                        w.drag = None;
                        if was {
                            w.roam.release(now);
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
    fn mask() -> Ink {
        let w = rgb(255, 255, 255);
        Ink { fur: w, dark: w, light: w, belly: w, line: w, ink: w, pink: w, acc: w, bg: w, dim: w, iris: w, nose: w, red: w, gold: w, food: w, white: w, glass: w, dirt: w, acc_dark: w, acc_light: w, door: w, snow: w, rain: w }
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
unsafe fn brush(c: u32) -> *mut GpSolidFill {
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    br
}
unsafe fn pen(c: u32, w: f32) -> *mut GpPen {
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), w.max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        pen
    } else {
        null_mut()
    }
}

unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    with_gfx(dc, |g| {
        let br = brush(c);
        if !br.is_null() {
            GdipFillEllipse(g, br as *mut GpBrush, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
            GdipDeleteBrush(br as *mut GpBrush);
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
            GdipDeletePen(pen);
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
            GdipDeletePen(pen);
        }
    });
}

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    let mut buf = [POINT { x: 0, y: 0 }; 8];
    let n = pts.len().min(buf.len());
    for (dst, &(x, y)) in buf.iter_mut().zip(pts) {
        *dst = POINT { x, y };
    }
    let b = CreateSolidBrush(c);
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
    Polygon(dc, buf.as_ptr(), n as i32);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(b);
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
            GdipDeleteBrush(br as *mut GpBrush);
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
        GdipDeletePen(pen);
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

/// The head in profile at design (hx, hy): ears, skull, muzzle or snout,
/// one eye. `shut` squeezes the eye closed (stretch, petted).
#[allow(clippy::too_many_arguments)]
unsafe fn head_side(dc: HDC, fr: &Frame, ink: Ink, species: Species, hx: f32, hy: f32, blink: f32, shut: bool, look: (f32, f32), twitch: f32) {
    let k = fr.k;
    let cat = species == Species::Cat;
    if cat {
        // far ear darker behind, near ear tall with a pink inside; the
        // near ear flicks with the twitch
        shape_o(dc, &[fr.p(hx - 16.0, hy + 12.0), fr.p(hx - 4.0, hy + 17.0), fr.p(hx - 13.0, hy + 36.0)], ink.dark, ink.line, fr.w(1.6));
        ell_o(dc, fr.x(hx), fr.y(hy), 23.0 * k, 20.0 * k, ink.fur, ink.line, fr.w(1.6));
        let tw = twitch * 3.0;
        shape_o(dc, &[fr.p(hx - 12.0, hy + 13.0 - tw), fr.p(hx + 6.0, hy + 18.0 - tw), fr.p(hx - 4.0, hy + 40.0 - tw)], ink.fur, ink.line, fr.w(1.6));
        shape(dc, &[fr.p(hx - 7.0, hy + 17.0 - tw), fr.p(hx + 2.0, hy + 19.0 - tw), fr.p(hx - 4.0, hy + 33.0 - tw)], ink.pink);
        for (i, dx) in [6.0f32, 13.0].into_iter().enumerate() {
            tube(dc, &[fr.p(hx + dx, hy + 17.0 - i as f32 * 2.0), fr.p(hx + dx + 1.0, hy + 11.0 - i as f32 * 2.0)], ink.dark, fr.w(3.2));
        }
        // small muzzle wedge, pink nose, whiskers fanning forward
        let muzzle = join(vec![
            bez2(fr.p(hx + 12.0, hy + 5.0), fr.p(hx + 25.0, hy + 1.0), fr.p(hx + 26.0, hy - 6.0)),
            bez2(fr.p(hx + 26.0, hy - 6.0), fr.p(hx + 19.0, hy - 12.0), fr.p(hx + 8.0, hy - 13.0)),
        ]);
        shape_o(dc, &muzzle, ink.belly, ink.line, fr.w(1.2));
        shape(dc, &[fr.p(hx + 22.0, hy - 2.0), fr.p(hx + 28.0, hy - 4.0), fr.p(hx + 22.0, hy - 8.0)], ink.nose);
        arc(dc, fr.x(hx + 19.0).round() as i32, fr.y(hy - 8.0).round() as i32, (5.0 * k).round() as i32, (4.0 * k).round() as i32, 20.0, 140.0, ink.ink, (fr.w(1.8)).round() as i32);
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
        arc(dc, fr.x(hx + 24.0).round() as i32, fr.y(hy - 8.0).round() as i32, (7.0 * k).round() as i32, (5.0 * k).round() as i32, 20.0, 130.0, ink.ink, (fr.w(2.0)).round() as i32);
        // the floppy ear hangs over the cheek, swinging a little as it walks
        rell(dc, fr.x(hx - 9.0), fr.y(hy - 3.0), 11.0 * k, 25.0 * k, fr.f * (12.0 + twitch * 6.0), ink.dark, ink.line, fr.w(1.6));
        ell(dc, fr.x(hx + 8.0), fr.y(hy + 18.0), 4.0 * k, 2.6 * k, ink.belly); // brow dot
    }
    // the one visible eye
    let (ex, ey) = (hx + if cat { 9.0 } else { 8.0 }, hy + if cat { 4.0 } else { 7.0 });
    if shut {
        arc(dc, fr.x(ex).round() as i32, fr.y(ey).round() as i32, (6.0 * k).round() as i32, (5.0 * k).round() as i32, 200.0, 140.0, ink.ink, (fr.w(2.4)).round() as i32);
    } else if blink > 0.85 {
        arc(dc, fr.x(ex).round() as i32, fr.y(ey + 2.0).round() as i32, (6.0 * k).round() as i32, (4.5 * k).round() as i32, 20.0, 140.0, ink.ink, (fr.w(2.4)).round() as i32);
    } else {
        let (erx, ery) = if cat { (6.0, 7.5 * (1.0 - blink) + 0.7) } else { (5.2, 6.0 * (1.0 - blink) + 0.7) };
        let iris = ink.iris;
        ell_o(dc, fr.x(ex), fr.y(ey), erx * k, ery * k, iris, ink.line, fr.w(1.3));
        if cat {
            ell(dc, fr.x(ex + 1.0 + look.0 * 1.5), fr.y(ey - look.1 * 1.5), 1.7 * k, ery * 0.78 * k, ink.ink);
        }
        ell(dc, fr.x(ex + 2.4), fr.y(ey + 3.0), 1.4 * k, 1.4 * k, ink.white);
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

/// The pet from the side, centred at `cx` with feet on `ground`, drawn
/// at scale `k` (1.0 = the design's ~175x122 units). `look` is the pupil
/// pull toward the pointer, -1..=1 each way.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_pet_side(dc: HDC, c: &PetConfig, st: &PetState, mode: RoamMode, facing: i32, turn: f32, gait: f32, amount: f32, progress: f32, cx: i32, ground: i32, k: f32, now: u64, look: (f32, f32), petted: bool, eating: bool, ink: Ink) {
    let cat = c.species == Species::Cat;
    let breath = winrust_common::pet::breath(now, mode == RoamMode::Sleep);
    let sway = winrust_common::pet::tail_sway(now, c.species, st.needs.happiness, mode == RoamMode::Sleep);
    let blink = winrust_common::pet::blink_amount(now);
    let twitch = winrust_common::pet::ear_twitch(now);
    let tilt = winrust_common::pet::head_tilt(now);
    let walking = mode == RoamMode::Walk || mode == RoamMode::ReturnHome;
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
        RoamMode::Land => a * 6.0,
        RoamMode::ChaseTail => (tsec * 10.0).sin().abs() * 3.0 * a,
        _ => 0.0,
    };
    let shake_x = if mode == RoamMode::Shake { (tsec * 46.0).sin() * 4.5 * a * (1.0 - pr * 0.5) } else { 0.0 };
    let wiggle_x = if matches!(mode, RoamMode::Play | RoamMode::Pounce) { (tsec * 13.0).sin() * 2.0 * a } else { 0.0 };
    let bob = if walking { phase.sin().abs() * 2.5 } else if eating { (tsec * 6.0).sin().abs() * 2.0 } else { 0.0 };
    // eased turn: the body squashes through the flip instead of mirroring
    let f = if turn.abs() < 0.35 { 0.35 * facing as f32 } else { turn };
    let fr = Frame { cx: cx as f32 + (shake_x + wiggle_x) * k, ground: ground as f32 - (bob + leap - crouch) * k, k, f };
    // acts share the sit/stand anatomy and differ by posture, paws and
    // props, all scaled by the envelope so they blend in and out
    let base = match mode {
        RoamMode::Groom | RoamMode::Yawn | RoamMode::Look | RoamMode::Beg => RoamMode::Sit,
        RoamMode::Play | RoamMode::Pounce | RoamMode::ChaseTail | RoamMode::Sniff | RoamMode::Shake | RoamMode::Land => RoamMode::Walk,
        m => m,
    };
    // soft shadow on the ground (not while dragged through the air)
    if mode != RoamMode::Dragged {
        ell(dc, cx as f32, ground as f32 - 2.0 * k, 62.0 * k, 7.0 * k, mix(ink.bg, ink.dim, 0.35));
    }

    match base {
        RoamMode::Sleep => {
            // curled into a comma, head on its paws at the front, tail
            // wrapped round, breath slow and deep
            let rise = breath * 2.0;
            ell_o(dc, fr.x(0.0), fr.y(27.0 + rise * 0.4), 63.0 * k, (30.0 + rise * 0.4) * k, ink.fur, ink.line, fr.w(1.6));
            if cat {
                for i in 0..3 {
                    let dx = 6.0 - i as f32 * 24.0;
                    tube(dc, &bez2(fr.p(dx, 54.0 - i as f32 * 3.0 + rise), fr.p(dx - 5.0, 44.0), fr.p(dx - 3.0, 36.0)), ink.dark, fr.w(4.5));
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
            let (hx, hy) = (40.0, 30.0 + rise * 0.5);
            if cat {
                shape_o(dc, &[fr.p(hx - 6.0, hy + 18.0), fr.p(hx - 20.0, hy + 14.0), fr.p(hx - 14.0, hy + 32.0)], ink.dark, ink.line, fr.w(1.6));
                shape_o(dc, &[fr.p(hx + 20.0, hy + 12.0), fr.p(hx + 2.0, hy + 18.0), fr.p(hx + 16.0, hy + 38.0)], ink.fur, ink.line, fr.w(1.6));
                shape(dc, &[fr.p(hx + 15.0, hy + 16.0), fr.p(hx + 5.0, hy + 19.0), fr.p(hx + 14.0, hy + 31.0)], ink.pink);
            }
            ell_o(dc, fr.x(hx), fr.y(hy), 27.0 * k, 22.0 * k, ink.fur, ink.line, fr.w(1.6));
            if cat {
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
            if !cat {
                ell(dc, fr.x(-24.0), fr.y(56.0), 14.0 * k, 11.0 * k, ink.dark);
            }
            leg(dc, &fr, ink, (-40.0, 40.0), 0.0, 0.0, 13.0, ink.fur);
            for (dy, col) in [(7.0f32, ink.dark), (0.0, ink.fur)] {
                tube(dc, &[fr.p(30.0, 30.0 - dy), fr.p(62.0, 9.0 - dy * 0.4)], col, fr.w(11.0));
                ell_o(dc, fr.x(68.0), fr.y(6.0 - dy * 0.4), 10.0 * k, 5.0 * k, ink.light, ink.line, fr.w(1.2));
            }
            head_side(dc, &fr, ink, c.species, 48.0, 48.0, blink, true, look, twitch);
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
            // four paws up, paddling out of phase
            for (i, (px, py)) in [(-38.0f32, 40.0f32), (-24.0, 46.0), (18.0, 46.0), (32.0, 40.0)].into_iter().enumerate() {
                let pad = (tsec * 8.0 + i as f32 * 1.7).sin() * 6.0 * a;
                tube(dc, &[fr.p(px, py - 12.0), fr.p(px + pad, py + 8.0)], if i % 2 == 0 { ink.dark } else { ink.fur }, fr.w(10.0));
                ell_o(dc, fr.x(px + pad + 2.0), fr.y(py + 11.0), 8.0 * k, 5.5 * k, ink.light, ink.line, fr.w(1.2));
            }
            let (hx, hy) = (44.0, 26.0 + wrig * 0.5);
            head_side(dc, &fr, ink, c.species, hx, hy, blink, a > 0.6, look, twitch);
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
                tube(dc, &[fr.p(24.0, 46.0), fr.p(24.0, 10.0)], ink.fur, fr.w(13.0));
                tube(dc, &[fr.p(17.5, 40.0), fr.p(17.5, 12.0)], ink.line, fr.w(1.8));
                tube(dc, &[fr.p(30.5, 40.0), fr.p(30.5, 12.0)], ink.line, fr.w(1.8));
                ell_o(dc, fr.x(26.0), fr.y(6.0), 10.5 * k, 6.0 * k, ink.light, ink.line, fr.w(1.6));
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
                _ => (26.0 + tilt * 3.0, 92.0 + breath * 1.2),
            };
            let shut = petted || mode == RoamMode::Yawn && a > 0.5 || mode == RoamMode::Groom && a > 0.7;
            head_side(dc, &fr, ink, c.species, hx, hy, blink, shut, look, if mode == RoamMode::Look { twitch.max(a * 0.7) } else { twitch });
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
            let tail = if cat {
                bez3(fr.p(-42.0, 56.0), fr.p(-70.0, 62.0), fr.p(-80.0, 96.0), fr.p(-64.0 + sway * 8.0, 114.0))
            } else {
                bez3(fr.p(-44.0, 58.0), fr.p(-66.0, 74.0), fr.p(-62.0 + sway * 12.0, 96.0), fr.p(-48.0 + sway * 16.0, 102.0))
            };
            tube(dc, &tail, ink.line, fr.w(13.5));
            tube(dc, &tail, if cat { ink.fur } else { ink.dark }, fr.w(11.0));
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
            leg(dc, &fr, ink, (26.0, 36.0), s1, l1, 11.0, ink.dark); // far front
            leg(dc, &fr, ink, (-30.0, 36.0), s2, l2, 12.0, ink.dark); // far hind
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
                leg(dc, &fr, ink, (32.0, 36.0), s2, l2, 12.0, ink.fur); // near front (Play reaches with it below)
            }
            leg(dc, &fr, ink, (-36.0, 36.0), s1, l1, 13.0, ink.fur); // near hind
            // neck into the head; eating lowers it to the bowl
            let (hx, hy) = match mode {
                RoamMode::Sniff => (58.0, 71.0 - 38.0 * a + (tsec * 9.0).sin() * 2.0 * a),
                RoamMode::ChaseTail => (50.0 - 34.0 * a, 71.0 - 10.0 * a),
                RoamMode::Play => (50.0 + 4.0 * a, 71.0 - 8.0 * a + (tsec * 8.0).sin() * 2.0 * a),
                RoamMode::Pounce => (52.0, 71.0 - 6.0 * a + (pr * std::f32::consts::PI).sin() * 4.0),
                RoamMode::Shake => (50.0 + (tsec * 46.0 + 1.2).sin() * 5.0 * a, 71.0),
                RoamMode::Land => (50.0, 71.0 - 7.0 * a),
                _ => (50.0 + tilt * 2.0, (if cat { 71.0 } else { 73.0 }) + breath * 0.8 - if eating { 16.0 + (tsec * 6.0).sin() * 3.0 } else { 0.0 }),
            };
            shape(dc, &[fr.p(30.0, 68.0), fr.p(hx - 6.0, hy + 14.0), fr.p(hx - 8.0, hy - 16.0), fr.p(34.0, 34.0)], ink.fur);
            head_side(dc, &fr, ink, c.species, hx, hy, blink, petted, look, if walking { phase.sin().abs() * 0.4 } else if mode == RoamMode::Shake { a } else { twitch });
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
    mask: Vec<u8>,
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
            win.roam.act_amount(now),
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
            draw_pet_side(dc, c, st, mode, facing, turn, gait, amount, progress, w / 2, h - sc(8), k, now, look, petted, eating, ink);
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
            *slot = Some(Surf { dc, bmp, old, bits: bits as *mut u32, w, h, mask: vec![0; (w * h) as usize] });
        }
        let s = slot.as_mut().unwrap();
        let px = std::slice::from_raw_parts_mut(s.bits, (w * h) as usize);
        if which == 2 {
            // weather: opaque dots/streaks on nothing. One colour pass
            // and alpha from the ink itself — the mask pass plus two
            // full-screen pixel loops at 30 fps was the pet system's
            // biggest CPU line (poin 10), for a sheet of snow.
            px.fill(0);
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
            // mask pass: white shapes on black, green channel is the coverage
            px.fill(0);
            gfx_begin(s.dc);
            draw(s.dc, Ink::mask());
            gfx_end();
            for (dst, p) in s.mask.iter_mut().zip(px.iter()) {
                *dst = (p >> 8 & 0xFF) as u8;
            }
            // colour pass, then coverage becomes premultiplied alpha
            px.fill(0);
            gfx_begin(s.dc);
            draw(s.dc, Ink::of(c));
            gfx_end();
            for (p, &cov) in px.iter_mut().zip(s.mask.iter()) {
                let a = cov as u32;
                let (r, g, b) = (((*p >> 16) & 255) * a / 255, ((*p >> 8) & 255) * a / 255, (*p & 255) * a / 255);
                *p = a << 24 | r << 16 | g << 8 | b;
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
    gfx_begin(dc);
    draw_pet_side(dc, &c, &st, mode, facing, turn, gait, amount, progress, cx, ground, k, now, look, now < DOCK_PET_UNTIL.get(), now < DOCK_EAT_UNTIL.get(), ink);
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
        let home = home_rect(work);
        assert!(home.left >= work.left && home.right <= work.right && home.bottom == work.bottom);
    }
}
