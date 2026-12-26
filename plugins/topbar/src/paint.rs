//! topbar: drawing the bar.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    // the running-app mark's own colour per app, by exe path (lower case): "path\tRRGGBB" lines
    pub(super) static MARK_COLORS: RefCell<Option<HashMap<String, u32>>> = const { RefCell::new(None) };
    pub(super) static BG: Cell<(HDC, HBITMAP, HBITMAP, u64)> = const { Cell::new((null_mut(), null_mut(), null_mut(), 0)) }; // cached background layer, its bitmap, the DC's stock bitmap, key
}

/// Fills `r` (right / bottom exclusive) in colour `c`; `rad` > 0 rounds the corners (rad = corner diameter), anti-aliased
/// through GDI+. Plain GDI for square boxes and when GDI+ is not available.
pub(super) unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    let rad = if style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    // on a frame of glass: straight into its pixels (`rad` is the corner's diameter)
    if liquid::fill(dc, r.left as f32, r.top as f32, w, h, rad.max(0) as f32 / 2.0, c, 1.0) {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        if rad <= 0 {
            FillRect(dc, &r, b);
        } else {
            let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
            SelectObject(dc, ob);
            SelectObject(dc, op);
        }
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): straight edges stay crisp
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// A rounded-rectangle stroke (the one rim of a glass pill, the thick
/// outline of a cartoon cell), anti-aliased through GDI+. `rad` is the
/// corner diameter like `fill`; `alpha` 255 is solid.
pub(super) unsafe fn stroke_round(dc: HDC, r: RECT, c: u32, rad: i32, width: f32, alpha: u8) {
    use windows_sys::Win32::Graphics::GdiPlus::GdipDrawPath;
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32 + width / 2.0, r.top as f32 + width / 2.0, (rad as f32).min(w).min(h));
    let (w, h) = (w - width, h - width);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1((alpha as u32) << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), width, UnitPixel, &mut pen);
    GdipDrawPath(g, pen, path);
    GdipDeletePen(pen);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// The specular top highlight of a glass surface: white fading down the top
/// third, clipped to the surface's own rounded shape so it never draws a
/// straight band (a second edge) across the pill's corners.
pub(super) unsafe fn specular(dc: HDC, r: RECT, rad: i32, alpha: u8) {
    use windows_sys::Win32::Graphics::GdiPlus::{CombineModeReplace, GdipCreateLineBrush, GdipFillRectangle, GdipSetClipPath, GpLineGradient, PointF, WrapModeTileFlipXY};
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 || alpha == 0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    GdipSetClipPath(g, path, CombineModeReplace);
    let band = (h * 0.45).max(1.0);
    let mut br: *mut GpLineGradient = null_mut();
    GdipCreateLineBrush(&PointF { X: x, Y: y }, &PointF { X: x, Y: y + band }, (alpha as u32) << 24 | 0x00FF_FFFF, 0x00FF_FFFF, WrapModeTileFlipXY, &mut br);
    GdipFillRectangle(g, br as *mut GpBrush, x, y, w, band);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// A paw print mark (the cartoon Start button): pad and toes in one colour
/// over a slightly larger outline-coloured print, vector ellipses only.
pub(super) unsafe fn paw_mark(dc: HDC, cx: i32, cy: i32, size: i32, c: u32, outline: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::GdipSetSolidFillColor;
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let argb = |c: u32| 0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(outline), &mut br);
    winrust_common::style::paw_print(g, br, cx as f32, cy as f32, size as f32 * 1.22);
    GdipSetSolidFillColor(br, argb(c));
    winrust_common::style::paw_print(g, br, cx as f32, cy as f32, size as f32);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

/// A button cell's fill: plain in most looks; in a cartoon theme the cell
/// is a flat sticker — solid fill, thick outline, generous radius.
pub(super) unsafe fn cell_fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    if let Some(t) = i18n::style::cartoon_tokens() {
        fill(dc, r, c, sc(28));
        stroke_round(dc, r, t.outline, sc(28), sc(t.outline_width - 1).max(2) as f32, 255);
    } else {
        fill(dc, r, c, rad);
    }
}

/// Bars lit at time `ms` while charging: 0, 1 … 4, over again.
pub(super) fn charge_bars(ms: u64) -> i32 {
    (ms / CHARGE_STEP_MS % (CHARGE_BARS as u64 + 1)) as i32
}

/// The inside of the battery outlined by `b`: the level; while charging bars that fill up one by one, as on an old Nokia;
/// plugged in but not charging (full, or held by a charge limit), the level with a bolt.
pub(super) static CHARGING: AtomicBool = AtomicBool::new(false); // BatteryFlag 8; plugged in alone is not charging

pub(super) unsafe fn battery_level(dc: HDC, b: RECT, pct: i32, ac: bool, col: u32) {
    let (left, top, bottom, w) = (b.left + sc(2), b.top + sc(2), b.bottom - sc(2), b.right - b.left - sc(4));
    if ac && pct < 100 && CHARGING.load(Relaxed) {
        let gap = sc(1).max(1);
        for k in 0..charge_bars(now_ms()) {
            let (l, r) = (left + (w + gap) * k / CHARGE_BARS, left + (w + gap) * (k + 1) / CHARGE_BARS - gap);
            fill(dc, RECT { left: l, top, right: r, bottom }, col, sc(1));
        }
        return;
    }
    fill(dc, RECT { left, top, right: left + (w * pct / 100).max(sc(1)), bottom }, col, sc(2));
    if ac {
        bolt(dc, RECT { top: b.top - sc(4), bottom: b.bottom + sc(4), ..b });
    }
}

/// A solid charging bolt filling the height of `r`, centred; its border in the bar colour keeps it readable on the green fill.
pub(super) unsafe fn bolt(dc: HDC, r: RECT) {
    use windows_sys::Win32::Graphics::Gdi as g;
    let (h, cx) = (r.bottom - r.top, (r.left + r.right) / 2);
    let w = h * 2 / 3;
    // corners in tenths of the bolt's box
    let pts = [(6, 0), (0, 6), (4, 6), (3, 10), (10, 4), (6, 4), (8, 0)].map(|(x, y)| POINT { x: cx - w / 2 + w * x / 10, y: r.top + h * y / 10 });
    let (pen, brush) = (g::CreatePen(g::PS_SOLID, sc(1).max(1), pal().bg), g::CreateSolidBrush(pal().text));
    let (op, ob) = (g::SelectObject(dc as _, pen), g::SelectObject(dc as _, brush));
    g::Polygon(dc as _, pts.as_ptr() as _, pts.len() as i32);
    g::SelectObject(dc as _, op);
    g::SelectObject(dc as _, ob);
    g::DeleteObject(pen);
    g::DeleteObject(brush);
}

