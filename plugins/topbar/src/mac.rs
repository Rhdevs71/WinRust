// The macOS style: one slim shelf of Liquid Glass (liquid.rs) as wide as its icons, centred on the screen.
// Left to right: Start, the apps (a soft tile behind the one in front, a short line under each running one)
// and the folder stacks. Search, the tray, the status group and the clock live in the top menu bar
// (macui.rs), never in the dock. App icons are scaled smoothly from hi-res sources by GDI+.
use super::*;
use windows_sys::Win32::Graphics::GdiPlus::{
    ColorAdjustTypeDefault, ColorMatrix, ColorMatrixFlagsDefault, GdipAddPathArc, GdipClosePathFigure, GdipCreateBitmapFromScan0, GdipCreateImageAttributes, GdipCreatePath, GdipDeletePath, GdipDisposeImage,
    GdipDisposeImageAttributes, GdipDrawImageRectRect, GdipDrawLine, GdipFillPath, GdipSetImageAttributesColorMatrix, GdipSetInterpolationMode, GdipSetPixelOffsetMode, GdipSetSmoothingMode, GpBitmap, GpImage,
    GpImageAttributes, InterpolationModeHighQualityBicubic, PixelOffsetModeHighQuality,
};

const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;

thread_local! {
    static SEEN: RefCell<HashMap<isize, u64>> = RefCell::new(HashMap::new()); // when each dock icon first showed
}

/// 0..1 over 260 ms after an icon first appears on the dock: a new window's icon pops in instead of snapping into place.
unsafe fn appear(key: isize) -> f32 {
    let now = now_ms();
    let t0 = SEEN.with_borrow_mut(|m| {
        if m.len() > 512 {
            m.clear(); // closed windows are never pruned one by one; a clear only replays the pop-in
        }
        *m.entry(key).or_insert(now)
    });
    let t = now.saturating_sub(t0) as f32 / 260.0;
    if t >= 1.0 {
        return 1.0;
    }
    BUSY.set(true);
    ease(t)
}

thread_local! {
    static BMPS: RefCell<HashMap<isize, (usize, Vec<u8>)>> = RefCell::new(HashMap::new()); // HICON -> GDI+ bitmap and its pixels
    static BOUNCE: RefCell<HashMap<isize, (u64, bool)>> = RefCell::new(HashMap::new()); // button key -> (since, attention)
    static NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new()); // exe -> product name
    static UNDER: Cell<(bool, [i32; 4])> = const { Cell::new((false, [0; 4])) }; // a window lies under the dock, and where
}

fn size_step() -> i32 {
    [-4, 0, 6][i18n::style::bar_size() as usize % 3]
}

/// The app icon and the dock's height in logical px: each has its own setting (Oxid settings, Dock); unset, the icon
/// size setting takes the icon from 30 to 38 px and the dock is 9 px more.
fn sizes() -> (f32, f32) {
    let g = i18n::style::glass_cfg();
    i18n::style::dock_sizes(g.icon, g.dock, (22 + size_step()) as f32 + 16.0 * i18n::style::icon_size() as f32 / 100.0)
}

/// The size of the side text and of the side symbols (1.0: 13 px and 16 px): they follow the dock's height.
pub(crate) fn side() -> (f32, f32) {
    i18n::style::dock_side(sizes().1)
}

/// The dock's status group, px from its left edge: the language's slot, then one pill with the network symbol, the
/// volume and the battery with its percentage. The three symbols are one height, and the air between their ink is
/// the same as at the pill's two ends.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Status {
    pub lang: i32,      // the language slot's width
    pub pill: i32,      // where the pill starts
    pub wifi: (i32, i32), // the network symbol: its centre and its size (the symbol is 1.25 of it wide, as tall as it)
    pub vol: i32,       // the volume's ink: its left edge
    pub bat: (i32, i32, i32), // the battery: its left edge (-1: none), width and height
    pub pct: i32,       // the percentage's left edge
    pub cuts: (i32, i32), // where the volume's and the battery's parts of the pill start, for the pointer
    pub w: i32,         // the whole group
}

/// `u`: px per unit (a symbol's box is 16 units); `vol_w`: the volume glyph's ink; `pct_w`: the percentage's text,
/// None without a battery.
pub(crate) fn status_layout(u: f32, vol_w: i32, pct_w: Option<i32>) -> Status {
    let r = |v: f32| (v * u).round() as i32;
    let (pad, gap) = (r(9.0), r(9.0));
    let (lang, size) = (r(36.0), r(13.5)); // as tall as the volume glyph's ink
    let wifi_w = (size as f32 * 1.25).round() as i32;
    let pill = lang + r(2.0);
    let x0 = pill + pad;
    let vol = x0 + wifi_w + gap;
    let mut st = Status { lang, pill, wifi: (x0 + wifi_w / 2, size), vol, bat: (-1, r(22.0), r(11.0)), cuts: (vol - gap / 2, i32::MAX), ..Default::default() };
    let mut end = vol + vol_w;
    if let Some(pw) = pct_w {
        st.bat.0 = end + gap;
        st.cuts.1 = st.bat.0 - gap / 2;
        st.pct = st.bat.0 + st.bat.1 + r(2.5) + r(5.5); // after the battery's nub
        end = st.pct + pw;
    }
    st.w = end + pad;
    st
}

thread_local! {
    static STATUS: Cell<(u64, Status, [i32; 4])> = const { Cell::new((0, Status { lang: 0, pill: 0, wifi: (0, 0), vol: 0, bat: (0, 0, 0), pct: 0, cuts: (0, 0), w: 0 }, [0; 4])) };
}

/// The status group as it stands now. The speaker is a drawn icon in a
/// fixed box (vecicon), so its width is a number, not a glyph measurement;
/// the second value stays for the layout's old shape and is the box.
/// Measured again only when the fonts or the percentage change.
pub(crate) unsafe fn status() -> (Status, [i32; 4]) {
    let [_, f_small, _, _] = bar_fonts();
    let (pct, ac) = BAT.get();
    let u = side().1 * crate::SCALE.get();
    let key = crate::FONTS.get()[0].1 ^ key_of((pct, ac, u.to_bits())) | 1;
    let (k, st, ink) = STATUS.get();
    if k == key {
        return (st, ink);
    }
    let dc = CreateCompatibleDC(null_mut());
    // the battery cell is always reserved: percent, or AC on a desktop
    let pw = Some(text_size(dc, f_small, &crate::bat_label(pct, ac)).0 + sc(4));
    DeleteDC(dc);
    let vol_w = (17.0 * u).round() as i32;
    let st = status_layout(u, vol_w, pw);
    let ink = [0, vol_w, 0, vol_w];
    STATUS.set((key, st, ink));
    (st, ink)
}

/// An app icon, px.
pub(crate) fn icon_rest() -> f32 {
    sizes().0 * crate::display_scale()
}

/// The bar's height: the icon and a little air, room for the line under a running app.
pub(crate) fn bar_height() -> i32 {
    (sizes().1 * crate::display_scale()).round() as i32
}

/// One app's cell.
pub(crate) fn cell() -> i32 {
    icon_rest().round() as i32 + sc(18)
}

/// The size app icons are loaded at.
pub(crate) fn icon_load_px() -> i32 {
    icon_rest().round() as i32 // drawn at this size: no scaling
}

/// The air a divider stands in: a hairline with a little air each side,
/// like a real dock's separator. At 29 the pin-to-Downloads centre
/// distance measured 80 against 51 app-to-app, a hole in the row.
pub(crate) fn divider_room() -> i32 {
    sc(13)
}

/// One folder stack's cell: wider than an app cell by the room its
/// label needs ("Downloads" was ellipsised inside an app cell).
pub(crate) fn stack_cell() -> i32 {
    cell() + sc(20)
}

pub(crate) fn pad() -> i32 {
    sc(12)
}

/// Search has no dock cell any more (Spotlight/the menu bar own it):
/// kept as a zero-width answer so hit tests and tooltips that still ask
/// land nowhere instead of on an app.
pub(crate) fn search() -> (i32, i32, bool) {
    (pad() + cell(), 0, false)
}

/// Task View likewise: Mission Control in the menu bar owns the window
/// grid in this style, so the dock keeps no cell for it.
pub(crate) fn taskview() -> (i32, i32) {
    (pad() + cell(), 0)
}

/// Where the first app's cell starts: after Start and a divider.
pub(crate) fn apps_x0() -> i32 {
    pad() + cell() + divider_room()
}

/// The middle of search or Task View, along the bar (for their labels).
pub(crate) fn lead_cx(h: i32) -> i32 {
    let (x, w) = if h == SEARCH { let s = search(); (s.0, s.1) } else { taskview() };
    x + w / 2
}

thread_local! {
    static NOTES: Cell<usize> = const { Cell::new(0) }; // notifications that wait, as last counted
}

/// The notification bell's width: wider when it shows a number (0 when it is switched off).
pub(crate) fn bell_w() -> i32 {
    if !i18n::style::glass_cfg().bell { 0 } else if NOTES.get() > 0 { sc(50) } else { sc(34) }
}

/// Notifications waiting, as last counted by `bell_tick`.
pub(crate) fn bell_notes() -> usize {
    NOTES.get()
}

