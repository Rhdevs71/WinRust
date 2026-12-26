//! Tepi behaviour, Group A — the Win32 half. Decisions live in
//! `winrust_common::tepi_glass` (pure, host-tested); this module only
//! applies them: the DWM acrylic/blur accent, capture affinity, and the
//! geometry hand-off for in-place magnification and dock notification
//! cards. Behaviour reference only (Tepi, MIT); no copied code.
//!
//! ## Hook note (the only integration this file needs)
//!
//! Wired live: bar_material backdrop, dock dots, island eyes/edge,
//! dock notification cards when the island is off. Originally: `liquid.rs` / `mac.rs` / `island.rs`
//! are being edited by the fix agent and this slice must not collide.
//! Wiring it in is four small, separate hooks:
//!
//! 1. `common/src/lib.rs`: `pub mod tepi_glass;`
//! 2. `plugins/topbar/src/main.rs`: `mod tepi_glass;`
//! 3. Paint: the bar's glass is this compositor path only (accent blur +
//!    painted fill + one rim, cut to the pill mask in `paint::present`);
//!    the baked Liquid Glass base no longer paints the bar at all, it
//!    remains for panels and the shelf. Ask [`BackdropSurface::frame`]
//!    for the backdrop in force and paint the fill at the returned
//!    alpha — **not** opaque. An opaque base over a live accent is the
//!    ghost-halo rectangle; live glass and the baked base are
//!    alternatives per surface, never stacked. While the surface
//!    is dragged/resized (`WM_ENTERSIZEMOVE`..`WM_EXITSIZEMOVE`, or the
//!    dock's slide animation), call `note_moving`/`settle` so the frame
//!    falls back to a plain fill instead of smeared backdrop.
//! 4. Notifications: at the `TOAST` handler (main.rs) and island
//!    `note`/`announce`, consult `winrust_common::tepi_glass::route` first.
//!    Island fully off (`Opt::Island` = 0) routes to the dock stack; the
//!    card window below ([`dock_notif_card`]) is a real layered window
//!    above the dock: stacked cards (config cap), click opens the
//!    notification calendar, the close corner / right click dismisses,
//!    cards auto-expire and hold while the pointer rests on them. The island
//!    window/timer/polling already stay dead while off (`island::update`
//!    returns before creating anything), so "fully off" needs no new code
//!    on that side, only the route.
//!
//! Magnification likewise: `mac::spread`/`wave_row` widen cells and the
//! window (neighbours slide). The in-place variant
//! (`tepi_glass::magnify_row`) keeps every centre, cell and the window
//! fixed and grows icons upward into reserved headroom. Pick per surface
//! via `dock-magnify-in-place`; never run both in one row.

use std::cell::RefCell;
use std::collections::HashMap;

use winrust_common::tepi_glass as tg;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmIsCompositionEnabled};
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity;

/// Is DWM composition on? Without it there is no backdrop to blur and
/// every surface is plain (remote sessions, composition disabled).
///
/// # Safety
/// No window handle involved; safe to call on any thread.
pub fn dwm_available() -> bool {
    let mut on: i32 = 0;
    unsafe { DwmIsCompositionEnabled(&mut on) >= 0 && on != 0 }
}

/// The user's system-wide transparency switch
/// (`HKCU\...\Themes\Personalize\EnableTransparency` = 0 means off).
/// Missing value = transparency on, the Windows default.
///
/// # Safety
/// Reads one registry value; no handles escape.
pub fn reduced_transparency() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect();
    let name: Vec<u16> = "EnableTransparency\0".encode_utf16().collect();
    let (mut value, mut size) = (1u32, 4u32);
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut std::ffi::c_void,
            &mut size,
        ) == 0
    };
    ok && value == 0
}

thread_local! {
    /// Last accent applied per window, and when: paint runs at display
    /// rate, the accent call must not — but the cache alone cannot be
    /// trusted forever, because placement's style switch and liquid
    /// adopt/release write the same accent through `style::set_glass`
    /// behind this cache's back. `accent_due` re-asserts an unchanged
    /// spec once a second so a stomped accent (off under glass, or live
    /// under a plain surface) repairs itself. Keyed by hwnd; entries for
    /// dead windows are pruned when the map grows.
    static APPLIED: RefCell<HashMap<isize, (tg::AccentSpec, u64)>> = RefCell::new(HashMap::new());
}