pub(super) unsafe fn text(dc: HDC, s: &str, r: RECT, c: u32, flags: u32) {
    winrust_common::dwrite::draw_text(dc, s, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

/// The network symbol at `size` px, centred on (cx, cy), drawn inside
/// its cell in every state: wifi arcs, or for a cable a monitor with
/// its stand and plug dot. The old path drew the cable plug at twice
/// the wifi size, so it overflowed the menu bar and read as a stray
/// glyph instead of a network icon (run169, every theme).
/// Ink for the bar's status/clock group: a retro template's own text
/// colour while it paints, else the palette's. The palette can be a
/// previous theme's leavings under a retro bar (run202).
pub(crate) fn bar_ink() -> u32 {
    crate::retro::ink().unwrap_or(pal().text)
}

/// Dim companion of `bar_ink` (date line, chevron).
pub(crate) fn bar_ink_dim() -> u32 {
    crate::retro::ink_dim().unwrap_or_else(|| mix(pal().dim, pal().text, 0.35))
}

pub(crate) unsafe fn net_icon_fit(dc: HDC, cx: i32, cy: i32, size: i32) {
    net_icon_fit_ink(dc, cx, cy, size, pal().text)
}

pub(crate) unsafe fn net_icon_fit_ink(dc: HDC, cx: i32, cy: i32, size: i32, on: u32) {
    match net() {
        Link::Cable => {
            let (w, h) = (size * 6 / 5, size * 4 / 5);
            let scr = RECT { left: cx - w / 2, top: cy - h / 2 - size / 8, right: cx + w / 2, bottom: cy + h / 2 - size / 8 };
            stroke_round(dc, scr, on, sc(6), (size as f32 * 0.11).max(1.6), 255);
            fill(dc, RECT { left: cx - size / 10, top: scr.bottom, right: cx + size / 10, bottom: scr.bottom + size / 5 }, on, 0); // stand
            fill(dc, RECT { left: cx - w / 4, top: scr.bottom + size / 5, right: cx + w / 4, bottom: scr.bottom + size / 5 + (size / 10).max(2) }, on, sc(2)); // foot
            fill(dc, RECT { left: scr.right - size / 5, top: scr.bottom - size / 5, right: scr.right - size / 10, bottom: scr.bottom - size / 10 }, on, size / 10); // plug dot
        }
        // wifi / offline arcs already fit their cell at this size
        _ => net_icon_ink(dc, cx, cy, size, on),
    }
}

/// The battery cell's text: the percent, or AC where there is no
/// battery to read (a desktop) — the cell is reserved either way.
pub(crate) fn bat_label(pct: i32, ac: bool) -> String {
    if pct >= 0 { format!("{pct}%") } else if ac { "AC".into() } else { "\u{2014}".into() }
}

pub(super) unsafe fn icon_of(h: HWND) -> HICON {
    for which in [1usize, 2] {
        // ICON_BIG, ICON_SMALL2
        let mut r = 0usize;
        SendMessageTimeoutW(h, WM_GETICON, which, 0, SMTO_ABORTIFHUNG, 40, &mut r);
        if r != 0 {
            return r as HICON;
        }
    }
    let c = GetClassLongPtrW(h, GCLP_HICON);
    (if c != 0 { c } else { GetClassLongPtrW(h, GCLP_HICONSM) }) as HICON
}

/// Anchor the attention marker to the icon so it follows hover, press and DPI scaling.
pub(super) unsafe fn task_icon(dc: HDC, icon: HICON, x: i32, y: i32, size: i32, attention: bool, wins: &[HWND]) {
    if size <= 0 {
        return;
    }
    if !icon.is_null() {
        icon_contrast::draw(dc, x, y, icon, size); // faint glyphs get a backing (#533)
    }
    let badge = overlay_for(wins);
    if !badge.is_null() {
        let d = (size * 3 / 5).max(1);
        DrawIconEx(dc, x + size - d, y + size - d, badge, d, d, 0, null_mut(), DI_NORMAL);
    } else if let Some(n) = discord_for(wins) {
        count_badge(dc, x, y, size, &discord::label(n));
    } else if attention && size >= 6 {
        let d = ((size * 2 + 2) / 5).max(5);
        let rim = (d / 8).max(1);
        // Let the dot overlap the corner slightly, within the button's side padding.
        let shift = ((d + 2) / 4).min(sc(3));
        let right = x + size + shift;
        let top = (y - shift).max(0);
        let r = RECT { left: right - d, top, right, bottom: top + d };
        fill(dc, r, pal().bg, d);
        fill(dc, RECT { left: r.left + rim, top: r.top + rim, right: r.right - rim, bottom: r.bottom - rim }, BAD, d - 2 * rim);
    }
}

pub(super) fn mark_colors<T>(f: impl FnOnce(&mut HashMap<String, u32>) -> T) -> T {
    MARK_COLORS.with_borrow_mut(|m| f(m.get_or_insert_with(|| parse_mark_colors(&std::fs::read_to_string(appdata_file("topbar-app-colors.txt")).unwrap_or_default()))))
}

pub(super) fn parse_mark_colors(s: &str) -> HashMap<String, u32> {
    s.lines().filter_map(|l| { let (k, v) = l.split_once('\t')?; Some((k.to_string(), u32::from_str_radix(v.trim(), 16).ok().filter(|&c| c <= 0xFF_FF_FF)?)) }).filter(|(k, _)| !k.is_empty()).collect()
}

pub(super) unsafe fn mark_color(wins: &[HWND]) -> Option<u32> {
    let exe = exe_of(*wins.first()?);
    mark_colors(|m| m.get(&exe).copied())
}

pub(super) fn set_mark_color(exe: &str, c: Option<u32>) {
    mark_colors(|m| {
        match c { Some(c) => _ = m.insert(exe.to_string(), c), None => _ = m.remove(exe) }
        let _ = std::fs::write(appdata_file("topbar-app-colors.txt"), m.iter().map(|(k, v)| format!("{k}\t{v:06X}\n")).collect::<String>());
    });
    unsafe {
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
        second::invalidate();
    }
}

/// The running-app mark in the chosen style (Settings: Running app mark). `r` is the default pill, `along` the button's
/// length along the bar. Returns false when nothing was drawn or the mark is not the pill (no second pill next to it).
pub(crate) unsafe fn app_mark(dc: HDC, mut r: RECT, along: i32, wins: &[HWND], col: u32, active: bool, vertical: bool) -> bool {
    let style = opt(Opt::IndicatorStyle);
    if style >= 3 || wins.is_empty() {
        return false;
    }
    let col = mark_color(wins).map_or(col, |c| if active { c } else { mix(pal().bg, c, 0.65) });
    if style != 0 {
        let len = if style == 1 { sc(if active { 6 } else { 4 }) } else { along - sc(10) }.max(1);
        if vertical { let m = (r.top + r.bottom) / 2; (r.top, r.bottom) = (m - len / 2, m - len / 2 + len) } else { let m = (r.left + r.right) / 2; (r.left, r.right) = (m - len / 2, m - len / 2 + len) }
    }
    fill(dc, r, col, sc(3));
    style == 0
}

/// A red pill with a number over the icon's top right corner.
pub(super) unsafe fn count_badge(dc: HDC, x: i32, y: i32, size: i32, label: &str) {
    let h = sc(14).max(9);
    let w = (sc(7) * label.len() as i32 + sc(6)).max(h);
    let l = x + size - w / 2 - sc(2);
    let t = (y - h / 3).max(0);
    fill(dc, RECT { left: l - 1, top: t - 1, right: l + w + 1, bottom: t + h + 1 }, pal().bg, h + 2);
    fill(dc, RECT { left: l, top: t, right: l + w, bottom: t + h }, BAD, h);
    let font = CreateFontW(-sc(10).max(7), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    let prev = SelectObject(dc, font as HGDIOBJ);
    let old = GetTextColor(dc);
    text(dc, label, RECT { left: l, top: t, right: l + w, bottom: t + h }, 0xFF_FF_FF, DT_CENTER);
    SetTextColor(dc, old);
    SelectObject(dc, prev);
    DeleteObject(font as HGDIOBJ);
}

/// The side bar: the same layout as the bottom one, run along the height (top to bottom: gear, search, Start, pins and windows,
/// tray, system, clock), icons only.
pub(super) unsafe fn paint_vert(hwnd: HWND, dc: HDC, cr: RECT, fonts: [HFONT; 4]) {
    let [f_txt, f_small, f_glyph, f_bold] = fonts;
    let l = layout_paint(hwnd, cr.bottom);
    let fg = GetForegroundWindow();
    let (lft, rgt) = (sc(6), cr.right - sc(6));
    let cx = (lft + rgt) / 2;
    let left = i18n::style::side() == i18n::style::Side::Left;
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12);
    let cell = |y: i32, len: i32| RECT { left: lft, top: y, right: rgt, bottom: y + len };

    paint_lead(dc, &l, hot, f_glyph, cell);

    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().take(PRIMARY_N.get()).enumerate() {
            let y = l.btn_pos(i as i32);
            let r = cell(y, l.btn_width(i as i32)); // a widened Start plate is taller here too, not clipped to bw
            let mid = y + l.bw / 2;
            let act = b.wins.contains(&fg);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))); // flashing: lit until it is activated
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || ta > 0.01 || tp > 0.0 {
                cell_fill(dc, r, mix(mix(mix(pal().bg, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), sc(8));
            }
            if att {
                cell_fill(dc, r, mix(pal().bg, pal().accent, 0.4), sc(8));
            }
            if i == 0 {
                if crate::retro::paint_start(dc, r, mid, th, tp, f_bold) {
                    continue;
                }
                if let Some(tk) = i18n::style::cartoon_tokens() {
                    paw_mark(dc, cx, mid, sc(26), tk.paw, tk.outline);
                    continue;
                }
                let t = ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32;
                let g = sc(1).max(1);
                let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
                for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            // no pop-in: an icon is always drawn at the size it was loaded at (the 260 ms zoom read as "the icons
            // changed size when the app opened")
            let isz = (icon_px().min(l.bw - sc(6)) as f32 * (1.0 - 0.10 * tp)) as i32;
            task_icon(dc, ic, cx - isz / 2, mid - isz / 2, isz, att, &b.wins);
            if !b.wins.is_empty() {
                // the running-app pill stands on the edge facing the screen's border
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let pl = sc(6) + (sc(12) as f32 * ta) as i32;
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                let px = if left { sc(1) } else { cr.right - sc(4) };
                app_mark(dc, RECT { left: px, top: mid - pl / 2, right: px + sc(3), bottom: mid + pl / 2 }, l.bw, &b.wins, col, act || att, true);
            }
        }
    });

    // the dock-widget pills stack in the free length above the tray,
    // below the last app button; no room there means no pills
    let btns_end = BTNS.with_borrow(|btns| {
        (0..btns.len().min(PRIMARY_N.get())).map(|i| l.btn_pos(i as i32) + l.btn_width(i as i32)).max().unwrap_or(sc(8))
    }).max(l.x0 + l.lead * (l.bw + l.gap));
    crate::dock_widgets::paint_dock_widgets_vert(hwnd, dc,
        RECT { left: lft, top: btns_end + sc(8), right: rgt, bottom: l.apps.0 - sc(10) },
        crate::quick::wall_ms());

    fill(dc, RECT { left: cx - sc(9), top: l.apps.0 - sc(5), right: cx + sc(9), bottom: l.apps.0 - sc(5) + 1 }, pal().line, 0);

    let has_chevron = tray::chevron_shown();
    if has_chevron {
        glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
        let turn = ease(hv(TF_KEY, IsWindowVisible(TRAYFLY.get()) != 0));
        chevron(dc, cx, l.apps.0 + sc(12), icon_sc(5), if left { 90.0 } else { 270.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let y = l.apps.0 + tray::tray_slot(k, has_chevron) as i32 * sc(24);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, cell(y, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::main_icon_bounds(cr, y);
                let size = r.right - r.left;
                icon_contrast::draw(dc, r.left, r.top, ti.icon, size);
            }
        }
    });

    paint_power(dc, &l, hot, f_glyph, cell);
    if lang_slot() > 0 {
        glow(dc, LANG, hot == LANG, cell(l.sys.0, sc(lang_slot())), pal().bg, pal().hover, sc(8));
    }
    let grp = cell(l.sys.0 + sc(lang_slot() + 2), l.sys.1 - l.sys.0 - sc(lang_slot() + 2));
    let (tg, pg) = (hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || fly::is_open(fly::Kind::Quick)), press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)));
    if tg > 0.01 || pg > 0.0 {
        fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), sc(8));
    }
    SelectObject(dc, f_bold);
    if lang_slot() > 0 {
        paint_language(dc, cell(l.sys.0, sc(lang_slot())), bar_ink());
    }
    let y0 = l.sys.0 + sc(lang_slot());
    net_icon_fit_ink(dc, cx, y0 + sc(SYS_WIFI) / 2, icon_sc(17), bar_ink());
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let y1 = y0 + sc(SYS_WIFI);
    let vc = cell(y1, sc(SYS_VOL));
    draw_vec_icon(dc, speaker_icon(vol, muted), (vc.left + vc.right) / 2, (vc.top + vc.bottom) / 2, icon_sc(19), if muted { BAD } else { bar_ink() });
    let (pct, ac) = BAT.get();
    {
        // always drawn: percent with a battery, AC on a desktop
        let col = if pct < 0 { pal().dim } else if ac { GOOD } else if pct <= 15 { BAD } else { pal().text };
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let (bx, by) = (cx - bw / 2 - sc(1), y1 + sc(SYS_VOL));
        fill(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, col, sc(4));
        fill(dc, RECT { left: bx + sc(1), top: by + sc(1), right: bx + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        battery_level(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, pct.max(0), ac, col);
        fill(dc, RECT { left: bx + bw + sc(1), top: by + sc(3), right: bx + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1));
        SelectObject(dc, f_small);
        text(dc, &bat_label(pct, ac), cell(y1 + sc(SYS_VOL + SYS_BAT_W + 8), sc(18)), bar_ink(), DT_CENTER);
    }

    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    crate::retro::paint_clock_plate(dc, cb);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, sc(8));
    let (tm, dt) = clock_texts();
    let mid = (cb.top + cb.bottom) / 2;
    SelectObject(dc, f_bold);
    text(dc, &tm, RECT { left: cb.left, top: cb.top, right: cb.right, bottom: mid + sc(1) }, bar_ink(), DT_CENTER);
    SelectObject(dc, f_small);
    text(dc, &dt, RECT { left: cb.left, top: mid - sc(1), right: cb.right, bottom: cb.bottom }, bar_ink_dim(), DT_CENTER);
    // the one edge facing the windows: cartoon outline or glass rim
    if let Some(t) = i18n::style::cartoon_tokens() {
        let w = sc(t.outline_width).max(2);
        let x = if left { cr.right - w } else { 0 };
        fill(dc, RECT { left: x, top: 0, right: x + w, bottom: cr.bottom }, t.outline, 0);
    } else if bar_glass_fill().is_some() {
        let x = if left { cr.right - 1 } else { 0 };
        fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: cr.bottom }, i18n::style::glass_tokens().rim, 0);
    }
}

