//! Tepi behaviour, Group A: live glass, in-place dock magnification, and
//! dock-only notifications while the island is fully off. Pure logic only —
//! no Win32, no I/O — so every rule here is host-tested. The Win32 half
//! lives in topbar's `tepi_glass.rs`; this module decides, that one applies.
//!
//! Behaviour reference only (Tepi, MIT): nothing here is copied code, the
//! shapes below are this project's own.
//!
//! ## Why live glass is a decision, not a paint
//!
//! The existing Liquid Glass surface (`liquid.rs`) bakes a *copy* of the
//! screen behind the panel and blurs that. Content moving behind the panel
//! (a video, a dragged window, scrolling) does not move in the glass until
//! somebody calls `refresh`. A DWM acrylic/blur backdrop is the opposite:
//! DWM composites whatever is behind the window *now*, every frame, so the
//! panel is a window onto live content. The price is that the painted fill
//! over it must stay translucent — an opaque baked base (what `liquid::base`
//! produces) hides the backdrop completely and the accent becomes a halo
//! rectangle around the shape, which is exactly why `paint::bar_material`
//! forces the accent off while Liquid Glass tokens are enabled.
//!
//! So the contract for a live-glass surface is three parts, all decided
//! here: (1) which backdrop is in force ([`decide`]), (2) how translucent
//! the painted fill over it must be ([`fill_alpha`]), and (3) when to fall
//! back to a plain fill ([`MotionGate`]: while the panel itself is being
//! moved/resized the backdrop lags a frame behind the shape and smears, so
//! the surface goes plain until it settles).
//!
//! ## Capture affinity, and the black bar
//!
//! `SetWindowDisplayAffinity` has three values that matter:
//! `WDA_NONE` (0, captured normally), `WDA_MONITOR` (1, captured as a
//! **black rectangle**), and `WDA_EXCLUDEFROMCAPTURE` (0x11, left out of
//! the capture entirely — what is behind shows through, no black bar).
//! A shell panel must never sit at `WDA_MONITOR`: every screenshot and
//! screen share would show a black bar where the dock is. It must also not
//! sit permanently at `WDA_EXCLUDEFROMCAPTURE`, or the dock vanishes from
//! the user's own screenshots. Exclusion is a *transient* tool — set it,
//! `DwmFlush`, copy the screen behind the panel, restore `WDA_NONE` — which
//! is what `liquid::grab_behind` already does. [`CapturePlan`] makes that
//! sequence, and the never-black-bar invariant, explicit and testable.

/// What the user asked the panel material to be.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BackdropWant {
    /// No backdrop: the painted fill is the whole surface.
    #[default]
    Plain,
    /// DWM blur behind the window (accent state 3): soft, cheap, no
    /// saturation boost.
    Blur,
    /// DWM acrylic behind the window (accent state 4): blur plus
    /// saturation, the frosted-glass look.
    Acrylic,
}

/// What is actually in force for one frame. `Plain` covers both "asked for
/// plain" and every fallback; the caller paints an opaque fill for it and a
/// translucent one (see [`fill_alpha`]) for the other two.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backdrop {
    Plain,
    Blur,
    Acrylic,
}

impl Backdrop {
    /// The `ACCENT_STATE` for `SetWindowCompositionAttribute`
    /// (`WCA_ACCENT_POLICY`): 0 disabled, 3 blur-behind, 4 acrylic-blur-behind.
    pub fn accent_state(self) -> u32 {
        match self {
            Backdrop::Plain => 0,
            Backdrop::Blur => 3,
            Backdrop::Acrylic => 4,
        }
    }
    pub fn is_live(self) -> bool {
        self != Backdrop::Plain
    }
}

/// Everything [`decide`] is allowed to look at. The caller observes; this
/// module never asks the OS.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BackdropInputs {
    pub want: BackdropWant,
    /// DWM composition is on and the accent call exists. Off (a remote
    /// session, composition disabled) every backdrop is plain.
    pub dwm_available: bool,
    /// The user turned transparency effects off system-wide, or asked for
    /// reduced transparency. Honoured over the material choice.
    pub reduced_transparency: bool,
    /// The panel is being dragged/resized, or its backdrop is moving fast
    /// enough that a live backdrop would smear (see [`MotionGate`]).
    pub moving: bool,
}

/// The one backdrop decision. Order matters: accessibility and a missing
/// compositor beat the material choice, and the moving fallback beats it
/// too — a plain panel that tracks the pointer beats glass that lags it.
pub fn decide(i: BackdropInputs) -> Backdrop {
    if !i.dwm_available || i.reduced_transparency || i.moving {
        return Backdrop::Plain;
    }
    match i.want {
        BackdropWant::Plain => Backdrop::Plain,
        BackdropWant::Blur => Backdrop::Blur,
        BackdropWant::Acrylic => Backdrop::Acrylic,
    }
}

/// Alpha (0..=255) for the fill painted *over* a live backdrop. This is the
/// number that makes or breaks live glass: 255 hides the backdrop (the
/// baked-liquid failure mode), 0 leaves text floating on raw blur. Light
/// surfaces need less body than dark ones, where white text needs the fill
/// to darken a bright backdrop. Plain is opaque by definition.
pub fn fill_alpha(backdrop: Backdrop, light: bool) -> u8 {
    match (backdrop, light) {
        (Backdrop::Plain, _) => 255,
        (Backdrop::Acrylic, true) => 72,
        (Backdrop::Acrylic, false) => 128,
        (Backdrop::Blur, true) => 96,
        (Backdrop::Blur, false) => 150,
    }
}

/// The accent policy payload, packed the way `SetWindowCompositionAttribute`
/// wants it: an ABGR tint. Pure so the packing is tested once, here, instead
/// of re-derived at each call site (style.rs has two copies of it today).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AccentSpec {
    pub state: u32,
    pub flags: u32,
    /// ABGR: alpha in the top byte, then blue, green, red.
    pub color_abgr: u32,
}

/// Pack an accent for `backdrop` with a COLORREF tint (`0x00BBGGRR`, the
/// order GDI and the style tokens use) at `tint_alpha`.
///
/// Two guards, both learned from ghost rectangles: the tint alpha is never
/// 0 for a live backdrop (a fully transparent acrylic tint is the shape
/// that produced a pale halo with no body), and plain always packs state 0
/// with no colour, so "off" cannot leave a tinted rectangle behind.
pub fn accent_spec(backdrop: Backdrop, tint_colorref: u32, tint_alpha: u8) -> AccentSpec {
    if backdrop == Backdrop::Plain {
        return AccentSpec { state: 0, flags: 0, color_abgr: 0 };
    }
    let (r, g, b) = (tint_colorref & 255, (tint_colorref >> 8) & 255, (tint_colorref >> 16) & 255);
    let a = tint_alpha.max(1) as u32;
    // flags 2 = draw the accent over the whole window incl. borders; the
    // shape's own rim is painted over it, so no border is left unblurred.
    AccentSpec { state: backdrop.accent_state(), flags: 2, color_abgr: a << 24 | b << 16 | g << 8 | r }
}

/// Tint alpha for the DWM accent itself. Exactly one layer owns the
/// translucency: the painted fill (see [`fill_alpha`]). The accent only
/// supplies blur/saturation, so its tint is the minimum live value (1,
/// never 0: a fully transparent acrylic tint is the pale-halo shape),
/// never the fill alpha again -- passing the fill alpha here stacked a
/// second, accent-coloured tint under the white fill and washed the
/// pill out with a ghost rectangle. Plain is clean off (0).
pub fn accent_tint_alpha(backdrop: Backdrop) -> u8 {
    match backdrop {
        Backdrop::Plain => 0,
        Backdrop::Blur | Backdrop::Acrylic => 1,
    }
}

/// How often an unchanged accent is re-asserted. Other owners of the same
/// window (placement's style switch, liquid adopt/release) write the accent
/// through `style::set_glass`, which this cache cannot see: trusting the
/// cache forever left a glass fill floating over no blur after such a
/// transition stomped the accent off, and a plain surface over a live
/// accent the other way. Re-asserting the same spec once a second repairs
/// the stomp within a second without a call per frame.
pub const ACCENT_REASSERT_MS: u64 = 1000;

/// Whether the accent call must be made: the spec changed, or the last
/// assertion is old enough that another owner may have stomped it.
pub fn accent_due(last: Option<(AccentSpec, u64)>, spec: AccentSpec, now_ms: u64) -> bool {
    match last {
        Some((s, at)) => s != spec || now_ms.saturating_sub(at) >= ACCENT_REASSERT_MS,
        None => true,
    }
}

/// Who owns a bar window's DWM frame (corner preference + border colour).
/// Glass paints its own one rim inside a rounded alpha mask, so DWM must
/// add neither rounding (its clip and shadow were the second outline) nor
/// a border: `DONOTROUND` + border-none. A plain pill has no painted rim,
/// so DWM rounding is its one shape and shadow source. Everything else is
/// the DWM default. Returns `(corner, border_none)` with corner in
/// `DWMWCP_*` values (0 default, 1 do-not-round, 2 round).
pub fn dwm_frame(glass: bool, pill: bool, square: bool) -> (i32, bool) {
    if glass {
        (1, true)
    } else if pill && !square {
        (2, false)
    } else {
        (0, false)
    }
}