/// Apply (or remove) the DWM backdrop accent on `hwnd`, only when it
/// actually changes. Returns whether the accent call was made. The accent
/// is the undocumented-but-stable `SetWindowCompositionAttribute`
/// (`WCA_ACCENT_POLICY`) the rest of the shell already uses via
/// `style::set_glass`/`set_bar_material`; this is the same call with the
/// packing decided (and tested) in common, including the never-zero tint
/// alpha and the clean-off plain state.
///
/// # Safety
/// `hwnd` must be a live window handle for the duration of the call.
pub unsafe fn apply_backdrop(hwnd: HWND, backdrop: tg::Backdrop, tint_colorref: u32, tint_alpha: u8) -> bool {
    let spec = tg::accent_spec(backdrop, tint_colorref, tint_alpha);
    let now = unsafe { crate::now_ms() };
    let changed = APPLIED.with_borrow_mut(|m| {
        if m.len() > 16 {
            m.retain(|&k, _| unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(k as HWND) } != 0);
        }
        let due = tg::accent_due(m.get(&(hwnd as isize)).copied(), spec, now);
        if due {
            m.insert(hwnd as isize, (spec, now));
        }
        due
    });
    if !changed {
        return false;
    }
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        anim: u32,
    }
    #[repr(C)]
    struct Data {
        attr: u32,
        data: *mut Accent,
        size: usize,
    }
    type Swca = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    let Some(f) = (unsafe { GetProcAddress(GetModuleHandleW(user32.as_ptr()), c"SetWindowCompositionAttribute".as_ptr() as *const u8) }) else {
        return false; // missing on this Windows: the plain fill carries the surface
    };
    let f: Swca = unsafe { std::mem::transmute(f) };
    let mut accent = Accent { state: spec.state, flags: spec.flags, color: spec.color_abgr, anim: 0 };
    let mut data = Data { attr: 19, data: &mut accent, size: std::mem::size_of::<Accent>() };
    unsafe { f(hwnd, &mut data) };
    true
}

/// Forget a closed window's applied accent (its hwnd may be recycled).
pub fn forget(hwnd: HWND) {
    APPLIED.with_borrow_mut(|m| m.remove(&(hwnd as isize)));
    BLUR.with_borrow_mut(|m| m.remove(&(hwnd as isize)));
}

thread_local! {
    /// Last blur-behind shape applied per window: (left, top, right,
    /// bottom, radius), None = blur-behind off. The accent policy has
    /// no sub-rectangle: on a floating pill it blurred the whole
    /// window and ghosted as a square around the pill's corners, and
    /// the window region did not clip it on the layered bar (proven
    /// live, run169, primary dock and second monitor alike).
    /// `DwmEnableBlurBehindWindow` is the one DWM backdrop that takes
    /// a region, so a pill's blur lives inside the pill shape itself.
    static BLUR: RefCell<HashMap<isize, Option<(i32, i32, i32, i32, i32)>>> = RefCell::new(HashMap::new());
}

/// Apply (or remove) region-clipped blur-behind on `hwnd`: `shape` is
/// the pill rect in client px plus its corner radius. Only on change,
/// so paint may ask every frame. Where the call is unavailable the
/// painted fill alone carries the pill — still no square ghost,
/// because the accent stays off on this path (see `frame`).
///
/// # Safety
/// `hwnd` must be a live window handle for the duration of the call.
pub unsafe fn apply_region_blur(hwnd: HWND, shape: Option<(RECT, i32)>) {
    let want = shape.map(|(r, rad)| (r.left, r.top, r.right, r.bottom, rad.max(0)));
    let changed = BLUR.with_borrow_mut(|m| {
        if m.len() > 16 {
            m.retain(|&k, _| unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(k as HWND) } != 0);
        }
        if m.get(&(hwnd as isize)) == Some(&want) {
            false
        } else {
            m.insert(hwnd as isize, want);
            true
        }
    });
    if !changed {
        return;
    }
    use windows_sys::Win32::Graphics::Dwm::{DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject};
    let rgn = want.map_or(std::ptr::null_mut(), |(l, t, r, b, rad)| unsafe { CreateRoundRectRgn(l, t, r + 1, b + 1, rad * 2, rad * 2) });
    let bb = DWM_BLURBEHIND {
        dwFlags: DWM_BB_ENABLE | if want.is_some() { DWM_BB_BLURREGION } else { 0 },
        fEnable: i32::from(want.is_some()),
        hRgnBlur: rgn,
        fTransitionOnMaximized: 0,
    };
    unsafe { DwmEnableBlurBehindWindow(hwnd, &bb) };
    if !rgn.is_null() {
        unsafe { DeleteObject(rgn) }; // DWM copied the region
    }
}