pub(super) fn key_of(v: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish() | 1 // never 0, the "empty" key
}

/// The floating pill's shape in client pixels: its rect and corner radius.
/// The window may be taller than the resting pill (wave/magnification grow
/// upward), so the pill sits at the bottom. None for a full strip or a
/// side bar, whose background is the whole rect.
pub(super) fn pill_shape(cr: RECT) -> Option<(RECT, i32)> {
    if vert() || style().square() || !(dock() || floating_bar()) {
        return None;
    }
    let h = cr.bottom;
    // the resting pill always sits at the window's bottom: a window
    // left taller by a stale magnification grow (wave switched off
    // mid-grow) painted the background pill from y=0 while content and
    // outline sat at h-bar_h — a second pill offset above the first
    // (double taskbar, run175 screenshot/dump: window 83 tall, pill 71)
    let oy = if mac_dock() { (h - mac::bar_height()).max(0) } else { (h - bar_h()).max(0) };
    let radius = if mac_dock() { mac::radius(mac::bar_height()) } else { (h - oy) / 2 };
    Some((RECT { left: 0, top: oy, right: cr.right, bottom: h }, radius))
}

/// Paw-pattern alpha at a point: a whisper inside icon/indicator
/// zones (ENG/AC/clock must stay readable over it), a soft trail
/// elsewhere. Pure, so the cap is testable.
pub(super) fn paw_alpha(in_zone: bool) -> u32 {
    if in_zone { 16 } else { 48 }
}

/// Icon/indicator zones of the current layout, as rects the paw
/// pattern must stay faint inside.
unsafe fn paw_zones(cr: RECT) -> Vec<(i32, i32, i32, i32)> {
    let l = layout(if vert() { cr.bottom } else { cr.right });
    let mut zones = Vec::new();
    if vert() {
        for i in 0..primary_n() as i32 {
            zones.push((0, l.btn_pos(i), cr.right, l.btn_pos(i) + l.btn_width(i)));
        }
        for (a, b) in [l.apps, l.sys, l.clock, l.bell, l.power, l.wid] {
            if b > a {
                zones.push((0, a, cr.right, b));
            }
        }
    } else {
        for i in 0..primary_n() as i32 {
            zones.push((l.btn_pos(i), 0, l.btn_pos(i) + l.btn_width(i), cr.bottom));
        }
        for (x, w) in l.stack_x.iter().zip(&l.stack_w) {
            zones.push((*x, 0, x + w, cr.bottom));
        }
        for (a, b) in [l.apps, l.sys, l.clock, l.bell, l.power, l.wid] {
            if b > a {
                zones.push((a, 0, b, cr.bottom));
            }
        }
        // the dock extras (pet/widgets) at the right end
        let e = dock_extras_w();
        if e > 0 {
            zones.push((cr.right - e - sc(16), 0, cr.right, cr.bottom));
        }
    }
    // snapped: the wave moves cells by a px a frame, and the cached
    // background must not redraw for that; alpha zones are coarse
    zones.iter_mut().for_each(|z| *z = (z.0 & !15, z.1 & !15, (z.2 + 15) & !15, (z.3 + 15) & !15));
    zones
}

/// Paw prints walking over `r` (the pill/strip itself, never the
/// square window behind it) in the theme's soft wash, faint inside
/// `zones`. Vector ellipses only, like the shared backdrop.
unsafe fn paw_pattern(dc: HDC, r: RECT, wash: u32, zones: &[(i32, i32, i32, i32)]) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let saved = SaveDC(dc);
    IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
    let step = 92.0 * display_scale().max(0.5);
    let mut row = 0;
    let mut y = r.top as f32 + step * 0.35;
    while y < r.bottom as f32 + step {
        let mut x = r.left as f32 + step * if row % 2 == 0 { 0.3 } else { 0.8 };
        while x < r.right as f32 + step {
            let in_zone = zones.iter().any(|&(l, t, rr, b)| x >= l as f32 && x < rr as f32 && y >= t as f32 && y < b as f32);
            let argb = (paw_alpha(in_zone) << 24) | (wash & 255) << 16 | (wash & 0xFF00) | (wash >> 16 & 255);
            let mut br: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut br);
            winrust_common::style::paw_print(g, br, x, y, step * 0.30);
            GdipDeleteBrush(br as *mut GpBrush);
            x += step;
        }
        y += step * 0.82;
        row += 1;
    }
    RestoreDC(dc, saved);
    GdipDeleteGraphics(g);
}