/// The bell's number: Windows is asked every few seconds (in a thread),
/// the answer is counted here. Runs wherever the bell is painted — the
/// menu bar (type A), the wide pill, the strip and the Glass bar — not
/// only on the shelf, or the badge would freeze outside type A.
pub(crate) unsafe fn bell_tick(hwnd: HWND) {
    if !i18n::style::glass_cfg().bell {
        return;
    }
    thread_local! { static N: Cell<u32> = const { Cell::new(0) }; }
    let n = N.get();
    N.set(n + 1);
    if n % 5 == 1 {
        notif::refresh();
    }
    let count = notif::LIST.lock().map(|l| l.as_ref().map_or(0, |v| v.len())).unwrap_or(0);
    if NOTES.replace(count) != count {
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Where the apps end (`n`: buttons on the bar, Start included).
fn apps_end(n: i32) -> i32 {
    if n > 1 { apps_x0() + (n - 1) * cell() } else { apps_x0() - divider_room() }
}

/// The width the shelf wants: Start, the apps, the stacks and the
/// opt-in extras, and no more — the shelf is centred by `bar_x_w`, so
/// the icons sit in the middle of the screen at any count.
pub(crate) unsafe fn target_w() -> i32 {
    let big = 100_000;
    let l = layout(big);
    let n = primary_n() as i32;
    let end = if l.stacks.1 > 0 {
        l.stacks.0 + l.stacks.1
    } else if n > 1 {
        l.btn_pos(n - 1) + l.btn_width(n - 1)
    } else {
        apps_end(n)
    };
    let extras = extras_reserve();
    let w = end + if extras > 0 { divider_room() } else { 0 } + extras + pad();
    w.min(GetSystemMetrics(SM_CXSCREEN) - sc(16))
}

thread_local! {
    static GROW: Cell<f32> = const { Cell::new(0.0) }; // extra window height while magnification is up
    static GROW_T: Cell<u64> = const { Cell::new(0) }; // when GROW last moved (its damping is by time, not by frame)
    static LAST_SPREAD: Cell<f32> = const { Cell::new(0.0) }; // width the spread actually added last layout (rounded cells)
    // The one magnification state: (pointer x in resting coordinates, strength 0..1, when it last moved).
    // Pointer, strength and window height all damp by elapsed time from this state, so the cells, the icons
    // and the shelf move as one; three separate per-frame fractions made the dock jump and settle in pieces.
    static MAG: Cell<(f32, f32, u64)> = const { Cell::new((0.0, 0.0, 0)) };
    static MAG_GROW: Cell<f32> = const { Cell::new(0.0) }; // extra height the current magnification wants
    // A newly running app's cell grows in damped (seen count, when it
    // appeared, its width factor 0..1) instead of shoving the stacks
    // one cell sideways in a single frame under the pointer.
    static REFLOW: Cell<(i32, u64, f32)> = const { Cell::new((0, 0, 1.0)) };
}

/// Width factor of the newest app cell: 0 the frame it appears,
/// easing to 1 over 260 ms. Pure, so the damped reflow is testable.
pub(crate) fn reflow_factor(elapsed_ms: u64) -> f32 {
    ease((elapsed_ms as f32 / 260.0).clamp(0.0, 1.0))
}

/// The newest cell's factor now. Only a paint frame (`advance`)
/// moves it; measuring/hit layouts read the painted factor (0 for a
/// button no frame has painted yet, so the shelf never jumps wide
/// before the icon is even seen).
fn reflow(n: i32, advance: bool) -> f32 {
    let (seen, since, factor) = REFLOW.get();
    if !advance {
        return if n > seen && seen > 0 { 0.0 } else { factor };
    }
    if n != seen {
        let f = if n > seen && seen > 0 { 0.0 } else { 1.0 };
        REFLOW.set((n, unsafe { now_ms() }, f));
        if f < 1.0 {
            BUSY.set(true);
        }
        return f;
    }
    if factor >= 1.0 {
        return 1.0;
    }
    let f = reflow_factor(unsafe { now_ms() }.saturating_sub(since));
    REFLOW.set((seen, since, f));
    if f < 1.0 {
        BUSY.set(true); // the next frame continues the glide
    }
    f
}

/// One spread frame: app cells and stack cells as painted.
pub(crate) struct Spread {
    pub btn_x: Vec<i32>,
    pub btn_w: Vec<i32>,
    pub stack_x: Vec<i32>,
    pub stack_w: Vec<i32>,
}

/// Exponential damping factor for `dt_ms` toward a target with time constant `tau_ms`.
fn damp(dt_ms: f32, tau_ms: f32) -> f32 {
    1.0 - (-dt_ms.max(0.0) / tau_ms.max(1.0)).exp()
}

/// Extra height the dock window currently has for magnified icons (0 at rest).
pub(crate) fn grow_px() -> i32 {
    GROW.get().round() as i32
}

/// Fullscreen (or the feature switched off): the dock is its resting size again at once.
pub(crate) fn grow_reset() {
    GROW.set(0.0);
    LAST_SPREAD.set(0.0);
    MAG.set((0.0, 0.0, 0));
    MAG_GROW.set(0.0);
    REFLOW.set((0, 0, 1.0));
}

/// Width the magnification spread added to the window (0 at rest): layout takes it back out of the
/// room it measures, so the resting cell width never feeds on the grown window and widens itself.
pub(crate) fn spread_px() -> i32 {
    LAST_SPREAD.get().round() as i32
}

/// Folder stacks on the dock: (folder, label) per cell, empty while switched off.
/// Cached by the config's stack fields: layout asks on every frame and must not stat.
pub(crate) fn stacks() -> Vec<(std::path::PathBuf, String)> {
    thread_local! {
        static CACHE: RefCell<Option<((bool, Vec<String>), Vec<(std::path::PathBuf, String)>)>> = const { RefCell::new(None) };
    }
    let cfg = personal_ui::cfg();
    if let Some(hit) = CACHE.with_borrow(|c| {
        c.as_ref()
            .filter(|(k, _)| k.0 == cfg.macos_dock_stacks && k.1 == cfg.stack_folders)
            .map(|(_, v)| v.clone())
    }) {
        return hit;
    }
    let key = (cfg.macos_dock_stacks, cfg.stack_folders.clone());
    let out: Vec<(std::path::PathBuf, String)> = personal_ui::stack_folders()
        .into_iter()
        .map(|f| {
            let label = f.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| f.to_string_lossy().into_owned());
            (f, label)
        })
        .collect();
    CACHE.with_borrow_mut(|c| *c = Some((key, out.clone())));
    out
}

/// Width the stack cells take, divider included (0 = no stacks).
/// Counts the stacks actually painted (`stacks()`: existing folders,
/// at most four), not the configured list: counting the config reserved
/// dead cells for missing/extra folders and mapped their clicks onto
/// the fourth stack. Cached by the same key as `stacks()`.
pub(crate) fn stacks_w() -> i32 {
    thread_local! {
        static CACHE: RefCell<Option<((bool, Vec<String>), i32)>> = const { RefCell::new(None) };
    }
    let cfg = personal_ui::cfg();
    let n = CACHE.with_borrow(|c| {
        c.as_ref()
            .filter(|(k, _)| k.0 == cfg.macos_dock_stacks && k.1 == cfg.stack_folders)
            .map(|(_, n)| *n)
    });
    let n = match n {
        Some(n) => n,
        None => {
            let n = stacks().len() as i32;
            CACHE.with_borrow_mut(|c| *c = Some(((cfg.macos_dock_stacks, cfg.stack_folders.clone()), n)));
            n
        }
    };
    if n == 0 { 0 } else { n * stack_cell() + divider_room() }
}

/// Room the dock extras (countdown/habit pills + pet, painted left of
/// the tray) take in the mac dock: their width plus air, 0 while off.
/// `layout` keeps the apps/stacks clear of it and `target_w` widens the
/// shelf by it, so turning them on never covers the clock or an app.
pub(crate) fn extras_reserve() -> i32 {
    let e = dock_extras_w();
    if e > 0 { e + sc(8) } else { 0 }
}

/// One cell of a dock row for the wave engine: where it rests, how wide it
/// is, its icon's resting size, and whether the wave may magnify it. The
/// resting centre is separate from `x` because a grown window offsets the
/// row (the floating pill widens around its centre) while the pointer is
/// tracked in resting coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct WaveCell {
    pub x: i32,
    pub w: i32,
    pub cx_rest: f32,
    pub icon: f32,
    pub air: f32, // cell width minus icon at rest; the widened cell keeps it
    pub magnify: bool,
}

/// The one wave engine for every dock row (macOS shelf, floating pill, and
/// the lead/stack cells when the layout hands them over): each magnified
/// cell widens by what its icon grows past the cell, neighbours move aside,
/// gaps and non-magnified cells keep their size, nobody is covered. Pure:
/// positions come from cumulative rounding, so the cells tile exactly, their
/// widths sum to the window's widening, and no cell jitters by a rounding px
/// while the pointer stands still. Returns (x, w, icon size) per cell.
pub(crate) fn wave_row(cells: &[WaveCell], px: f32, strength: f32, max: f32, radius: f32) -> (Vec<i32>, Vec<i32>, Vec<f32>) {
    let mut xs = Vec::with_capacity(cells.len());
    let mut ws = Vec::with_capacity(cells.len());
    let mut icons = Vec::with_capacity(cells.len());
    let strength = strength.clamp(0.0, 1.0);
    let mut edge = cells.first().map_or(0.0, |c| c.x as f32);
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            let prev = &cells[i - 1];
            edge += (c.x - (prev.x + prev.w)).max(0) as f32; // the resting gap survives the wave
        }
        let scale = if c.magnify && strength > 0.0 {
            1.0 + (winrust_common::personal::dock_scale(px - c.cx_rest, max, radius) - 1.0) * strength
        } else {
            1.0
        };
        let size = c.icon.max(1.0) * scale;
        let w = (size + c.air.max(0.0)).max(c.w as f32);
        let x = edge.round() as i32;
        edge += w;
        xs.push(x);
        ws.push(edge.round() as i32 - x);
        icons.push(size);
    }
    (xs, ws, icons)
}

/// The magnified app cells for a pointer at `px` (resting coordinates) with magnification
/// `strength` 0..1. Returns (btn_x, btn_w, tallest icon) for buttons 0..n
/// (button 0 is Start, never magnified by the layout; its mark still grows
/// in the paint, see `mag_scale_at`).
#[cfg(test)]
fn dock_cells(a0: i32, bw: i32, gap: i32, edge0: i32, n: i32, start_w: i32, pad: i32, app_rest: f32, air: f32, px: f32, strength: f32, max: f32, radius: f32) -> (Vec<i32>, Vec<i32>, f32) {
    let (sp, tallest) = row_cells(a0, bw, gap, edge0, n, start_w, pad, app_rest, air, &[], 1.0, px, strength, max, radius);
    (sp.btn_x, sp.btn_w, tallest)
}

/// The whole dock row as wave cells: Start, the apps (the newest
/// scaled by the reflow `factor`), then the folder stacks after
/// their divider — one geometry for paint, hit, divider and target
/// width, so a stack's folder ink can never outgrow its hit cell.
/// `stacks`: (resting x, cell width, icon, air) per stack; their
/// frame x shifts left by the reflow still owed, so they glide with
/// the new app instead of teleporting. Returns (spread, tallest app icon).
fn row_cells(a0: i32, bw: i32, gap: i32, edge0: i32, n: i32, start_w: i32, pad: i32, app_rest: f32, air: f32, stacks: &[(i32, i32, f32, f32)], factor: f32, px: f32, strength: f32, max: f32, radius: f32) -> (Spread, f32) {
    let mut cells: Vec<WaveCell> = Vec::with_capacity((n.max(0) as usize) + stacks.len());
    for i in 0..n {
        if i == 0 {
            cells.push(WaveCell { x: pad, w: start_w, cx_rest: pad as f32 + start_w as f32 / 2.0, icon: app_rest, air: (start_w as f32 - app_rest).max(0.0), magnify: false });
        } else {
            let rest_x = a0 + (i - 1) * (bw + gap);
            let f = if i == n - 1 { factor.clamp(0.0, 1.0) } else { 1.0 };
            cells.push(WaveCell {
                x: edge0 + (i - 1) * (bw + gap),
                w: (bw as f32 * f).round() as i32,
                cx_rest: rest_x as f32 + bw as f32 / 2.0,
                icon: app_rest * f,
                air: air * f,
                magnify: f > 0.0,
            });
        }
    }
    let owed = if n > 1 { (bw as f32 * (1.0 - factor.clamp(0.0, 1.0))).round() as i32 } else { 0 };
    for &(rest_x, w, icon, air) in stacks {
        cells.push(WaveCell { x: rest_x - owed, w, cx_rest: rest_x as f32 + w as f32 / 2.0, icon, air, magnify: true });
    }
    let (xs, ws, icons) = wave_row(&cells, px, strength, max, radius);
    let apps = n.max(0) as usize;
    let tallest = icons.iter().take(apps).copied().fold(app_rest, f32::max);
    (Spread { btn_x: xs[..apps].to_vec(), btn_w: ws[..apps].to_vec(), stack_x: xs[apps..].to_vec(), stack_w: ws[apps..].to_vec() }, tallest)
}

/// The in-place caps, one place: a small gap to the neighbour's column,
/// a bounded overlap allowance (Tepi's default), and the headroom the
/// window actually has. Pure, so the caps are testable.
pub(crate) fn inplace_params(max: f32, radius: f32, headroom: f32) -> winrust_common::tepi_glass::MagnifyParams {
    winrust_common::tepi_glass::MagnifyParams {
        max_scale: max,
        radius_px: radius,
        min_gap_px: 4.0,
        overlap_px: 12.0,
        headroom_px: headroom.max(0.0),
    }
}

/// How much a mark at window centre `cx` grows right now (1.0 = rest): the
/// same damped pointer state the app cells use, so Start, search, Task View
/// and the folder stacks swell with the wave instead of standing still
/// inside it. Their cells do not move (the layout and hit tests own those);
/// the mark grows bottom-anchored into the window's extra height, capped so
/// a stack's label is never covered.
/// `pitch`/`icon` are the mark's resting cell width and icon size: the
/// in-place caps are measured from them. Passing the radius for both
/// (the old call) made every cap vacuous, so an in-place icon could
/// swallow its neighbours whole and grow past the window's headroom.
pub(crate) fn mag_scale_at(cx: i32, cap: f32, pitch: f32, icon: f32) -> f32 {
    let Some((max, radius)) = personal_ui::magnification() else { return 1.0 };
    let (px, strength, _) = MAG.get();
    if strength <= 0.0 {
        return 1.0;
    }
    // the pointer is tracked in resting coordinates; a window centre maps
    // back by half the spread the grown window gained
    let rest_cx = cx as f32 - LAST_SPREAD.get() / 2.0;
    if personal_ui::magnification_inplace() {
        // Tepi in-place: the shared magnify_row model, centre fixed,
        // pitch/headroom caps from the real cell and the grown window
        let cell = winrust_common::tepi_glass::DockCell { cx: rest_cx, cell_w: pitch.max(1.0), icon: icon.max(1.0), baseline_y: 0.0 };
        let params = inplace_params(max.min(cap.max(1.0)), radius, grow_px() as f32 + sc(12) as f32);
        if let Some(icon) = crate::tepi_glass::magnify_icons(&[cell], Some(px), strength.clamp(0.0, 1.0), params).first() {
            return icon.scale.clamp(1.0, cap.max(1.0));
        }
    }
    let scale = 1.0 + (winrust_common::personal::dock_scale(px - rest_cx, max, radius) - 1.0) * strength.clamp(0.0, 1.0);
    scale.clamp(1.0, cap.max(1.0))
}