/// Coverage (0..=1) of pixel centre `(x, y)` by a rounded rect
/// `(left, top, right, bottom)` with corner `radius`: the pill mask the
/// bar's present step cuts its background with, so the glass fill is a
/// rounded pill and never a translucent square corner. Anti-aliased by
/// signed distance, like the liquid bake's cut corners.
pub fn pill_coverage(x: f32, y: f32, rect: [f32; 4], radius: f32) -> f32 {
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    let r = radius.clamp(0.0, (w / 2.0).min(h / 2.0));
    let (cx, cy) = (rect[0] + w / 2.0, rect[1] + h / 2.0);
    let (qx, qy) = ((x - cx).abs() - (w / 2.0 - r), (y - cy).abs() - (h / 2.0 - r));
    let (ax, ay) = (qx.max(0.0), qy.max(0.0));
    let d = (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// The window region of a floating glass pill: the rounded pill itself,
/// plus — while magnification has grown the window above the resting
/// pill — the strip the risen icons occupy. The DWM acrylic accent is
/// drawn over the whole window, not over the painted alpha mask, so
/// without this region the accent shows as a ghost rectangle around
/// the pill's corners (and over the whole grow strip at rest). The
/// grow strip is inset by half the corner radius and overlaps the
/// pill, so the union is one shape with no seam and the accent never
/// reaches the window's square corners. Rects are
/// `(left, top, right, bottom)` in client pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PillRegion {
    pub pill: [i32; 4],
    pub radius: i32,
    pub grow: Option<[i32; 4]>,
}

/// The region for a `win_w` x `win_h` window whose resting pill is
/// `pill_h` tall at its bottom, with corner `radius`. `None` for a
/// degenerate window (the caller clears the region instead).
pub fn pill_region(win_w: i32, win_h: i32, pill_h: i32, radius: i32) -> Option<PillRegion> {
    if win_w <= 0 || win_h <= 0 || pill_h <= 0 {
        return None;
    }
    let pill_h = pill_h.min(win_h);
    let top = win_h - pill_h;
    let radius = radius.clamp(0, (win_w / 2).min(pill_h / 2));
    let grow = (top > 0).then(|| {
        let inset = (radius / 2).min(win_w / 4);
        [inset, 0, win_w - inset, top + radius]
    });
    Some(PillRegion { pill: [0, top, win_w, win_h], radius, grow })
}

/// Plain-while-moving, with settle hysteresis. Feed it movement events
/// (`note_move`) and ask each frame whether the backdrop may be live.
/// Without hysteresis the surface flickers glass/plain/glass during a slow
/// drag, which reads worse than either state held steady.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MotionGate {
    /// How long after the last movement the surface stays plain.
    pub settle_ms: u64,
    last_move_ms: Option<u64>,
}

impl Default for MotionGate {
    fn default() -> MotionGate {
        MotionGate { settle_ms: 120, last_move_ms: None }
    }
}

impl MotionGate {
    pub const fn new(settle_ms: u64) -> MotionGate {
        MotionGate { settle_ms, last_move_ms: None }
    }
    /// The panel moved/resized, or the content behind it jumped.
    pub fn note_move(&mut self, now_ms: u64) {
        self.last_move_ms = Some(now_ms);
    }
    /// The panel was placed for good (drag ended, animation finished):
    /// glass may come back on the next frame, no settle wait.
    pub fn settle_now(&mut self) {
        self.last_move_ms = None;
    }
    pub fn moving(&self, now_ms: u64) -> bool {
        match self.last_move_ms {
            None => false,
            Some(t) => now_ms.saturating_sub(t) < self.settle_ms,
        }
    }
}

// ---------------------------------------------------------------- capture

/// `SetWindowDisplayAffinity` values. Named so no call site passes a bare
/// `1` and paints a black bar into every screenshot.
pub mod affinity {
    /// Captured normally. The resting state of every shell surface.
    pub const NONE: u32 = 0;
    /// Captured as a black rectangle. **Never** for a shell panel.
    pub const MONITOR_BLACK_BAR: u32 = 1;
    /// Left out of captures; what is behind shows. Transient use only.
    pub const EXCLUDE_FROM_CAPTURE: u32 = 0x11;
}

/// The affinity a panel rests at. Always [`affinity::NONE`]: the dock is
/// part of the user's screen and belongs in their screenshots.
pub fn resting_affinity() -> u32 {
    affinity::NONE
}

/// A transient exclusion, as an ordered plan the Win32 side executes:
/// set exclude, flush DWM so the exclusion is composited, copy, restore.
/// Restoring is part of the plan, not a courtesy — a leaked exclusion makes
/// the panel invisible to capture until restart, and a leaked
/// `MONITOR_BLACK_BAR` is the black-bar bug.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CapturePlan {
    pub set_to: u32,
    pub flush_before_copy: bool,
    pub restore_to: u32,
}

pub fn capture_plan() -> CapturePlan {
    CapturePlan { set_to: affinity::EXCLUDE_FROM_CAPTURE, flush_before_copy: true, restore_to: affinity::NONE }
}

/// Is `value` one a shell panel may ever be left at? Only `NONE` rests;
/// `EXCLUDE_FROM_CAPTURE` is legal only inside a [`CapturePlan`], and
/// `MONITOR_BLACK_BAR` is never legal.
pub fn affinity_may_rest(value: u32) -> bool {
    value == affinity::NONE
}

// ------------------------------------------------- in-place magnification

/// One dock cell at rest. Centres and widths are inputs and never outputs:
/// in-place magnification grows the *icon* inside its cell's column, so
/// neighbours, hit targets and the window itself do not move. (The current
/// wave in mac.rs widens cells and the window — neighbours slide aside.
/// That is a different, also-valid dock feel; this is the no-layout-shift
/// one, and the two must not be mixed in one row.)
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DockCell {
    /// Resting centre x. Invariant: the magnified icon keeps it exactly.
    pub cx: f32,
    /// Cell width (the hit target). Never changes under magnification.
    pub cell_w: f32,
    /// Icon size at rest.
    pub icon: f32,
    /// Baseline y the icon sits on (its bottom edge at rest). The icon
    /// grows upward from here; the baseline never moves.
    pub baseline_y: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MagnifyParams {
    /// Peak scale under the pointer (1.0 = off). Clamped to 1.0..=2.5.
    pub max_scale: f32,
    /// Pointer influence radius in px; cosine falloff to 1.0 at the edge.
    pub radius_px: f32,
    /// Clear space kept between neighbouring magnified icons before the
    /// overlap allowance below is spent.
    pub min_gap_px: f32,
    /// How far a magnified icon may grow over its neighbours' columns.
    /// Overlap is not layout shift — centres, cells and hit targets stay
    /// put, the painter just draws larger icons last — and without some
    /// allowance a normal dock's pitch caps growth at a barely-visible
    /// ~1.3x. Bounded, so a crowded dock still cannot swallow its row.
    pub overlap_px: f32,
    /// Room above the resting icon top the growth may use (the window's
    /// extra height, or the gap to whatever sits above the dock). Growth
    /// past it is capped, not clipped mid-icon.
    pub headroom_px: f32,
}

impl Default for MagnifyParams {
    fn default() -> MagnifyParams {
        MagnifyParams { max_scale: 1.6, radius_px: 90.0, min_gap_px: 4.0, overlap_px: 12.0, headroom_px: 48.0 }
    }
}

/// Where one icon is drawn this frame. `cx` and `bottom` equal the resting
/// cell's, always — that is the whole point, and the tests pin it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct IconRect {
    pub cx: f32,
    pub size: f32,
    pub scale: f32,
    pub left: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Cosine falloff scale for an icon centre `distance_px` from the pointer:
/// `max_scale` under the pointer, easing to exactly 1.0 at `radius_px`.
/// (Same family as `personal::dock_scale`; kept local so this module's
/// caps and falloff are tested together.)
pub fn magnify_scale(distance_px: f32, max_scale: f32, radius_px: f32) -> f32 {
    let max_scale = max_scale.clamp(1.0, 2.5);
    if radius_px <= 0.0 || distance_px.abs() >= radius_px || max_scale <= 1.0 {
        return 1.0;
    }
    let t = distance_px.abs() / radius_px;
    1.0 + (max_scale - 1.0) * 0.5 * (1.0 + (t * std::f32::consts::PI).cos())
}

/// Magnified icon rects for a row, in place. `pointer_x` is in the same
/// coordinates as the cells' centres; `None` (pointer away) or a strength
/// of 0 returns every icon at rest. `strength` 0..=1 is the enter/leave
/// glide the caller damps; geometry here is a pure function of it.
///
/// Caps, in order: the requested scale, then headroom (the icon may not
/// grow past the room above it), then pitch — an icon may not widen into
/// its neighbour's column past `min_gap_px`. Pitch is measured from the
/// nearer neighbour centre (or the cell width at the row's ends), so a
/// crowded dock magnifies less instead of overlapping.
pub fn magnify_row(cells: &[DockCell], pointer_x: Option<f32>, strength: f32, p: MagnifyParams) -> Vec<IconRect> {
    let strength = strength.clamp(0.0, 1.0);
    cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let icon = c.icon.max(1.0);
            let want = match pointer_x {
                Some(px) if strength > 0.0 => 1.0 + (magnify_scale(px - c.cx, p.max_scale, p.radius_px) - 1.0) * strength,
                _ => 1.0,
            };
            // pitch cap: half the distance to each neighbour, minus the gap
            let half_pitch = |j: Option<&DockCell>| j.map_or(c.cell_w / 2.0, |n| (n.cx - c.cx).abs() / 2.0);
            let room_x = half_pitch(cells.get(i.wrapping_sub(1)).filter(|_| i > 0)).min(half_pitch(cells.get(i + 1)));
            let cap_x = ((room_x - p.min_gap_px.max(0.0) / 2.0 + p.overlap_px.max(0.0) / 2.0) * 2.0 / icon).max(1.0);
            let cap_y = ((icon + p.headroom_px.max(0.0)) / icon).max(1.0);
            let scale = want.min(cap_x).min(cap_y).max(1.0);
            let size = icon * scale;
            IconRect { cx: c.cx, size, scale, left: c.cx - size / 2.0, top: c.baseline_y - size, bottom: c.baseline_y }
        })
        .collect()
}

/// Extra height above the resting icon tops a row needs at full strength,
/// so the caller can size the window's headroom once instead of per frame.
/// With in-place magnification the window never resizes under the pointer:
/// this room is reserved up front (transparent), or the cap in
/// [`magnify_row`] simply limits growth to the room that exists.
pub fn headroom_needed(cells: &[DockCell], p: MagnifyParams) -> f32 {
    cells.iter().map(|c| c.icon.max(1.0) * (p.max_scale.clamp(1.0, 2.5) - 1.0)).fold(0.0, f32::max)
}

// ------------------------------------------- island off: dock notifications