/// The bar's background for this size, side and style, redrawn only when one of them changes.
pub(super) unsafe fn bg_layer(wdc: HDC, cr: RECT, tint_pct: u8) -> HDC {
    let h = cr.bottom;
    let p = pal();
    // the tinted material pulls the background toward the accent before the
    // alpha snapshot is taken, so the tint fades with the background instead
    // of painting over it solid
    let base = if tint_pct > 0 { mix(p.bg, p.accent, tint_pct as f32 / 100.0) } else { p.bg };
    let pill = pill_shape(cr).map(|(r, rad)| (r.left, r.top, r.right, r.bottom, rad));
    let zones = if i18n::style::active_cartoon().is_some() { paw_zones(cr) } else { Vec::new() };
    let key = key_of(((cr.right, h, pill), vert(), at_top(), dock(), floating_bar(), i18n::style::side() == i18n::style::Side::Left, style().light(), format!("{:?}", style()), [p.bg, p.text, p.line, p.accent], SCALE.get().to_bits(), tint_pct, (crate::retro::active().map(|r| r.key), i18n::style::active_cartoon().map(|t| t.id), bar_glass_fill(), &zones)));
    let (mut dc, bmp, mut stock, k) = BG.get();
    if k == key && !dc.is_null() {
        return dc;
    }
    if dc.is_null() {
        dc = CreateCompatibleDC(wdc);
    }
    // select the new bitmap first, then delete the old: DeleteObject
    // on the bitmap still selected into the DC fails silently, so
    // every theme/size key change leaked a full bar bitmap (1152x60
    // and up) — topbar RAM climbed 50 -> 93 MB over one 12-theme
    // cycle (run202)
    let new_bmp = CreateCompatibleBitmap(wdc, cr.right, h);
    let prev = SelectObject(dc, new_bmp);
    if stock.is_null() {
        stock = prev; // the DC's stock 1x1 bitmap, kept for restore
    }
    if !bmp.is_null() {
        DeleteObject(bmp);
    }
    BG.set((dc, new_bmp, stock, key));
    // a retro template paints its own ground: gradient and bevel, solid
    if crate::retro::paint_ground(dc, cr) {
        // no backdrop over a retro ground: in this style it could only
        // draw the cartoon paw trail (run202 hybrid)
        return dc;
    }
    // a cartoon theme: flat opaque colour with paw prints walking over it.
    // No gradient, no hairline, no highlight band — those straight lines
    // across a rounded pill were the ghost second edge.
    if let Some(t) = i18n::style::active_cartoon() {
        // flat opaque pill/strip; the paw trail lives inside that
        // shape only (over the whole window it read as a second bar
        // behind the pill) and stays faint under icons/indicators
        match pill_shape(cr) {
            Some((r, rad)) => {
                fill(dc, r, base, rad * 2);
                paw_pattern(dc, r, t.paw_soft, &zones);
            }
            None => {
                fill(dc, cr, base, 0);
                paw_pattern(dc, cr, t.paw_soft, &zones);
            }
        }
        return dc;
    }
    // glass, one path for every glass bar (the macOS style and a
    // Blur/Acrylic effect alike): one flat white/light fill, rounded to
    // the pill where the bar floats; the one rim and the specular top
    // highlight are drawn over it in paint, DWM acrylic behind supplies
    // blur and saturation with no tint, and present cuts the background
    // to the same pill shape so no translucent square corner survives.
    // The uniform clear first keeps the snapshot (and the rounded fill's
    // anti-aliased edge) free of whatever the cached bitmap held before.
    if let Some(fill_c) = bar_glass_fill() {
        fill(dc, cr, fill_c, 0);
        if let Some((r, rad)) = pill_shape(cr) {
            fill(dc, r, fill_c, rad * 2);
        }
        return dc;
    }
    // the floating pill is flat too: a gradient band across its full width
    // cut through the rounded corners and read as a ghost outline inside it
    if dock() && !vert() {
        fill(dc, cr, base, 0);
        if let Some((r, rad)) = pill_shape(cr) {
            fill(dc, r, base, rad * 2);
        }
        winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
        return dc;
    }
    // frosted-glass look: a hairline on top, a faint light catch under it, then the panel colour fading in;
    // the mixes and the hairline width are the shared glass tokens
    let tokens = i18n::style::glass_tokens();
    let bw = tokens.border_width as i32;
    let lit = mix(base, pal().text, tokens.hover_mix);
    if vert() {
        fill(dc, cr, base, 0);
    } else {
        for y in 0..h {
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, mix(lit, base, (y as f32 / sc(18) as f32).min(1.0)), 0);
        }
    }
    winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    if vert() {
        // the hairline faces the windows
        let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - bw } else { 0 };
        fill(dc, RECT { left: x, top: 0, right: x + bw, bottom: h }, pal().line, 0);
    }
    let edge = if at_top() { h - bw } else { 0 }; // the hairline faces the windows
    // the floating pill gets its one edge (and its shadow) from DWM's rounding: a straight
    // painted hairline + highlight across the full width cut through the rounded corners and
    // read as a second, ghost outline inside the pill, so the pill paints neither
    if !vert() && !dock() {
        fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + bw }, pal().line, 0);
    }
    if !at_top() && !vert() && !dock() {
        fill(dc, RECT { left: 0, top: bw, right: cr.right, bottom: 2 * bw }, mix(pal().bg, pal().text, tokens.highlight_mix), 0);
    }
    dc
}

pub(super) fn bar_fonts_key(scale: f32, ui: &str, icon: &str, icon_size: u8) -> u64 {
    key_of((scale.to_bits(), ui, icon, icon_size))
}