thread_local! {
    /// Last pill region applied per window: (pill rect, radius, window height).
    static PILL_RGN: RefCell<HashMap<isize, Option<(i32, i32, i32, i32, i32, i32)>>> = RefCell::new(HashMap::new());
}

/// The floating pill's window region, every material: the rounded
/// pill plus the full-width grow strip magnified icons rise into.
/// Opaque pills carried no region (DWM rounding alone), so the
/// square strip behind the pill read as a second taskbar; blur
/// pills need the same shape the blur-behind is clipped to. The
/// painted per-pixel mask anti-aliases the corners the 1-bit
/// region cannot. `shape` None (strip/side/square) clears it.
///
/// # Safety
/// `hwnd` must be a live window handle for the duration of the call.
pub unsafe fn apply_pill_region(hwnd: HWND, shape: Option<(RECT, i32)>, win_h: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GetRgnBox, GetWindowRgn, RGN_OR, SetWindowRgn};
    let want = shape.map(|(r, rad)| (r.left, r.top, r.right, r.bottom, rad.max(0), win_h));
    let changed = PILL_RGN.with_borrow_mut(|m| {
        if m.len() > 16 {
            m.retain(|&k, _| unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(k as HWND) } != 0);
        }
        if m.get(&(hwnd as isize)) == Some(&want) {
            false
        } else {
            m.insert(hwnd as isize, want);
            true
        }
    });
    if !changed {
        // Placement writes the same region behind this cache (its
        // glass-only rule clears it, a wave resize re-cuts it), so the
        // cache alone cannot be trusted — but mere existence cannot
        // either: a stale smaller region passed the old probe and kept
        // clipping the bar to an earlier pill (run183's small pill), and
        // a stale region under a new full strip was never cleared at
        // all (the bar stayed cut away after a theme change). The
        // region standing must be exactly the wanted one: none, or a
        // box of exactly the pill plus its grow strip.
        let probe = unsafe { CreateRectRgn(0, 0, 0, 0) };
        let kind = unsafe { GetWindowRgn(hwnd, probe) };
        let mut standing: RECT = unsafe { std::mem::zeroed() };
        let boxed = kind > 1 && unsafe { GetRgnBox(probe, &mut standing) } > 1;
        unsafe { DeleteObject(probe) };
        let exact = match want {
            None => kind <= 1,
            Some((l, t, r, b, rad, _)) => {
                let bottom = if t > 0 { (b + 1).max(t + rad) } else { b + 1 }; // the grow strip's own bottom
                boxed && (standing.left, standing.top, standing.right, standing.bottom) == (l, if t > 0 { 0 } else { t }, r + 1, bottom)
            }
        };
        if exact {
            return;
        }
    }
    let Some((l, t, r, b, rad, h)) = want else {
        unsafe { SetWindowRgn(hwnd, std::ptr::null_mut(), 1) };
        return;
    };
    let rgn = unsafe { CreateRoundRectRgn(l, t, r + 1, b + 1, rad * 2, rad * 2) };
    if t > 0 {
        // the grow strip, full width: magnified icons and the dock
        // pet at the pill's ends must not be clipped by the region;
        // the painted mask keeps its background transparent
        let strip = unsafe { CreateRectRgn(l, 0, r, t + rad) };
        unsafe { CombineRgn(rgn, rgn, strip, RGN_OR) };
        unsafe { DeleteObject(strip) };
    }
    let _ = h;
    unsafe { SetWindowRgn(hwnd, rgn, 1) }; // the system owns it now
}

/// One surface's live-glass state: the motion gate plus the decision.
/// The painter asks once per frame and gets back what to paint.
#[derive(Clone, Copy, Debug, Default)]
pub struct BackdropSurface {
    gate: tg::MotionGate,
}