/// Auto-hide reveal: whether a hidden dock should come back for a pointer at
/// `pointer_y` on a screen `screen_h` tall whose dock rests with its top at
/// `dock_top`. The reveal strip is the bottom `strip` px; a fullscreen app
/// or an open menu keeps the dock away, and a dock that is not hidden never
/// needs revealing. Pure: the slide itself stays in anim.rs.
#[cfg_attr(not(test), allow(dead_code))] // called by the autohide poll once it is hooked in
pub(crate) fn reveal_wanted(hidden: bool, fullscreen: bool, menu_open: bool, pointer_y: i32, screen_h: i32, dock_top: i32, strip: i32) -> bool {
    if !hidden || fullscreen || menu_open {
        return false;
    }
    let strip = strip.clamp(1, 24);
    pointer_y >= screen_h - strip && pointer_y < screen_h && dock_top < screen_h
}

/// Magnification spread for the app and stack cells. Only a paint
/// frame (`advance`) reads the pointer and damps the state toward
/// it; every other caller (hit snapshot fallback, target width)
/// gets the cells of the state the last frame painted, so geometry
/// never moves between seeing and clicking.
pub(crate) unsafe fn spread(a0: i32, bw: i32, n: i32, n_stacks: i32, advance: bool) -> Spread {
    let air = (bw as f32 - icon_rest()).max(sc(4) as f32);
    let app_rest = (bw as f32 - air).max(sc(10) as f32);
    let stacks: Vec<(i32, i32, f32, f32)> = (0..n_stacks.max(0))
        .map(|i| {
            let rest_x = a0 + (n - 1).max(0) * bw + divider_room() + i * stack_cell();
            let icon = icon_rest() * 0.80;
            (rest_x, stack_cell(), icon, (stack_cell() as f32 - icon).max(sc(4) as f32))
        })
        .collect();
    spread_inner(a0, bw, 0, a0, n, cell(), pad(), app_rest, air, &stacks, advance)
}

/// The same wave for the floating (Hyprland-style) pill, which is not the macOS
/// shelf: its cells keep their gap, Start sits where the floating layout put
/// it, and the whole row is offset by half the spread because that window
/// widens symmetrically around its centre. `a0` is the first app cell in
/// resting coordinates; the returned positions are in the grown window.
pub(crate) unsafe fn spread_floating(a0: i32, bw: i32, gap: i32, n: i32, start_x: i32, start_w: i32, icon: i32, advance: bool) -> Spread {
    let app_rest = (icon as f32).max(sc(10) as f32);
    let air = (bw as f32 - app_rest).max(sc(4) as f32);
    let off = (LAST_SPREAD.get() / 2.0).round() as i32;
    spread_inner(a0, bw, gap, a0 + off, n, start_w, start_x + off, app_rest, air, &[], advance)
}

unsafe fn spread_inner(a0: i32, bw: i32, gap: i32, edge0: i32, n: i32, start_w: i32, start_x: i32, app_rest: f32, air: f32, stacks: &[(i32, i32, f32, f32)], advance: bool) -> Spread {
    let factor = reflow(n, advance);
    let rest = |px: f32, strength: f32, max: f32, radius: f32| row_cells(a0, bw, gap, edge0, n, start_w, start_x, app_rest, air, stacks, factor, px, strength, max, radius).0;
    let Some((max, radius)) = personal_ui::magnification() else {
        if advance {
            MAG.set((0.0, 0.0, 0));
            LAST_SPREAD.set(0.0);
            MAG_GROW.set(0.0);
        }
        return rest(0.0, 0.0, 1.0, 1.0);
    };
    if n <= 1 && stacks.is_empty() {
        if advance {
            MAG.set((0.0, 0.0, 0));
            LAST_SPREAD.set(0.0);
            MAG_GROW.set(0.0);
        }
        return rest(0.0, 0.0, 1.0, 1.0);
    }
    // where the pointer wants the magnification: over the apps and
    // the stacks (hovering Downloads used to let the wave die under
    // it, shifting the folder away from the click). Only paint asks.
    let (mut px, mut strength, last) = MAG.get();
    if advance {
        thread_local! { static PTR: Cell<(u64, i32, i32, [i32; 4], bool)> = const { Cell::new((0, 0, 0, [0; 4], false)) }; }
        let now0 = now_ms();
        let (pt, wr, over_bar) = {
            let (at, px0, py0, r, over) = PTR.get();
            if now0.saturating_sub(at) < 8 && at != 0 {
                (POINT { x: px0, y: py0 }, RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }, over)
            } else {
                let (mut pt, mut wr): (POINT, RECT) = (zeroed(), zeroed());
                GetCursorPos(&mut pt);
                let bar = BAR.load(Relaxed) as HWND;
                let over = !bar.is_null() && !FULLSCREEN.load(Relaxed) && IsWindowVisible(bar) != 0 && GetWindowRect(bar, &mut wr) != 0 && pt.y >= wr.top && pt.y < wr.bottom && pt.x >= wr.left && pt.x < wr.right;
                PTR.set((now0, pt.x, pt.y, [wr.left, wr.top, wr.right, wr.bottom], over));
                (pt, wr, over)
            }
        };
        // pointer in resting coordinates: the grown window's left edge moved by half the spread
        let want_px = (pt.x - wr.left) as f32 - LAST_SPREAD.get() / 2.0;
        let row_end = stacks.last().map_or((a0 + (n - 2).max(0) * (bw + gap) + bw) as f32, |&(x, w, _, _)| (x + w) as f32);
        let want = if over_bar && want_px >= a0 as f32 - radius && want_px <= row_end + radius { 1.0 } else { 0.0 };
        let now = now_ms();
        if last != now {
            let dt = if last == 0 { 16.0 } else { now.saturating_sub(last).min(100) as f32 };
            if want > 0.0 {
                // entering from rest: start under the pointer, never slide in from where it left last time
                if strength <= 0.0 {
                    px = want_px;
                } else {
                    px += (want_px - px) * damp(dt, 40.0);
                }
            }
            let tau = if want > strength { 75.0 } else { 120.0 }; // up a little quicker than down, as the real dock settles
            strength += (want - strength) * damp(dt, tau);
            if (want - strength).abs() < 0.002 {
                strength = want;
            }
            if want > 0.0 && (want_px - px).abs() < 0.05 {
                px = want_px;
            }
            MAG.set((px, strength, now));
        }
        if strength != want || (want > 0.0 && px != want_px) {
            BUSY.set(true); // the next frame continues the glide, also after the pointer has left
        }
    }
    if strength <= 0.0 {
        if advance {
            LAST_SPREAD.set(0.0);
            MAG_GROW.set(0.0);
        }
        return rest(px, 0.0, max, radius);
    }
    let (sp, tallest) = row_cells(a0, bw, gap, edge0, n, start_w, start_x, app_rest, air, stacks, factor, px, strength, max, radius);
    if personal_ui::magnification_inplace() {
        // enlarge in place: cells (layout + hit test) stay at rest, only
        // the painted icon grows (mag_scale_at) into the extra height;
        // neighbours never shift. The extra height follows the capped
        // scale the paint will use, not the wave's tallest, or the
        // window grows taller than any icon needs.
        if advance {
            LAST_SPREAD.set(0.0);
            let peak = winrust_common::tepi_glass::DockCell { cx: px, cell_w: bw as f32, icon: app_rest, baseline_y: 0.0 };
            let capped = crate::tepi_glass::magnify_icons(&[peak], Some(px), strength.clamp(0.0, 1.0), inplace_params(max, radius, f32::MAX / 4.0))
                .first()
                .map_or(app_rest, |i| i.size);
            MAG_GROW.set((capped - app_rest + sc(4) as f32).max(0.0));
        }
        return rest(px, 0.0, max, radius);
    }
    if advance {
        MAG_GROW.set((tallest - app_rest + sc(4) as f32).max(0.0));
        // the spread the window really gained (rounded cells, stacks
        // included, reflow owed excluded), so resting coordinates and
        // the room layout measures stay exact
        let apps_rest = (n - 2).max(0) as f32 * bw as f32 + if n > 1 { bw as f32 * factor } else { 0.0 };
        let stacks_rest: i32 = stacks.iter().map(|&(_, w, _, _)| w).sum();
        LAST_SPREAD.set(sp.btn_w.iter().skip(1).sum::<i32>() as f32 - apps_rest + (sp.stack_w.iter().sum::<i32>() - stacks_rest) as f32);
    }
    sp
}

/// Whether the pointer is close enough to the app row for in-place
/// magnification to be up: over the bar and within `radius` of the row's
/// span. Pure, so the gate is testable without a pointer.
pub(crate) fn inplace_want(over_bar: bool, px: f32, row: (f32, f32), radius: f32) -> bool {
    over_bar && px >= row.0 - radius && px <= row.1 + radius
}

/// In-place magnification for a plain bar (geometry::inplace_bar): the
/// same one damped pointer state the dock wave uses, fed with the app
/// cells as they stand (`cells`: icon centre, the pitch the caps are
/// measured from, resting icon size; a labelled cell passes its icon
/// slot as the pitch, not its label width, so the grown icon stays off
/// the label). Cells never move — layout and hit tests stay at rest,
/// paint grows the icon via `mag_scale_at`, and MAG_GROW is the extra
/// window height the capped peak icon needs. Called from layout, so
/// paint, hit test and window size all read one state per frame.
pub(crate) unsafe fn inplace_tick(cells: &[(i32, i32, i32)]) {
    let Some((max, radius)) = personal_ui::magnification().filter(|_| personal_ui::magnification_inplace()) else {
        return;
    };
    if cells.is_empty() {
        MAG.set((0.0, 0.0, 0));
        MAG_GROW.set(0.0);
        return;
    }
    LAST_SPREAD.set(0.0); // in place: the window never widens, client x is resting x
    thread_local! { static PTR: Cell<(u64, i32, i32, [i32; 4], bool)> = const { Cell::new((0, 0, 0, [0; 4], false)) }; }
    let now0 = now_ms();
    let (pt, wr, over_bar) = {
        let (at, px0, py0, r, over) = PTR.get();
        if now0.saturating_sub(at) < 8 && at != 0 {
            (POINT { x: px0, y: py0 }, RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] }, over)
        } else {
            let (mut pt, mut wr): (POINT, RECT) = (zeroed(), zeroed());
            GetCursorPos(&mut pt);
            let bar = BAR.load(Relaxed) as HWND;
            let over = !bar.is_null() && !FULLSCREEN.load(Relaxed) && IsWindowVisible(bar) != 0 && GetWindowRect(bar, &mut wr) != 0 && pt.y >= wr.top && pt.y < wr.bottom && pt.x >= wr.left && pt.x < wr.right;
            PTR.set((now0, pt.x, pt.y, [wr.left, wr.top, wr.right, wr.bottom], over));
            (pt, wr, over)
        }
    };
    let want_px = (pt.x - wr.left) as f32;
    let row = (cells.iter().map(|c| c.0 - c.1 / 2).min().unwrap_or(0) as f32, cells.iter().map(|c| c.0 + c.1 / 2).max().unwrap_or(0) as f32);
    let want = if inplace_want(over_bar, want_px, row, radius) { 1.0 } else { 0.0 };
    let now = now_ms();
    let (mut px, mut strength, last) = MAG.get();
    if last != now {
        let dt = if last == 0 { 16.0 } else { now.saturating_sub(last).min(100) as f32 };
        if want > 0.0 {
            if strength <= 0.0 {
                px = want_px; // entering from rest: start under the pointer
            } else {
                px += (want_px - px) * damp(dt, 40.0);
            }
        }
        let tau = if want > strength { 75.0 } else { 120.0 };
        strength += (want - strength) * damp(dt, tau);
        if (want - strength).abs() < 0.002 {
            strength = want;
        }
        if want > 0.0 && (want_px - px).abs() < 0.05 {
            px = want_px;
        }
        MAG.set((px, strength, now));
    }
    if strength != want || (want > 0.0 && px != want_px) {
        BUSY.set(true);
    }
    if strength <= 0.0 {
        MAG_GROW.set(0.0);
        return;
    }
    // the extra height follows the capped icon paint will draw nearest
    // the pointer, not the uncapped wave peak
    let near = cells.iter().min_by_key(|c| (c.0 as f32 - px).abs() as i32).copied().unwrap_or((0, 1, 1));
    let peak = winrust_common::tepi_glass::DockCell { cx: px, cell_w: near.1.max(1) as f32, icon: near.2.max(1) as f32, baseline_y: 0.0 };
    let capped = crate::tepi_glass::magnify_icons(&[peak], Some(px), strength.clamp(0.0, 1.0), inplace_params(max, radius, f32::MAX / 4.0))
        .first()
        .map_or(near.2 as f32, |i| i.size);
    MAG_GROW.set((capped - near.2 as f32 + sc(4) as f32).max(0.0));
}