/// Config keys (personal.txt, `key=value`). The island's existing on/off is
/// the `topbar-island.txt` opt file; these keys add the dock-only route so
/// turning the island fully off does not silently swallow notifications.
pub mod keys {
    /// `1`/`0`: the island exists at all. `0` = fully off: no window, no
    /// timer, no activity polling (the state island.rs already honours via
    /// `Opt::Island`; this key mirrors it for the personal.txt surface).
    pub const ISLAND_ENABLED: &str = "island-enabled";
    /// `auto` (default: dock route only while the island is off), `on`
    /// (always above the dock), `off` (never; notifications stay in the
    /// bell/history only).
    pub const DOCK_NOTIFICATIONS: &str = "dock-notifications";
    /// Most cards stacked above the dock at once (1..=5, default 3).
    pub const DOCK_NOTIF_MAX: &str = "dock-notif-max";
    /// How long a card stays, ms (2000..=30000, default 6000).
    pub const DOCK_NOTIF_DWELL_MS: &str = "dock-notif-dwell-ms";
    /// `1`/`0`: show the image thumbnail on image notifications (the
    /// image-send flow: a sent/received picture previews in its card).
    pub const DOCK_NOTIF_IMAGE: &str = "dock-notif-image";
    /// `acrylic`/`blur`/`plain`: the dock cards' (and panel's) backdrop.
    pub const BACKDROP: &str = "tepi-backdrop";
    /// `1`/`0`: in-place dock magnification (no layout shift).
    pub const MAGNIFY_IN_PLACE: &str = "dock-magnify-in-place";
    /// `clear`/`balanced`/`dense`: glass clarity level.
    pub const CLARITY: &str = "tepi-clarity";
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DockNotifMode {
    /// Above the dock only while the island is off. The default: exactly
    /// one surface ever shows a notification.
    #[default]
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TepiConfig {
    pub island_enabled: bool,
    pub dock_notifications: DockNotifMode,
    pub dock_notif_max: usize,
    pub dock_notif_dwell_ms: u64,
    pub dock_notif_image: bool,
    pub backdrop: BackdropWant,
    pub magnify_in_place: bool,
    pub clarity: Clarity,
}

impl Default for TepiConfig {
    fn default() -> TepiConfig {
        TepiConfig {
            island_enabled: true,
            dock_notifications: DockNotifMode::Auto,
            dock_notif_max: 3,
            dock_notif_dwell_ms: 6000,
            dock_notif_image: true,
            backdrop: BackdropWant::Acrylic,
            magnify_in_place: false,
            clarity: Clarity::Balanced,
        }
    }
}

/// Parse the Tepi keys out of a personal.txt body. Unknown keys and bad
/// values are ignored (defaults stand), matching hud.rs's parser contract:
/// a hand-edited file must never break the shell. Pure.
pub fn parse_config(text: &str) -> TepiConfig {
    let mut cfg = TepiConfig::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().to_ascii_lowercase());
        match k {
            keys::ISLAND_ENABLED => cfg.island_enabled = v != "0",
            keys::DOCK_NOTIFICATIONS => {
                cfg.dock_notifications = match v.as_str() {
                    "on" | "1" => DockNotifMode::On,
                    "off" | "0" => DockNotifMode::Off,
                    _ => DockNotifMode::Auto,
                }
            }
            keys::DOCK_NOTIF_MAX => {
                if let Ok(n) = v.parse::<usize>() {
                    cfg.dock_notif_max = n.clamp(1, 5);
                }
            }
            keys::DOCK_NOTIF_DWELL_MS => {
                if let Ok(n) = v.parse::<u64>() {
                    cfg.dock_notif_dwell_ms = n.clamp(2000, 30_000);
                }
            }
            keys::DOCK_NOTIF_IMAGE => cfg.dock_notif_image = v != "0",
            keys::BACKDROP => {
                cfg.backdrop = match v.as_str() {
                    "blur" => BackdropWant::Blur,
                    "plain" | "off" => BackdropWant::Plain,
                    _ => BackdropWant::Acrylic,
                }
            }
            keys::MAGNIFY_IN_PLACE => cfg.magnify_in_place = v == "1",
            keys::CLARITY => {
                cfg.clarity = match v.as_str() {
                    "clear" => Clarity::Clear,
                    "dense" => Clarity::Dense,
                    _ => Clarity::Balanced,
                }
            }
            _ => {}
        }
    }
    cfg
}

/// Where a notification is shown. Exactly one route per notification: the
/// island and the dock never both flash the same event.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotifRoute {
    Island,
    /// A card stacked above the dock.
    DockAbove,
    /// No flash anywhere; history/bell only.
    Quiet,
}

pub fn route(cfg: &TepiConfig) -> NotifRoute {
    match cfg.dock_notifications {
        DockNotifMode::On => NotifRoute::DockAbove,
        DockNotifMode::Off => {
            if cfg.island_enabled { NotifRoute::Island } else { NotifRoute::Quiet }
        }
        DockNotifMode::Auto => {
            if cfg.island_enabled { NotifRoute::Island } else { NotifRoute::DockAbove }
        }
    }
}

/// What a dock card is about. `Image` is the image-send flow: a picture
/// sent or received, previewed in the card when thumbnails are on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotifKind {
    Text,
    Image,
    /// A change the user just made (volume, brightness): short-lived, and
    /// it replaces its own previous card instead of stacking.
    Hud,
}

/// The one primary action a banner/card offers (Selesai, Batal, Buka…):
/// exactly one, always visible, high contrast. Secondary actions belong
/// in the opened app, not competing on the card.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PrimaryAction {
    pub label: String,
    /// Caller-defined verb id (e.g. "done", "cancel", "open").
    pub verb: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DockNotif {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    pub kind: NotifKind,
    /// Higher shows first (above lower cards) and survives the cap.
    pub priority: u8,
    pub born_ms: u64,
    pub ttl_ms: u64,
    /// Coalesced repeats ("3 messages from …"), 1 = single.
    pub count: u32,
    /// The banner's one primary action, if it has one.
    pub action: Option<PrimaryAction>,
}

impl DockNotif {
    pub fn alive(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.born_ms) < self.ttl_ms
    }
    /// Card height in logical px. An image card is taller only when its
    /// thumbnail will actually be drawn.
    pub fn height(&self, image_thumbs: bool) -> f32 {
        match self.kind {
            NotifKind::Image if image_thumbs => 96.0,
            NotifKind::Hud => 44.0,
            _ => 64.0,
        }
    }
}

/// The stack above the dock: bounded, coalescing, expiring. Pure model —
/// the caller owns the window and the pixels.
#[derive(Clone, Debug, Default)]
pub struct DockNotifStack {
    items: Vec<DockNotif>,
    next_id: u64,
}

impl DockNotifStack {
    pub const fn new() -> DockNotifStack {
        DockNotifStack { items: Vec::new(), next_id: 0 }
    }