impl BackdropSurface {
    pub const fn new() -> BackdropSurface {
        BackdropSurface { gate: tg::MotionGate::new(120) }
    }
    /// The panel is being moved/resized, or slid by its own animation:
    /// plain fill until it settles (see `MotionGate`).
    pub fn note_moving(&mut self, now_ms: u64) {
        self.gate.note_move(now_ms);
    }
    /// Movement finished for good: glass may return next frame.
    pub fn settle(&mut self) {
        self.gate.settle_now();
    }
    /// Decide and apply this frame's backdrop. Returns the backdrop in
    /// force and the alpha to paint the fill at over it (255 = plain,
    /// opaque; anything less and live content moves behind the panel).
    ///
    /// # Safety
    /// `hwnd` must be a live window handle for the duration of the call.
    pub unsafe fn frame(&mut self, hwnd: HWND, want: tg::BackdropWant, clarity: tg::Clarity, tint_colorref: u32, light: bool, now_ms: u64, pill: Option<(RECT, i32)>) -> (tg::Backdrop, u8) {
        let backdrop = tg::decide(tg::BackdropInputs {
            want,
            dwm_available: dwm_available(),
            reduced_transparency: reduced_transparency(),
            moving: self.gate.moving(now_ms),
        });
        // One translucency owner: the painted fill carries the alpha,
        // the DWM accent only blurs/saturates at the minimum live tint.
        // Passing the fill alpha as the accent tint stacked a second
        // tint under the fill (ghost halo, accent leaking into glass).
        let fill = tg::fill_alpha_clarity(backdrop, clarity, light);
        // One backdrop owner per shape: a floating pill's blur is the
        // region-clipped blur-behind alone (the accent has no region
        // and ghosted square around the pill); a full strip's rect is
        // the bar itself, so the accent is exact there and stays.
        match pill {
            Some(shape) if backdrop != tg::Backdrop::Plain => unsafe {
                apply_backdrop(hwnd, tg::Backdrop::Plain, tint_colorref, tg::accent_tint_alpha(tg::Backdrop::Plain));
                apply_region_blur(hwnd, Some(shape));
            },
            _ => unsafe {
                apply_region_blur(hwnd, None);
                apply_backdrop(hwnd, backdrop, tint_colorref, tg::accent_tint_alpha(backdrop));
            },
        }
        (backdrop, fill)
    }
}

/// Put a panel back at its resting capture affinity (`WDA_NONE`). Call on
/// adopt/release and after any capture: this is the repair for a leaked
/// exclusion — and it can never produce the black bar, because the only
/// value ever written here is 0.
///
/// # Safety
/// `hwnd` must be a live window handle for the duration of the call.
pub unsafe fn assert_resting_affinity(hwnd: HWND) {
    unsafe { SetWindowDisplayAffinity(hwnd, tg::resting_affinity()) };
}

/// Transient capture exclusion as RAII: while it lives, `hwnd` is left out
/// of screen captures (`WDA_EXCLUDEFROMCAPTURE`, flushed through DWM so
/// the exclusion is composited before the copy); on drop — including an
/// early return — affinity is restored to `WDA_NONE`. Never
/// `WDA_MONITOR`: that is the black rectangle in screenshots/shares.
pub struct CaptureExclusion {
    hwnd: HWND,
}

impl CaptureExclusion {
    /// # Safety
    /// `hwnd` must stay a live window handle while the guard lives.
    pub unsafe fn new(hwnd: HWND) -> CaptureExclusion {
        let plan = tg::capture_plan();
        unsafe {
            SetWindowDisplayAffinity(hwnd, plan.set_to);
            if plan.flush_before_copy {
                DwmFlush();
            }
        }
        CaptureExclusion { hwnd }
    }
}

impl Drop for CaptureExclusion {
    fn drop(&mut self) {
        unsafe { assert_resting_affinity(self.hwnd) };
    }
}

/// Dock notification cards as window rects: the pure layout in common,
/// scaled from logical px. `dock` is the dock window's screen rect; cards
/// centre on it and stack above its top edge. The dock does not move.
pub fn card_rects(cards: &[tg::DockNotif], dock: RECT, screen_w: i32, scale: f32, image_thumbs: bool) -> Vec<(u64, RECT)> {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let dock_cx = (dock.left + dock.right) as f32 / 2.0 / s;
    let dock_top = dock.top as f32 / s;
    tg::layout_cards(cards, dock_cx, dock_top, screen_w as f32 / s, 10.0, image_thumbs)
        .into_iter()
        .map(|c| {
            (
                c.id,
                RECT {
                    left: (c.x * s).round() as i32,
                    top: (c.y * s).round() as i32,
                    right: ((c.x + c.w) * s).round() as i32,
                    bottom: ((c.y + c.h) * s).round() as i32,
                },
            )
        })
        .collect()
}

/// In-place magnification for a dock row, ready to paint: icon rects whose
/// centres and baselines are the resting cells', exactly (the model and
/// its invariants are in common; this is only the hand-off so mac.rs's
/// painter can consume it without knowing the model).
pub fn magnify_icons(cells: &[tg::DockCell], pointer_x: Option<f32>, strength: f32, params: tg::MagnifyParams) -> Vec<tg::IconRect> {
    tg::magnify_row(cells, pointer_x, strength, params)
}