/// Damps the window's extra height toward what the wave wants this frame, by
/// elapsed time; asks for another frame while it is still moving. Shared by
/// the macOS shelf paint and the floating pill paint.
pub(crate) unsafe fn grow_step() {
    let grow_target = if personal_ui::magnification().is_some() { MAG_GROW.get() } else { 0.0 };
    let now = now_ms();
    let grow_now = GROW.get();
    if GROW_T.get() != now {
        let dt = if GROW_T.get() == 0 { 16.0 } else { now.saturating_sub(GROW_T.get()).min(100) as f32 };
        GROW_T.set(now);
        let next = grow_now + (grow_target - grow_now) * damp(dt, 75.0);
        GROW.set(if (grow_target - next).abs() < 0.5 { grow_target } else { next });
    }
    if GROW.get() != grow_target {
        BUSY.set(true); // the next frame continues the growth
    }
}

pub(crate) unsafe fn width() -> i32 {
    target_w()
}

thread_local! {
    static WIDTH_PENDING: Cell<bool> = const { Cell::new(false) };
}

/// The bar takes its new width when what is on it changed (asked for after the frame, not inside it).
/// Armed at most once and on a vsync-ish 16 ms, not a 1 ms spin that
/// re-ran layout between frames and made the resize land mid-paint.
pub(crate) unsafe fn follow_width(hwnd: HWND) {
    if WIDTH_PENDING.get() {
        return;
    }
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    if cr.right != target_w() || cr.bottom != bar_h() + grow_px() {
        WIDTH_PENDING.set(true);
        SetTimer(hwnd, 41, 16, None);
    }
}

pub(crate) unsafe fn width_step(hwnd: HWND) {
    KillTimer(hwnd, 41);
    WIDTH_PENDING.set(false);
    let mut old: RECT = zeroed();
    GetClientRect(hwnd, &mut old);
    let (x, w) = bar_x_w();
    let h = bar_h() + grow_px();
    SetWindowPos(hwnd, null_mut(), x, bar_y(), w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    // the pill region follows the wave resize, pill and grow strip
    // together (placement::pill_region decides glass vs DWM rounding)
    // the pill region (paint, every material) owns the shape; DWM
    // rounding on top of it was the ghost second outline
    let corner = if dock() || floating_bar() { 1 } else { pill_corner() };
    let dwm = DwmSetWindowAttribute(hwnd, 33, &corner as *const i32 as _, 4) == 0;
    pill_region(hwnd, w, dwm);
    // dirty only what the resize actually changed: the strip past the
    // old width/height (or the whole bar when it shrank, since content
    // reflows left). A full invalidate repainted every icon per resize.
    if w >= old.right && h >= old.bottom {
        let strip = RECT { left: old.right.min(w), top: 0, right: w, bottom: h };
        if strip.right > strip.left {
            InvalidateRect(hwnd, &strip, 0);
        }
        let strip = RECT { left: 0, top: old.bottom.min(h), right: w, bottom: h };
        if strip.bottom > strip.top {
            InvalidateRect(hwnd, &strip, 0);
        }
    } else {
        InvalidateRect(hwnd, null(), 0);
    }
    corner_place(hwnd);
}

// ---------- the corner ----------
//
// The bottom right corner of the screen shows the desktop, as the end of the Windows taskbar does. Nothing is drawn
// there: a window of 1/255 opacity (a fully clear one would not be clicked) in the bar's own strip, right of the bar.

static CORNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn corner_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let (down, up) = winrust_common::desktop::toggle_report();
            liquid::note(&format!("corner click: minimized {down}, restored {up}"));
            0
        }
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE: the click takes the focus from nobody
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// The corner is there whenever the dock is up, over the desktop and over an app alike (a maximized one that reaches
/// under the dock too: "show the desktop" is wanted most from inside an app). Only full screen keeps it away.
pub(crate) fn corner_wanted(full_screen: bool, dock_up: bool, dock: bool, picking: bool) -> bool {
    dock && dock_up && !full_screen && !picking
}

pub(crate) unsafe fn corner_hide() {
    let c = CORNER.load(Relaxed) as HWND;
    if !c.is_null() {
        ShowWindow(c, SW_HIDE);
    }
}

/// Puts the corner where it belongs (made on first use): right of the bar, in the strip the bar keeps free. Hidden
/// while something fills the whole screen (a film, a game): its corner is its own.
pub(crate) unsafe fn corner_place(bar: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, RegisterClassW, SetLayeredWindowAttributes, LWA_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP};
    let mut c = CORNER.load(Relaxed) as HWND;
    if c.is_null() {
        let class = wide("topbar-corner");
        let inst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(corner_proc);
        wc.hInstance = inst;
        wc.lpszClassName = class.as_ptr();
        wc.hbrBackground = GetStockObject(BLACK_BRUSH) as _;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc);
        c = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), inst, null());
        if c.is_null() {
            return;
        }
        SetLayeredWindowAttributes(c, 0, 1, LWA_ALPHA);
        CORNER.store(c as isize, Relaxed);
    }
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    // the bar's own test (it is out of the way then too), and a look of its own: the bar's settles for a moment
    // first, and a click in that moment would be the film's
    let full = crate::FULLSCREEN.load(Relaxed) || crate::fullscreen_now(bar);
    let mut b: RECT = zeroed();
    GetWindowRect(bar, &mut b);
    // Not while a region of the screen is being picked either: the corner was raised over the dimmed screen again
    // every second, so a selection begun in it (the dock's right end, say) showed the desktop instead.
    if !corner_wanted(full, IsWindowVisible(bar) != 0, crate::mac_dock(), crate::clip::running()) {
        ShowWindow(c, SW_HIDE);
        return;
    }
    let w = sc(72).min(sw - b.right - sc(2)).max(sc(5));
    let h = (sh - b.top + sc(2)).clamp(sc(20), sc(90));
    // it is topmost from its creation on: once shown it keeps its place in the order, as the bar does, instead of
    // climbing over whatever came up since (a screen capture's overlay, a menu)
    let keep = if IsWindowVisible(c) != 0 { SWP_NOZORDER } else { 0 };
    SetWindowPos(c, HWND_TOPMOST, sw - w, sh - h, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW | keep);
}

/// Apps may reach under the dock: "fill the screen" is chosen, or some apps are set to. The dock keeps no strip of
/// the screen then, because Windows lets a maximized window be made smaller than the work area but never larger:
/// everything fills, and fit_app shortens the windows that are to stop above the dock.
pub(crate) fn floats() -> bool {
    i18n::style::glass_cfg().fill || !i18n::style::dock_apps().is_empty()
}

/// This window's app takes the whole screen when maximized (the setting, turned around for the apps in dock-apps.txt).
unsafe fn fills(w: HWND) -> bool {
    let exe = exe_of(w);
    let name = exe.rsplit('\\').next().unwrap_or("").to_lowercase();
    i18n::style::glass_cfg().fill != (!name.is_empty() && i18n::style::dock_apps().contains(&name))
}

/// The frame a maximized window of this bar's screen hangs over the edges by, None for any other window.
unsafe fn zoomed_here(w: HWND) -> Option<(RECT, i32)> {
    if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || IsZoomed(w) == 0 {
        return None;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    let frame = -r.left;
    ((0..=sc(16)).contains(&frame) && r.right == GetSystemMetrics(SM_CXSCREEN) + frame && r.top == -frame).then_some((r, frame))
}

/// A maximized window gets the height its app is set to: the whole screen, or down to the dock. Only the size
/// changes, as when the work area changes: the window stays maximized.
pub(crate) unsafe fn fit_app(w: HWND) {
    if !crate::mac_dock() || i18n::style::autohide() || !floats() || IsHungAppWindow(w) != 0 {
        return;
    }
    let Some((r, frame)) = zoomed_here(w) else { return };
    if crate::bare(GetWindowLongW(w, GWL_STYLE) as u32) {
        return; // in full screen (a video): never cut down to the dock
    }
    let sh = GetSystemMetrics(SM_CYSCREEN);
    let want = if fills(w) { sh } else { sh - bar_h() - dock_gap() } + frame;
    if (r.bottom - want).abs() > 1 {
        SetWindowPos(w, null_mut(), 0, 0, r.right - r.left, want - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// The dock lies over an app that fills the screen and is set to get out of its way: the topmost window that
/// reaches under the dock is such a maximized one.
pub(crate) unsafe fn covered(bar: HWND) -> bool {
    if !floats() || i18n::style::glass_cfg().float || i18n::style::autohide() {
        return false;
    }
    app_under(bar)
}

/// The topmost window that reaches under the dock is an app that fills the screen (maximized and set to, or snapped
/// to a side): what shows around the dock is the app, not the desktop.
pub(crate) unsafe fn app_under(bar: HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let top = sh - bar_h() - dock_gap();
    let (x, bw) = bar_x_w();
    let mut w = GetTopWindow(null_mut());
    let mut left = 400; // never the whole list: the answer is near the top
    while !w.is_null() && left > 0 {
        left -= 1;
        let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        let mut r: RECT = zeroed();
        let mut cloak = 0u32;
        if w != bar && IsWindowVisible(w) != 0 && IsIconic(w) == 0 && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) == 0 && GetWindowRect(w, &mut r) != 0 && r.bottom > top + sc(4) && r.right > x && r.left < x + bw && r.top < sh && r.left < sw {
            DwmGetWindowAttribute(w, 14, &mut cloak as *mut u32 as _, 4); // DWMWA_CLOAKED: another desktop's, or a sleeping store app's
            if cloak == 0 {
                let mut cls = [0u16; 32];
                let n = GetClassNameW(w, cls.as_mut_ptr(), 32).max(0) as usize;
                if matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW" | "RustExplorer") {
                    return false; // the desktop
                }
                // a maximized app that fills the screen, or a window snapped to a side (it runs the screen's whole height)
                return match zoomed_here(w) {
                    Some(_) => fills(w),
                    None => IsZoomed(w) == 0 && r.top >= -sc(16) && r.top <= sc(2) && r.bottom >= sh && r.bottom <= sh + sc(16),
                };
            }
        }
        w = GetWindow(w, GW_HWNDNEXT);
    }
    false
}

/// The apps on the dock, written down for Oxid's settings app when they change (it lists them for the exceptions).
unsafe fn seen_apps() {
    thread_local! { static LAST: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) }; }
    let n = BTNS.with_borrow(|b| b.len());
    let mut v: Vec<(String, String)> = vec![];
    for i in 1..n {
        let Some((p, w, pin_id, stem)) = button_app(i) else { continue };
        let file = p.rsplit('\\').next().unwrap_or("").to_lowercase();
        if file.ends_with(".exe") && !is_host(&p) && !v.iter().any(|x| x.0 == file) {
            let name = real_name(&p, w, &pin_id);
            v.push((file, if name.is_empty() { stem } else { name }));
        }
    }
    if LAST.with_borrow(|l| *l != v) {
        i18n::style::set_dock_seen(&v);
        LAST.set(v);
    }
}