    /// Push a notification. A repeat from the same app with the same title
    /// inside its lifetime coalesces into the existing card (count + 1,
    /// lifetime renewed) instead of stacking a twin; a HUD card replaces
    /// the previous HUD card outright. Returns the card's id.
    pub fn push(&mut self, mut n: DockNotif, now_ms: u64) -> u64 {
        if n.kind == NotifKind::Hud {
            self.items.retain(|i| i.kind != NotifKind::Hud);
        } else if let Some(old) = self.items.iter_mut().find(|i| i.kind == n.kind && i.app == n.app && i.title == n.title && i.alive(now_ms)) {
            old.count += 1;
            old.body = n.body;
            old.born_ms = now_ms;
            old.ttl_ms = old.ttl_ms.max(n.ttl_ms);
            old.priority = old.priority.max(n.priority);
            return old.id;
        }
        self.next_id += 1;
        n.id = self.next_id;
        n.born_ms = now_ms;
        n.count = n.count.max(1);
        let id = n.id;
        self.items.push(n);
        id
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|i| i.id != id);
    }

    /// Hold every live card's clock while the pointer rests on the stack:
    /// a card being read must not expire under the cursor. Shifting
    /// `born_ms` forward by the held span keeps `alive` the one rule.
    pub fn hold(&mut self, now_ms: u64, held_ms: u64) {
        for i in &mut self.items {
            if i.alive(now_ms) {
                i.born_ms = i.born_ms.saturating_add(held_ms).min(now_ms);
            }
        }
    }

    /// The cards to draw now, top card first: alive, highest priority
    /// first, newest first within a priority, capped at `max`. Expired
    /// cards are dropped from the model, not just hidden.
    pub fn visible(&mut self, now_ms: u64, max: usize) -> Vec<DockNotif> {
        self.items.retain(|i| i.alive(now_ms));
        let mut out = self.items.clone();
        out.sort_by(|a, b| b.priority.cmp(&a.priority).then(b.born_ms.cmp(&a.born_ms)).then(b.id.cmp(&a.id)));
        out.truncate(max.clamp(1, 5));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One card's rectangle (logical px, screen coordinates).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CardRect {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Lay the visible cards out above the dock: centred on the dock, stacked
/// upward with `gap` between, the first (highest priority) card nearest the
/// dock so the eye lands on it first, clamped inside the screen. The dock
/// itself never moves to make room — cards float over whatever is behind.
pub fn layout_cards(cards: &[DockNotif], dock_cx: f32, dock_top: f32, screen_w: f32, gap: f32, image_thumbs: bool) -> Vec<CardRect> {
    let w = 340.0f32.min((screen_w - 16.0).max(160.0));
    let x = (dock_cx - w / 2.0).clamp(8.0, (screen_w - w - 8.0).max(8.0));
    let mut bottom = dock_top - gap.max(0.0);
    cards
        .iter()
        .map(|c| {
            let h = c.height(image_thumbs);
            let y = bottom - h;
            bottom = y - gap.max(0.0);
            CardRect { id: c.id, x, y, w, h }
        })
        .collect()
}

// ------------------------------------------------------------- motion feel

/// A 2D morph spring for the island/card shape: position and size each
/// carry velocity, retargeting preserves velocity (a morph interrupted
/// mid-flight continues from where it is, at the speed it had — never a
/// restart, never a jump). Sub-stepped so a late frame cannot blow it up.
/// Stiffness/damping match the island's existing spring family (k=700,
/// d=48: about a quarter second, a hint of overshoot).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Morph {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    vx: f32,
    vy: f32,
    vw: f32,
    vh: f32,
    tx: f32,
    ty: f32,
    tw: f32,
    th: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Morph {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Morph {
        Morph { x, y, w, h, vx: 0.0, vy: 0.0, vw: 0.0, vh: 0.0, tx: x, ty: y, tw: w, th: h, stiffness: 700.0, damping: 48.0 }
    }
    /// Aim at a new shape. Velocity is kept: that is what makes chained
    /// morphs (nub → compact → expanded → compact) read as one motion.
    pub fn retarget(&mut self, x: f32, y: f32, w: f32, h: f32) {
        (self.tx, self.ty, self.tw, self.th) = (x, y, w.max(1.0), h.max(1.0));
    }
    /// Reduced motion / instant setting: land now, no travel.
    pub fn snap(&mut self) {
        (self.x, self.y, self.w, self.h) = (self.tx, self.ty, self.tw, self.th);
        (self.vx, self.vy, self.vw, self.vh) = (0.0, 0.0, 0.0, 0.0);
    }
    pub fn step(&mut self, dt_s: f32) {
        let mut left = dt_s.clamp(0.0, 0.1);
        while left > 0.0 {
            let dt = left.min(1.0 / 240.0);
            left -= dt;
            for (pos, vel, to) in [(&mut self.x, &mut self.vx, self.tx), (&mut self.y, &mut self.vy, self.ty), (&mut self.w, &mut self.vw, self.tw), (&mut self.h, &mut self.vh, self.th)] {
                let acc = self.stiffness * (to - *pos) - self.damping * *vel;
                *vel += acc * dt;
                *pos += *vel * dt;
            }
        }
        self.w = self.w.max(1.0);
        self.h = self.h.max(1.0);
        if self.settled() {
            self.snap();
        }
    }
    pub fn settled(&self) -> bool {
        let near = |a: f32, b: f32, v: f32| (a - b).abs() < 0.25 && v.abs() < 4.0;
        near(self.x, self.tx, self.vx) && near(self.y, self.ty, self.vy) && near(self.w, self.tw, self.vw) && near(self.h, self.th, self.vh)
    }
    /// 0..=1 how far the shape is from its target, for content crossfades:
    /// content swaps while the shape is still travelling, not after it lands.
    pub fn travel(&self) -> f32 {
        let d = ((self.tx - self.x).powi(2) + (self.ty - self.y).powi(2) + (self.tw - self.w).powi(2) + (self.th - self.h).powi(2)).sqrt();
        (d / 120.0).clamp(0.0, 1.0)
    }
}

/// Content transition inside a morphing shape: outgoing content fades and
/// sinks slightly, incoming fades in rising, rows stagger. `t` is 0..=1
/// transition progress. Returns (out_alpha, in_alpha, in_rise_px).
pub fn content_transition(t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let ease = t * t * (3.0 - 2.0 * t); // smoothstep: no linear pop at either end
    ((1.0 - ease * 1.6).clamp(0.0, 1.0), ((ease - 0.25) / 0.75).clamp(0.0, 1.0), (1.0 - ease) * 6.0)
}

/// Per-row stagger: row `i` of `n` starts its fade a beat after the row
/// above. Returns that row's local 0..=1 progress for transition `t`.
pub fn row_progress(t: f32, i: usize, n: usize) -> f32 {
    if n <= 1 {
        return t.clamp(0.0, 1.0);
    }
    let start = 0.35 * i as f32 / (n - 1) as f32;
    ((t - start) / (1.0 - start)).clamp(0.0, 1.0)
}

/// The island being *alive* without being busy: a barely-there breathing
/// of the activity glyph while something is genuinely live (music playing,
/// a transfer running). Amplitude is capped tiny and it is exactly 1.0
/// when nothing is live or reduced motion is on — a resting island is
/// still, not pulsing for attention.
pub fn alive_pulse(now_ms: u64, live: bool, reduced_motion: bool) -> f32 {
    if !live || reduced_motion {
        return 1.0;
    }
    let phase = (now_ms % 2400) as f32 / 2400.0;
    1.0 + 0.04 * (phase * std::f32::consts::TAU).sin()
}

/// Image-send flow states (pick → send → sent/failed), as a guard so the
/// card, the island tab and any future surface agree on legal moves: a
/// failed send may retry, a sent one may not un-send, progress only moves
/// forward within a send.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ImageSend {
    #[default]
    Idle,
    Picking,
    Sending { pct: u8 },
    Sent,
    Failed,
}

impl ImageSend {
    pub fn next(self, to: ImageSend) -> Option<ImageSend> {
        use ImageSend::*;
        match (self, to) {
            (Idle, Picking) | (Picking, Idle) | (Picking, Sending { .. }) => Some(to),
            (Sending { pct }, Sending { pct: next }) if next >= pct => Some(to),
            (Sending { .. }, Sent) | (Sending { .. }, Failed) => Some(to),
            (Failed, Sending { .. }) | (Failed, Idle) | (Sent, Idle) => Some(to),
            _ => None,
        }
    }
}


// ------------------------------------------- study gaps 1/2/3/9/10, applied
//
// From STUDI-TEPI-UI.md (behaviour study, own implementation): compositor
// glass with three clarity levels and no redraw at idle (gap 1), dock
// dots/tooltip (gap 2), island-off dock cards (gap 3, above), the Mini
// eyes sliver (gap 9), hierarchical cards + banner primary action
// (gap 10), plus the progress light along the shape's edge.

/// Glass clarity, three levels (clear / balanced / dense). Clarity moves
/// the painted fill alpha only; the backdrop itself is DWM's either way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Clarity {
    Clear,
    #[default]
    Balanced,
    Dense,
}

/// Fill alpha for a backdrop at a clarity level. Invariants: never opaque
/// over a live backdrop at any level, clear < balanced < dense, dark
/// surfaces carry more body than light ones at the same level.
pub fn fill_alpha_clarity(backdrop: Backdrop, clarity: Clarity, light: bool) -> u8 {
    if backdrop == Backdrop::Plain {
        return 255;
    }
    let base = fill_alpha(backdrop, light) as i32;
    let delta = match clarity {
        Clarity::Clear => -28,
        Clarity::Balanced => 0,
        Clarity::Dense => 44,
    };
    (base + delta).clamp(28, 220) as u8
}

/// Cursor shine: where the rim highlight sits and how strong, from the
/// pointer's position over the shape. Pure; the painter draws one soft
/// radial/linear highlight at (x, 0) along the top rim. Away = no shine.
pub fn shine(pointer: Option<(f32, f32)>, w: f32, h: f32) -> Option<(f32, f32)> {
    let (px, py) = pointer?;
    if w <= 0.0 || h <= 0.0 || px < -w * 0.25 || px > w * 1.25 || py < -h || py > h * 2.0 {
        return None;
    }
    let edge = 1.0 - (py.abs() / h).clamp(0.0, 1.0) * 0.6;
    Some((px.clamp(0.0, w), 0.35 * edge))
}

/// Idle = no redraw (gap 1's performance rule). The painter builds a
/// cheap signature of everything that would change pixels; a frame is
/// drawn only when it differs. A settled morph, a still backdrop and no
/// content change produce the same signature forever, so the surface
/// costs nothing at rest — and a live backdrop needs no redraw anyway,
/// DWM recomposites it under the unchanged fill.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FrameSignature {
    pub backdrop: u8,
    pub w: i32,
    pub h: i32,
    pub content_rev: u64,
    /// Quantised morph position/size (whole px): sub-pixel spring tail
    /// does not force frames once the shape reads as settled.
    pub shape_px: [i32; 4],
    pub pointer_bucket: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RedrawGate {
    last: Option<FrameSignature>,
}

impl RedrawGate {
    /// True when this frame must be painted. Records the signature.
    pub fn needs_redraw(&mut self, sig: FrameSignature) -> bool {
        let draw = self.last != Some(sig);
        self.last = Some(sig);
        draw
    }
    /// Force the next frame (theme change, wake, resize).
    pub fn invalidate(&mut self) {
        self.last = None;
    }
}

/// Running-window dots under a dock icon: one per window, at most three
/// (gap 2). Returns (centre x, radius, alpha) per dot; the focused
/// window's dot is the bright one. More than three windows still reads
/// as three — count past that is the preview's job, not the dots'.
pub fn window_dots(windows: usize, any_focused: bool, cx: f32, unit: f32) -> Vec<(f32, f32, f32)> {
    let n = windows.min(3);
    let u = unit.max(0.5);
    let (r, step) = (2.0 * u, 7.0 * u);
    let x0 = cx - step * (n.saturating_sub(1)) as f32 / 2.0;
    (0..n)
        .map(|i| {
            let alpha = if any_focused && i == 0 { 0.95 } else if windows > 0 { 0.55 } else { 0.0 };
            (x0 + step * i as f32, r, alpha)
        })
        .collect()
}

/// The dock tooltip pill: name plus state ("Terminal · Terbuka"), one
/// pill centred over the icon, clamped to the screen, sitting above the
/// magnified icon's top so growth never covers it. Width is estimated
/// from a caller-measured average glyph width — layout only, no text
/// measurement here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TooltipPill {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn tooltip_pill(text_chars: usize, glyph_w: f32, icon_cx: f32, icon_top: f32, screen_w: f32, unit: f32) -> TooltipPill {
    let u = unit.max(0.5);
    let w = (text_chars as f32 * glyph_w.max(1.0) + 28.0 * u).clamp(48.0 * u, (screen_w - 16.0).max(48.0 * u));
    let h = 28.0 * u;
    TooltipPill {
        x: (icon_cx - w / 2.0).clamp(8.0, (screen_w - w - 8.0).max(8.0)),
        y: icon_top - h - 10.0 * u,
        w,
        h,
    }
}

/// Inside one dock card: avatar circle, text column, and the one primary
/// action pill at the right (gap 10). Rects are (x, y, w, h) logical px.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CardParts {
    pub avatar: [f32; 4],
    pub text_x: f32,
    pub text_w: f32,
    pub action: Option<[f32; 4]>,
}