/// Mini sliver / resting pill click-through (study gap 9): toggle
/// `WS_EX_TRANSPARENT` so clicks pass to whatever is under the shape.
/// The panel shape takes clicks again. Only flips the bit on change.
///
/// # Safety
/// `hwnd` must be a live window handle for the duration of the call.
pub unsafe fn set_click_through(hwnd: HWND, through: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_TRANSPARENT};
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let want = if through { ex | WS_EX_TRANSPARENT as isize } else { ex & !(WS_EX_TRANSPARENT as isize) };
    if want != ex {
        unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want) };
    }
}

thread_local! {
    static DOCK_CARDS: RefCell<tg::DockNotifStack> = const { RefCell::new(tg::DockNotifStack::new()) };
    /// The card window and what it last painted (screen rects per card id).
    /// Created on the first island-off notification, hidden (timer killed)
    /// the moment the stack empties or the island comes back: while the
    /// island is on, or no card is alive, this costs nothing at all.
    static CARD_WIN: RefCell<CardWin> = const { RefCell::new(CardWin { hwnd: 0, rects: Vec::new(), cards: Vec::new(), cfg: tg::TepiConfig { island_enabled: false, dock_notifications: tg::DockNotifMode::Auto, dock_notif_max: 3, dock_notif_dwell_ms: 6000, dock_notif_image: true, backdrop: tg::BackdropWant::Acrylic, magnify_in_place: false, clarity: tg::Clarity::Balanced } }) };
}

struct CardWin {
    hwnd: isize,
    rects: Vec<(u64, RECT)>,
    cards: Vec<tg::DockNotif>,
    cfg: tg::TepiConfig,
}

const CARD_CLASS: &str = "topbar_dock_cards";
const CARD_TIMER: usize = 1;
const CARD_TICK_MS: u32 = 250; // expiry + hover-hold cadence, only while cards live

/// The Tepi keys from personal.txt, with the caller's island switch as
/// the authority (Opt::Island is what actually creates/destroys the
/// island; the personal.txt mirror must never overrule it). Read only
/// when a notification arrives with the island off.
fn card_cfg(island_enabled: bool) -> tg::TepiConfig {
    let text = winrust_common::style::data_file("personal.txt")
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    tg::TepiConfig { island_enabled, ..tg::parse_config(&text) }
}

/// Route a notification when the island is off: coalesce into the dock
/// card stack (config cap + dwell, one primary action "Open") and show
/// it in its own layered window stacked above the dock. Returns
/// `Some("")` when this surface owns the notification (the caller then
/// shows no tip of its own), the card text as a tip fallback only when
/// the window could not be created, and `None` when the island owns it
/// (exactly one surface ever flashes). Island on returns before any
/// file read or window work: zero cost.
pub fn dock_notif_card(island_enabled: bool, app: &str, text: &str, now_ms: u64) -> Option<String> {
    if island_enabled {
        card_hide(true);
        return None;
    }
    let cfg = card_cfg(false);
    match tg::route(&cfg) {
        tg::NotifRoute::Island => None,
        // dock-notifications=off with the island off: quiet means quiet,
        // so own it silently instead of letting the tip fallback flash it
        tg::NotifRoute::Quiet => Some(String::new()),
        tg::NotifRoute::DockAbove => {
            DOCK_CARDS.with_borrow_mut(|stack| {
                stack.push(tg::DockNotif {
                    id: 0,
                    app: app.to_string(),
                    title: app.to_string(),
                    body: text.to_string(),
                    kind: tg::NotifKind::Text,
                    priority: 1,
                    born_ms: now_ms,
                    ttl_ms: cfg.dock_notif_dwell_ms,
                    count: 1,
                    action: Some(tg::PrimaryAction {
                        label: t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", cs: "Otevřít", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기", id: "Buka").into(),
                        verb: "open".into(),
                    }),
                }, now_ms);
            });
            CARD_WIN.with_borrow_mut(|w| w.cfg = cfg);
            if card_show(now_ms) {
                Some(String::new())
            } else {
                // no window could be made: the caller falls back to its tip
                Some(if text.is_empty() { app.to_string() } else { format!("{app}\n{text}") })
            }
        }
    }
}