/// Once a second: when the window in front lies under the bar (or just left), the glass copies the screen again.
/// A maximized window never does: the bar keeps its own strip.
pub(crate) unsafe fn tick(hwnd: HWND) {
    let fg = GetForegroundWindow();
    let (mut over, mut at) = (false, [0; 4]);
    if !fg.is_null() && fg != hwnd && IsIconic(fg) == 0 && IsWindowVisible(fg) != 0 && IsWindowVisible(hwnd) != 0 {
        let (mut r, mut b): (RECT, RECT) = (zeroed(), zeroed());
        GetWindowRect(fg, &mut r);
        GetWindowRect(hwnd, &mut b);
        // a maximized window hangs over its edges by its (invisible) frame: that part does not count
        let frame = if IsZoomed(fg) != 0 {
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            let mon_left = if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 { mi.rcMonitor.left } else { 0 };
            (mon_left - r.left).clamp(0, sc(16))
        } else {
            0
        };
        over = r.bottom - frame > b.top && r.top < b.bottom && r.right > b.left && r.left < b.right;
        at = [r.left, r.top, r.right, r.bottom];
    }
    // "fill the screen" switched, or the list of exceptions changed: the strip comes or goes, the windows follow
    thread_local! { static FIT: RefCell<Option<(bool, Vec<String>)>> = const { RefCell::new(None) }; }
    fit_app(fg);
    let now = (i18n::style::glass_cfg().fill, i18n::style::dock_apps());
    if FIT.with_borrow(|f| f.as_ref() != Some(&now)) {
        let first = FIT.replace(Some(now)).is_none();
        if !first {
            place(hwnd);
        }
        BTNS.with_borrow(|b| b.iter().flat_map(|b| &b.wins).for_each(|&w| fit_app(w)));
    }
    seen_apps();
    // what lies under the glass moves (a page scrolls): looked at again every other second (the setting: every one
    // to ten, or never), not while the bar is in use. The new look is blended in, not swapped (fade.rs).
    thread_local! { static AGE: Cell<u32> = const { Cell::new(0) }; }
    let age = AGE.get() + 1;
    AGE.set(age);
    let every = i18n::style::glass_cfg().look as u32;
    if over && every > 0 && age.is_multiple_of(every) && HOT.get() == NONE && !fly::any_open() {
        liquid::refresh(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
    corner_place(hwnd);
    bell_tick(hwnd);
    let (was, was_at) = UNDER.replace((over, at));
    if over != was || (over && at != was_at) {
        liquid::refresh(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// An app starts (or asks for attention): its icon bounces until a window shows up (at most a few seconds).
pub(crate) unsafe fn bounce(key: isize, attention: bool) {
    BOUNCE.with_borrow_mut(|m| {
        m.entry(key).or_insert((now_ms(), attention));
    });
    let bar = BAR.load(Relaxed) as HWND;
    // coalesce: a bounce during an already-queued repaint needs no
    // second full-bar invalidate
    if !bar.is_null() && GetUpdateRect(bar, null_mut(), 0) == 0 {
        InvalidateRect(bar, null(), 0);
    }
}

/// How high the icon of `key` is in its bounce now (0 = resting). `running`: its window is up, the launch bounce ends
/// with the hop it is in.
unsafe fn hop(key: isize, running: bool, attention: bool) -> f32 {
    const PERIOD: f32 = 420.0;
    let now = now_ms();
    if attention {
        BOUNCE.with_borrow_mut(|m| {
            m.entry(key).or_insert((now, true));
        });
    }
    let Some((t0, att)) = BOUNCE.with_borrow(|m| m.get(&key).copied()) else { return 0.0 };
    let t = now.saturating_sub(t0) as f32;
    let n = (t / PERIOD).floor();
    // a launch hops until the window shows (12 s at most); attention hops three times and rests, again while it flashes
    let over = if att { !attention && n >= 1.0 || n >= 3.0 } else { running && n >= 1.0 || t > 12_000.0 };
    if over {
        BOUNCE.with_borrow_mut(|m| m.remove(&key));
        if att && attention {
            // still flashing: a pause, then three more hops
            BOUNCE.with_borrow_mut(|m| m.insert(key, (now + 1600, true)));
        }
        return 0.0;
    }
    if t < 0.0 || now < t0 {
        return 0.0;
    }
    BUSY.set(true);
    let p = (t % PERIOD) / PERIOD;
    (std::f32::consts::PI * p).sin() * if att { 0.7 } else { 1.0 }
}

/// GDI+ bitmap of an icon with its alpha (GdipCreateBitmapFromHICON drops it), cached by handle.
unsafe fn bitmap_of(ic: HICON) -> *mut GpBitmap {
    if ic.is_null() {
        return null_mut();
    }
    if let Some(b) = BMPS.with_borrow(|m| m.get(&(ic as isize)).map(|b| b.0)) {
        return b as *mut GpBitmap;
    }
    let mut ii: ICONINFO = zeroed();
    if GetIconInfo(ic, &mut ii) == 0 {
        return null_mut();
    }
    let mut bm: BITMAP = zeroed();
    let src = if ii.hbmColor.is_null() { ii.hbmMask } else { ii.hbmColor };
    GetObjectW(src, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
    let (w, h) = (bm.bmWidth, if ii.hbmColor.is_null() { bm.bmHeight / 2 } else { bm.bmHeight });
    let mut out = null_mut();
    if w > 0 && h > 0 && !ii.hbmColor.is_null() {
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: 0, ..zeroed() };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(null_mut());
        GetDIBits(dc, ii.hbmColor, 0, h as u32, px.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
        if !px.chunks(4).any(|p| p[3] != 0) {
            // an old icon without alpha: the mask says what is transparent
            let mut m = vec![0u8; (w * h * 4) as usize];
            GetDIBits(dc, ii.hbmMask, 0, h as u32, m.as_mut_ptr() as _, &mut bi, DIB_RGB_COLORS);
            for (p, q) in px.chunks_mut(4).zip(m.chunks(4)) {
                p[3] = if q[0] == 0 { 255 } else { 0 };
            }
        }
        ReleaseDC(null_mut(), dc);
        let mut b: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromScan0(w, h, w * 4, PIXEL_FORMAT_32BPP_ARGB, px.as_mut_ptr(), &mut b) == 0 && !b.is_null() {
            BMPS.with_borrow_mut(|m| {
                if m.len() > 400 {
                    forget_icons_in(m);
                }
                m.insert(ic as isize, (b as usize, px));
            });
            out = b;
        }
    }
    if !ii.hbmColor.is_null() {
        DeleteObject(ii.hbmColor);
    }
    if !ii.hbmMask.is_null() {
        DeleteObject(ii.hbmMask);
    }
    out
}

unsafe fn forget_icons_in(m: &mut HashMap<isize, (usize, Vec<u8>)>) {
    for (b, _) in m.values() {
        GdipDisposeImage(*b as *mut GpImage);
    }
    m.clear();
}

/// Drops the cached bitmaps (the icons were loaded again: their handles may be reused).
pub(crate) unsafe fn forget_icons() {
    BMPS.with_borrow_mut(|m| forget_icons_in(m));
}

/// A GDI+ canvas over `dc`, smoothing on.
pub(crate) unsafe fn canvas(dc: HDC) -> *mut GpGraphics {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 {
        return null_mut();
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
    g
}

/// Draws `ic` at (x, y) `s` px wide, smoothly scaled; `dark` 0..1 dims it (pressed). Falls back to DrawIconEx.
pub(crate) unsafe fn draw_icon(dc: HDC, ic: HICON, x: f32, y: f32, s: f32, dark: f32) {
    let b = bitmap_of(ic);
    let g = if b.is_null() { null_mut() } else { canvas(dc) };
    if g.is_null() {
        DrawIconEx(dc, x as i32, y as i32, ic, s as i32, s as i32, 0, null_mut(), DI_NORMAL);
        return;
    }
    let (mut bw, mut bh) = (0u32, 0u32);
    windows_sys::Win32::Graphics::GdiPlus::GdipGetImageWidth(b as *mut GpImage, &mut bw);
    windows_sys::Win32::Graphics::GdiPlus::GdipGetImageHeight(b as *mut GpImage, &mut bh);
    if (s - bw as f32).abs() < 0.5 {
        // drawn at its own size: nothing to resample
        GdipSetInterpolationMode(g, windows_sys::Win32::Graphics::GdiPlus::InterpolationModeNearestNeighbor);
    }
    let mut attrs: *mut GpImageAttributes = null_mut();
    if dark > 0.01 {
        let k = 1.0 - 0.45 * dark.min(1.0);
        let mut m: ColorMatrix = zeroed();
        m.m[0] = k;
        m.m[6] = k;
        m.m[12] = k;
        m.m[18] = 1.0;
        m.m[24] = 1.0;
        GdipCreateImageAttributes(&mut attrs);
        GdipSetImageAttributesColorMatrix(attrs, ColorAdjustTypeDefault, 1, &m, null(), ColorMatrixFlagsDefault);
    }
    GdipDrawImageRectRect(g, b as *mut GpImage, x, y, s, s, 0.0, 0.0, bw as f32, bh as f32, UnitPixel, attrs, 0, null_mut());
    if !attrs.is_null() {
        GdipDisposeImageAttributes(attrs);
    }
    GdipDeleteGraphics(g);
}

/// A rounded rectangle path (`rad` = corner radius) in `g`.
unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, rad: f32) -> *mut GpPath {
    let d = (2.0 * rad).min(w).min(h).max(0.5);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

fn argb(c: u32, a: f32) -> u32 {
    ((a.clamp(0.0, 1.0) * 255.0).round() as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// A hairline on glass (dividers, separators in panels): solid, a step off the glass.
pub(crate) fn hair() -> u32 {
    if style().light() { rgb(198, 201, 208) } else { rgb(72, 72, 78) }
}

pub(crate) unsafe fn fill_round(dc: HDC, x: f32, y: f32, w: f32, h: f32, rad: f32, c: u32, a: f32) {
    if a <= 0.004 || w <= 0.0 || h <= 0.0 || liquid::fill(dc, x, y, w, h, rad, c, a) {
        return;
    }
    let g = canvas(dc);
    if g.is_null() {
        return;
    }
    let path = round_path(x, y, w, h, rad);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c, a), &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// A soft rounded wash over the glass (hover, the app in front, the open panel's item) of strength `a`: a veil of
/// white on dark glass, of black on light glass.
pub(crate) unsafe fn wash(dc: HDC, r: RECT, a: f32, rad: i32) {
    let (c, a) = if style().light() { (rgb(20, 24, 34), a * 0.62) } else { (rgb(255, 255, 255), a) };
    fill_round(dc, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, rad as f32, c, a);
}

/// Start: four rounded squares in the text colour.
unsafe fn start_mark(dc: HDC, cx: f32, cy: f32, s: f32, c: u32, a: f32) {
    let gap = (s * 0.1).round().max(1.0);
    let q = ((s - gap) / 2.0).round();
    let (x, y) = ((cx - q - gap / 2.0).round(), (cy - q - gap / 2.0).round());
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        fill_round(dc, x + i as f32 * (q + gap), y + j as f32 * (q + gap), q, q, q * 0.22, c, a);
    }
}

/// A magnifier, drawn (the icon font is sized by the icon setting, a drawn one stays crisp at any size).
unsafe fn magnifier(dc: HDC, cx: f32, cy: f32, s: f32, c: u32, a: f32) {
    let g = canvas(dc);
    if g.is_null() {
        return;
    }
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(argb(c, a), (s * 0.13).max(1.0), UnitPixel, &mut pen);
    let d = s * 0.68;
    let (x, y) = (cx - s / 2.0, cy - s / 2.0);
    windows_sys::Win32::Graphics::GdiPlus::GdipDrawEllipse(g, pen, x, y, d, d);
    GdipDrawLine(g, pen, x + d * 0.86, y + d * 0.86, x + s, y + s);
    GdipDeletePen(pen);
    GdipDeleteGraphics(g);
}

/// A folder, drawn: body with a tab, tinted per stack so folders tell apart at a glance.
pub(crate) unsafe fn folder_mark(dc: HDC, cx: f32, cy: f32, s: f32, tint: u32) {
    let (w, h) = (s * 1.15, s * 0.88);
    let (x, y) = (cx - w / 2.0, cy - h / 2.0);
    fill_round(dc, x, y, w * 0.46, h * 0.30, s * 0.10, mix(tint, pal().bg, 0.25), 1.0); // the tab
    fill_round(dc, x, y + h * 0.16, w, h * 0.84, s * 0.14, tint, 1.0); // the body
    fill_round(dc, x + w * 0.07, y + h * 0.30, w * 0.86, h * 0.10, s * 0.05, mix(tint, rgb(255, 255, 255), 0.35), 0.8); // paper edge
}

/// The magnifier for the macOS overlays (macui.rs), same drawn shape as the dock's.
pub(crate) unsafe fn magnifier_pub(dc: HDC, cx: i32, cy: i32, s: i32, c: u32) {
    magnifier(dc, cx as f32, cy as f32, s as f32, c, 0.7);
}

/// An upright hairline (a divider).
unsafe fn divider(dc: HDC, x: i32, top: i32, bottom: i32) {
    let h = bottom - top;
    let air = (h as f32 * 0.28).min(sc(13) as f32); // a small dock keeps a line worth the name
    fill_round(dc, x as f32, top as f32 + air, sc(i18n::style::glass_tokens().border_width as i32).max(1) as f32, h as f32 - 2.0 * air, 0.0, pal().text, 0.2);
}

/// The product name of an exe ("Google Chrome"), else its file name; cached.
pub(crate) unsafe fn app_name(exe: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    if let Some(n) = NAMES.with_borrow(|m| m.get(exe).cloned()) {
        return n;
    }
    let stem = || std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let w = wide(exe);
    let size = GetFileVersionInfoSizeW(w.as_ptr(), null_mut());
    let mut name = String::new();
    if size > 0 {
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, buf.as_mut_ptr() as _) != 0 {
            // the first language / code page the file lists
            let (mut p, mut n) = (null_mut(), 0u32);
            if VerQueryValueW(buf.as_ptr() as _, wide(r"\VarFileInfo\Translation").as_ptr(), &mut p, &mut n) != 0 && n >= 4 {
                let (lang, cp) = (*(p as *const u16), *(p as *const u16).add(1));
                for key in ["FileDescription", "ProductName"] {
                    let q = wide(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{key}"));
                    let (mut v, mut vn) = (null_mut(), 0u32);
                    if VerQueryValueW(buf.as_ptr() as _, q.as_ptr(), &mut v, &mut vn) != 0 && vn > 1 {
                        let s = String::from_utf16_lossy(std::slice::from_raw_parts(v as *const u16, vn as usize - 1)).trim().to_string();
                        if !s.is_empty() && s.len() < 48 {
                            name = s;
                            break;
                        }
                    }
                }
            }
        }
    }
    if name.is_empty() {
        name = stem();
    }
    NAMES.with_borrow_mut(|m| m.insert(exe.to_string(), name.clone()));
    name
}

/// What people call the app: its name in the Start menu (a store app's by its app id, any other by the exe its
/// shortcut starts), else what the exe says of itself. "" when nothing is known. `w` is a window of it, if one is open;
/// `pin_id` the app id its pin carries, if it is pinned.
pub(crate) unsafe fn real_name(exe: &str, w: HWND, pin_id: &str) -> String {
    thread_local! { static IDS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new()); } // store app ids, by exe
    let low = exe.to_lowercase();
    let mut id = pin_id.to_lowercase();
    if id.is_empty() && !w.is_null() {
        if is_host(exe) {
            id = win_aumid(w); // a store app in Windows' frame window: the window carries the id
        } else if low.contains("\\windowsapps\\") {
            id = IDS.with_borrow(|m| m.get(&low).cloned()).unwrap_or_else(|| {
                let mut pid = 0;
                GetWindowThreadProcessId(w, &mut pid);
                let id = proc_aumid(pid).to_lowercase();
                IDS.with_borrow_mut(|m| m.insert(low.clone(), id.clone()));
                id
            });
        }
    }
    // A store app that is not running (pinned to Start by its program file) has no window to ask for its id. Its
    // folder names the package: "...\WindowsApps\Microsoft.ScreenSketch_11.2610.23.0_x64__8wekyb3d8bbwe\..." is
    // the family microsoft.screensketch_8wekyb3d8bbwe, and the app ids of the Start menu begin with that and a "!".
    let family = low.split_once("\\windowsapps\\").and_then(|(_, rest)| {
        let parts: Vec<&str> = rest.split('\\').next()?.split('_').collect();
        (parts.len() >= 5).then(|| format!("{}_{}!", parts[0], parts[parts.len() - 1]))
    });
    let found = fly::APP_NAMES.lock().unwrap().as_ref().and_then(|(exes, ids)| {
        ids.get(&id)
            .filter(|_| !id.is_empty())
            .or_else(|| exes.get(&low))
            .or_else(|| family.as_ref().filter(|_| id.is_empty()).and_then(|f| ids.iter().find(|(k, _)| k.starts_with(f.as_str())).map(|(_, v)| v)))
            .cloned()
    });
    match found {
        Some(n) => n,
        None if low.is_empty() || is_host(exe) => String::new(),
        None if low.ends_with("\\explorer.exe") => t!("Проводник", "File Explorer", ja: "エクスプローラー", pt: "Explorador de Arquivos", zh: "文件资源管理器", cs: "Průzkumník souborů", es: "Explorador de archivos", de: "Explorer", fr: "Explorateur de fichiers", tr: "Dosya Gezgini", tw: "檔案總管", ko: "파일 탐색기").into(),
        None => app_name(exe),
    }
}

/// Dock button `i`'s app: (exe path, a window of it or null, its pin's app id, its pin's file name).
unsafe fn button_app(i: usize) -> Option<(String, HWND, String, String)> {
    BTNS.with_borrow(|b| {
        let b = b.get(i)?;
        PINS.with_borrow(|pins| {
            let pin = b.pin.and_then(|p| pins.get(p));
            let w = b.wins.first().copied().unwrap_or(null_mut());
            let exe = if w.is_null() { pin.map(|p| p.target.clone()).unwrap_or_default() } else { exe_of(w) };
            let stem = pin.map(|p| std::path::Path::new(&wstr_of(&p.lnk)).file_stem().unwrap_or_default().to_string_lossy().into_owned()).unwrap_or_default();
            Some((exe, w, pin.map(|p| p.aumid.clone()).unwrap_or_default(), stem))
        })
    })
}

/// The name label of dock button `i`: the app's name (not a window title, as on a Mac).
pub(crate) unsafe fn label(i: i32) -> String {
    if i == 0 {
        return t!("Пуск", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작").into();
    }
    let Some((exe, w, pin_id, stem)) = button_app(i as usize) else { return String::new() };
    let name = real_name(&exe, w, &pin_id);
    if !name.is_empty() {
        name
    } else if !stem.is_empty() {
        stem
    } else if !w.is_null() && !win_title(w).is_empty() {
        win_title(w)
    } else if let Some(stem) = std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()) {
        stem // a tooltip always names its app, never an empty box
    } else {
        t!("Приложение", "App", ja: "アプリ", pt: "Aplicativo", zh: "应用", cs: "Aplikace", es: "Aplicación", de: "App", fr: "Application", tr: "Uygulama", tw: "應用程式", ko: "앱").into()
    }
}

/// The hover tooltip of dock button `i`: the name plus its state
/// ("Terminal · Open", "Files · 3 windows", "Music · Pinned"), in the
/// current language. `label` stays the plain name for group titles.
pub(crate) unsafe fn tooltip(i: i32) -> String {
    let name = label(i);
    if i <= 0 || name.is_empty() {
        return name;
    }
    let (windows, pinned) = BTNS.with_borrow(|b| b.get(i as usize).map(|b| (b.wins.len(), b.pin.is_some())).unwrap_or((0, false)));
    winrust_common::dock_groups::tooltip_text(&name, windows, pinned)
}

/// The menu-bar clock as macOS writes it: weekday, day, month, then the
/// time ("Fri 25 Dec  19:29"), never time-first with a bullet.
fn menu_clock(date: &str, time: &str) -> String {
    format!("{date}  {time}")
}

/// The date and the time on one line.
pub(crate) unsafe fn clock_line() -> String {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let mut b = [0u16; 40];
    let n = GetDateFormatW(0x0400, 0, &t, wide("ddd d MMM").as_ptr(), b.as_mut_ptr(), 40).max(1) as usize - 1;
    menu_clock(&String::from_utf16_lossy(&b[..n]), &clock_texts().0)
}

/// Paints the shelf over its glass. Returns the content's right edge,
/// where the dock extras' reserved zone ends.
pub(crate) unsafe fn paint(hwnd: HWND, dc: HDC, cr: RECT, fonts: [HFONT; 4]) -> i32 {
    let [_, f_small, _, _] = fonts;
    // the window may be taller than the resting dock (magnification): everything but the
    // magnified icons lives in the bottom `h` px, the extra room is above them
    let h = bar_height().min(cr.bottom);
    let oy = cr.bottom - h;
    let _l = liquid::Span::new("    layout");
    let l = layout_paint(hwnd, cr.right); // the frame snapshot hit/tooltip read
    drop(_l);
    let fg = GetForegroundWindow();
    let hot = HOT.get();
    let ink = pal().text;
    let rest = icon_rest();
    let mid = oy + h / 2;
    let n = primary_n() as i32;
    let tile = |x: i32, w: i32| {
        let m = (w / 6).min(sc(4));
        RECT { left: x + m, top: oy + sc(3), right: x + w - m, bottom: oy + h - sc(3) }
    };
    let lit = |k: i32, on: bool| hv(k, on) * 0.1 + press_t(k) * 0.07;
    // a hovered tile's corner: the shared glass radius plus one (sc(9) by default)
    let tile_rad = sc(i18n::style::glass_tokens().radius as i32 + 1);

    // Start
    let start_w = l.btn_width(0);
    wash(dc, tile(l.start_x, start_w), lit(0, hot == 0 || fly::is_open(fly::Kind::Start)), tile_rad);
    // the lead marks swell with the same wave as the apps (mag_scale_at)
    let start_s = (rest * 0.68 * mag_scale_at(l.start_x + start_w / 2, 1.45, start_w as f32, rest * 0.68)).round();
    start_mark(dc, l.start_x as f32 + start_w as f32 / 2.0, (oy + h / 2 + (rest * 0.68) as i32 / 2) as f32 - start_s / 2.0, start_s, ink, 0.9 - 0.3 * press_t(0));

    if n > 1 && (stacks_w() > 0 || extras_reserve() > 0) {
        divider(dc, apps_x0() - divider_room() / 2, oy, oy + h);
    }
    let _a = liquid::Span::new("    apps");

    // the apps: a tile behind the one in front, a short line under each running one
    let a0 = apps_x0();
    let apps_limit = if l.stacks.1 > 0 { (l.stacks.0 - divider_room() / 2).max(a0) } else { (l.apps.0 - divider_room()).max(a0) };
    let app_rest = if l.bw >= cell() {
        rest
    } else {
        let air = (sc(18) as f32 * l.bw as f32 / cell().max(1) as f32).round().clamp(sc(4) as f32, sc(18) as f32);
        rest.min((l.bw as f32 - air).max(sc(10) as f32))
    };
    // opt-in dock magnification (personal.txt): layout's spread already moved the cells from the
    // one damped state; the window height follows the tallest icon that state wants (MAG_GROW),
    // damped by the same elapsed time, resized by follow_width after the frame. Entering, moving
    // and leaving are one motion: cells, icons and shelf never settle in separate pieces.
    let magnify = personal_ui::magnification().filter(|_| MAG.get().1 > 0.0);
    grow_step();
    let saved = SaveDC(dc);
    IntersectClipRect(dc, a0 - sc(24), 0, apps_limit, cr.bottom);
    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().take(PRIMARY_N.get()).enumerate().skip(1) {
            let k = i as i32;
            let x = l.btn_pos(k);
            if x >= apps_limit {
                break;
            }
            let bw_i = l.btn_width(k);
            let cx = x as f32 + bw_i as f32 / 2.0;
            let act = b.wins.contains(&fg);
            let tp = press_t(k);
            let key = b.pin.map(|p| -(p as isize) - 1).or_else(|| b.wins.first().map(|&w| w as isize)).unwrap_or(0);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w)));
            // the icon's size is its cell's spread (layout) less its air, bottom-anchored on the
            // one baseline every icon shares; capped only by the room the window has this frame,
            // so its top never leaves the window while the shelf is still growing
            let air = (l.bw as f32 - app_rest).max(sc(4) as f32);
            let full = if personal_ui::magnification_inplace() {
                app_rest * mag_scale_at(cx.round() as i32, personal_ui::magnification().map_or(1.0, |(m, _)| m), l.bw as f32, app_rest)
            } else {
                (bw_i as f32 - air).max(app_rest)
            };
            let room = (oy as f32 + h as f32 / 2.0 + app_rest / 2.0 - sc(1) as f32).max(app_rest);
            let s = (full.min(room) * (0.7 + 0.3 * appear(key)) * (bw_i as f32 / l.bw.max(1) as f32).clamp(0.0, 1.0)).round(); // reflow: icon grows with its cell
            let tile_top = (oy as f32 + h as f32 / 2.0 + app_rest / 2.0 - s - sc(3) as f32).max(0.0) as i32;
            // no hover/active tile in a mac dock: the wave and the dot say it; only the press washes
            wash(dc, RECT { left: x + sc(2), top: tile_top, right: x + bw_i - sc(2), bottom: oy + h - sc(3) }, tp * 0.07, tile_rad);
            let lift = hop(key, !b.wins.is_empty(), att) * sc(4) as f32;
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic };
            if !ic.is_null() {
                // bottom-anchored: a magnified icon grows upward into the extra room
                draw_icon(dc, ic, (cx - s / 2.0).round(), (oy as f32 + h as f32 / 2.0 + app_rest / 2.0 - s - sc(1) as f32 - lift).round(), s, tp);
            }
            if !b.wins.is_empty() && (i18n::style::glass_cfg().dots || magnify.is_some() || l.stacks.1 > 0) {
                // Tepi: one dot per window, at most three, focused brightest
                let c = if att { pal().accent } else { ink };
                for (dx, r, a) in winrust_common::tepi_glass::window_dots(b.wins.len(), act, cx, sc(1) as f32) {
                    let d = (r * 2.0).max(2.0);
                    fill_round(dc, dx - d / 2.0, (oy + h) as f32 - sc(5) as f32 * 0.5 - d, d, d, d / 2.0, c, if att { 0.95 } else { a });
                }
            }
        }
    });
    RestoreDC(dc, saved);
    let apps_right = if n > 1 { (l.btn_pos(n - 1) + l.btn_width(n - 1)).min(apps_limit) } else { a0 - divider_room() };
    if l.stacks.1 > 0 || extras_reserve() > 0 {
        divider(dc, apps_right + divider_room() / 2, oy, oy + h);
    }
    // folder stacks: one cell per folder after the apps, a drawn folder and its name
    if l.stacks.1 > 0 {
        let tints = [rgb(96, 165, 250), rgb(52, 199, 123), rgb(250, 176, 96), rgb(196, 141, 250)];
        for (i, (_, label)) in stacks().iter().enumerate() {
            // the painted wave cell is the hit cell: folder and label
            // stay inside it at every magnification strength
            let (x, cw) = (l.stack_x.get(i).copied().unwrap_or(l.stacks.0), l.stack_w.get(i).copied().unwrap_or(stack_cell()));
            wash(dc, tile(x, cw), lit(STACK - i as i32, hot == STACK - i as i32), tile_rad);
            let air = (stack_cell() as f32 - rest * 0.80).max(sc(4) as f32);
            let f_s = if personal_ui::magnification_inplace() {
                (rest * 0.80 * mag_scale_at(x + cw / 2, 1.35, stack_cell() as f32, rest * 0.80)).min((cw - sc(8)).max(1) as f32)
            } else {
                (cw as f32 - air).max(rest * 0.80)
            };
            folder_mark(dc, x as f32 + cw as f32 / 2.0, (mid - sc(7)) as f32 + (rest * 0.80 - f_s) / 2.0, f_s, tints[i % tints.len()]);
            SelectObject(dc, f_small);
            text(dc, label, RECT { left: x + sc(2), top: oy + h - sc(18), right: x + cw - sc(2), bottom: oy + h - sc(2) }, ink, DT_CENTER);
        }
        if extras_reserve() > 0 {
            divider(dc, l.stacks.0 + l.stacks.1 + divider_room() / 2, oy, oy + h);
        }
    }

    drop(_a);
    // no right group in the dock: tray, status and clock are the menu
    // bar's (macui.rs). The return is where the opt-in extras' zone ends.
    cr.right - pad()
}

/// The bar's corner radius for a bar `h` px tall (the roundness setting: nearly square .. capsule).
pub(crate) fn radius(h: i32) -> i32 {
    if !crate::mac_dock() {
        return 0;
    }
    let k = i18n::style::glass_cfg().round as f32 / 100.0;
    ((h as f32 / 2.0) * (0.12 + 0.88 * k)) as i32
}

/// A 32-bit top-down DIB section (a glass window's back buffer), and its pixels.
pub(crate) unsafe fn dib(wdc: HDC, w: i32, h: i32) -> (HBITMAP, *mut u32) {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w.max(1), biHeight: -h.max(1), biPlanes: 1, biBitCount: 32, biCompression: 0, ..zeroed() };
    let mut bits = null_mut();
    let bmp = CreateDIBSection(wdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (bmp, bits as *mut u32)
}

/// A first install: opens the welcome page of Oxid's settings, once. The mark is written before the page opens, so a
/// bar that starts again in the meantime does not open a second one. The page runs as the user, not as the
/// administrator the bar is: the settings it writes have to stay the user's own files.
pub(crate) unsafe fn welcome() {
    if !crate::mac() || !i18n::style::welcome_due() {
        return;
    }
    let Some(app) = std::env::current_exe().ok().map(|p| p.with_file_name("oxid-settings.exe")).filter(|p| p.exists()) else { return };
    i18n::style::welcome_seen();
    i18n::launch::executable_args(&app, &["--welcome"]);
}

/// The name of the account the bar runs as, as Windows shows it ("Ada Lovelace"); a local account has only its user
/// name. Asked once.
pub(crate) fn user_name() -> String {
    #[link(name = "secur32")]
    unsafe extern "system" {
        fn GetUserNameExW(format: i32, name: *mut u16, len: *mut u32) -> u8;
    }
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let mut b = [0u16; 256];
        let mut n = b.len() as u32;
        let full = if unsafe { GetUserNameExW(3 /* NameDisplay */, b.as_mut_ptr(), &mut n) } != 0 { String::from_utf16_lossy(&b[..(n as usize).min(b.len())]).trim().to_string() } else { String::new() };
        if full.is_empty() { std::env::var("USERNAME").unwrap_or_default() } else { full }
    })
    .clone()
}