pub fn card_parts(card: CardRect, has_action: bool, action_chars: usize, glyph_w: f32) -> CardParts {
    let pad = 12.0;
    let avatar_d = (card.h - 2.0 * pad).clamp(24.0, 44.0);
    let avatar = [card.x + pad, card.y + (card.h - avatar_d) / 2.0, avatar_d, avatar_d];
    let action_w = if has_action { (action_chars as f32 * glyph_w.max(1.0) + 28.0).clamp(64.0, card.w * 0.4) } else { 0.0 };
    let action = has_action.then(|| [card.x + card.w - pad - action_w, card.y + (card.h - 32.0) / 2.0, action_w, 32.0]);
    let text_x = avatar[0] + avatar_d + 10.0;
    let text_right = card.x + card.w - pad - if has_action { action_w + 10.0 } else { 0.0 };
    CardParts { avatar, text_x, text_w: (text_right - text_x).max(40.0), action }
}

/// What a click on a dock card means. The close corner and the primary
/// action pill are their own zones; the body opens the source (the same
/// verb as the pill, so the whole card is one big honest target) and a
/// right click anywhere dismisses without opening.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardHit {
    Open,
    Dismiss,
    Miss,
}

/// Hit-test one card (logical px, same space as [`layout_cards`]).
/// `action_chars` sizes the pill exactly as the painter drew it.
pub fn card_hit(card: CardRect, has_action: bool, action_chars: usize, glyph_w: f32, x: f32, y: f32, right_click: bool) -> CardHit {
    if x < card.x || x >= card.x + card.w || y < card.y || y >= card.y + card.h {
        return CardHit::Miss;
    }
    if right_click {
        return CardHit::Dismiss;
    }
    // close corner: a 26x26 target at the top right, drawn as a vector cross
    if x >= card.x + card.w - 26.0 && y < card.y + 26.0 {
        return CardHit::Dismiss;
    }
    let _ = card_parts(card, has_action, action_chars, glyph_w); // pill geometry shared with the painter
    CardHit::Open
}

/// QR receive (phone -> PC over the island's LAN session) as one state
/// machine, so the compact pill, the activity strip and the Tools tab
/// card all say the same thing: progress while bytes land, the received
/// image's thumbnail once saved, cancel while it runs, resend (the phone
/// form again / a fresh session) after a cancel or a refusal.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ReceiveState {
    #[default]
    Idle,
    Receiving { pct: u8 },
    Done,
    Cancelled,
    Failed,
}

impl ReceiveState {
    /// Legal moves; progress never runs backwards inside one upload, a
    /// finished receive may start the next one (resend), and cancel only
    /// exists while bytes are actually landing.
    pub fn next(self, to: ReceiveState) -> Option<ReceiveState> {
        use ReceiveState::*;
        match (self, to) {
            (Idle, Receiving { .. }) => Some(to),
            (Receiving { pct }, Receiving { pct: next }) if next >= pct => Some(to),
            (Receiving { .. }, Done) | (Receiving { .. }, Cancelled) | (Receiving { .. }, Failed) => Some(to),
            (Done | Cancelled | Failed, Receiving { .. }) | (Done | Cancelled | Failed, Idle) => Some(to),
            _ => None,
        }
    }
    pub fn pct(self) -> Option<u8> {
        match self {
            ReceiveState::Receiving { pct } => Some(pct.min(100)),
            ReceiveState::Done => Some(100),
            _ => None,
        }
    }
    /// The one primary verb the card offers in this state.
    pub fn verb(self) -> Option<&'static str> {
        match self {
            ReceiveState::Receiving { .. } => Some("cancel"),
            ReceiveState::Done => Some("open"),
            ReceiveState::Cancelled | ReceiveState::Failed => Some("resend"),
            ReceiveState::Idle => None,
        }
    }
    /// How long the island keeps showing the state after it last changed:
    /// receiving until it ends, a done image long enough to notice and
    /// open, a cancel/refusal only briefly. `age_ms` since the change.
    pub fn shows(self, age_ms: u64) -> bool {
        match self {
            ReceiveState::Idle => false,
            ReceiveState::Receiving { .. } => true,
            ReceiveState::Done => age_ms < 60_000,
            ReceiveState::Cancelled | ReceiveState::Failed => age_ms < 15_000,
        }
    }
    /// Only a saved image has a thumbnail; a partial upload never previews
    /// bytes that may still be refused.
    pub fn has_thumb(self) -> bool {
        self == ReceiveState::Done
    }
}

/// The island's shapes: one form morphing between them (never a separate
/// popup window). Target sizes in logical px; the spring ([`Morph`])
/// travels between them keeping its velocity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IslandShape {
    /// Mini sliver: eyes + date/time, click-through.
    Mini,
    /// Resting pill.
    Pill,
    /// A live activity, briefly.
    Compact,
    /// Hover/click panel.
    Panel,
}

impl IslandShape {
    pub fn target_size(self, content_w: f32) -> (f32, f32) {
        match self {
            IslandShape::Mini => (168.0, 28.0),
            IslandShape::Pill => (196.0, 36.0),
            IslandShape::Compact => (content_w.clamp(220.0, 340.0), 44.0),
            IslandShape::Panel => (content_w.clamp(340.0, 460.0), 320.0),
        }
    }
    /// Mini and the resting pill never take a click; the panel does.
    /// (Hover expansion is the edge-dwell's decision, not a click's.)
    pub fn click_through(self) -> bool {
        matches!(self, IslandShape::Mini | IslandShape::Pill | IslandShape::Compact)
    }
}

/// The Mini eyes (gap 9): state, not decoration. Two eyes that blink on
/// a calm schedule, glance toward the cursor, and bounce faintly with
/// the music's beat; expression follows what the island is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EyeMood {
    #[default]
    Idle,
    Music,
    Alert,
    Sleepy,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Eyes {
    /// 0 closed .. 1 open, per eye (a wink/alert may differ).
    pub openness: [f32; 2],
    /// Gaze offset in px, clamped small: eyes glance, they don't stare
    /// across the screen.
    pub gaze: (f32, f32),
    /// Vertical bounce from the music beat, px (0 without music).
    pub bounce_y: f32,
}

/// Blink schedule: open most of a ~4.2 s cycle, closed for ~140 ms with
/// smooth lids. Deterministic in `now_ms` so frames agree and tests pin
/// it; `seed` desynchronises surfaces.
pub fn blink_openness(now_ms: u64, seed: u64) -> f32 {
    let cycle = 4200u64;
    let t = (now_ms.wrapping_add(seed.wrapping_mul(977)) % cycle) as f32;
    let (close_at, closed_ms) = (cycle as f32 - 220.0, 140.0);
    if t < close_at {
        1.0
    } else if t < close_at + 40.0 {
        1.0 - (t - close_at) / 40.0
    } else if t < close_at + 40.0 + closed_ms {
        0.0
    } else {
        ((t - close_at - 40.0 - closed_ms) / 40.0).clamp(0.0, 1.0)
    }
}

/// Eyes for one frame. `cursor` is relative to the sliver centre;
/// `beat_phase` is 0..1 within the current beat when music plays.
pub fn eyes(now_ms: u64, mood: EyeMood, cursor: Option<(f32, f32)>, beat_phase: Option<f32>, reduced_motion: bool) -> Eyes {
    let base = match mood {
        EyeMood::Sleepy => 0.25,
        EyeMood::Alert => 1.0,
        _ => blink_openness(now_ms, 1),
    };
    let openness = match mood {
        EyeMood::Music => [base, base * 0.85], // a hint of a happy squint
        _ => [base, base],
    };
    let gaze = match (cursor, reduced_motion) {
        (Some((dx, dy)), false) => ((dx / 90.0).clamp(-3.0, 3.0), (dy / 90.0).clamp(-1.5, 1.5)),
        _ => (0.0, 0.0),
    };
    let bounce_y = match (mood, beat_phase, reduced_motion) {
        (EyeMood::Music, Some(ph), false) => -1.6 * (ph.clamp(0.0, 1.0) * std::f32::consts::PI).sin(),
        _ => 0.0,
    };
    Eyes { openness, gaze, bounce_y }
}

/// Progress as light along the shape's edge (timer, download, charge):
/// polyline points along the rounded-rect perimeter from the top centre,
/// clockwise, covering `pct` of the perimeter. The painter strokes it
/// with a glow; there is no separate bar inside.
pub fn progress_edge(x: f32, y: f32, w: f32, h: f32, radius: f32, pct: f32) -> Vec<(f32, f32)> {
    let pct = pct.clamp(0.0, 1.0);
    if pct <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    // Sample the full perimeter densely, then cut at pct of its length.
    let mut full: Vec<(f32, f32)> = Vec::new();
    let corner = |cx: f32, cy: f32, from: f32, full: &mut Vec<(f32, f32)>| {
        for i in 0..=8 {
            let a = from + (i as f32 / 8.0) * std::f32::consts::FRAC_PI_2;
            full.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    };
    full.push((x + w / 2.0, y));
    full.push((x + w - r, y));
    corner(x + w - r, y + r, -std::f32::consts::FRAC_PI_2, &mut full);
    full.push((x + w, y + h - r));
    corner(x + w - r, y + h - r, 0.0, &mut full);
    full.push((x + r, y + h));
    corner(x + r, y + h - r, std::f32::consts::FRAC_PI_2, &mut full);
    full.push((x, y + r));
    corner(x + r, y + r, std::f32::consts::PI, &mut full);
    full.push((x + w / 2.0, y));
    let seg = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let total: f32 = full.windows(2).map(|s| seg(s[0], s[1])).sum();
    let mut left = total * pct;
    let mut out = vec![full[0]];
    for s in full.windows(2) {
        let d = seg(s[0], s[1]);
        if d <= left {
            out.push(s[1]);
            left -= d;
        } else {
            if d > 0.0 {
                let t = left / d;
                out.push((s[0].0 + (s[1].0 - s[0].0) * t, s[0].1 + (s[1].1 - s[0].1) * t));
            }
            break;
        }
    }
    out
}

/// Hierarchical panel cards (gap 10): size follows importance, not a
/// uniform grid. Hero spans the panel, halves pair up, rows span.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardTier {
    Hero,
    Half,
    Row,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PanelCard {
    pub tier: CardTier,
    pub height: f32,
}

/// Pack panel cards top-down. Returns (x, y, w, h) per card in panel
/// coordinates. A lone half (odd count) spans full width rather than
/// leaving a hole; halves pair in input order.
pub fn layout_panel_cards(cards: &[PanelCard], panel_w: f32, pad: f32, gap: f32) -> Vec<[f32; 4]> {
    let inner = (panel_w - 2.0 * pad).max(80.0);
    let half_w = (inner - gap) / 2.0;
    let mut out = Vec::with_capacity(cards.len());
    let mut y = pad;
    let mut i = 0;
    while i < cards.len() {
        let c = cards[i];
        match c.tier {
            CardTier::Half if i + 1 < cards.len() && cards[i + 1].tier == CardTier::Half => {
                let h = c.height.max(cards[i + 1].height);
                out.push([pad, y, half_w, h]);
                out.push([pad + half_w + gap, y, half_w, h]);
                y += h + gap;
                i += 2;
            }
            _ => {
                out.push([pad, y, inner, c.height]);
                y += c.height + gap;
                i += 1;
            }
        }
    }
    out
}

/// Scrollable tab strip with pill + dots indicator (study pattern 4):
/// tabs scroll horizontally, the selected tab wears a pill, dots under
/// the strip show position. Pure scroll/indicator geometry.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TabStrip {
    pub scroll_x: f32,
    pub viewport_w: f32,
}

