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
    Accessory, DockAction, DockMood, DockSignals, ParticleField, ParticleKind, PetConfig, PetState, Roam, RoamBounds, RoamMode, Species,
};

const CLASS: &str = "WinRustPetRoam";
const TIMER: usize = 1;
/// The roaming window's logical size; the pet walks inside it and the
/// window follows, so the drawing never stretches.
const PET_W: i32 = 240;
const PET_H: i32 = 190;
const HOME_W: i32 = 200;
const HOME_H: i32 = 168;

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
    home_painted_ms: u64,
}

thread_local! {
    static WIN: RefCell<Option<RoamWin>> = const { RefCell::new(None) };
    static CFG: RefCell<Option<(Option<(std::time::SystemTime, u64)>, PetConfig)>> = const { RefCell::new(None) };
    static STATE: RefCell<Option<(Option<(std::time::SystemTime, u64)>, PetState)>> = const { RefCell::new(None) };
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
    let path = winrust_common::style::data_file("personal.txt");
    let now_stamp = path.as_ref().and_then(|p| stamp(p));
    CFG.with_borrow_mut(|slot| {
        if let Some((was, cfg)) = slot.as_ref() {
            if *was == now_stamp {
                return cfg.clone();
            }
        }
        let text = path.as_ref().map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
        let cfg = PetConfig::from_personal_text(&text);
        *slot = Some((now_stamp, cfg.clone()));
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
    let path = state_file();
    let now_stamp = stamp(&path);
    STATE.with_borrow_mut(|slot| {
        let fresh = match slot.as_ref() {
            Some((was, _)) if *was == now_stamp => None,
            _ => Some(PetState::from_text(&std::fs::read_to_string(&path).unwrap_or_default())),
        };
        if let Some(st) = fresh {
            *slot = Some((now_stamp, st));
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
        STATE.with_borrow_mut(|slot| *slot = Some((stamp(&path), st)));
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

/// The home corner: bottom-left of the work area, clear of the edge.
fn home_rect(work: RECT) -> RECT {
    let (w, h) = (sc(HOME_W), sc(HOME_H));
    RECT { left: work.left + sc(10), top: work.bottom - h, right: work.left + sc(10) + w, bottom: work.bottom }
}

/// Frame interval by what the pet is doing: walking and weather at 10 fps,
/// sitting slower, sleeping slowest. Nothing here runs while off.
fn frame_interval(mode: RoamMode, weather: bool, hidden_fs: bool) -> u32 {
    if hidden_fs {
        1000
    } else if weather || matches!(mode, RoamMode::Walk | RoamMode::ReturnHome | RoamMode::Dragged) {
        100
    } else if mode == RoamMode::Sleep {
        500
    } else {
        200
    }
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
        }
        return;
    }
    let mut created = false;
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
                home_painted_ms: 0,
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
            }
        }
    });
    if created {
        frame(true);
    }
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
    // fullscreen (game, F11 video, presentation): hide and slow down
    let fs = quns_fullscreen();
    let st = state();
    let tired = st.asleep || st.needs.energy < 30.0;
    let mut paint: Vec<(HWND, i32, i32, i32, i32, u8)> = Vec::new(); // hwnd, x, y, w, h, which
    WIN.with_borrow_mut(|slot| {
        let Some(w) = slot.as_mut() else { return };
        let dt = now.saturating_sub(w.last_ms);
        w.last_ms = now;
        w.hidden_fs = fs;
        // the monitor the pet is on now (its own centre, so a drag onto
        // the next screen re-homes the walk span there)
        let work = work_area_at(POINT { x: w.roam.x as i32, y: 0 });
        let bounds = bounds_of(work);
        let home = if c.home { Some(((home_rect(work).left + home_rect(work).right) / 2) as f32) } else { None };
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
        // falling asleep at home is written back; waking is the decay's job
        if w.roam.mode == RoamMode::Sleep && !st.asleep && now.saturating_sub(w.saved_ms) > 5_000 {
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
        let host = [w.pet, w.weather, w.home].into_iter().find(|h| !h.is_null()).unwrap_or(null_mut());
        let interval = frame_interval(w.roam.mode, kind.is_some(), fs);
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
                paint.push((w.weather, work.left, work.top, work.right - work.left, work.bottom - work.top, 2));
            } else {
                ShowWindow(w.weather, SW_HIDE);
            }
        }
        // the home corner is a still drawing: repaint on creation, on a
        // forced frame (theme/config change) and every two seconds, not
        // at the pet's frame rate
        if !w.home.is_null() && (force || now.saturating_sub(w.home_painted_ms) >= 2_000) {
            w.home_painted_ms = now;
            let r = home_rect(work);
            paint.push((w.home, r.left, r.top, r.right - r.left, r.bottom - r.top, 1));
        }
        if !w.pet.is_null() {
            let (pw, ph) = (sc(PET_W), sc(PET_H));
            let x = (w.roam.x as i32 - pw / 2).clamp(work.left, (work.right - pw).max(work.left));
            paint.push((w.pet, x, work.bottom - ph, pw, ph, 0));
        }
    });
    for (hwnd, x, y, wdt, hgt, which) in paint {
        present(hwnd, x, y, wdt, hgt, which, &c, now);
    }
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
                                SetWindowPos(hwnd, HWND_TOPMOST, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                            }
                        }
                    }
                }
            });
            if moved {
                let c = cfg();
                let mut wr: RECT = zeroed();
                GetWindowRect(hwnd, &mut wr);
                present(hwnd, wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, 0, &c, crate::quick::wall_ms());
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
/// white, so the same shapes give the coverage.
#[derive(Clone, Copy)]
struct Ink {
    fur: u32,
    dark: u32,
    light: u32,
    belly: u32,
    ink: u32,
    pink: u32,
    acc: u32,
    bg: u32,
    dim: u32,
}

impl Ink {
    fn of(c: &PetConfig) -> Ink {
        let (r, g, b) = c.fur.rgb();
        let fur = rgb(r, g, b);
        Ink {
            fur,
            dark: mix(fur, rgb(0, 0, 0), 0.28),
            light: mix(fur, rgb(255, 255, 255), 0.42),
            belly: mix(fur, rgb(255, 255, 255), 0.62),
            ink: if r as u32 + g as u32 + b as u32 > 420 { rgb(43, 36, 32) } else { rgb(245, 240, 235) },
            pink: rgb(244, 150, 165),
            acc: pal().accent,
            bg: pal().bg,
            dim: pal().dim,
        }
    }
    fn mask() -> Ink {
        let w = rgb(255, 255, 255);
        Ink { fur: w, dark: w, light: w, belly: w, ink: w, pink: w, acc: w, bg: w, dim: w }
    }
}

unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        fill(dc, r, c, (r.right - r.left).min(r.bottom - r.top));
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    GdipFillEllipse(g, br as *mut GpBrush, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

unsafe fn disc(dc: HDC, cx: i32, cy: i32, r: i32, c: u32) {
    if r > 0 {
        oval(dc, RECT { left: cx - r, top: cy - r, right: cx + r, bottom: cy + r }, c);
    }
}

unsafe fn seg(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawLine(g, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn arc(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, from: f32, sweep: f32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if rx <= 0 || ry <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawArc(g, pen, (cx - rx) as f32, (cy - ry) as f32, (rx * 2) as f32, (ry * 2) as f32, from, sweep);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    let pts: Vec<POINT> = pts.iter().map(|&(x, y)| POINT { x, y }).collect();
    let b = CreateSolidBrush(c);
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
    Polygon(dc, pts.as_ptr(), pts.len() as i32);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(b);
}

unsafe fn heart(dc: HDC, x: i32, y: i32, r: i32, c: u32) {
    disc(dc, x - r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    disc(dc, x + r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    poly(dc, &[(x - r, y - r / 4), (x + r, y - r / 4), (x, y + r)], c);
}

/// One ear at (x, y): a cat's triangle, a dog's floppy oval.
unsafe fn ear(dc: HDC, species: Species, x: i32, y: i32, u: i32, ink: Ink, flat: bool) {
    match species {
        Species::Cat => {
            let tip = if flat { y + u / 3 } else { y - u };
            poly(dc, &[(x - u * 2 / 3, y + u / 2), (x + u * 2 / 3, y + u / 2), (x, tip)], ink.fur);
            poly(dc, &[(x - u / 3, y + u / 3), (x + u / 3, y + u / 3), (x, tip + u / 2)], ink.pink);
        }
        Species::Dog => {
            let drop = if flat { u / 2 } else { u + u / 5 };
            oval(dc, RECT { left: x - u / 2, right: x + u / 2, top: y - u / 3, bottom: y + drop }, ink.dark);
        }
    }
}

unsafe fn accessory(dc: HDC, acc_kind: Accessory, hx: i32, neck_y: i32, r: i32, ink: Ink) {
    match acc_kind {
        Accessory::None => {}
        Accessory::Bow => {
            let (bx, by) = (hx + r - r / 5, neck_y - r * 2);
            poly(dc, &[(bx, by), (bx - r * 2 / 3, by - r / 3), (bx - r * 2 / 3, by + r / 3)], rgb(236, 72, 110));
            poly(dc, &[(bx, by), (bx + r * 2 / 3, by - r / 3), (bx + r * 2 / 3, by + r / 3)], rgb(236, 72, 110));
            disc(dc, bx, by, (r / 5).max(2), rgb(200, 40, 84));
        }
        Accessory::Collar => {
            arc(dc, hx, neck_y - r / 2, r, r * 2 / 3, 25.0, 130.0, rgb(220, 60, 60), (r / 3).max(2));
            disc(dc, hx, neck_y + r / 6, (r / 4).max(2), rgb(245, 190, 60));
        }
        Accessory::Scarf => {
            oval(dc, RECT { left: hx - r, right: hx + r, top: neck_y - r / 3, bottom: neck_y + r / 4 }, ink.acc);
            fill(dc, RECT { left: hx + r - r * 2 / 3, right: hx + r - r / 8, top: neck_y, bottom: neck_y + r }, ink.acc, r / 4);
        }
        Accessory::Glasses => {
            let ey = neck_y - r - r / 3;
            arc(dc, hx - r / 2, ey, r / 2, r / 2, 0.0, 360.0, ink.ink, (r / 7).max(2));
            arc(dc, hx + r / 2, ey, r / 2, r / 2, 0.0, 360.0, ink.ink, (r / 7).max(2));
            seg(dc, hx - r / 8, ey - r / 8, hx + r / 8, ey - r / 8, ink.ink, (r / 7).max(2));
        }
    }
}

/// The pet from the side, walking/sitting/stretching/sleeping, centred at
/// `cx` with feet on `ground`, drawn at unit `u` (about a head radius).
/// `look` is the pupil pull toward the pointer, -1..=1 each way.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_pet_side(dc: HDC, c: &PetConfig, st: &PetState, mode: RoamMode, facing: i32, cx: i32, ground: i32, u: i32, now: u64, look: (f32, f32), petted: bool, eating: bool, ink: Ink) {
    let f = facing;
    let breath = winrust_common::pet::breath(now, mode == RoamMode::Sleep);
    let sway = winrust_common::pet::tail_sway(now, c.species, st.needs.happiness, mode == RoamMode::Sleep);
    // soft shadow on the ground
    oval(dc, RECT { left: cx - u * 2, right: cx + u * 2, top: ground - u / 4, bottom: ground + u / 6 }, mix(ink.bg, ink.dim, 0.35));
    match mode {
        RoamMode::Sleep => {
            let rise = (breath * (u / 8).max(1) as f32) as i32;
            oval(dc, RECT { left: cx - u * 2, right: cx + u * 2, top: ground - u - u / 2 - rise, bottom: ground }, ink.fur);
            oval(dc, RECT { left: cx - u, right: cx + u + u / 2, top: ground - u - rise, bottom: ground - u / 6 }, ink.light);
            arc(dc, cx, ground - u / 2, u * 2 - u / 4, u / 2, 15.0, 150.0, ink.dark, (u / 3).max(2));
            let (hx, hy) = (cx - f * (u + u / 4), ground - u - rise);
            disc(dc, hx, hy, u - u / 6, ink.fur);
            ear(dc, c.species, hx - u / 2, hy - u / 2, u * 2 / 3, ink, true);
            ear(dc, c.species, hx + u / 2, hy - u / 2, u * 2 / 3, ink, true);
            arc(dc, hx + f * u / 4, hy, u / 4, u / 5, 20.0, 140.0, ink.ink, (u / 8).max(2));
            disc(dc, hx + f * (u / 2), hy + u / 3, (u / 7).max(2), ink.pink);
            accessory(dc, c.accessory, hx, hy + u * 2 / 3, u * 2 / 3, ink);
            for i in 0..3u64 {
                let t = ((now / 700 + i) % 3) as i32;
                let (zx, zy, zs) = (hx + u + t * u / 3, hy - u - t * u / 2, u / 5 + t * u / 10);
                let col = mix(ink.dim, ink.bg, t as f32 * 0.3);
                seg(dc, zx - zs, zy - zs, zx + zs, zy - zs, col, (u / 10).max(2));
                seg(dc, zx + zs, zy - zs, zx - zs, zy + zs, col, (u / 10).max(2));
                seg(dc, zx - zs, zy + zs, zx + zs, zy + zs, col, (u / 10).max(2));
            }
        }
        RoamMode::Stretch => {
            // front down, back up, tail high
            oval(dc, RECT { left: cx - u - u / 2, right: cx + u + u / 2, top: ground - u - u / 2, bottom: ground - u / 4 }, ink.fur);
            seg(dc, cx + f * u, ground - u / 2, cx + f * (u + u / 2), ground - u / 8, ink.fur, (u / 2).max(2));
            seg(dc, cx - f * u, ground - u / 2, cx - f * u, ground - u / 8, ink.fur, (u / 2).max(2));
            let wag = (sway * (u / 3) as f32) as i32;
            seg(dc, cx - f * (u + u / 3), ground - u - u / 3, cx - f * (u * 2) + wag, ground - u * 2 - u / 2, ink.dark, (u / 3).max(2));
            let (hx, hy) = (cx + f * (u + u / 2), ground - u);
            disc(dc, hx, hy, u - u / 6, ink.fur);
            ear(dc, c.species, hx - u / 2, hy - u / 2, u * 2 / 3, ink, true);
            ear(dc, c.species, hx + u / 2, hy - u / 2, u * 2 / 3, ink, true);
            arc(dc, hx + f * u / 3, hy, u / 4, u / 5, 200.0, 140.0, ink.ink, (u / 8).max(2));
            disc(dc, hx + f * (u * 2 / 3), hy + u / 3, (u / 7).max(2), ink.pink);
            accessory(dc, c.accessory, hx, hy + u * 2 / 3, u * 2 / 3, ink);
        }
        _ => {
            let walking = mode == RoamMode::Walk || mode == RoamMode::ReturnHome;
            let bob = if walking {
                ((now as f32 / 130.0).sin().abs() * (u / 6) as f32) as i32
            } else if eating {
                ((now as f32 / 140.0).sin() * (u / 7) as f32) as i32
            } else {
                (breath * (u / 12).max(1) as f32) as i32
            };
            let body_y = ground - bob;
            // tail, wagging with happiness
            let wag = (sway * (u / 3) as f32) as i32;
            seg(dc, cx - f * (u + u / 3), body_y - u, cx - f * (u * 2), body_y - u - u / 2 + wag / 2, ink.dark, (u / 3).max(2));
            seg(dc, cx - f * (u * 2), body_y - u - u / 2 + wag / 2, cx - f * (u * 2) + wag, body_y - u * 2, ink.dark, (u / 4).max(2));
            // legs: a walking gait, or tucked while sitting
            for (i, lx) in [cx - f * u, cx - f * u / 2, cx + f * u / 2, cx + f * u].into_iter().enumerate() {
                let swing = if walking {
                    (((now as f32 / 130.0) + i as f32 * std::f32::consts::PI).sin() * (u / 3) as f32) as i32 * f
                } else {
                    0
                };
                seg(dc, lx, body_y - u / 2, lx + swing, ground, ink.fur, (u / 3).max(2));
                oval(dc, RECT { left: lx + swing - u / 4, right: lx + swing + u / 4, top: ground - u / 5, bottom: ground }, ink.light);
            }
            // body and belly
            oval(dc, RECT { left: cx - u - u / 2, right: cx + u + u / 2, top: body_y - u * 2, bottom: body_y - u / 5 }, ink.fur);
            oval(dc, RECT { left: cx - u / 2, right: cx + u + u / 4, top: body_y - u - u / 3, bottom: body_y - u / 4 }, ink.belly);
            if c.species == Species::Cat {
                for i in 0..3 {
                    arc(dc, cx - u / 3, body_y - u * 2 + u / 3 + i * u / 3, u / 2, u / 4, 40.0, 80.0, ink.dark, (u / 9).max(2));
                }
            } else {
                disc(dc, cx - f * u / 2, body_y - u - u / 3, u / 3, ink.dark);
            }
            if st.needs.cleanliness < 35.0 {
                let dirt = mix(ink.fur, rgb(96, 78, 58), 0.55);
                disc(dc, cx - u / 2, body_y - u, (u / 5).max(2), dirt);
                disc(dc, cx + u / 3, body_y - u - u / 2, (u / 6).max(2), dirt);
            }
            // head at the front, ears first
            let (hx, hy) = (cx + f * (u + u / 3), body_y - u * 2 - u / 4);
            let twitch = if (now + 1_700) % 5_300 < 220 { u / 8 } else { 0 };
            ear(dc, c.species, hx - u / 2, hy - u / 2 + twitch, u * 2 / 3, ink, false);
            ear(dc, c.species, hx + u / 2, hy - u / 2, u * 2 / 3, ink, false);
            disc(dc, hx, hy, u, ink.fur);
            if c.species == Species::Dog {
                disc(dc, hx + u / 3, hy - u / 4, u / 2, ink.dark);
            }
            oval(dc, RECT { left: hx - u / 2, right: hx + u / 2, top: hy + u / 4, bottom: hy + u - u / 6 }, ink.belly);
            // eyes: shut while petted or blinking, pupils on the pointer
            let shut = petted || winrust_common::pet::blinking(now);
            for side in [-1i32, 1] {
                let ex = hx + side * u / 3;
                let ey = hy - u / 8;
                if shut {
                    arc(dc, ex, ey, u / 5, u / 6, 200.0, 140.0, ink.ink, (u / 10).max(2));
                } else {
                    oval(dc, RECT { left: ex - u / 5, right: ex + u / 5, top: ey - u / 4, bottom: ey + u / 4 }, rgb(255, 255, 255));
                    let (ox, oy) = ((look.0 * (u / 9) as f32) as i32, (look.1 * (u / 9) as f32) as i32);
                    disc(dc, ex + ox, ey + oy, (u / 8).max(2), rgb(32, 28, 26));
                }
            }
            if c.species == Species::Cat {
                poly(dc, &[(hx - u / 7, hy + u / 3), (hx + u / 7, hy + u / 3), (hx, hy + u / 2)], ink.pink);
                for side in [-1i32, 1] {
                    seg(dc, hx + side * u / 3, hy + u / 3, hx + side * u, hy + u / 4, mix(ink.ink, ink.fur, 0.45), 1);
                }
            } else {
                oval(dc, RECT { left: hx - u / 5, right: hx + u / 5, top: hy + u / 4, bottom: hy + u / 2 }, rgb(52, 42, 40));
            }
            arc(dc, hx - u / 5, hy + u / 2, u / 5, u / 5, 20.0, 120.0, ink.ink, (u / 10).max(2));
            arc(dc, hx + u / 5, hy + u / 2, u / 5, u / 5, 40.0, 120.0, ink.ink, (u / 10).max(2));
            accessory(dc, c.accessory, hx, hy + u - u / 8, u * 3 / 4, ink);
            if eating {
                // the bowl at its feet, dinner in it
                let bx = cx + f * (u + u / 2);
                poly(dc, &[(bx - u, ground - u / 2), (bx + u, ground - u / 2), (bx + u * 2 / 3, ground), (bx - u * 2 / 3, ground)], ink.acc);
                oval(dc, RECT { left: bx - u, right: bx + u, top: ground - u * 2 / 3, bottom: ground - u / 3 }, mix(ink.acc, rgb(255, 255, 255), 0.25));
                for i in 0..4 {
                    disc(dc, bx - u / 2 + i * u / 3, ground - u / 2, (u / 8).max(2), rgb(196, 132, 74));
                }
            }
            if petted {
                for i in 0..3u64 {
                    let t = ((now / 450 + i) % 3) as i32;
                    heart(dc, hx - u + i as i32 * u, hy - u - u / 3 - t * u / 3, (u / 4 - t * 2).max(3), rgb(236, 72, 110));
                }
            }
        }
    }
}

/// The home corner: a little house with a basket, the pet's name plate
/// left blank for the pet itself. Vector only, theme colours.
unsafe fn draw_home(dc: HDC, c: &PetConfig, w: i32, h: i32, ink: Ink) {
    let ground = h - sc(6);
    let cx = w / 2;
    let u = sc(30);
    // rug and basket
    oval(dc, RECT { left: cx - u * 2 - u / 2, right: cx + u * 2 + u / 2, top: ground - u / 2, bottom: ground + u / 6 }, mix(ink.acc, ink.bg, 0.65));
    // house body and roof; its corner is the shared glass radius plus the
    // house's own extra (the old sc(14) at the default tokens)
    let house_rad = sc(6 + i18n::style::glass_tokens().radius as i32);
    fill(dc, RECT { left: cx - u * 2, right: cx + u * 2, top: ground - u * 3, bottom: ground }, mix(ink.bg, ink.acc, 0.18), house_rad);
    poly(dc, &[(cx - u * 2 - u / 3, ground - u * 3), (cx + u * 2 + u / 3, ground - u * 3), (cx, ground - u * 4 - u / 2)], ink.acc);
    // round doorway the pet sleeps in, dark inside with a cushion
    oval(dc, RECT { left: cx - u - u / 4, right: cx + u + u / 4, top: ground - u * 2 - u / 2, bottom: ground }, mix(ink.bg, rgb(0, 0, 0), 0.45));
    oval(dc, RECT { left: cx - u, right: cx + u, top: ground - u / 2, bottom: ground }, mix(ink.acc, rgb(255, 255, 255), 0.35));
    // a paw print over the door: pad and toes, drawn not typed
    disc(dc, cx, ground - u * 3 - u / 4, u / 4, ink.belly);
    for dx in [-u / 3, -u / 9, u / 9, u / 3] {
        disc(dc, cx + dx, ground - u * 3 - u / 2, (u / 9).max(2), ink.belly);
    }
    // food bowl beside the house, fuller for a dog's bigger dinner
    let bx = cx + u * 2 + u / 3;
    poly(dc, &[(bx - u / 2, ground - u / 3), (bx + u / 2, ground - u / 3), (bx + u / 3, ground), (bx - u / 3, ground)], ink.acc);
    oval(dc, RECT { left: bx - u / 2, right: bx + u / 2, top: ground - u / 2, bottom: ground - u / 4 }, rgb(196, 132, 74));
    let _ = c;
}

unsafe fn draw_weather(dc: HDC, field: &ParticleField, ink: Ink) {
    match field.kind {
        ParticleKind::Snow => {
            let col = mix(rgb(255, 255, 255), ink.acc, 0.12);
            for p in &field.parts {
                disc(dc, p.x as i32, p.y as i32, (p.size * display_scale()) as i32, col);
            }
        }
        ParticleKind::Rain => {
            let col = mix(rgb(150, 190, 235), ink.acc, 0.2);
            for p in &field.parts {
                let len = p.size * display_scale();
                seg(dc, p.x as i32, p.y as i32, (p.x - len * 0.18) as i32, (p.y + len) as i32, col, sc(2).max(1));
            }
        }
    }
}

/// Draws one window's content (`which`: 0 pet, 1 home, 2 weather) into a
/// layered window at (x, y): mask pass for coverage, colour pass, then
/// premultiplied alpha to UpdateLayeredWindow.
unsafe fn present(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, which: u8, c: &PetConfig, now: u64) {
    if hwnd.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let st = state();
    let (mode, facing, petted, eating, field) = WIN.with_borrow(|slot| match slot.as_ref() {
        Some(win) => (win.roam.mode, win.roam.facing, win.roam.petted(now), now < win.eat_until_ms, win.field.clone()),
        None => (RoamMode::Sit, 1, false, false, None),
    });
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let look = if c.eyes_follow {
        let (dx, dy) = winrust_common::pet::eye_offset(pt.x - (x + w / 2), pt.y - (y + h / 3));
        (dx, dy)
    } else {
        (0.0, 0.0)
    };
    let draw = |dc: HDC, ink: Ink| match which {
        1 => draw_home(dc, c, w, h, ink),
        2 => {
            if let Some(field) = field.as_ref() {
                draw_weather(dc, field, ink);
            }
        }
        _ => {
            let u = sc(30);
            draw_pet_side(dc, c, &st, mode, facing, w / 2, h - sc(10), u, now, look, petted, eating, ink);
        }
    };
    let screen = GetDC(null_mut());
    let dc = CreateCompatibleDC(screen);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
    let mut bits: *mut std::ffi::c_void = null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        return;
    }
    let old = SelectObject(dc, bmp);
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
    // mask pass: white shapes on black, green channel is the coverage
    px.fill(0);
    draw(dc, Ink::mask());
    let mask: Vec<u8> = px.iter().map(|p| (p >> 8 & 0xFF) as u8).collect();
    // colour pass, then coverage becomes premultiplied alpha
    px.fill(0);
    draw(dc, Ink::of(c));
    for (p, &cov) in px.iter_mut().zip(mask.iter()) {
        let a = cov as u32;
        let (r, g, b) = (((*p >> 16) & 255) * a / 255, ((*p >> 8) & 255) * a / 255, (*p & 255) * a / 255);
        *p = a << 24 | r << 16 | g << 8 | b;
    }
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let (dst, size, src) = (POINT { x, y }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
    UpdateLayeredWindow(hwnd, screen, &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ReleaseDC(null_mut(), screen);
}

// ---------- the dock pet ----------

/// Width the bar should reserve for the dock pet, 0 while it is off.
pub(crate) fn dock_pet_width() -> i32 {
    let c = cfg();
    if c.enabled && c.dock {
        sc(46)
    } else {
        0
    }
}

/// A click on the dock pet: wake it, feed it when hungry, else pet it.
/// Returns true when the click was the pet's.
pub(crate) fn dock_click() -> bool {
    let c = cfg();
    if !c.enabled || !c.dock {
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
    let (l, t, r, b) = DOCK_RECT.get();
    r > l && x >= l && x < r && y >= t && y < b && dock_click()
}

pub(crate) unsafe fn paint_dock_pet(dc: HDC, r: RECT, now: u64) {
    DOCK_RECT.set((r.left, r.top, r.right, r.bottom));
    let c = cfg();
    if !c.enabled || !c.dock {
        return;
    }
    let st = state();
    let mood = winrust_common::pet::dock_mood(&st, dock_signals());
    let ink = Ink::of(&c);
    let cx = (r.left + r.right) / 2;
    let ground = r.bottom - sc(3);
    let u = ((r.bottom - r.top) / 4).max(sc(8));
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let look = if c.eyes_follow {
        winrust_common::pet::eye_offset(pt.x - cx, pt.y - (r.top + r.bottom) / 2)
    } else {
        (0.0, 0.0)
    };
    let mode = match mood {
        DockMood::Sleep => RoamMode::Sleep,
        DockMood::Dance => RoamMode::Walk,
        _ => RoamMode::Sit,
    };
    let facing = if look.0 < -0.15 { -1 } else { 1 };
    let dance_bob = if mood == DockMood::Dance { ((now as f32 / 160.0).sin().abs() * (u / 3) as f32) as i32 } else { 0 };
    draw_pet_side(dc, &c, &st, mode, facing, cx, ground - dance_bob, u, now, look, now < DOCK_PET_UNTIL.get(), now < DOCK_EAT_UNTIL.get(), ink);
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
                let t = ((now / 320 + i) % 2) as i32;
                let (nx, ny) = (cx + u + i as i32 * u / 2, r.top + u - t * u / 4);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_interval_slows_down_and_fullscreen_crawls() {
        assert_eq!(frame_interval(RoamMode::Walk, false, false), 100);
        assert_eq!(frame_interval(RoamMode::Sit, true, false), 100);
        assert_eq!(frame_interval(RoamMode::Sit, false, false), 200);
        assert_eq!(frame_interval(RoamMode::Sleep, false, false), 500);
        assert_eq!(frame_interval(RoamMode::Walk, true, true), 1000);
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