/// The picture of that account, or null when it has none: Windows keeps the sizes it made of it listed under
/// HKLM\...\AccountPicture\Users\<the account's SID>. Loaded once.
unsafe fn account_picture() -> *mut GpImage {
    use windows_sys::Win32::{
        Graphics::GdiPlus::GdipLoadImageFromFile,
        Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        System::{Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW}, Threading::{GetCurrentProcess, OpenProcessToken}},
    };
    thread_local! { static PICTURE: Cell<Option<isize>> = const { Cell::new(None) }; }
    if let Some(p) = PICTURE.get() {
        return p as *mut GpImage;
    }
    let mut img: *mut GpImage = null_mut();
    let mut tok = null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) != 0 {
        let mut buf = [0u64; 64];
        let mut need = 0;
        let mut sid = null_mut();
        if GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as _, size_of_val(&buf) as u32, &mut need) != 0 && ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut sid) != 0 {
            let len = (0..).take_while(|&i| *sid.add(i) != 0).count();
            let key = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{}", String::from_utf16_lossy(std::slice::from_raw_parts(sid, len))));
            windows_sys::Win32::Foundation::LocalFree(sid as _);
            // 96 px is enough for the small round picture at any scale; the others in case that one is missing
            for size in ["Image96", "Image192", "Image64", "Image48"] {
                let mut path = [0u16; 520];
                let mut n = (path.len() * 2) as u32;
                if RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), wide(size).as_ptr(), RRF_RT_REG_SZ, null_mut(), path.as_mut_ptr().cast(), &mut n) == 0 && GdipLoadImageFromFile(path.as_ptr(), &mut img) == 0 && !img.is_null() {
                    break;
                }
                img = null_mut();
            }
        }
        CloseHandle(tok);
    }
    PICTURE.set(Some(img as isize));
    img
}