impl TabStrip {
    pub fn max_scroll(&self, tab_ws: &[f32], gap: f32) -> f32 {
        let total: f32 = tab_ws.iter().sum::<f32>() + gap * tab_ws.len().saturating_sub(1) as f32;
        (total - self.viewport_w).max(0.0)
    }
    pub fn scroll_by(&mut self, dx: f32, tab_ws: &[f32], gap: f32) {
        self.scroll_x = (self.scroll_x + dx).clamp(0.0, self.max_scroll(tab_ws, gap));
    }
    /// Scroll the minimum amount that fully shows tab `sel`.
    pub fn ensure_visible(&mut self, sel: usize, tab_ws: &[f32], gap: f32) {
        let mut x = 0.0;
        for (i, w) in tab_ws.iter().enumerate() {
            if i == sel {
                if x < self.scroll_x {
                    self.scroll_x = x;
                } else if x + w > self.scroll_x + self.viewport_w {
                    self.scroll_x = x + w - self.viewport_w;
                }
                break;
            }
            x += w + gap;
        }
        self.scroll_x = self.scroll_x.clamp(0.0, self.max_scroll(tab_ws, gap));
    }
    /// Indicator: pill (x, w) over the selected tab in viewport coords,
    /// plus dot centres — one dot per tab, the selected dot wider
    /// (returned as (cx, radius) with the selected radius larger).
    pub fn indicator(&self, sel: usize, tab_ws: &[f32], gap: f32) -> ((f32, f32), Vec<(f32, f32)>) {
        let mut x = 0.0;
        let mut pill = (0.0, 0.0);
        for (i, w) in tab_ws.iter().enumerate() {
            if i == sel {
                pill = (x - self.scroll_x, *w);
            }
            x += w + gap;
        }
        let n = tab_ws.len();
        let step = 10.0;
        let x0 = self.viewport_w / 2.0 - step * n.saturating_sub(1) as f32 / 2.0;
        let dots = (0..n).map(|i| (x0 + step * i as f32, if i == sel { 3.5 } else { 2.0 })).collect();
        (pill, dots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(want: BackdropWant) -> BackdropInputs {
        BackdropInputs { want, dwm_available: true, reduced_transparency: false, moving: false }
    }

    #[test]
    fn live_backdrop_decision_and_fallbacks() {
        assert_eq!(decide(inputs(BackdropWant::Acrylic)), Backdrop::Acrylic);
        assert_eq!(decide(inputs(BackdropWant::Blur)), Backdrop::Blur);
        assert_eq!(decide(inputs(BackdropWant::Plain)), Backdrop::Plain);
        // every fallback beats the material choice
        for flip in [
            |i: &mut BackdropInputs| i.dwm_available = false,
            |i: &mut BackdropInputs| i.reduced_transparency = true,
            |i: &mut BackdropInputs| i.moving = true,
        ] {
            let mut i = inputs(BackdropWant::Acrylic);
            flip(&mut i);
            assert_eq!(decide(i), Backdrop::Plain);
        }
    }

    #[test]
    fn fill_over_live_glass_is_never_opaque() {
        for b in [Backdrop::Blur, Backdrop::Acrylic] {
            for light in [true, false] {
                let a = fill_alpha(b, light);
                assert!((40..=200).contains(&a), "backdrop must show through, text must read: {a}");
            }
        }
        assert_eq!(fill_alpha(Backdrop::Plain, true), 255);
        assert!(fill_alpha(Backdrop::Acrylic, false) > fill_alpha(Backdrop::Acrylic, true));
    }

    #[test]
    fn accent_packing_abgr_and_plain_is_clean_off() {
        // COLORREF 0x00332211 = R 0x11 G 0x22 B 0x33 -> ABGR A=0x80 B=0x33 G=0x22 R=0x11
        let s = accent_spec(Backdrop::Acrylic, 0x0033_2211, 0x80);
        assert_eq!((s.state, s.flags, s.color_abgr), (4, 2, 0x8033_2211));
        assert_eq!(accent_spec(Backdrop::Blur, 0, 0).state, 3);
        assert!(accent_spec(Backdrop::Acrylic, 0, 0).color_abgr >> 24 >= 1, "tint alpha never 0 on live glass");
        assert_eq!(accent_spec(Backdrop::Plain, 0x00FF_FFFF, 255), AccentSpec { state: 0, flags: 0, color_abgr: 0 });
        // one translucency owner: the accent tint is the live minimum,
        // never the painted fill alpha stacked a second time
        assert_eq!(accent_tint_alpha(Backdrop::Plain), 0);
        for b in [Backdrop::Blur, Backdrop::Acrylic] {
            assert_eq!(accent_tint_alpha(b), 1);
            assert!(accent_tint_alpha(b) < fill_alpha(b, true));
        }
    }

    #[test]
    fn accent_reasserts_after_an_external_stomp() {
        let live = accent_spec(Backdrop::Acrylic, 0x00FF_FFFF, 1);
        let off = accent_spec(Backdrop::Plain, 0, 0);
        assert!(accent_due(None, live, 0), "never applied");
        assert!(!accent_due(Some((live, 1000)), live, 1000 + ACCENT_REASSERT_MS - 1), "same spec, fresh: no per-frame call");
        assert!(accent_due(Some((live, 1000)), live, 1000 + ACCENT_REASSERT_MS), "same spec, stale: another owner may have stomped it off");
        assert!(accent_due(Some((live, 1000)), off, 1001), "transition to plain releases the accent at once");
        assert!(accent_due(Some((off, 1000)), live, 1001), "transition to glass applies at once");
    }

    #[test]
    fn dwm_frame_has_one_owner() {
        // glass: painted rim + mask own the edge; DWM adds no rounding/shadow/border
        assert_eq!(dwm_frame(true, true, false), (1, true));
        assert_eq!(dwm_frame(true, false, false), (1, true));
        // plain pill: DWM rounding is the one shape/shadow source
        assert_eq!(dwm_frame(false, true, false), (2, false));
        assert_eq!(dwm_frame(false, true, true), (0, false), "square styles stay square");
        assert_eq!(dwm_frame(false, false, false), (0, false));
    }

    #[test]
    fn pill_mask_cuts_the_corners() {
        let rect = [0.0, 0.0, 100.0, 40.0];
        assert_eq!(pill_coverage(50.5, 20.5, rect, 20.0), 1.0, "centre is solid");
        assert_eq!(pill_coverage(50.5, 0.5, rect, 20.0), 1.0, "top edge centre is solid");
        assert_eq!(pill_coverage(0.5, 0.5, rect, 20.0), 0.0, "corner is cut, no square halo");
        assert_eq!(pill_coverage(99.5, 39.5, rect, 20.0), 0.0);
        let edge = pill_coverage(6.5, 5.5, rect, 20.0);
        assert!((0.0..1.0).contains(&edge), "arc pixels are anti-aliased: {edge}");
        assert_eq!(pill_coverage(0.5, 0.5, rect, 0.0), 1.0, "radius 0 is the plain rect");
        assert_eq!(pill_coverage(50.5, 20.5, [0.0, 0.0, 0.0, 40.0], 20.0), 0.0, "empty rect covers nothing");
    }

    #[test]
    fn pill_region_is_the_pill_plus_the_grow_strip() {
        // at rest the region is exactly the pill: no square corner for
        // the acrylic accent to ghost into
        let rest = pill_region(600, 56, 56, 25).unwrap();
        assert_eq!(rest.pill, [0, 0, 600, 56]);
        assert_eq!(rest.grow, None);
        // grown by magnification: the pill sits at the bottom and the
        // strip above it is inset, overlapping the pill so the union
        // has no seam and risen icons are not clipped
        let grown = pill_region(600, 96, 56, 25).unwrap();
        assert_eq!(grown.pill, [0, 40, 600, 96]);
        assert_eq!(grown.grow, Some([12, 0, 588, 65]));
        // radius clamps to the pill, a pill taller than the window is
        // the window, degenerate sizes have no region
        assert_eq!(pill_region(40, 56, 56, 99).unwrap().radius, 20);
        assert_eq!(pill_region(600, 40, 56, 10).unwrap().pill, [0, 0, 600, 40]);
        assert_eq!(pill_region(0, 56, 56, 10), None);
        assert_eq!(pill_region(600, 56, 0, 10), None);
    }

    #[test]
    fn motion_gate_plain_while_moving_then_settles() {
        let mut g = MotionGate::new(120);
        assert!(!g.moving(0));
        g.note_move(1000);
        assert!(g.moving(1000) && g.moving(1119));
        assert!(!g.moving(1120), "settle window elapsed: glass returns");
        g.note_move(2000);
        g.settle_now();
        assert!(!g.moving(2000), "drag ended: no wait");
    }

    #[test]
    fn capture_affinity_never_black_bar_and_always_restores() {
        assert_eq!(resting_affinity(), affinity::NONE);
        let plan = capture_plan();
        assert_eq!(plan.set_to, affinity::EXCLUDE_FROM_CAPTURE);
        assert!(plan.flush_before_copy);
        assert_eq!(plan.restore_to, affinity::NONE);
        assert!(!affinity_may_rest(affinity::MONITOR_BLACK_BAR), "the black bar may never rest");
        assert!(!affinity_may_rest(affinity::EXCLUDE_FROM_CAPTURE), "exclusion is transient only");
        assert!(affinity_may_rest(affinity::NONE));
    }

    fn row(n: usize) -> Vec<DockCell> {
        (0..n).map(|i| DockCell { cx: 100.0 + i as f32 * 56.0, cell_w: 52.0, icon: 40.0, baseline_y: 200.0 }).collect()
    }

    #[test]
    fn magnification_is_in_place_no_layout_shift() {
        let cells = row(7);
        let p = MagnifyParams::default();
        let rects = magnify_row(&cells, Some(cells[3].cx), 1.0, p);
        for (c, r) in cells.iter().zip(&rects) {
            assert_eq!(r.cx, c.cx, "centre never moves");
            assert_eq!(r.bottom, c.baseline_y, "baseline never moves");
            assert!((r.left + r.size / 2.0 - c.cx).abs() < 0.001);
        }
        assert!(rects[3].scale > 1.3, "hovered icon grows: {}", rects[3].scale);
        assert!(rects[3].size > rects[2].size && rects[2].size > rects[0].size, "falloff by distance");
        assert_eq!(rects[0].scale, 1.0, "outside the radius: rest");
        // overlap is bounded by the allowance, even at peak
        for w in rects.windows(2) {
            assert!(w[0].left + w[0].size - w[1].left <= p.overlap_px + 0.001, "bounded overlap: {:?} {:?}", w[0], w[1]);
        }
    }

    #[test]
    fn magnification_caps_headroom_pitch_and_strength() {
        let cells = row(5);
        // no headroom: no growth at all, however hard the pointer pushes
        let p = MagnifyParams { headroom_px: 0.0, ..MagnifyParams::default() };
        assert!(magnify_row(&cells, Some(cells[2].cx), 1.0, p).iter().all(|r| r.scale == 1.0));
        // crowded row: pitch caps below the requested max
        let tight: Vec<DockCell> = (0..5).map(|i| DockCell { cx: i as f32 * 44.0, cell_w: 42.0, icon: 40.0, baseline_y: 100.0 }).collect();
        let r = magnify_row(&tight, Some(tight[2].cx), 1.0, MagnifyParams { max_scale: 2.5, headroom_px: 200.0, ..MagnifyParams::default() });
        assert!(r[2].size <= 44.0 - 4.0 + 12.0 + 0.001, "pitch minus gap plus overlap: {}", r[2].size);
        // strength glides: half strength is between rest and full
        let p = MagnifyParams::default();
        let half = magnify_row(&cells, Some(cells[2].cx), 0.5, p)[2].scale;
        let full = magnify_row(&cells, Some(cells[2].cx), 1.0, p)[2].scale;
        assert!(1.0 < half && half < full);
        // pointer away / strength 0 / degenerate inputs: rest, no NaN
        assert!(magnify_row(&cells, None, 1.0, p).iter().all(|r| r.scale == 1.0));
        assert!(magnify_row(&cells, Some(f32::NAN), 1.0, p).iter().all(|r| r.size.is_finite()));
        assert_eq!(magnify_scale(0.0, 1.0, 90.0), 1.0);
        assert!((headroom_needed(&cells, p) - 24.0).abs() < 0.01);
    }

    #[test]
    fn config_parse_defaults_clamps_and_bad_values() {
        assert_eq!(parse_config(""), TepiConfig::default());
        let c = parse_config("island-enabled=0\ndock-notifications=auto\ndock-notif-max=99\ndock-notif-dwell-ms=10\ntepi-backdrop=blur\ndock-magnify-in-place=1\njunk line\ndock-notif-image=0\n");
        assert!(!c.island_enabled && !c.dock_notif_image && c.magnify_in_place);
        assert_eq!(c.dock_notif_max, 5);
        assert_eq!(c.dock_notif_dwell_ms, 2000);
        assert_eq!(c.backdrop, BackdropWant::Blur);
        assert_eq!(parse_config("dock-notif-max=abc").dock_notif_max, 3, "bad value: default stands");
    }

    #[test]
    fn island_off_routes_to_dock_exactly_one_surface() {
        let mut c = TepiConfig::default();
        assert_eq!(route(&c), NotifRoute::Island);
        c.island_enabled = false;
        assert_eq!(route(&c), NotifRoute::DockAbove, "island fully off: dock-only notifications");
        c.dock_notifications = DockNotifMode::Off;
        assert_eq!(route(&c), NotifRoute::Quiet);
        c.island_enabled = true;
        assert_eq!(route(&c), NotifRoute::Island);
        c.dock_notifications = DockNotifMode::On;
        assert_eq!(route(&c), NotifRoute::DockAbove);
    }

    fn notif(app: &str, title: &str, kind: NotifKind, prio: u8) -> DockNotif {
        DockNotif { id: 0, app: app.into(), title: title.into(), body: "b".into(), kind, priority: prio, born_ms: 0, ttl_ms: 6000, count: 1, action: None }
    }

    #[test]
    fn dock_stack_coalesces_caps_expires_and_hud_replaces() {
        let mut s = DockNotifStack::default();
        let a = s.push(notif("Chat", "Ana", NotifKind::Text, 1), 0);
        assert_eq!(s.push(notif("Chat", "Ana", NotifKind::Text, 1), 1000), a, "repeat coalesces");
        assert_eq!(s.visible(1000, 3)[0].count, 2);
        s.push(notif("Mail", "Invoice", NotifKind::Text, 5), 1100);
        s.push(notif("Sys", "Volume", NotifKind::Hud, 9), 1200);
        s.push(notif("Sys", "Volume", NotifKind::Hud, 9), 1300);
        let v = s.visible(1300, 3);
        assert_eq!(v.len(), 3, "one HUD card, not two");
        assert_eq!(v[0].kind, NotifKind::Hud, "priority first");
        assert!(s.visible(1300, 1).len() == 1, "cap honoured");
        assert!(s.visible(100_000, 3).is_empty(), "expired cards leave the model");
        assert!(s.is_empty());
    }

    #[test]
    fn cards_stack_above_dock_clamped_to_screen() {
        let cards = vec![notif("A", "t", NotifKind::Text, 2), notif("B", "img", NotifKind::Image, 1)];
        let r = layout_cards(&cards, 960.0, 1000.0, 1920.0, 10.0, true);
        assert_eq!(r[0].y + r[0].h, 990.0, "first card sits just above the dock");
        assert!(r[1].y + r[1].h < r[0].y, "next card stacks above it");
        assert_eq!(r[1].h, 96.0, "image card previews");
        assert_eq!(layout_cards(&cards, 960.0, 1000.0, 1920.0, 10.0, false)[1].h, 64.0, "thumbs off: text height");
        let edge = layout_cards(&cards, 30.0, 1000.0, 800.0, 10.0, true);
        assert!(edge[0].x >= 8.0 && edge[0].x + edge[0].w <= 800.0 - 8.0 + 0.001);
    }

    #[test]
    fn morph_retarget_keeps_velocity_and_settles() {
        let mut m = Morph::new(0.0, 0.0, 36.0, 4.0);
        m.retarget(-130.0, 0.0, 340.0, 106.0);
        for _ in 0..8 {
            m.step(1.0 / 60.0);
        }
        let (w_mid, travel_mid) = (m.w, m.travel());
        assert!(w_mid > 36.0 && w_mid < 340.0 && travel_mid > 0.0);
        m.retarget(0.0, 0.0, 92.0, 24.0); // interrupted: continues, no jump
        assert_eq!(m.w, w_mid, "retarget does not move the shape");
        for _ in 0..240 {
            m.step(1.0 / 60.0);
        }
        assert!(m.settled() && (m.w - 92.0).abs() < 0.01 && (m.h - 24.0).abs() < 0.01);
        // a huge late frame is sub-stepped, not explosive
        let mut m2 = Morph::new(0.0, 0.0, 36.0, 4.0);
        m2.retarget(0.0, 0.0, 340.0, 106.0);
        m2.step(5.0);
        assert!(m2.w.is_finite() && m2.w < 600.0);
        m2.snap();
        assert_eq!((m2.w, m2.h), (340.0, 106.0));
    }

    #[test]
    fn content_transition_and_alive_pulse_are_bounded() {
        assert_eq!(content_transition(0.0), (1.0, 0.0, 6.0));
        let (out, inn, rise) = content_transition(1.0);
        assert_eq!((out, inn, rise), (0.0, 1.0, 0.0));
        assert!(row_progress(0.5, 0, 4) > row_progress(0.5, 3, 4), "rows stagger top-first");
        assert_eq!(row_progress(1.0, 3, 4), 1.0);
        assert_eq!(alive_pulse(600, false, false), 1.0, "resting island is still");
        assert_eq!(alive_pulse(600, true, true), 1.0, "reduced motion wins");
        assert!((alive_pulse(600, true, false) - 1.04).abs() < 0.001);
    }

    #[test]
    fn image_send_flow_guards_illegal_moves() {
        use ImageSend::*;
        assert_eq!(Idle.next(Picking), Some(Picking));
        assert_eq!(Picking.next(Sending { pct: 0 }), Some(Sending { pct: 0 }));
        assert_eq!(Sending { pct: 40 }.next(Sending { pct: 30 }), None, "progress never goes backwards");
        assert_eq!(Sending { pct: 40 }.next(Sent), Some(Sent));
        assert_eq!(Sent.next(Sending { pct: 0 }), None, "sent cannot un-send");
        assert_eq!(Failed.next(Sending { pct: 0 }), Some(Sending { pct: 0 }), "failed may retry");
        assert_eq!(Idle.next(Sent), None);
    }
    #[test]
    fn clarity_levels_ordered_never_opaque_and_parse() {
        for light in [true, false] {
            let (c, b, d) = (
                fill_alpha_clarity(Backdrop::Acrylic, Clarity::Clear, light),
                fill_alpha_clarity(Backdrop::Acrylic, Clarity::Balanced, light),
                fill_alpha_clarity(Backdrop::Acrylic, Clarity::Dense, light),
            );
            assert!(c < b && b < d && d <= 220, "clear<balanced<dense, never opaque: {c} {b} {d}");
        }
        assert_eq!(fill_alpha_clarity(Backdrop::Plain, Clarity::Clear, true), 255);
        assert_eq!(parse_config("tepi-clarity=dense").clarity, Clarity::Dense);
        assert_eq!(parse_config("tepi-clarity=clear").clarity, Clarity::Clear);
        assert_eq!(parse_config("").clarity, Clarity::Balanced);
        assert!(shine(Some((50.0, 2.0)), 200.0, 40.0).is_some());
        assert!(shine(None, 200.0, 40.0).is_none());
        assert!(shine(Some((900.0, 0.0)), 200.0, 40.0).is_none(), "far pointer: no shine");
    }

    #[test]
    fn idle_surface_never_redraws() {
        let sig = FrameSignature { backdrop: 4, w: 600, h: 64, content_rev: 7, shape_px: [0, 0, 600, 64], pointer_bucket: -1 };
        let mut g = RedrawGate::default();
        assert!(g.needs_redraw(sig), "first frame draws");
        for _ in 0..600 {
            assert!(!g.needs_redraw(sig), "idle: no redraw, however long");
        }
        assert!(g.needs_redraw(FrameSignature { content_rev: 8, ..sig }), "content change draws");
        g.invalidate();
        assert!(g.needs_redraw(FrameSignature { content_rev: 8, ..sig }), "invalidate forces");
    }

    #[test]
    fn dock_dots_max_three_and_tooltip_pill_above_icon() {
        assert!(window_dots(0, false, 100.0, 1.0).is_empty());
        assert_eq!(window_dots(1, true, 100.0, 1.0).len(), 1);
        let d = window_dots(9, true, 100.0, 1.0);
        assert_eq!(d.len(), 3, "one per window, max three");
        assert!(d[0].2 > d[1].2, "focused dot brightest");
        assert!((d[1].0 - 100.0).abs() < 0.01, "centred under the icon");
        let tip = tooltip_pill(18, 7.0, 960.0, 900.0, 1920.0, 1.0);
        assert!(tip.y + tip.h < 900.0, "pill clears the magnified icon top");
        assert!((tip.x + tip.w / 2.0 - 960.0).abs() < 0.01);
        let edge = tooltip_pill(18, 7.0, 20.0, 900.0, 800.0, 1.0);
        assert!(edge.x >= 8.0 && edge.x + edge.w <= 792.0);
    }

    #[test]
    fn banner_card_has_exactly_one_primary_action() {
        let card = CardRect { id: 1, x: 100.0, y: 800.0, w: 340.0, h: 64.0 };
        let parts = card_parts(card, true, 7, 7.0);
        let a = parts.action.expect("primary action present");
        assert!(a[0] + a[2] <= card.x + card.w - 12.0 + 0.01, "action inside the card");
        assert!(parts.text_x + parts.text_w <= a[0] - 10.0 + 0.01, "text never under the action");
        assert!(card_parts(card, false, 0, 7.0).action.is_none());
        let mut n = notif("Pengingat", "Minum vitamin", NotifKind::Text, 3);
        n.action = Some(PrimaryAction { label: "Selesai".into(), verb: "done".into() });
        let mut stack = DockNotifStack::default();
        stack.push(n, 0);
        assert_eq!(stack.visible(0, 3)[0].action.as_ref().unwrap().verb, "done");
    }

    #[test]
    fn mini_eyes_blink_gaze_beat_and_click_through() {
        assert!(IslandShape::Mini.click_through() && IslandShape::Compact.click_through());
        assert!(!IslandShape::Panel.click_through());
        assert_eq!(blink_openness(0, 1), 1.0);
        // somewhere in the cycle the lids fully close, most of it open
        let closed = (0..4200).step_by(20).filter(|&t| blink_openness(t, 1) == 0.0).count();
        assert!((3..=10).contains(&closed), "brief blink: {closed}");
        let e = eyes(0, EyeMood::Idle, Some((900.0, 0.0)), None, false);
        assert_eq!(e.gaze.0, 3.0, "gaze clamps");
        assert_eq!(eyes(0, EyeMood::Idle, Some((900.0, 0.0)), None, true).gaze, (0.0, 0.0), "reduced motion: no gaze");
        assert!(eyes(0, EyeMood::Music, None, Some(0.5), false).bounce_y < 0.0, "beat bounce");
        assert_eq!(eyes(0, EyeMood::Idle, None, Some(0.5), false).bounce_y, 0.0, "no music, no bounce");
        assert!(eyes(0, EyeMood::Sleepy, None, None, false).openness[0] < 0.5);
    }

    #[test]
    fn progress_light_runs_along_the_edge() {
        assert!(progress_edge(0.0, 0.0, 200.0, 44.0, 22.0, 0.0).is_empty());
        let half = progress_edge(0.0, 0.0, 200.0, 44.0, 22.0, 0.5);
        assert_eq!(half[0], (100.0, 0.0), "starts top centre");
        let last = *half.last().unwrap();
        assert!((last.0 - 100.0).abs() < 2.0 && (last.1 - 44.0).abs() < 0.01, "half way: bottom centre {last:?}");
        let full = progress_edge(0.0, 0.0, 200.0, 44.0, 22.0, 1.0);
        let end = *full.last().unwrap(); assert!((end.0 - 100.0).abs() < 0.01 && end.1 == 0.0, "full loop returns to start: {end:?}");
        for (x, y) in progress_edge(10.0, 10.0, 200.0, 44.0, 22.0, 0.73) {
            assert!((9.9..=210.1).contains(&x) && (9.9..=54.1).contains(&y), "on the shape: {x} {y}");
        }
    }

    #[test]
    fn hierarchical_cards_and_tab_strip_pill_dots() {
        let cards = [
            PanelCard { tier: CardTier::Hero, height: 120.0 },
            PanelCard { tier: CardTier::Half, height: 80.0 },
            PanelCard { tier: CardTier::Half, height: 90.0 },
            PanelCard { tier: CardTier::Half, height: 70.0 },
            PanelCard { tier: CardTier::Row, height: 56.0 },
        ];
        let r = layout_panel_cards(&cards, 400.0, 16.0, 12.0);
        assert_eq!(r[0][2], 368.0, "hero spans");
        assert_eq!(r[1][1], r[2][1], "halves pair on one row");
        assert_eq!(r[1][3], r[2][3], "paired halves share the taller height");
        assert_eq!(r[3][2], 368.0, "lone half spans, no hole");
        assert!(r[4][1] > r[3][1] + r[3][3], "rows stack downward");

        let ws = [80.0f32; 8];
        let mut strip = TabStrip { scroll_x: 0.0, viewport_w: 300.0 };
        strip.ensure_visible(7, &ws, 8.0);
        assert_eq!(strip.scroll_x, strip.max_scroll(&ws, 8.0), "last tab fully shown");
        let (pill, dots) = strip.indicator(7, &ws, 8.0);
        assert!(pill.0 >= 0.0 && pill.0 + pill.1 <= 300.0 + 0.01, "pill inside viewport: {pill:?}");
        assert_eq!(dots.len(), 8);
        assert!(dots[7].1 > dots[0].1, "selected dot wider");
        strip.scroll_by(-9999.0, &ws, 8.0);
        assert_eq!(strip.scroll_x, 0.0, "scroll clamps");
    }


    #[test]
    fn dock_card_hold_and_hit_zones() {
        let mut stack = DockNotifStack::new();
        let id = stack.push(DockNotif { id: 0, app: "a".into(), title: "a".into(), body: "b".into(), kind: NotifKind::Text, priority: 1, born_ms: 0, ttl_ms: 6000, count: 1, action: None }, 0);
        stack.hold(5000, 5000); // pointer resting on the card for its whole dwell so far
        assert_eq!(stack.visible(10_999, 3).len(), 1, "held card survives past its plain ttl");
        assert!(stack.visible(11_000, 3).is_empty(), "and still expires once the hold ends");
        stack.dismiss(id);
        let card = CardRect { id: 1, x: 100.0, y: 200.0, w: 340.0, h: 64.0 };
        assert_eq!(card_hit(card, true, 4, 7.0, 150.0, 230.0, false), CardHit::Open, "body opens");
        assert_eq!(card_hit(card, true, 4, 7.0, 430.0, 210.0, false), CardHit::Dismiss, "close corner dismisses");
        assert_eq!(card_hit(card, true, 4, 7.0, 150.0, 230.0, true), CardHit::Dismiss, "right click dismisses");
        assert_eq!(card_hit(card, true, 4, 7.0, 50.0, 230.0, false), CardHit::Miss);
        assert_eq!(card_hit(card, true, 4, 7.0, 150.0, 300.0, false), CardHit::Miss);
    }

    #[test]
    fn receive_state_machine_and_card_verbs() {
        use ReceiveState::*;
        assert_eq!(Idle.next(Receiving { pct: 10 }), Some(Receiving { pct: 10 }));
        assert_eq!(Receiving { pct: 40 }.next(Receiving { pct: 30 }), None, "progress never runs backwards");
        assert_eq!(Receiving { pct: 40 }.next(Cancelled), Some(Cancelled));
        assert_eq!(Cancelled.next(Receiving { pct: 0 }), Some(Receiving { pct: 0 }), "resend starts again");
        assert_eq!(Done.next(Cancelled), None, "a saved file cannot be un-received");
        assert_eq!(Receiving { pct: 40 }.verb(), Some("cancel"));
        assert_eq!(Done.verb(), Some("open"));
        assert_eq!(Failed.verb(), Some("resend"));
        assert!(Done.has_thumb() && !Receiving { pct: 99 }.has_thumb());
        assert!(Done.shows(59_999) && !Done.shows(60_000));
        assert!(Cancelled.shows(14_999) && !Cancelled.shows(15_000));
        assert!(!Idle.shows(0));
    }
}