/// Lay the live cards out above the dock and paint them. False when
/// there is nothing to show or the window cannot be created.
fn card_show(now_ms: u64) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN};
    let cfg = CARD_WIN.with_borrow(|w| w.cfg);
    let cards = DOCK_CARDS.with_borrow_mut(|stack| stack.visible(now_ms, cfg.dock_notif_max));
    if cards.is_empty() {
        card_hide(false);
        return false;
    }
    let (screen_w, screen_h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let bar = crate::BAR.load(std::sync::atomic::Ordering::Relaxed) as HWND;
    let mut dock: RECT = unsafe { std::mem::zeroed() };
    if bar.is_null() || unsafe { GetWindowRect(bar, &mut dock) } == 0 {
        dock = RECT { left: screen_w / 2 - crate::sc(100), top: screen_h - crate::sc(56), right: screen_w / 2 + crate::sc(100), bottom: screen_h };
    }
    let mut rects = card_rects(&cards, dock, screen_w, crate::display_scale(), cfg.dock_notif_image);
    // a top (or vertical) bar: the stack would leave the screen, so it
    // flips to below the bar instead of clipping its first card away
    let min_top = rects.iter().map(|(_, r)| r.top).min().unwrap_or(0);
    if min_top < crate::sc(8) {
        let dy = dock.bottom + crate::sc(10) - min_top;
        for (_, r) in &mut rects {
            r.top += dy;
            r.bottom += dy;
        }
    }
    let max_bottom = rects.iter().map(|(_, r)| r.bottom).max().unwrap_or(0);
    if max_bottom > screen_h - crate::sc(8) {
        let dy = max_bottom - (screen_h - crate::sc(8));
        for (_, r) in &mut rects {
            r.top -= dy;
            r.bottom -= dy;
        }
    }
    let hwnd = card_window();
    if hwnd.is_null() {
        return false;
    }
    CARD_WIN.with_borrow_mut(|w| {
        w.rects = rects;
        w.cards = cards;
    });
    card_paint(hwnd);
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(hwnd, CARD_TIMER, CARD_TICK_MS, None) };
    true
}

/// Hide the window and kill its timer; `clear` also drops the stack
/// (the island came back and owns notifications again).
fn card_hide(clear: bool) {
    if clear {
        DOCK_CARDS.with_borrow_mut(|stack| *stack = tg::DockNotifStack::new());
    }
    let hwnd = CARD_WIN.with_borrow_mut(|w| {
        w.rects.clear();
        w.cards.clear();
        w.hwnd as HWND
    });
    if !hwnd.is_null() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SW_HIDE, ShowWindow};
        unsafe {
            KillTimer(hwnd, CARD_TIMER);
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// The card window, created once on first use: layered (per-pixel alpha
/// from the painted cards), topmost, never activating, clicks taken.
fn card_window() -> HWND {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, IDC_ARROW, LoadCursorW, RegisterClassW, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    let have = CARD_WIN.with_borrow(|w| w.hwnd as HWND);
    if !have.is_null() {
        return have;
    }
    unsafe {
        let hi = GetModuleHandleW(std::ptr::null());
        let class = crate::wide(CARD_CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(card_proc), hInstance: hi, hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..std::mem::zeroed() });
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let h = CreateWindowExW(ex, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), hi, std::ptr::null());
        if !h.is_null() {
            CARD_WIN.with_borrow_mut(|w| w.hwnd = h as isize);
        }
        h
    }
}

unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetCursorPos, GetWindowRect, MA_NOACTIVATE, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_RBUTTONUP, WM_TIMER,
    };
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_TIMER if wp == CARD_TIMER => {
            let now = unsafe { crate::now_ms() };
            if crate::opt(crate::Opt::Island) != 0 {
                card_hide(true); // the island is back: it owns the next one
                return 0;
            }
            // pointer resting on the stack holds its clock (reading a
            // card must not expire it under the cursor)
            let (mut pt, mut wr) = (windows_sys::Win32::Foundation::POINT { x: 0, y: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 });
            if unsafe { GetCursorPos(&mut pt) } != 0 && unsafe { GetWindowRect(hwnd, &mut wr) } != 0
                && pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom
            {
                DOCK_CARDS.with_borrow_mut(|stack| stack.hold(now, u64::from(CARD_TICK_MS)));
            }
            // repaint only when the visible stack actually changed
            // (a card expired); an unchanged stack costs one compare
            let cfg = CARD_WIN.with_borrow(|w| w.cfg);
            let live: Vec<u64> = DOCK_CARDS.with_borrow_mut(|stack| stack.visible(now, cfg.dock_notif_max)).iter().map(|c| c.id).collect();
            let shown: Vec<u64> = CARD_WIN.with_borrow(|w| w.cards.iter().map(|c| c.id).collect());
            if live != shown {
                card_show(now);
            }
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            card_click(hwnd, x, y, msg == WM_RBUTTONUP);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// One click in window coordinates: the close corner and a right click
/// dismiss that card, anywhere else opens the notification calendar
/// (where the island's note row goes too) and dismisses.
fn card_click(hwnd: HWND, x: i32, y: i32, right: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut wr: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut wr) } == 0 {
        return;
    }
    let (sx, sy) = (wr.left + x, wr.top + y);
    let scale = crate::display_scale().max(0.5);
    let hit = CARD_WIN.with_borrow(|w| {
        w.rects.iter().zip(w.cards.iter()).find_map(|((id, r), c)| {
            let card = tg::CardRect {
                id: *id,
                x: r.left as f32 / scale,
                y: r.top as f32 / scale,
                w: (r.right - r.left) as f32 / scale,
                h: (r.bottom - r.top) as f32 / scale,
            };
            let label_chars = c.action.as_ref().map_or(0, |a| a.label.chars().count());
            match tg::card_hit(card, c.action.is_some(), label_chars, 7.0, sx as f32 / scale, sy as f32 / scale, right) {
                tg::CardHit::Miss => None,
                h => Some((*id, h)),
            }
        })
    });
    if let Some((id, h)) = hit {
        DOCK_CARDS.with_borrow_mut(|stack| stack.dismiss(id));
        if h == tg::CardHit::Open {
            crate::fly::toggle(crate::fly::Kind::Cal);
        }
        card_show(unsafe { crate::now_ms() });
    }
}