/// The bar's four fonts, made again only when the scale, icon size or style's faces change.
pub(super) unsafe fn bar_fonts() -> [HFONT; 4] {
    let icon_size = i18n::style::icon_size();
    let pct = match opt(Opt::FontPct) { 0 => 100, p => p as i32 }; // text only (#240)
    // the Oxid dock sizes its text and its symbols from its own height; the other styles: fixed text, symbols by the setting
    let (kt, kg) = if mac_dock() { mac::side() } else { (1.0, icon_size as f32 / 100.0) };
    let key = bar_fonts_key(SCALE.get(), ui_face(), winrust_common::style::icon_face(), icon_size) ^ pct as u64 ^ key_of((kt.to_bits(), kg.to_bits()));
    let [recent, older] = FONTS.get();
    if recent.1 == key {
        return recent.0;
    }
    if older.1 == key {
        FONTS.set([older, recent]); // the other scale's set (a bar on a monitor with its own DPI): kept, not remade per paint
        return older.0;
    }
    older.0.iter().filter(|f| !f.is_null()).for_each(|&f| {
        DeleteObject(f);
    });
    let (face, gface) = (wide(ui_face()), wide(winrust_common::style::icon_face()));
    let font = |f: &[u16], px: f32, wt: i32| CreateFontW(-((px * SCALE.get()).round() as i32).max(1), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let (txt, small) = ((13 * pct / 100) as f32 * kt, (12 * pct / 100) as f32 * kt);
    let fonts = [font(&face, txt, 400), font(&face, small, 400), font(&gface, (16.0 * kg).round(), 400), font(&face, txt, 600)];
    FONTS.set([(fonts, key), recent]);
    fonts
}

/// Whether the layered mode must be rebuilt: the window lost WS_EX_LAYERED
/// altogether (GetLayeredWindowAttributes then fails in both modes, and a
/// per-pixel present could never succeed again), or it is driven by the
/// other call than the one about to paint it.
pub(super) fn layer_rebuild(layered: bool, lwa_mode: bool, per_pixel: bool) -> bool {
    !layered || lwa_mode == per_pixel
}

/// A layered window is driven either by SetLayeredWindowAttributes or by UpdateLayeredWindow; changing over takes a
/// fresh WS_EX_LAYERED. GetLayeredWindowAttributes succeeds only in the first mode.
/// Only a real change invalidates: this runs inside WM_PAINT (the bar and the
/// second bars paint through it), and an unconditional InvalidateRect there
/// re-queued WM_PAINT for ever — the UI thread painted without pause and
/// Start, the clock and every click starved behind it (run183 freeze).
/// Callers outside paint (place, relook, second::sync) invalidate themselves.
pub(super) unsafe fn layer(hwnd: HWND, per_pixel: bool) {
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let lwa_mode = GetLayeredWindowAttributes(hwnd, null_mut(), null_mut(), null_mut()) != 0;
    if layer_rebuild(ex & WS_EX_LAYERED as isize != 0, lwa_mode, per_pixel) {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
        if !per_pixel {
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The bar's back buffer. For per-pixel alpha it is a 32-bit DIB whose pixels `present` can read.
pub(crate) unsafe fn back_buffer(wdc: HDC, w: i32, h: i32, per_pixel: bool) -> (HBITMAP, *mut u32) {
    if !per_pixel {
        return (CreateCompatibleBitmap(wdc, w, h), null_mut());
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight) = (w.max(1), -h.max(1));
    (bmi.bmiHeader.biPlanes, bmi.bmiHeader.biBitCount) = (1, 32);
    let mut bits = null_mut();
    let bmp = CreateDIBSection(wdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (bmp, bits as *mut u32)
}

/// The background alone, taken before anything is drawn over it; empty without per-pixel alpha.
pub(crate) unsafe fn background(bits: *mut u32, w: i32, h: i32) -> Vec<u32> {
    if bits.is_null() {
        return Vec::new();
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, (w.max(1) * h.max(1)) as usize);
    px.iter_mut().for_each(|p| *p &= 0x00FF_FFFF);
    px.to_vec()
}

/// One premultiplied pixel: the background fades to `a`, whatever was drawn over it stays solid. GDI leaves alpha 0
/// on what it draws, so a pixel counts as drawn when its colour differs from the background's.
pub(super) fn composite_pixel(bg: u32, fg: u32, a: u8) -> u32 {
    let (rgb, fa, a) = (fg & 0x00FF_FFFF, fg >> 24, a as u32);
    if fa == 0 {
        if rgb != bg {
            return 0xFF00_0000 | rgb;
        }
        let ch = |s: u32| (((bg >> s) & 255) * a / 255) << s;
        return (a << 24) | ch(16) | ch(8) | ch(0);
    }
    // drawn with alpha (icons): keep it, scaled-down background showing through the rest
    let out = fa + a * (255 - fa) / 255;
    let ch = |s: u32| {
        let less = ((bg >> s) & 255) * (255 - fa) * (255 - a) / (255 * 255);
        ((rgb >> s) & 255).saturating_sub(less).min(out) << s
    };
    (out << 24) | ch(16) | ch(8) | ch(0)
}

thread_local! {
    /// The pill shape the next `present` cuts its background to (rect +
    /// radius), set by the painting bar when it floats translucent.
    /// Consumed by that present, so another bar's present is never cut
    /// by a shape it did not set.
    static PILL_MASK: Cell<Option<(RECT, i32)>> = const { Cell::new(None) };
}

/// Arms the pill mask for the next `present` (a second monitor's pill
/// paint; the main bar sets its own from `pill_shape`).
pub(crate) fn set_pill_mask(shape: Option<(RECT, i32)>) {
    PILL_MASK.set(shape);
}

/// Puts the back buffer on screen: a plain copy, or with per-pixel alpha `alpha` of 255 for the background.
/// A floating translucent pill's background is cut to its rounded shape
/// here: unchanged background outside the pill is transparent (the square
/// translucent corner was the ghost halo), while anything drawn over it —
/// a wave-magnified icon rising past the pill, the rim — stays solid.
pub(crate) unsafe fn present(hwnd: HWND, wdc: HDC, dc: HDC, bits: *mut u32, bg: &[u32], cr: RECT, alpha: u8) -> bool {
    let mask = PILL_MASK.take();
    if bits.is_null() {
        return BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY) != 0;
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, bg.len());
    match mask {
        Some((r, rad)) if cr.right > 0 => {
            let rect = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
            for (i, (p, &b)) in px.iter_mut().zip(bg).enumerate() {
                let (x, y) = ((i as i32) % cr.right, (i as i32) / cr.right);
                // interior fast path: only the corner squares need the distance
                let cov = if x >= r.left + rad && x < r.right - rad && y >= r.top && y < r.bottom {
                    1.0
                } else {
                    winrust_common::tepi_glass::pill_coverage(x as f32 + 0.5, y as f32 + 0.5, rect, rad as f32)
                };
                let a = if cov >= 1.0 { alpha } else { (alpha as f32 * cov) as u8 };
                *p = if cov < 1.0 && *p >> 24 == 0 && *p & 0x00FF_FFFF == b {
                    composite_pixel(b, *p, a) // unchanged background: cut to the pill
                } else {
                    composite_pixel(b, *p, alpha) // drawn content keeps its own alpha
                };
            }
        }
        _ => px.iter_mut().zip(bg).for_each(|(p, &b)| *p = composite_pixel(b, *p, alpha)),
    }
    let size = SIZE { cx: cr.right, cy: cr.bottom };
    let from = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    if UpdateLayeredWindow(hwnd, null_mut(), null(), &size, dc, &from, 0, &blend, ULW_ALPHA) != 0 {
        return true;
    }
    // One retry on a rebuilt layered mode, with the same already-composited
    // bits (re-compositing would darken them): a window left in
    // SetLayeredWindowAttributes mode, or stripped of WS_EX_LAYERED by a
    // style switch, rejects every UpdateLayeredWindow, and the caller used
    // to ignore that — the bar stayed invisible until a theme change
    // happened to rebuild the mode (run183: taskbar gone after a theme).
    let err = GetLastError();
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
    let ok = UpdateLayeredWindow(hwnd, null_mut(), null(), &size, dc, &from, 0, &blend, ULW_ALPHA) != 0;
    liquid::note(&format!("present failed err={err} {}x{} retry={ok}", cr.right, cr.bottom));
    ok
}

/// Whether a failed present may ask for one more paint: at most three
/// retries for the same window, then the next natural repaint (the 1 s
/// tick, a hover, a look change) tries again. An unbounded invalidate here
/// would rebuild the paint loop `layer` used to cause.
pub(super) fn present_retry_due(failures: u32) -> bool {
    failures < 3
}

/// The painters' half of a present: success clears the window's failure
/// count, failure logs (in `present`) and re-invalidates only within the
/// bound above, so a bar that cannot present is retried promptly but
/// never spins the UI thread.
pub(crate) unsafe fn present_done(hwnd: HWND, ok: bool) {
    thread_local! { static FAILURES: std::cell::RefCell<HashMap<isize, u32>> = std::cell::RefCell::new(HashMap::new()) }
    let failures = FAILURES.with_borrow_mut(|m| {
        if m.len() > 16 {
            m.retain(|&k, _| unsafe { IsWindow(k as HWND) } != 0);
        }
        if ok {
            m.remove(&(hwnd as isize));
            0
        } else {
            let n = m.entry(hwnd as isize).or_insert(0);
            *n = n.saturating_add(1);
            *n
        }
    });
    if !ok && present_retry_due(failures) {
        InvalidateRect(hwnd, null(), 0);
    }
}

thread_local! {
    /// The glass fill colour in force for this paint, when a Blur/Acrylic
    /// bar effect is on: bg_layer paints it flat and paint draws the one
    /// rim and specular over it. None for every other material.
    static GLASS_FILL: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The glass fill in force (see GLASS_FILL).
pub(crate) fn bar_glass_fill() -> Option<u32> {
    GLASS_FILL.get()
}

/// Assert who owns this bar window's DWM frame (see
/// `tepi_glass::dwm_frame`): glass paints its one rim, so DWM rounding,
/// its shadow and its border are off — never a second outline around the
/// pill; a plain pill keeps DWM rounding as its one shape/shadow source.
/// Cached per window and re-asserted once a second, because placement's
/// style switch writes the same attributes behind this cache's back.
unsafe fn dwm_frame_apply(hwnd: HWND, glass: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    thread_local! { static FRAMES: std::cell::RefCell<std::collections::HashMap<isize, (i32, bool, u64)>> = std::cell::RefCell::new(std::collections::HashMap::new()) }
    let pill = hwnd as isize == BAR.load(Relaxed) && (dock() || floating_bar());
    // a pill's window region + painted mask own its shape in every
    // material now; DWM rounding/border on top is a second outline
    let (corner, border_none) = if pill && !style().square() { (1, true) } else { winrust_common::tepi_glass::dwm_frame(glass, pill, style().square()) };
    let now = now_ms();
    let due = FRAMES.with_borrow_mut(|m| {
        if m.len() > 16 {
            m.retain(|&k, _| unsafe { IsWindow(k as HWND) } != 0);
        }
        let due = m.get(&(hwnd as isize)).is_none_or(|&(c, b, at)| (c, b) != (corner, border_none) || now.saturating_sub(at) >= winrust_common::tepi_glass::ACCENT_REASSERT_MS);
        if due {
            m.insert(hwnd as isize, (corner, border_none, now));
        }
        due
    });
    if due {
        DwmSetWindowAttribute(hwnd, 33, &corner as *const i32 as _, 4); // DWMWA_WINDOW_CORNER_PREFERENCE
        let border = if border_none { 0xFFFF_FFFEu32 } else { 0xFFFF_FFFFu32 }; // COLOR_NONE / COLOR_DEFAULT
        DwmSetWindowAttribute(hwnd, 34, &border as *const u32 as _, 4); // DWMWA_BORDER_COLOR
    }
}

/// The material in force for this paint: (background alpha, tint percent for
/// the background layer). Off keeps the bar opacity setting; an effect's own
/// opacity rules while it is on. The DWM blur/acrylic accent is applied here
/// too, only when it actually changes (plus a once-a-second re-assert).
///
/// One glass path for the bar, whatever asked for it — the macOS style or
/// a Blur/Acrylic effect: DWM supplies the backdrop blur (the accent at
/// the minimum live tint on a full strip; region-clipped blur-behind on
/// a floating pill, whose square accent ghosted around the corners),
/// the painted white/light fill carries the alpha (0.18-0.35 in a light
/// look, more body in a dark one so white text stays readable), one rim
/// over it, and the pill mask cuts the corners. The bar is never baked
/// by liquid.rs any more, and no second translucency stacks under the
/// fill. A cartoon theme is the opposite: fully opaque, accent off,
/// whatever effect a template left.
pub(crate) unsafe fn bar_material(hwnd: HWND) -> (u8, u8) {
    use winrust_common::personal::BarEffect;
    // the accent call only on a change (plus the re-assert): paint runs
    // at the display's rate, and every material — cartoon included —
    // goes through apply, so a transition always releases or applies the
    // accent instead of leaving the previous style's alive.
    // One motion gate per bar window: a single shared gate let the main
    // dock's grow animation force every second bar plain (and back).
    thread_local! { static SURFACES: std::cell::RefCell<std::collections::HashMap<isize, crate::tepi_glass::BackdropSurface>> = std::cell::RefCell::new(std::collections::HashMap::new()) } // not const: HashMap::new is not a const fn
    let tokens = i18n::style::glass_tokens();
    // compositor glass (Tepi): BackdropSurface decides + applies the DWM
    // accent, plain while the dock is growing/sliding so it never smears.
    // The accent tint colour is the white/light fill itself, never the
    // accent-mixed token: the accent only enters glass when the user
    // switched glass-accent on, and then through the painted fill.
    let apply = |state: u32| -> winrust_common::tepi_glass::Backdrop {
        let want = match state {
            3 => winrust_common::tepi_glass::BackdropWant::Blur,
            4 => winrust_common::tepi_glass::BackdropWant::Acrylic,
            _ => winrust_common::tepi_glass::BackdropWant::Plain,
        };
        SURFACES.with_borrow_mut(|surfaces| {
            if surfaces.len() > 16 {
                surfaces.retain(|&k, _| unsafe { IsWindow(k as HWND) } != 0);
            }
            let surface = surfaces.entry(hwnd as isize).or_insert_with(crate::tepi_glass::BackdropSurface::new);
            // an effect-glass floating pill goes plain while it grows
            // (its shape morphs); the macOS dock's magnification is its
            // resting hover state and a full Windows strip only gets
            // taller, so their glass stays live through the resize
            if !tokens.enabled && crate::mac::grow_px() > 0 && hwnd as isize == BAR.load(Relaxed) && (dock() || floating_bar()) && !inplace_bar() {
                surface.note_moving(now_ms());
            } else {
                surface.settle();
            }
            let clarity = winrust_common::tepi_glass::Clarity::Balanced;
            // the pill shape the backdrop must stay inside: the main
            // bar's own pill, a second monitor's capsule. A strip (or
            // a square style) has no shape to clip to and keeps the
            // accent; a pill's blur is region-clipped instead, so no
            // square acrylic ghost survives around its corners.
            let pill = if (dock() || floating_bar()) && !vert() && !style().square() {
                let mut cr: RECT = zeroed();
                GetClientRect(hwnd, &mut cr);
                if hwnd as isize == BAR.load(Relaxed) { pill_shape(cr) } else { Some((cr, cr.bottom / 2)) }
            } else {
                None
            };
            surface.frame(hwnd, want, clarity, tokens.fill, style().light(), now_ms(), pill).0
        })
    };
    if i18n::style::active_cartoon().is_some() {
        GLASS_FILL.set(None);
        apply(0); // accent released on the transition, never left live under cartoon
        dwm_frame_apply(hwnd, false);
        return (255, 0);
    }
    let window_open = BTNS.with_borrow(|btns| btns.iter().any(|b| b.wins.iter().any(|&w| IsIconic(w) == 0)));
    let (effect, opacity, tint) = crate::personal_ui::bar_effect(fly::is_open(fly::Kind::Start), window_open);
    // the glass style is acrylic glass by definition; its fill alpha is
    // the token's, an effect's opacity rules only for the effect path
    let effect_alpha = if tokens.enabled { tokens.fill_alpha } else { i18n::style::alpha_for_opacity(opacity) };
    let light = style().light();
    let (state, alpha, tint_pct, glass_fill) = match effect {
        BarEffect::Off if !tokens.enabled => (0, tokens.surface_alpha, 0, None),
        BarEffect::Transparent if !tokens.enabled => (0, effect_alpha, 0, None),
        BarEffect::Tinted if !tokens.enabled => (0, effect_alpha, tint, None),
        // glass: acrylic blur + saturation behind, white/light fill in front
        _ => {
            // compositor-drawn glass (Tepi): DWM acrylic behind at the
            // minimum live tint, one translucent painted fill in front;
            // plain when DWM/reduced-transparency says so
            let want = if tokens.enabled || effect == BarEffect::Acrylic { winrust_common::tepi_glass::BackdropWant::Acrylic } else { winrust_common::tepi_glass::BackdropWant::Blur };
            let backdrop = winrust_common::tepi_glass::decide(winrust_common::tepi_glass::BackdropInputs {
                want,
                dwm_available: crate::tepi_glass::dwm_available(),
                reduced_transparency: crate::tepi_glass::reduced_transparency(),
                moving: false,
            });
            if backdrop == winrust_common::tepi_glass::Backdrop::Plain {
                (0, tokens.surface_alpha, 0, None)
            } else {
                let alpha = if light { effect_alpha.clamp(46, 89) } else { effect_alpha.clamp(tokens.fill_alpha, 204) };
                // glass-accent is the one accent door into glass, and it
                // tints the painted fill; off, the fill stays white/light
                let fill = if crate::personal_ui::cfg().glass_accent { mix(tokens.fill, pal().accent, 0.18) } else { tokens.fill };
                (backdrop.accent_state(), alpha, 0, Some(fill))
            }
        }
    };
    let backdrop = apply(state);
    if glass_fill.is_some() && backdrop == winrust_common::tepi_glass::Backdrop::Plain {
        // the gate fell back to plain this frame (dock growing): paint
        // the plain surface at bar opacity, not a translucent glass fill
        // floating over no blur; DWM rounding is the pill's shape again
        GLASS_FILL.set(None);
        dwm_frame_apply(hwnd, false);
        return (tokens.surface_alpha, 0);
    }
    GLASS_FILL.set(glass_fill);
    dwm_frame_apply(hwnd, glass_fill.is_some());
    (alpha, tint_pct)
}

pub(super) unsafe fn paint(hwnd: HWND) {
    let _perf = crate::perf::span(winrust_common::perf::Surface::Bar);
    let _t = liquid::Span::new("bar-frame");
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let h = cr.bottom;
    BUSY.set(false);
    let (alpha, tint_pct) = bar_material(hwnd);
    let dc = CreateCompatibleDC(wdc);
    // one path for every material, glass included: the cached background
    // layer (the glass fill, rounded to the pill) copied in, content over
    // it, present cuts the translucent background to the pill mask. The
    // bar is never baked by liquid.rs.
    // a floating pill is per-pixel in every material: the mask cuts
    // its background to the rounded shape (opaque included), so no
    // square strip stands behind it as a second bar
    let pill = pill_shape(cr);
    if hwnd as isize == BAR.load(Relaxed) {
        crate::tepi_glass::apply_pill_region(hwnd, pill, h);
        layer(hwnd, alpha < 255 || pill.is_some());
    }
    let per_pixel = alpha < 255 || pill.is_some();
    let (bmp, bits) = back_buffer(wdc, cr.right, h, per_pixel);
    let old = SelectObject(dc, bmp);
    // the background (gradient, facets, hairlines) is the same every frame: drawn once per size / style, then copied
    BitBlt(dc, 0, 0, cr.right, h, bg_layer(wdc, cr, tint_pct), 0, 0, SRCCOPY);
    let bg = background(bits, cr.right, h);
    let _pm = winrust_common::dwrite::premultiplied_scope(per_pixel);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, f_glyph, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_txt);

    'horiz: {

    if vert() {
        paint_vert(hwnd, dc, cr, [f_txt, f_small, f_glyph, f_bold]);
        break 'horiz;
    }
    if mac_dock() {
        {
            // the dock paint is a sub-span of this bar frame, logged as its own surface
            let _dock = crate::perf::span(winrust_common::perf::Surface::Dock);
            let _c = liquid::Span::new("  bar-content");
            let content_r = mac::paint(hwnd, dc, cr, [f_txt, f_small, f_glyph, f_bold]);
            // the extras sit in the zone layout reserved at the shelf's
            // right end, after the apps/stacks divider
            let pw = dock_pet_reserve();
            let dw = crate::dock_widgets::dock_widgets_width(true);
            let zone_r = content_r - sc(5);
            if dw == 0 {
                crate::dock_widgets::clear_rects(hwnd);
            } else {
                crate::dock_widgets::paint_dock_widgets(hwnd, true, dc, RECT { left: zone_r - pw - dw, top: cr.bottom - mac::bar_height() + sc(4), right: zone_r - pw, bottom: cr.bottom - sc(4) }, crate::quick::wall_ms());
            }
            if pw > 0 {
                // the whole reserve and a little headroom above the
                // shelf: ears/tail are not cut by the slot or the top
                crate::pet_roam::paint_dock_pet(dc, RECT { left: zone_r - pw, top: (cr.bottom - mac::bar_height() - sc(12)).max(0), right: zone_r, bottom: cr.bottom - sc(2) }, crate::quick::wall_ms());
            }
            // the one rim and specular over the compositor glass, drawn
            // last like the pill's: DWM rounding/border are off (see
            // dwm_frame_apply), so this is the dock's only edge
            if bar_glass_fill().is_some() {
                let tokens = i18n::style::glass_tokens();
                let oy = (cr.bottom - mac::bar_height()).max(0);
                let surf = RECT { left: 1, top: oy + 1, right: cr.right - 1, bottom: cr.bottom - 1 };
                let rad = mac::radius(mac::bar_height()) * 2;
                let boost = if HOT.get() >= 0 { 44 } else { 0 };
                specular(dc, surf, rad, tokens.specular_alpha.saturating_add(boost));
                stroke_round(dc, surf, tokens.rim, rad, 1.0, tokens.rim_alpha);
            }
        }
        let _w = liquid::Span::new("  bar-follow");
        mac::follow_width(hwnd);
        break 'horiz;
    }
    let l = layout_paint(hwnd, cr.right);
    let fg = GetForegroundWindow();
    // the floating pill's wave grows the window upward: the resting bar sits
    // at the bottom of the taller window and magnified icons rise into it
    let wave = wave_dock() && !mac_dock() && !show_labels();
    let inplace = !wave && inplace_bar();
    if wave || inplace {
        mac::grow_step();
        if cr.right != bar_x_w().1 || cr.bottom != bar_h() + mac::grow_px() {
            SetTimer(hwnd, 41, 1, None); // the pill takes its new size after the frame
        }
    }
    let oy = (h - bar_h()).max(0);
    let (top, bot) = (oy + sc(4), h - sc(4));
    let mid = (top + bot) / 2;
    let cell = |x: i32, w: i32| RECT { left: x, top, right: x + w, bottom: bot };
    // a button being dragged follows the pointer (drawn last, on top); the others glide to their slots
    let dragging = BUTTON_DRAG.with_borrow(|d| d.as_ref().filter(|d| d.moved).map(|d| (d.button.clone(), d.cur_x - d.grab)));
    let hot = if dragging.is_some() { -1 } else { HOT.get() };
    let active_bg = mix(pal().active, pal().accent, 0.12); // the focused app's button: a hint of the accent, not plain grey

    paint_lead(dc, &l, hot, f_glyph, cell);

    // Start, pinned apps, open windows (center)
    SelectObject(dc, f_txt);
    BTNS.with_borrow(|btns| {
        let n = btns.len().min(PRIMARY_N.get());
        let keys: Vec<Option<DragButton>> = (0..n).map(|i| if i == 0 { None } else { key_for_button(&btns[i]) }).collect();
        let mut order: Vec<usize> = (0..n).collect();
        if let Some((d, _)) = &dragging {
            if let Some(p) = keys.iter().position(|k| k.as_ref() == Some(d)) { order.remove(p); order.push(p); }
        }
        for i in order {
            let b = &btns[i];
            let lifted = dragging.as_ref().is_some_and(|(d, _)| keys[i].as_ref() == Some(d));
            let x = if lifted {
                let x = dragging.as_ref().map_or(0, |d| d.1).clamp(l.x0, (l.apps.0 - l.bw).max(l.x0));
                SLIDE.with_borrow_mut(|v| if let Some(e) = v.iter_mut().find(|(k, _)| Some(k) == keys[i].as_ref()) { e.1 = x as f32 }); // dropping glides from here
                x
            } else if i == 0 || wave { l.btn_pos(i as i32) } else { slide_x(&keys[i], l.btn_pos(i as i32)) }; // wave cells move every frame: no glide on top of the wave
            let bw = l.btn_width(i as i32);
            let r = RECT { left: x, top, right: x + bw, bottom: bot };
            let labeled = show_labels() && i > 0 && !b.wins.is_empty() && bw > l.bw + sc(16);
            let act = b.wins.contains(&fg);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))); // flashing: lit until it is activated
            let (th, ta, tp) = (if lifted { 1.0 } else { hv(i as i32, hot == i as i32) }, hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || ta > 0.01 || tp > 0.0 {
                let base = if labeled { mix(pal().bg, pal().text, 0.05) } else { pal().bg };
                cell_fill(dc, r, mix(mix(mix(base, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), sc(8));
            } else if labeled {
                cell_fill(dc, r, mix(pal().bg, pal().text, 0.05), sc(8));
            }
            if att {
                cell_fill(dc, r, mix(pal().bg, pal().accent, 0.4), sc(8));
            }
            if i == 0 {
                // a retro template: its Start plate, bevel and word
                if crate::retro::paint_start(dc, r, mid, th, tp, f_bold) {
                    continue;
                }
                if let Some(tk) = i18n::style::cartoon_tokens() {
                    // the cartoon Start button is a paw print, not four tiles
                    paw_mark(dc, (r.left + r.right) / 2, mid, sc(28), tk.paw, tk.outline);
                    continue;
                }
                // Windows logo in four tiles, lit from the top left; grows a little on hover, squeezes on click
                let t = ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32;
                let (g, cx) = (sc(1).max(1), (r.left + r.right) / 2);
                let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
                for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            if labeled {
                let rest = icon_px().min(labeled_icon_cap()).min((bot - top - sc(8)).max(sc(12)));
                // in-place magnification on the labelled bar: the icon
                // grows bottom-anchored from its slot centre, the label
                // slides right by the growth so it is never covered
                let grown = if inplace {
                    let cap = crate::personal_ui::magnification().map_or(1.0, |(m, _)| m);
                    (rest as f32 * crate::mac::mag_scale_at(x + sc(8) + rest / 2, cap, (rest + sc(16)) as f32, rest as f32)).min((bot - sc(6)).max(1) as f32)
                } else {
                    rest as f32
                };
                let isz = (grown * (1.0 - 0.10 * tp)) as i32;
                let ix = x + sc(8) + rest / 2 - isz / 2;
                let label_x = x + sc(8) + rest + sc(6) + ((isz - rest).max(0) / 2);
                if inplace && isz > rest {
                    task_icon(dc, ic, ix, bot - sc(6) - isz, isz, att, &b.wins);
                } else {
                    task_icon(dc, ic, ix, mid - isz / 2 - sc(1) - (sc(1) as f32 * th) as i32, isz, att, &b.wins);
                }
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let tc = if act || att { pal().text } else if min { mix(pal().dim, pal().text, 0.3) } else { mix(pal().text, pal().dim, 0.15) };
                text(dc, &b.title, RECT { left: label_x, top, right: x + bw - sc(8), bottom: bot - sc(2) }, tc, DT_LEFT);
                let pw = (sc(8) + (sc(16) as f32 * ta) as i32).min((bw - sc(4)).max(sc(4))); // never wider than its cell
                let py = bot - sc(4);
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                app_mark(dc, RECT { left: x + (bw - pw) / 2, top: py, right: x + (bw + pw) / 2, bottom: py + sc(3) }, bw, &b.wins, col, act || att, false);
            } else {
                // squeezes a little on click, lifts a pixel on hover; on the
                // floating pill the icon itself waves with its cell, bottom
                // anchored on the resting baseline so neighbours rise and
                // fall around the pointer like a wave
                let rest = icon_px().min(l.bw - sc(6)).min(bar_h() - sc(12));
                let isz = if (wave || inplace) && crate::personal_ui::magnification_inplace() {
                    // enlarge in place: cell stays, icon grows from centre
                    let cap = crate::personal_ui::magnification().map_or(1.0, |(m, _)| m);
                    ((rest as f32 * crate::mac::mag_scale_at(x + bw / 2, cap, l.bw as f32, rest as f32)).min((bot - sc(6)).max(1) as f32) * (1.0 - 0.10 * tp)) as i32 // capped at the baseline: iy never leaves the window
                } else if wave {
                    ((rest as f32 * bw as f32 / l.bw.max(1) as f32).min((bot - sc(6)).max(1) as f32) * (1.0 - 0.10 * tp)) as i32
                } else {
                    (rest as f32 * (1.0 - 0.10 * tp)) as i32
                };
                let iy = if wave || inplace { bot - sc(6) - isz } else { mid - isz / 2 - sc(2) - (sc(1) as f32 * th) as i32 };
                task_icon(dc, ic, x + (bw - isz) / 2, iy, isz, att, &b.wins);
                if !b.wins.is_empty() {
                    let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                    let pw = (sc(6) + (sc(12) as f32 * ta) as i32).min((bw - sc(8)).max(sc(4))); // stretches when active, never past its cell (the second pill needs its air)
                    let py = bot - sc(4);
                    let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                    let pill = app_mark(dc, RECT { left: x + (bw - pw) / 2, top: py, right: x + (bw + pw) / 2, bottom: py + sc(3) }, bw, &b.wins, col, act || att, false);
                    if pill && b.wins.len() > 1 {
                        // a second, shorter pill: more than one window behind this button
                        let col = mark_color(&b.wins).map_or(col, |c| if act || att { c } else { mix(pal().bg, c, 0.65) });
                        fill(dc, RECT { left: x + (bw + pw) / 2 + sc(2), top: py, right: x + (bw + pw) / 2 + sc(5), bottom: py + sc(3) }, col, sc(3));
                    }
                }
            }
        }
        SLIDE.with_borrow_mut(|v| v.retain(|(k, _)| keys.iter().any(|x| x.as_ref() == Some(k)))); // closed windows leave no entry
    });

    // the dock widgets and pet sit just left of the tray hairline when enabled
    let pw = dock_pet_reserve();
    let dw = crate::dock_widgets::dock_widgets_width(true);
    if dw == 0 {
        crate::dock_widgets::clear_rects(hwnd);
    } else {
        crate::dock_widgets::paint_dock_widgets(hwnd, true, dc, RECT { left: l.apps.0 - sc(5) - pw - dw, top, right: l.apps.0 - sc(5) - pw, bottom: bot }, crate::quick::wall_ms());
    }
    if pw > 0 {
        crate::pet_roam::paint_dock_pet(dc, RECT { left: l.apps.0 - sc(5) - pw, top: (top - sc(10)).max(0), right: l.apps.0 - sc(5), bottom: bot + sc(2) }, crate::quick::wall_ms());
    }
    // a hairline between the app buttons and the tray side
    fill(dc, RECT { left: l.apps.0 - sc(5), top: mid - sc(9), right: l.apps.0 - sc(5) + 1, bottom: mid + sc(9) }, pal().line, 0);

    // tray apps
    let has_chevron = tray::chevron_shown();
    if has_chevron {
        glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
        SelectObject(dc, f_glyph);
        let open_tf = IsWindowVisible(TRAYFLY.get()) != 0;
        let turn = ease(hv(TF_KEY, open_tf)); // the chevron turns over as the flyout opens, and back
        let cc = cell(l.apps.0, sc(24));
        chevron(dc, (cc.left + cc.right) / 2, mid, icon_sc(5), if at_top() { 180.0 } else { 0.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let x = l.apps.0 + tray::tray_slot(k, has_chevron) as i32 * sc(24);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, cell(x, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::main_icon_bounds(cr, x);
                let size = r.right - r.left;
                icon_contrast::draw(dc, r.left, r.top, ti.icon, size);
            }
        }
    });

    widgets::paint(dc, l.wid.0, top, bot);
    // system group: language on its own, then one pill for wifi + volume + battery (like Windows 11: they open one panel)
    paint_power(dc, &l, hot, f_glyph, |s, len| RECT { left: s, top, right: s + len, bottom: bot });
    let tb = RECT { left: l.sys.0, top, right: l.sys.1, bottom: bot };
    if lang_slot() > 0 {
        glow(dc, LANG, hot == LANG, cell(tb.left, sc(lang_slot())), pal().bg, pal().hover, sc(8));
    }
    let grp = RECT { left: tb.left + sc(lang_slot() + 2), top, right: tb.right, bottom: bot };
    let (tg, pg) = (hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || fly::is_open(fly::Kind::Quick)), press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)));
    if tg > 0.01 || pg > 0.0 {
        fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), sc(8));
    }
    let x = tb.left + sc(lang_slot());
    SelectObject(dc, f_bold);
    if lang_slot() > 0 {
        paint_language(dc, cell(tb.left, sc(lang_slot())), bar_ink());
    }
    net_icon_fit_ink(dc, x + sc(SYS_WIFI) / 2, mid, icon_sc(17), bar_ink());
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let xv = x + sc(SYS_WIFI);
    let vc = cell(xv, sc(SYS_VOL));
    draw_vec_icon(dc, speaker_icon(vol, muted), (vc.left + vc.right) / 2, (vc.top + vc.bottom) / 2, icon_sc(19), if muted { BAD } else { bar_ink() });
    let (pct, ac) = BAT.get();
    {
        // always drawn: percent with a battery, AC on a desktop
        let x = xv + sc(SYS_VOL);
        let col = if pct < 0 { pal().dim } else if ac { GOOD } else if pct <= 15 { BAD } else { pal().text };
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let by = mid - bh / 2;
        fill(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, col, sc(4)); // outline
        fill(dc, RECT { left: x + sc(1), top: by + sc(1), right: x + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        battery_level(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, pct.max(0), ac, col);
        fill(dc, RECT { left: x + bw + sc(1), top: by + sc(3), right: x + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1)); // terminal nub
        SelectObject(dc, f_txt);
        text(dc, &bat_label(pct, ac), cell(x + bw + sc(8), sc(SYS_BAT_PCT)), bar_ink(), DT_LEFT);
    }

    // the notification bell left of the clock (its layout span is empty
    // while switched off): a drawn vector bell, the waiting count beside
    // it when there is one; clicking it opens the calendar like the clock
    if l.bell.1 > l.bell.0 {
        let bc = cell(l.bell.0, l.bell.1 - l.bell.0);
        glow(dc, BELL, hot == BELL, bc, pal().bg, pal().hover, sc(8));
        let notes = mac::bell_notes();
        let bx = if notes > 0 { bc.left + sc(14) } else { (bc.left + bc.right) / 2 };
        draw_vec_icon(dc, VecIcon::Bell, bx, mid, icon_sc(17), pal().text);
        if notes > 0 {
            SelectObject(dc, f_small);
            text(dc, &notes.to_string(), RECT { left: bx + sc(9), top, right: bc.right, bottom: bot }, pal().dim, DT_LEFT);
        }
    }

    // time (semibold) over the date (dimmed); the cell is as wide as the wider line, so both get the same air
    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    crate::retro::paint_clock_plate(dc, cb);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, sc(8));
    let (tm, dt) = clock_texts();
    SelectObject(dc, f_bold);
    text(dc, &tm, RECT { left: cb.left, top: cb.top, right: cb.right, bottom: mid + sc(1) }, bar_ink(), DT_CENTER);
    SelectObject(dc, f_small);
    text(dc, &dt, RECT { left: cb.left, top: mid - sc(1), right: cb.right, bottom: cb.bottom }, bar_ink_dim(), DT_CENTER);

    // the one surface edge, drawn last so nothing paints over it: a cartoon
    // pill's thick outline, or a glass pill's single brighter rim with its
    // specular top highlight (brightening under the pointer is the cheap
    // liquid reaction). A full-width bar gets the edge that faces the
    // windows only. DWM's rounding shadow is the one soft shadow source;
    // no second outline is painted anywhere.
    let pill = dock() || floating_bar();
    let surf = RECT { left: 1, top: oy + 1, right: cr.right - 1, bottom: h - 1 };
    if let Some(t) = i18n::style::cartoon_tokens() {
        if pill {
            stroke_round(dc, surf, t.outline, h - oy - 2, sc(t.outline_width).max(2) as f32, 255);
        } else {
            let w = sc(t.outline_width).max(2);
            let y = if at_top() { h - w } else { 0 };
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + w }, t.outline, 0);
        }
    } else if bar_glass_fill().is_some() {
        let tokens = i18n::style::glass_tokens();
        let boost = if HOT.get() >= 0 { 44 } else { 0 };
        if pill {
            specular(dc, surf, h - oy - 2, tokens.specular_alpha.saturating_add(boost));
            stroke_round(dc, surf, tokens.rim, h - oy - 2, 1.0, tokens.rim_alpha);
        } else {
            specular(dc, RECT { left: 0, top: oy, right: cr.right, bottom: h }, 0, tokens.specular_alpha.saturating_add(boost));
            let y = if at_top() { h - 1 } else { oy };
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, tokens.rim, 0);
        }
    }
    }

    // every floating pill is cut to its rounded shape in present,
    // opaque included; drawn content above it stays solid
    PILL_MASK.set(pill);
    present_done(hwnd, present(hwnd, wdc, dc, bits, &bg, cr, alpha));
    SelectObject(dc, of);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() {
        SetTimer(hwnd, 4, 16, None); // next animation frame
    } else {
        KillTimer(hwnd, 4);
    }
    // the charging bars move: a repaint per step, only while charging
    let (pct, ac) = BAT.get();
    if ac && CHARGING.load(Relaxed) && (0..100).contains(&pct) {
        SetTimer(hwnd, 9, CHARGE_STEP_MS as u32, None);
    } else {
        KillTimer(hwnd, 9);
    }
    EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod paw_tests {
    #[test]
    fn paw_pattern_stays_faint_under_icons_and_indicators() {
        assert!(super::paw_alpha(true) <= 20, "zone alpha {}", super::paw_alpha(true));
        assert!(super::paw_alpha(false) > super::paw_alpha(true));
        assert!(super::paw_alpha(false) <= 64, "trail alpha {}", super::paw_alpha(false));
    }
}