/// The account's picture as a disc `s` px across at (x, y). false = the account has none (nothing is drawn).
pub(crate) unsafe fn draw_avatar(dc: HDC, x: f32, y: f32, s: f32) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateTexture, GdipDeleteBrush, GdipFillEllipse, GdipGetImageHeight, GdipGetImageWidth, GdipScaleTextureTransform, GdipTranslateTextureTransform, GpBrush, GpTexture, MatrixOrderAppend, WrapModeClamp};
    let img = account_picture();
    let g = if img.is_null() { null_mut() } else { canvas(dc) };
    if g.is_null() {
        return false;
    }
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    let mut brush: *mut GpTexture = null_mut();
    let ok = iw > 0 && ih > 0 && GdipCreateTexture(img, WrapModeClamp, &mut brush) == 0 && !brush.is_null();
    if ok {
        // the picture fills the disc: scaled by its shorter side and centred, then moved to where the disc is
        let k = s / iw.min(ih) as f32;
        GdipScaleTextureTransform(brush, k, k, MatrixOrderAppend);
        GdipTranslateTextureTransform(brush, x - (iw as f32 * k - s) / 2.0, y - (ih as f32 * k - s) / 2.0, MatrixOrderAppend);
        GdipFillEllipse(g, brush as *mut GpBrush, x, y, s, s);
        GdipDeleteBrush(brush as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
    ok
}

/// Windows has an update waiting for a restart (Settings, Windows Update: "Restart required"): it leaves this key
/// until the restart is done. Asked of the registry every ten seconds at most.
pub(crate) fn update_waits() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, RegCloseKey, RegOpenKeyExW};
    thread_local! { static LAST: Cell<(u64, bool)> = const { Cell::new((0, false)) }; }
    let now = unsafe { now_ms() }.max(1);
    let (at, was) = LAST.get();
    if at != 0 && now.saturating_sub(at) < 10_000 {
        return was;
    }
    let mut key = null_mut();
    let waits = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").as_ptr(), 0, KEY_QUERY_VALUE, &mut key) } == 0;
    if waits {
        unsafe { RegCloseKey(key) };
    }
    LAST.set((now, waits));
    waits
}

/// Restarts (or shuts down) letting Windows finish its update on the way, as its own "Update and restart" and
/// "Update and shut down" do; a plain restart leaves the update waiting. false = Windows refused, nothing happens.
pub(crate) unsafe fn power_with_update(restart: bool) -> bool {
    use windows_sys::Win32::{
        Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY},
        System::{
            Shutdown::{InitiateShutdownW, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OPERATINGSYSTEM, SHTDN_REASON_MINOR_UPGRADE, SHUTDOWN_INSTALL_UPDATES, SHUTDOWN_POWEROFF, SHUTDOWN_RESTART},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };
    // the right to shut down is in every user's token, switched off until asked for
    let mut tok = null_mut();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) != 0 {
        let mut tp: TOKEN_PRIVILEGES = zeroed();
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(null(), wide("SeShutdownPrivilege").as_ptr(), &mut tp.Privileges[0].Luid) != 0 {
            AdjustTokenPrivileges(tok, 0, &tp, 0, null_mut(), null_mut());
        }
        CloseHandle(tok);
    }
    let how = if restart { SHUTDOWN_RESTART } else { SHUTDOWN_POWEROFF };
    // nobody is logged off by force: with someone else signed in Windows refuses, and the plain restart is used
    InitiateShutdownW(null_mut(), null_mut(), 0, how | SHUTDOWN_INSTALL_UPDATES, SHTDN_REASON_MAJOR_OPERATINGSYSTEM | SHTDN_REASON_MINOR_UPGRADE | SHTDN_REASON_FLAG_PLANNED) == 0
}