/// Paint the stack into a 32bpp DIB and present it as the layered
/// window's per-pixel alpha: opaque rounded cards (the palette's own
/// glass-look fill; a live DWM accent under a per-pixel window would
/// blur the whole union rectangle, gaps included, so the fill carries
/// the surface), bell vector icon, title, body, one Open pill, and a
/// vector close cross. Text through DirectWrite like every surface.
fn card_paint(hwnd: HWND) {
    use windows_sys::Win32::Foundation::{POINT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, CreatePen, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, LineTo, MoveToEx,
        PS_SOLID, ReleaseDC, SelectObject, SetBkMode, TRANSPARENT,
    };
    use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER};
    use windows_sys::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
    let (rects, cards) = CARD_WIN.with_borrow(|w| (w.rects.clone(), w.cards.clone()));
    if rects.is_empty() {
        return;
    }
    let origin = (rects.iter().map(|(_, r)| r.left).min().unwrap_or(0), rects.iter().map(|(_, r)| r.top).min().unwrap_or(0));
    let (w, h) = (
        rects.iter().map(|(_, r)| r.right).max().unwrap_or(0) - origin.0,
        rects.iter().map(|(_, r)| r.bottom).max().unwrap_or(0) - origin.1,
    );
    if w <= 0 || h <= 0 {
        return;
    }
    let pal = winrust_common::style::pal();
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() },
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            return;
        }
        let old = SelectObject(dc, bmp);
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
        px.fill(0);
        SetBkMode(dc, TRANSPARENT as i32);
        let face = crate::wide(winrust_common::style::ui_face());
        let title_font = CreateFontW(-crate::sc(13), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let body_font = CreateFontW(-crate::sc(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let rad = crate::sc(14);
        for ((_, r), c) in rects.iter().zip(cards.iter()) {
            let lr = RECT { left: r.left - origin.0, top: r.top - origin.1, right: r.right - origin.0, bottom: r.bottom - origin.1 };
            crate::fill(dc, lr, pal.line, rad);
            crate::fill(dc, RECT { left: lr.left + 1, top: lr.top + 1, right: lr.right - 1, bottom: lr.bottom - 1 }, pal.bg, (rad - 1).max(0));
            let scale = crate::display_scale().max(0.5);
            let card = tg::CardRect { id: c.id, x: 0.0, y: 0.0, w: (lr.right - lr.left) as f32 / scale, h: (lr.bottom - lr.top) as f32 / scale };
            let label = c.action.as_ref().map_or("", |a| a.label.as_str());
            let parts = tg::card_parts(card, c.action.is_some(), label.chars().count(), 7.0);
            let px_of = |v: f32| (v * scale).round() as i32;
            // avatar disc + bell (vector icon, never a glyph)
            let av = RECT { left: lr.left + px_of(parts.avatar[0]), top: lr.top + px_of(parts.avatar[1]), right: lr.left + px_of(parts.avatar[0] + parts.avatar[2]), bottom: lr.top + px_of(parts.avatar[1] + parts.avatar[3]) };
            crate::fill(dc, av, crate::mix(pal.bg, pal.accent, 0.35), av.right - av.left);
            crate::draw_vec_icon(dc, crate::VecIcon::Bell, (av.left + av.right) / 2, (av.top + av.bottom) / 2, crate::sc(18), pal.text);
            let text_x = lr.left + px_of(parts.text_x);
            let text_right = lr.left + px_of(parts.text_x + parts.text_w);
            let title = if c.count > 1 { format!("{} ({})", c.title, c.count) } else { c.title.clone() };
            SelectObject(dc, title_font);
            winrust_common::dwrite::draw_text(dc, &title, RECT { left: text_x, top: lr.top + crate::sc(8), right: text_right, bottom: lr.top + crate::sc(30) }, pal.text, DT_LEFT | DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER);
            SelectObject(dc, body_font);
            let body = c.body.lines().next().unwrap_or("");
            winrust_common::dwrite::draw_text(dc, body, RECT { left: text_x, top: lr.top + crate::sc(30), right: text_right, bottom: lr.bottom - crate::sc(6) }, pal.dim, DT_LEFT | DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER);
            if let Some(a) = parts.action {
                let pill = RECT { left: lr.left + px_of(a[0]), top: lr.top + px_of(a[1]), right: lr.left + px_of(a[0] + a[2]), bottom: lr.top + px_of(a[1] + a[3]) };
                crate::fill(dc, pill, pal.accent, pill.bottom - pill.top);
                SelectObject(dc, body_font);
                winrust_common::dwrite::draw_text(dc, label, pill, winrust_common::style::on_accent(), DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
            // close cross, drawn lines in the card's top-right corner
            let pen = CreatePen(PS_SOLID, crate::sc(2).max(1), pal.dim);
            let old_pen = SelectObject(dc, pen);
            let (cx, cy, d) = (lr.right - crate::sc(13), lr.top + crate::sc(13), crate::sc(4));
            MoveToEx(dc, cx - d, cy - d, std::ptr::null_mut());
            LineTo(dc, cx + d, cy + d);
            MoveToEx(dc, cx + d, cy - d, std::ptr::null_mut());
            LineTo(dc, cx - d, cy + d);
            SelectObject(dc, old_pen);
            DeleteObject(pen);
        }
        // per-pixel alpha: inside a card's rounded rect opaque, else gone
        for y in 0..h {
            for x in 0..w {
                let inside = rects.iter().any(|(_, r)| {
                    let lr = RECT { left: r.left - origin.0, top: r.top - origin.1, right: r.right - origin.0, bottom: r.bottom - origin.1 };
                    in_rounded(x, y, lr, rad)
                });
                let p = &mut px[(y * w + x) as usize];
                *p = if inside { 0xFF00_0000 | (*p & 0x00FF_FFFF) } else { 0 };
            }
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (dst, size, src) = (POINT { x: origin.0, y: origin.1 }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        UpdateLayeredWindow(hwnd, screen, &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::HWND_TOPMOST, 0, 0, 0, 0, windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOMOVE | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOSIZE | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE | windows_sys::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW);
        SelectObject(dc, old);
        DeleteObject(title_font);
        DeleteObject(body_font);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
}

/// Point in a rounded rect (radius `rad`), the card window's alpha mask.
fn in_rounded(x: i32, y: i32, r: RECT, rad: i32) -> bool {
    if x < r.left || x >= r.right || y < r.top || y >= r.bottom {
        return false;
    }
    let rad = rad.min((r.right - r.left) / 2).min((r.bottom - r.top) / 2).max(0);
    let cx = x.clamp(r.left + rad, r.right - rad - 1);
    let cy = y.clamp(r.top + rad, r.bottom - rad - 1);
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= rad * rad
}

/// Dictation honest state: Windows speech recognition (Win+H) only works
/// when online speech privacy was accepted; otherwise say so, never fake it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DictationState { Ready, NeedsConsent, Off }

pub fn dictation_state(enabled: bool) -> DictationState {
    if !enabled { return DictationState::Off; }
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let sub: Vec<u16> = "Software\\Microsoft\\Speech_OneCore\\Settings\\OnlineSpeechPrivacy\0".encode_utf16().collect();
    let name: Vec<u16> = "HasAccepted\0".encode_utf16().collect();
    let (mut value, mut size) = (0u32, 4u32);
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut value as *mut u32 as *mut std::ffi::c_void, &mut size) == 0 };
    if ok && value != 0 { DictationState::Ready } else { DictationState::NeedsConsent }
}

/// Start Windows dictation (Win+H) into the focused field.
/// # Safety
/// Sends synthetic keys; call on the UI thread with a text field focused.
pub unsafe fn dictation_start() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    unsafe {
        keybd_event(0x5B, 0, 0, 0); // LWIN
        keybd_event(0x48, 0, 0, 0); // H
        keybd_event(0x48, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(0x5B, 0, KEYEVENTF_KEYUP, 0);
    }
}