#[cfg(test)]
mod dock_tests {
    use super::{apps_x0, cell, divider_room, dock_cells, dock_hit, inplace_params, inplace_want, menu_clock, pad, reflow_factor, reveal_wanted, row_cells, search, stack_cell, taskview, wave_row, WaveCell};

    // a0=100, five apps of 56, icon 38 with 18 air, pointer over the middle app
    fn cells(strength: f32, px: f32) -> (Vec<i32>, Vec<i32>, f32) {
        dock_cells(100, 56, 0, 100, 6, 56, 12, 38.0, 18.0, px, strength, 1.6, 90.0)
    }

    #[test]
    fn menu_clock_is_date_first() {
        assert_eq!(menu_clock("Fri 25 Dec", "19:29"), "Fri 25 Dec  19:29");
    }

    #[test]
    fn rest_is_even_and_aligned() {
        let (x, w, tallest) = cells(0.0, 240.0);
        assert_eq!(x, vec![12, 100, 156, 212, 268, 324]);
        assert_eq!(w, vec![56, 56, 56, 56, 56, 56]);
        assert_eq!(tallest, 38.0);
    }

    #[test]
    fn magnified_cells_tile_exactly_and_centre_wins() {
        let (x, w, tallest) = cells(1.0, 240.0);
        for i in 2..6 {
            assert_eq!(x[i], x[i - 1] + w[i - 1], "cells tile with no gap or overlap");
        }
        assert!(w[3] > w[2] && w[2] > w[1], "falloff is monotone away from the pointer: {w:?}");
        assert_eq!(w[2], w[4]);
        assert_eq!(w[1], w[5]);
        assert!((tallest - 38.0 * 1.6).abs() < 0.01);
        // the widening is exactly the sum of the rounded extras
        assert_eq!(x[5] + w[5] - 380, w[1..].iter().map(|&c| c - 56).sum::<i32>());
    }

    #[test]
    fn floating_wave_keeps_its_gap_and_wave_shape() {
        // the floating pill: cells of 48 with a 4 px gap, the row offset by
        // half the spread (edge0), pointer over the middle app's resting centre
        let (x, w, tallest) = dock_cells(100, 48, 4, 130, 6, 48, 42, 32.0, 16.0, 228.0, 1.0, 1.6, 90.0);
        assert_eq!(x[0], 42, "Start keeps its place, offset with the row");
        for i in 2..6 {
            assert_eq!(x[i], x[i - 1] + w[i - 1] + 4, "the gap survives the wave: {x:?} {w:?}");
        }
        assert!(w[3] > w[2] && w[2] > w[1] && w[1] >= 48, "neighbours rise and fall like a wave: {w:?}");
        // cumulative edge rounding can split a symmetric pair by 1 px
        assert!((w[2] - w[4]).abs() <= 1, "symmetric cells match within rounding: {w:?}");
        assert!((tallest - 32.0 * 1.6).abs() < 0.01);
    }

    #[test]
    fn wave_row_magnifies_lead_and_stacks_too() {
        // a whole row: Start, a lead cell, two apps, a stack; every cell may wave
        let cell = |x: i32, w: i32| WaveCell { x, w, cx_rest: x as f32 + w as f32 / 2.0, icon: 38.0, air: (w - 38) as f32, magnify: true };
        let row = [cell(12, 56), cell(76, 48), cell(140, 56), cell(196, 56), cell(268, 56)];
        // pointer over Start: Start wins, the stack at the far end rests
        let (x, w, icons) = wave_row(&row, 40.0, 1.0, 1.6, 90.0);
        assert!(icons[0] > icons[1] && icons[1] > icons[2], "{icons:?}");
        assert_eq!(icons[4], 38.0);
        for i in 1..row.len() {
            let gap = row[i].x - (row[i - 1].x + row[i - 1].w);
            assert_eq!(x[i], x[i - 1] + w[i - 1] + gap, "gaps survive, cells tile: {x:?} {w:?}");
        }
        // pointer over the stack: the stack wins instead, Start rests
        let (_, _, icons) = wave_row(&row, 296.0, 1.0, 1.6, 90.0);
        assert!(icons[4] > icons[3] && icons[3] > 38.0, "{icons:?}");
        assert_eq!(icons[0], 38.0);
        // strength 0 and an empty row are exact rest / empty, never a panic
        let (x, w, icons) = wave_row(&row, 40.0, 0.0, 1.6, 90.0);
        assert_eq!(x, vec![12, 76, 140, 196, 268]);
        assert_eq!(w, vec![56, 48, 56, 56, 56]);
        assert!(icons.iter().all(|&i| i == 38.0));
        assert_eq!(wave_row(&[], 0.0, 1.0, 1.6, 90.0), (vec![], vec![], vec![]));
        // a pointer far away magnifies nobody; a non-magnified cell never grows
        let mut row2 = row;
        row2[0].magnify = false;
        let (_, _, icons) = wave_row(&row2, 40.0, 1.0, 1.6, 90.0);
        assert_eq!(icons[0], 38.0);
        let (_, _, icons) = wave_row(&row, -10_000.0, 1.0, 1.6, 90.0);
        assert!(icons.iter().all(|&i| i == 38.0));
    }

    #[test]
    fn indicator_and_reveal_geometry() {
        // Tepi dots: one per window, max three, focused brightest
        let dots = winrust_common::tepi_glass::window_dots(5, true, 100.0, 1.0);
        assert_eq!(dots.len(), 3);
        assert!(dots[0].2 > dots[1].2);
        // reveal: only hidden, only the bottom strip, never over fullscreen/menu
        assert!(reveal_wanted(true, false, false, 1079, 1080, 1020, 4));
        assert!(!reveal_wanted(true, false, false, 1000, 1080, 1020, 4));
        assert!(!reveal_wanted(false, false, false, 1079, 1080, 1020, 4));
        assert!(!reveal_wanted(true, true, false, 1079, 1080, 1020, 4));
        assert!(!reveal_wanted(true, false, true, 1079, 1080, 1020, 4));
        assert!(!reveal_wanted(true, false, false, 1080, 1080, 1020, 4)); // off-screen pointer
        assert!(reveal_wanted(true, false, false, 1079, 1080, 1020, 999)); // strip clamps
    }

    #[test]
    fn inplace_caps_bound_overlap_and_headroom() {
        // a crowded cell (pitch 40, icon 36) at max 2.0: the pitch cap,
        // not the requested scale, decides; the centre never moves
        let cell = winrust_common::tepi_glass::DockCell { cx: 100.0, cell_w: 40.0, icon: 36.0, baseline_y: 50.0 };
        let got = winrust_common::tepi_glass::magnify_row(&[cell], Some(100.0), 1.0, inplace_params(2.0, 90.0, 1_000.0));
        assert_eq!(got[0].cx, 100.0);
        assert_eq!(got[0].bottom, 50.0);
        assert!(got[0].scale < 1.4, "pitch cap binds: {}", got[0].scale);
        assert!(got[0].size <= 40.0 + 12.0 - 4.0 + 0.01, "overlap allowance is the bound: {}", got[0].size);
        // headroom binds when the window has not grown yet
        let cell = winrust_common::tepi_glass::DockCell { cx: 100.0, cell_w: 56.0, icon: 38.0, baseline_y: 50.0 };
        let got = winrust_common::tepi_glass::magnify_row(&[cell], Some(100.0), 1.0, inplace_params(1.6, 90.0, 10.0));
        assert!((got[0].size - 48.0).abs() < 0.01, "icon + headroom: {}", got[0].size);
        // a roomy cell still reaches the requested scale
        let got = winrust_common::tepi_glass::magnify_row(&[cell], Some(100.0), 1.0, inplace_params(1.6, 90.0, 1_000.0));
        assert!((got[0].scale - 1.6).abs() < 0.01);
    }

    #[test]
    fn strength_glides_between_rest_and_full() {
        let (_, half, _) = cells(0.5, 240.0);
        let (_, full, _) = cells(1.0, 240.0);
        for i in 1..6 {
            assert!(half[i] >= 56 && half[i] <= full[i], "half strength sits between rest and full: {half:?} {full:?}");
        }
    }

    #[test]
    fn hit_matches_paint_at_every_strength_and_new_app_reflow() {
        // Start + 3 apps (56) from a0=100, divider 13, one stack (76)
        let stacks = [(100 + 3 * 56 + 13, 76, 30.4, 45.6)];
        for strength in [0.0, 0.5, 1.0] {
            // pointer over Downloads, then over the last app
            for px in [319.0, 240.0] {
                let (sp, _) = row_cells(100, 56, 0, 100, 4, 56, 12, 38.0, 18.0, &stacks, 1.0, px, strength, 1.6, 90.0);
                let centre = |x: &[i32], w: &[i32], i: usize| x[i] + w[i] / 2;
                assert_eq!(dock_hit(centre(&sp.stack_x, &sp.stack_w, 0), 68, &sp.btn_x, &sp.btn_w, &sp.stack_x, &sp.stack_w), super::STACK, "strength {strength} px {px}");
                assert_eq!(dock_hit(centre(&sp.btn_x, &sp.btn_w, 3), 68, &sp.btn_x, &sp.btn_w, &sp.stack_x, &sp.stack_w), 3, "strength {strength} px {px}");
                // cells tile: stack starts after divider past last app
                assert_eq!(sp.stack_x[0], sp.btn_x[3] + sp.btn_w[3] + 13);
            }
        }
        // a new app (4th) grows in: stack glides right damped, its
        // centre hits the stack at every step, never the new app
        let mut last_x = 0;
        for factor in [0.0, 0.5, 1.0] {
            let (sp, _) = row_cells(100, 56, 0, 100, 5, 56, 12, 38.0, 18.0, &[(100 + 4 * 56 + 13, 76, 30.4, 45.6)], factor, 357.0, 1.0, 1.6, 90.0);
            assert!(sp.stack_x[0] >= last_x, "stack only glides right: {} after {last_x}", sp.stack_x[0]);
            last_x = sp.stack_x[0];
            assert_eq!(dock_hit(sp.stack_x[0] + sp.stack_w[0] / 2, 68, &sp.btn_x, &sp.btn_w, &sp.stack_x, &sp.stack_w), super::STACK, "factor {factor}");
        }
        assert_eq!(reflow_factor(0), 0.0);
        assert!(reflow_factor(130) > 0.0 && reflow_factor(130) < 1.0);
        assert_eq!(reflow_factor(260), 1.0);
        assert_eq!(reflow_factor(10_000), 1.0);
    }

    #[test]
    fn dock_has_no_search_or_taskview_cell_and_inplace_gate() {
        // the dock is icons only: search/Task View answer zero width, and
        // the first app starts right after Start plus the divider
        assert_eq!(search().1, 0);
        assert_eq!(taskview().1, 0);
        assert_eq!(apps_x0(), pad() + cell() + divider_room());
        // the divider is a hairline's air, not a hole in the row, and a
        // stack cell carries its label's room on top of an app cell
        assert!(divider_room() * 3 < cell(), "divider {} against cell {}", divider_room(), cell());
        assert!(stack_cell() > cell());
        // in-place magnification: up only over the bar near the row
        assert!(inplace_want(true, 200.0, (100.0, 400.0), 90.0));
        assert!(inplace_want(true, 490.0, (100.0, 400.0), 90.0));
        assert!(!inplace_want(true, 491.0, (100.0, 400.0), 90.0));
        assert!(!inplace_want(false, 200.0, (100.0, 400.0), 90.0));
    }
}
