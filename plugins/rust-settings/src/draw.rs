//! rust-settings: drawing the window.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;
use crate::glyphs;
use winrust_common::style::Style;

/// `a` -> `b` by `t` (0..1), per channel.
pub(super) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| ((a >> s & 255) as f32 * (1.0 - t) + (b >> s & 255) as f32 * t) as u32;
    ch(0) | ch(8) << 8 | ch(16) << 16
}

thread_local! {
    /// The paint theme snapshot and when it was read. pal()/card()/style()
    /// re-read the shared look files at most once a second, but each call
    /// still walks mutexes and the theme cache; paint asked several times a
    /// frame. The snapshot is rebuilt at most twice a second and dropped at
    /// once on the style broadcast, so paint itself touches no file.
    static THEME_SNAP: std::cell::Cell<Option<(std::time::Instant, Theme)>> = const { std::cell::Cell::new(None) };
    static FONT_CHECK: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

pub(super) fn theme() -> Theme {
    if let Some((at, t)) = THEME_SNAP.get() {
        if at.elapsed() < std::time::Duration::from_millis(500) {
            return t;
        }
    }
    let p = winrust_common::style::pal();
    let up = |t: f32| mix(p.bg, p.text, t);
    let card = winrust_common::style::card();
    let style = winrust_common::style::style();
    // the surface mixes and the separator are the shared glass tokens
    let g = winrust_common::style::glass_tokens();
    // cartoon: one cream identity across settings/search/widgets pages
    let t = match winrust_common::style::cartoon_tokens() {
        Some(tk) => Theme { bg: tk.pal.bg, side: mix(tk.surface, tk.paw_soft, 0.55), card: tk.surface, sep: tk.outline, hover: tk.paw_soft, accent: tk.paw, fg: tk.pal.text, dim: tk.pal.dim, off: mix(tk.surface, tk.pal.dim, 0.35), square: false, light: true, plain: true },
        None => Theme { bg: p.bg, side: up(g.side_mix), card, sep: g.border, hover: mix(card, p.text, g.hover_mix), accent: p.accent, fg: p.text, dim: p.dim, off: up(g.off_mix), square: style.square(), light: style.light(), plain: !matches!(style, Style::Road | Style::Ruby | Style::Win98) },
    };
    THEME_SNAP.set(Some((std::time::Instant::now(), t)));
    t
}

/// The look changed elsewhere (style broadcast): the next paint re-reads it.
pub(super) fn forget_paint_caches() {
    THEME_SNAP.set(None);
    FONT_CHECK.set(None);
}

static GDIPLUS_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether GdiplusStartup succeeded (main reports it). No GDI+ call is
/// allowed before a successful startup, so paint checks this first and
/// falls back to plain GDI shapes instead of calling into a dead library.
pub(super) fn set_gdiplus_ok(ok: bool) {
    GDIPLUS_OK.store(ok, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn gdiplus_ok() -> bool {
    GDIPLUS_OK.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// One GDI+ graphics for the whole paint, keyed by the DC and its clip
    /// box. Creating and deleting a graphics (and a path) per shape, icon
    /// and mark was the bulk of the 101 ms average frame: dozens of shapes
    /// a frame each paid GdipCreateFromHDC. Drawing through the shared
    /// graphics is still immediate, so order against the GDI/DirectWrite
    /// text between shapes is kept; a changed clip box makes a fresh one.
    /// `end_gp` runs before the paint DC is deleted.
    static GP: std::cell::Cell<Option<(isize, RECT, isize)>> = const { std::cell::Cell::new(None) };
}

/// The shared GDI+ graphics for `dc` at its current clip, or None when
/// GDI+ is unavailable. Callers draw through it and never delete it.
pub(super) unsafe fn gp(dc: HDC) -> Option<*mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics> {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        if !gdiplus_ok() || dc.is_null() {
            return None;
        }
        let mut clip: RECT = std::mem::zeroed();
        GetClipBox(dc, &mut clip);
        if let Some((was_dc, was_clip, g)) = GP.get() {
            if was_dc == dc as isize && (was_clip.left, was_clip.top, was_clip.right, was_clip.bottom) == (clip.left, clip.top, clip.right, clip.bottom) && g != 0 {
                return Some(g as *mut GpGraphics);
            }
            if g != 0 {
                GdipDeleteGraphics(g as *mut GpGraphics);
            }
            GP.set(None);
        }
        let mut g = null_mut();
        if GdipCreateFromHDC(dc, &mut g) != Ok || g.is_null() {
            return None;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        GP.set(Some((dc as isize, clip, g as isize)));
        Some(g)
    }
}

/// Drops the shared graphics before its DC goes away (end of paint).
pub(super) fn end_gp() {
    if let Some((_, _, g)) = GP.take() {
        if g != 0 && gdiplus_ok() {
            unsafe { windows_sys::Win32::Graphics::GdiPlus::GdipDeleteGraphics(g as *mut _) };
        }
    }
}

/// Fills `r`; `d` is the corner diameter (0 = square corners). Rounded shapes go through GDI+ for smooth edges,
/// through the paint's shared graphics (see `gp`).
pub(super) unsafe fn shape(dc: HDC, r: RECT, color: u32, d: i32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        if d <= 0 || !GDIPLUS_OK.load(std::sync::atomic::Ordering::Relaxed) {
            let b = CreateSolidBrush(color);
            if d <= 0 {
                FillRect(dc, &r, b);
            } else {
                let pen = CreatePen(PS_SOLID, 1, color);
                let (was_brush, was_pen) = (SelectObject(dc, b), SelectObject(dc, pen));
                RoundRect(dc, r.left, r.top, r.right, r.bottom, d, d);
                SelectObject(dc, was_brush);
                SelectObject(dc, was_pen);
                DeleteObject(pen as _);
            }
            DeleteObject(b as _);
            return;
        }
        let Some(g) = gp(dc) else { return };
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let d = (d as f32).min(w).min(h);
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok || path.is_null() {
            return;
        }
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        // brushes are cached by colour: a hover animation paints dozens of shapes a frame
        thread_local! { static BRUSHES: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) } }
        let br = BRUSHES.with_borrow_mut(|cache| {
            if let Some(&(_, br)) = cache.iter().find(|&&(c, _)| c == color) {
                return br;
            }
            if cache.len() >= 64 {
                // hover blends make endless colours: start over instead of growing for good
                for &(_, old) in cache.iter() {
                    GdipDeleteBrush(old as *mut GpBrush);
                }
                cache.clear();
            }
            let mut br = null_mut();
            if GdipCreateSolidFill(0xFF00_0000 | (color & 255) << 16 | (color >> 8 & 255) << 8 | (color >> 16 & 255), &mut br) != Ok || br.is_null() {
                return 0; // not cached: the next paint tries again
            }
            cache.push((color, br as usize));
            br as usize
        });
        if br != 0 {
            GdipFillPath(g, br as *mut GpBrush, path);
        }
        GdipDeletePath(path);
    }
}

pub(super) unsafe fn text(dc: HDC, font: isize, s: &str, r: RECT, color: u32, flags: u32) {
    unsafe {
        SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as _);
        winrust_common::dwrite::draw_text(dc, s, r, color, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    }
}

/// Width of one line of `s` in `font` (device px), cached by (font, text):
/// the same labels are measured every frame, and measuring builds a
/// DirectWrite layout each time.
pub(super) unsafe fn text_width(dc: HDC, font: isize, s: &str) -> i32 {
    thread_local! { static WIDTHS: RefCell<Vec<(isize, String, i32)>> = const { RefCell::new(Vec::new()) } }
    if let Some(w) = WIDTHS.with_borrow(|c| c.iter().find(|(f, t, _)| *f == font && t == s).map(|e| e.2)) {
        return w;
    }
    let w = unsafe {
        SelectObject(dc, font as _);
        winrust_common::dwrite::measure_text(dc, s, 0, DT_SINGLELINE | DT_NOPREFIX).0
    };
    WIDTHS.with_borrow_mut(|c| {
        if c.len() >= 256 {
            c.clear(); // labels changed language or page: start over
        }
        c.push((font, s.to_string(), w));
    });
    w
}

/// Left and right edge of the content column (device px): at most `COL_MAX`
/// wide, centred in the space beside the sidebar.
pub(super) fn col(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let side = nav::side_width(cw, dpi);
    let avail = (cw - side).max(p(200));
    let w = (avail - p(56)).min(p(COL_MAX)).max(p(180)).min(avail - p(24));
    let l = side + ((avail - w) / 2).max(p(16));
    (l, l + w)
}

/// Where the controls of one volume-mixer row sit inside `inner` (device px):
/// the name keeps the left, then the output choice, the slider and the switch.
/// One layout for paint, clicks and the output list, so they cannot drift.
pub(super) struct MixerGeom {
    pub label_right: i32,
    pub out: Option<RECT>,
    pub slider: (i32, i32),
    pub switch: RECT,
}

pub(super) fn mixer_geom(inner: RECT, dpi: i32, has_out: bool) -> MixerGeom {
    let p = |v: i32| v * dpi / 96;
    let (sw_w, sw_h) = (p(42), p(24));
    let switch = RECT { left: inner.right - sw_w, top: inner.top + (inner.bottom - inner.top - sw_h) / 2, right: inner.right, bottom: inner.top + (inner.bottom - inner.top + sw_h) / 2 };
    let slider_w = p(190).min((inner.right - inner.left) / 3).max(p(110));
    let slider = (switch.left - p(18) - slider_w, switch.left - p(18));
    let out = has_out.then(|| {
        let w = p(150).min((slider.0 - inner.left) / 2).max(p(96));
        RECT { left: slider.0 - p(14) - w, top: inner.top + p(8), right: slider.0 - p(14), bottom: inner.bottom - p(8) }
    });
    let label_right = out.map_or(slider.0, |r| r.left) - p(14);
    MixerGeom { label_right, out, slider, switch }
}

/// Left and right end of the volume slider's bar for a client width `cw`.
pub(super) fn track(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let (_, r) = col(cw, dpi);
    (r - p(18 + 220), r - p(18))
}

/// The volume (0..=1) a click or drag at `x` means.
pub(super) fn slider_value(x: i32, l: i32, r: i32) -> f32 {
    (((x - l) as f32 / (r - l).max(1) as f32).clamp(0.0, 1.0) * 100.0).round() / 100.0
}

/// Fits the displays into `bx`, with room around them to drag a display to the other side.
pub(super) fn arr_map(mons: &[display::Mon], bx: RECT) -> Map {
    let l = mons.iter().map(|m| m.x).min().unwrap_or(0);
    let t = mons.iter().map(|m| m.y).min().unwrap_or(0);
    let r = mons.iter().map(|m| m.x + m.w).max().unwrap_or(1);
    let b = mons.iter().map(|m| m.y + m.h).max().unwrap_or(1);
    let (w, h) = (((r - l) as f32 * 1.8).max(1.0), ((b - t) as f32 * 1.8).max(1.0));
    let s = ((bx.right - bx.left) as f32 / w).min((bx.bottom - bx.top) as f32 / h).max(0.0001);
    Map { s, cx: (l + r) as f32 / 2.0, cy: (t + b) as f32 / 2.0, ox: (bx.left + bx.right) as f32 / 2.0, oy: (bx.top + bx.bottom) as f32 / 2.0 }
}

/// The picture's rectangle on screen (device px), from the page's first arrangement slot.
pub(super) fn arr_box(a: &App, cw: i32) -> Option<RECT> {
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let i = a.pages.get(a.page)?.rows.iter().position(|r| matches!(r, Row::Arrange(0)))?;
    let (cl, cr) = col(cw, a.dpi);
    let top = p(ROWS_TOP + ROW_H * i as i32 - a.scroll);
    Some(RECT { left: cl + p(16), top: top + p(10), right: cr - p(16), bottom: top + p(ROW_H * 4) - p(10) })
}

/// The most the rows of `rows` rows can be scrolled in a client area `ch` px high (logical px).
pub(super) fn max_scroll(rows: usize, ch: i32) -> i32 {
    (ROWS_TOP + ROW_H * rows as i32 + 24 - ch).max(0)
}

/// Paints the title bar and border in the style's colours (Windows 11; older Windows ignores the calls and keeps its own).
pub(super) unsafe fn frame(hwnd: HWND) {
    let t = theme();
    let set = |attr: u32, v: u32| unsafe { windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4) };
    set(20, !winrust_common::style::style().light() as u32); // dark caption buttons, except on the light style
    set(35, t.side); // caption colour: one surface with the sidebar
    set(36, t.fg); // caption text
    set(34, t.sep); // border
    set(33, if t.square { 1 } else { 2 }); // corners: square / round
}

/// (Re)creates the fonts when the style's face (Segoe UI Variable / Consolas) differs from the one in use.
/// 0 body, 1 page title, 2 icons, 3 small text, 4 section headers, 5 small icons.
pub(super) fn refresh_fonts() {
    refresh_fonts_for(null_mut());
}

/// As `refresh_fonts`, and the window's edit fields are pointed at the new
/// body font before the old one is deleted: a field left holding a deleted
/// HFONT can paint with whatever GDI reuses the handle for.
pub(super) fn refresh_fonts_for(hwnd: HWND) {
    // paint calls this every frame; the face/size behind it re-read the
    // theme file. Twice a second is plenty (the style broadcast clears it).
    if !hwnd.is_null() && APP.with_borrow(|a| a.fonts[0] != 0) && FONT_CHECK.get().is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500)) {
        return;
    }
    FONT_CHECK.set(Some(std::time::Instant::now()));
    let mono = winrust_common::style::style().mono();
    let face_now = format!("{}:{}", winrust_common::style::ui_face(), winrust_common::style::ui_font_size());
    APP.with_borrow_mut(|a| {
        if a.fonts[0] != 0 && a.mono == mono && a.face == face_now {
            return;
        }
        let font = |h: f32, w: i32, face: &str| unsafe { CreateFontW(-((h * a.dpi as f32 / 96.0).round() as i32), 0, 0, 0, w, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr()) as isize };
        let (face, icons) = (winrust_common::style::ui_face(), winrust_common::style::icon_face());
        let k = winrust_common::style::ui_font_size() as f32 / 13.0; // the theme's font size scales the text fonts
        let new = [font(14.5 * k, 400, face), font(28.0 * k, 600, face), font(16.0, 400, icons), font(12.0 * k, 400, face), font(12.5 * k, 600, face), font(13.0, 400, icons)];
        if !hwnd.is_null() {
            for field in [unsafe { GetDlgItem(hwnd, APP_SEARCH) }, unsafe { GetDlgItem(hwnd, APPS_FILTER) }, a.edit as HWND] {
                if !field.is_null() {
                    unsafe { SendMessageW(field, WM_SETFONT, new[0] as usize, 0) };
                }
            }
        }
        for f in a.fonts.into_iter().filter(|&f| f != 0) {
            unsafe { DeleteObject(f as _) };
        }
        (a.fonts, a.mono, a.face) = (new, mono, face_now);
    });
}

thread_local! {
    /// True while paint() runs. A nested message must not touch APP/THUMBS
    /// while paint holds their borrows (RefCell panic = abort). proc() drops
    /// nested input/paint while this is set; the invalid region repaints after.
    static PAINTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The window's picture, kept between paints: (bitmap, width, height).
    static SURFACE: std::cell::Cell<Option<(HBITMAP, i32, i32)>> = const { std::cell::Cell::new(None) };
    /// (page, scroll in device px) of the rows in that picture.
    static SCROLLED: std::cell::Cell<Option<(usize, i32)>> = const { std::cell::Cell::new(None) };
}

/// Program icons of the Apps page by (file, index, size), as HICON values (0: the file has
/// no such icon). Filled by the background read (preload_program_icons); paint only looks
/// up, because SHDefExtractIconW in paint blocked on disk/antivirus for every new row.
static PROGRAM_ICONS: std::sync::Mutex<Option<std::collections::HashMap<(String, i32, i32), isize>>> = std::sync::Mutex::new(None);

/// Extracts every program's icon at `px` pixels into the cache. Background thread only.
pub(super) fn preload_program_icons(apps: &[ext::App], px: i32) {
    for app in apps {
        let Some((file, index)) = &app.icon else { continue };
        let key = (file.clone(), *index, px);
        if PROGRAM_ICONS.lock().is_ok_and(|c| c.as_ref().is_some_and(|m| m.contains_key(&key))) {
            continue;
        }
        let mut ic: HICON = null_mut();
        let w = wide(file);
        let ok = unsafe { windows_sys::Win32::UI::Shell::SHDefExtractIconW(w.as_ptr(), *index, 0, &mut ic, null_mut(), px as u32 & 0xFFFF) } == 0;
        if let Ok(mut cache) = PROGRAM_ICONS.lock() {
            cache.get_or_insert_with(std::collections::HashMap::new).entry(key).or_insert(if ok { ic as isize } else { 0 });
        }
    }
}

/// The icon of an installed program at `px` pixels, or the generic program icon.
/// Never extracts: a size that was not preloaded (DPI changed) draws generic until the
/// next Apps visit preloads it.
unsafe fn program_icon(src: &Option<(String, i32)>, px: i32) -> HICON {
    let ic = src.as_ref().and_then(|(file, index)| {
        PROGRAM_ICONS.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&(file.clone(), *index, px)).copied()))
    }).unwrap_or(0);
    if ic == 0 { unsafe { LoadIconW(null_mut(), IDI_APPLICATION) } } else { ic as HICON }
}

thread_local! {
    /// The scaled pictures (the wallpaper, the video previews), made in the
    /// background (thumbs.rs) and only looked up here: paint never decodes a
    /// picture and never asks the shell for a frame. None is a file with no
    /// picture to show; its placeholder stays until the file itself changes.
    static THUMBS: RefCell<std::collections::HashMap<thumbs::Key, Option<(HBITMAP, i32, i32)>>> = RefCell::new(std::collections::HashMap::new());
    /// What the Personalization preview shows and which videos are playing on
    /// the chosen display, read with the page in the background (rows.rs):
    /// paint used to re-read the live-wallpaper file on every frame.
    static SHOWN: RefCell<(Option<std::path::PathBuf>, Option<std::time::SystemTime>)> = const { RefCell::new((None, None)) };
    static CHOSEN: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
}

/// The preview picture and the playing videos of a freshly read Personalization
/// page. A stage that does not know the playing videos yet keeps the old marks.
pub(super) fn set_personalization(shown: (Option<std::path::PathBuf>, Option<std::time::SystemTime>), chosen: Option<std::collections::HashSet<String>>) {
    // paint's look snapshot arrives with the stage (read in the background);
    // reading the theme folder here froze the window on every stage landing
    SHOWN.with_borrow_mut(|s| *s = shown);
    if let Some(chosen) = chosen {
        CHOSEN.with_borrow_mut(|c| *c = chosen);
    }
}

fn shown_picture() -> (Option<std::path::PathBuf>, Option<std::time::SystemTime>) {
    SHOWN.with_borrow(|s| s.clone())
}

fn is_chosen(path: &str) -> bool {
    CHOSEN.with_borrow(|c| c.contains(&path.to_lowercase()))
}

/// A picture the background finished (WM_THUMB): kept for paint and shown at
/// once. Copying its pixels into a bitmap is all that happens on this thread.
pub(super) unsafe fn apply_thumb(done: thumbs::Done) {
    let (w, h) = (done.key.1, done.key.2);
    if !thumbs::valid_box(w, h) {
        return;
    }
    let bmp = done.pixels.as_deref().and_then(|pixels| unsafe {
        let screen = GetDC(null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if bmp.is_null() || bits.is_null() || pixels.len() != (w as usize) * (h as usize) * 4 {
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        Some((bmp, w, h))
    });
    THUMBS.with_borrow_mut(|m| {
        if m.len() >= 160 && !m.contains_key(&done.key) {
            // sizes from every window resize would pile up for good; the disk
            // cache brings the visible ones back without decoding anything here
            for (old, _, _) in m.values().flatten() {
                unsafe { DeleteObject(*old as _) };
            }
            m.clear();
        }
        if let Some(Some((old, _, _))) = m.insert(done.key, bmp) {
            unsafe { DeleteObject(old as _) };
        }
    });
}

/// No picture (yet, or none to be had): the desktop colour with a plain drawn
/// mark, a play triangle for a video and hills for a picture. No emoji, and
/// nothing that looks like a broken image.
unsafe fn placeholder(dc: HDC, r: RECT, video: bool) {
    unsafe {
        let desktop = GetSysColor(COLOR_DESKTOP);
        FillRect(dc, &r, GetSysColorBrush(COLOR_DESKTOP));
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let s = (w.min(h) / 3).max(6);
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let brush = CreateSolidBrush(mix(desktop, 0x00FF_FFFF, 0.45));
        let pen = CreatePen(PS_SOLID, 1, mix(desktop, 0x00FF_FFFF, 0.45));
        let (was_brush, was_pen) = (SelectObject(dc, brush), SelectObject(dc, pen));
        if video {
            let points = [POINT { x: cx - s / 2, y: cy - s / 2 }, POINT { x: cx - s / 2, y: cy + s / 2 }, POINT { x: cx + s / 2, y: cy }];
            Polygon(dc, points.as_ptr(), points.len() as i32);
        } else {
            Ellipse(dc, cx + s / 4, cy - s / 2, cx + s / 2, cy - s / 4);
            let points = [POINT { x: cx - s, y: cy + s / 2 }, POINT { x: cx - s / 3, y: cy - s / 6 }, POINT { x: cx + s / 6, y: cy + s / 4 }, POINT { x: cx + s / 2, y: cy - s / 6 }, POINT { x: cx + s, y: cy + s / 2 }];
            Polygon(dc, points.as_ptr(), points.len() as i32);
        }
        SelectObject(dc, was_brush);
        SelectObject(dc, was_pen);
        DeleteObject(brush as _);
        DeleteObject(pen as _);
    }
}

/// The picture `source` (path, time it was written) in `r`, corners of diameter
/// `d`. A cache lookup only: a miss asks the background for it and draws the
/// placeholder meanwhile.
pub(super) unsafe fn picture(dc: HDC, r: RECT, d: i32, source: (Option<std::path::PathBuf>, Option<std::time::SystemTime>)) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let video = source.0.as_deref().is_some_and(live::is_video);
    // a box past the helper's bound (a very wide window at a high scale)
    // asks for the largest picture inside it and stretches that, instead
    // of a placeholder that could never be filled
    let (mut kw, mut kh) = (w, h);
    while !thumbs::valid_box(kw, kh) {
        kw = (kw / 2).max(1);
        kh = (kh / 2).max(1);
    }
    let key = (source, kw, kh);
    let bmp = THUMBS.with_borrow(|m| m.get(&key).copied());
    if bmp.is_none() {
        thumbs::request(key);
    }
    unsafe {
        let saved = SaveDC(dc);
        let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
        ExtSelectClipRgn(dc, rgn, RGN_AND);
        match bmp.flatten() {
            Some((bmp, bw, bh)) => {
                let mem = CreateCompatibleDC(dc);
                if !mem.is_null() {
                    let old = SelectObject(mem, bmp);
                    if (bw, bh) == (w, h) {
                        BitBlt(dc, r.left, r.top, w, h, mem, 0, 0, SRCCOPY);
                    } else {
                        SetStretchBltMode(dc, HALFTONE);
                        StretchBlt(dc, r.left, r.top, w, h, mem, 0, 0, bw, bh, SRCCOPY);
                    }
                    SelectObject(mem, old);
                    DeleteDC(mem);
                } else {
                    placeholder(dc, r, video);
                }
            }
            None => placeholder(dc, r, video),
        }
        RestoreDC(dc, saved);
        DeleteObject(rgn as _);
    }
}

pub(super) fn painting() -> bool {
    PAINTING.with(|c| c.get())
}

thread_local! {
    /// The region the running animation repaints next frame: the region the
    /// last paint was asked for, so a hover fade does not repaint the whole
    /// window and a content scroll does not repaint the sidebar.
    static FRAME_RECT: std::cell::Cell<Option<RECT>> = const { std::cell::Cell::new(None) };
}

pub(super) fn frame_rect() -> Option<RECT> {
    FRAME_RECT.with(|c| c.get())
}

thread_local! {
    /// Paint-frame numbers of this run: (frames, total, worst, fast frames,
    /// fast total), microseconds. Written to settings-paint.txt by a timer
    /// and on close, so scroll speed is measured, not claimed.
    static PAINT_STATS: std::cell::Cell<(u64, u64, u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0, 0, 0)) };
}

pub(super) fn write_paint_stats() {
    let (frames, total, worst, fast, fast_total) = PAINT_STATS.with(|c| c.get());
    if frames == 0 {
        return;
    }
    let avg = total as f64 / frames as f64 / 1000.0;
    let fast_avg = if fast > 0 { fast_total as f64 / fast as f64 / 1000.0 } else { 0.0 };
    crashnote::paint_stats(&format!(
        "frames={frames}\navg_ms={avg:.2}\nworst_ms={:.2}\nscroll_fast_frames={fast}\nscroll_fast_avg_ms={fast_avg:.2}\n",
        worst as f64 / 1000.0
    ));
}

pub(super) unsafe fn paint(hwnd: HWND) {
    unsafe {
        let paint_start = std::time::Instant::now();
        PAINTING.with(|c| c.set(true));
        refresh_fonts_for(hwnd);
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        if dc.is_null() || cw <= 0 || ch <= 0 {
            EndPaint(hwnd, &ps);
            PAINTING.with(|c| c.set(false));
            return;
        }
        let mem = CreateCompatibleDC(dc);
        let (bmp, kept) = SURFACE.with(|c| match c.get() {
            Some((bmp, w, h)) if (w, h) == (cw, ch) => (bmp, true),
            _ => {
                if let Some((old, ..)) = c.get() {
                    DeleteObject(old as _);
                }
                let bmp = CreateCompatibleBitmap(dc, cw, ch);
                c.set(Some((bmp, cw, ch)));
                (bmp, false)
            }
        });
        if mem.is_null() || bmp.is_null() {
            // no surface this frame (minimized, out of GDI objects): the
            // next paint tries again instead of drawing into a dead DC
            if !mem.is_null() {
                DeleteDC(mem);
            }
            EndPaint(hwnd, &ps);
            PAINTING.with(|c| c.set(false));
            return;
        }
        let old = SelectObject(mem, bmp);
        // what this paint was asked for: a wheel step invalidates one pane,
        // a hover one row; only that part is redrawn and blitted. A fresh
        // surface (resize) or an empty region means the whole window.
        let dirty = if kept && ps.rcPaint.right > ps.rcPaint.left && ps.rcPaint.bottom > ps.rcPaint.top { ps.rcPaint } else { rc };
        let t = theme();
        home::FX.with_borrow_mut(|f| f.begin());
        let mut fast = false; // only the scroll moved
        APP.with_borrow(|a| {
            let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
            let rd = |v: i32| if t.square { 0 } else { p(v) };
            let inset = |r: RECT, n: i32| RECT { left: r.left + n, top: r.top + n, right: r.right - n, bottom: r.bottom - n };
            let [body, title, _icon, small, section, _icon_s] = a.fonts;
            // a switch at the right end of `inner`: None is drawn disabled
            let switch = |i: usize, inner: RECT, r: RECT, on: Option<bool>| {
                let (w, h) = (p(42), p(24));
                let at = home::FX.with_borrow_mut(|f| f.knob(i, on == Some(true))); // the knob glides
                let (l, tp) = (inner.right - w, r.top + (r.bottom - r.top - h) / 2);
                let track = if on.is_none() { mix(t.card, t.off, 0.5) } else { mix(t.off, t.accent, at) };
                shape(mem, RECT { left: l, top: tp, right: l + w, bottom: tp + h }, track, rd(h));
                let k = h - p(4);
                let kx = l + p(2) + ((w - k - p(4)) as f32 * at) as i32;
                shape(mem, RECT { left: kx, top: tp + p(2), right: kx + k, bottom: tp + p(2) + k }, if on.is_none() { mix(t.fg, t.card, 0.5) } else { rgb(255, 255, 255) }, rd(k));
            };
            let rows_top = p(ROWS_TOP - 8);
            let side = nav::side_width(cw, a.dpi);
            let searching = !a.nav_query.trim().is_empty();
            // scroll position of this frame (device px), and how far it moved if nothing but the scroll is changing
            let sec_home = !searching && a.page == SECURITY_PAGE && security::is_home();
            let target = if searching {
                a.scroll.min(nav::search_max_scroll(a.search_hits.len(), ch, a.dpi.max(1)))
            } else if sec_home {
                a.scroll.min(security::home_max_scroll(cw, ch, a.dpi.max(1)))
            } else {
                a.pages.get(a.page).map_or(0, |pg| a.scroll.min(max_scroll(pg.rows.len(), ch * 96 / a.dpi.max(1))))
            };
            let side_dirty = dirty.left < side;
            let content_dirty = dirty.right > side;
            // stepping the scroll on a sidebar-only paint would move the
            // animation without drawing the content it belongs to
            let scroll = if content_dirty { home::FX.with_borrow_mut(|f| f.scroll(p(target))) } else { p(target) };
            let plain = t.plain; // no backdrop to smear (from the theme snapshot)
            let shift = SCROLLED.get().filter(|&(page, _)| {
                content_dirty && kept && plain && !searching && !sec_home && page == a.page && a.pick.is_none() && a.msg.is_none() && a.prompt.is_none() && a.pending == 0 && a.drag.is_none() && a.arr.is_none() && home::FX.with_borrow(|f| f.settled())
            });
            let shift = shift.map(|(_, was)| scroll - was).filter(|&d| d != 0 && d.abs() < ch - rows_top);
            // no highlight while rows move or the wheel is still fresh: half a
            // highlight would travel with the blitted picture, and a highlight
            // painted the moment scrolling stops would cancel the fast path
            // for the next wheel step. It returns on the next pointer move.
            let hover = a.hover.filter(|_| !searching && scroll == p(target) && !home::FX.with_borrow(|f| f.wheel_within(350)));
            if content_dirty {
                SCROLLED.set((!searching && !sec_home && hover.is_none()).then_some((a.page, scroll)));
            }
            fast = shift.is_some();
            // the band of the content area that has to be drawn; the sidebar
            // beside it is painted whole every frame and never shifts
            let band = match shift {
                Some(d) => {
                    BitBlt(mem, side, rows_top + (-d).max(0), cw - side, ch - rows_top - d.abs(), mem, side, rows_top + d.max(0), SRCCOPY);
                    if d > 0 { (ch - d, ch) } else { (rows_top, rows_top - d) }
                }
                None => (0, ch),
            };
            if content_dirty {
                shape(mem, RECT { left: side, top: band.0, bottom: band.1, ..rc }, t.bg, 0);
                if shift.is_none() && gdiplus_ok() {
                    winrust_common::style::backdrop(mem, RECT { left: side, ..rc }, a.dpi as f32 / 96.0);
                }
            }
            if side_dirty {
                paint_sidebar(mem, a, &t, cw, ch, dirty);
            }
            if content_dirty {
            if searching {
                paint_search(mem, a, &t, cw, ch, scroll);
            } else if sec_home {
                security::paint_home(mem, a, &t, cw, ch);
            } else if let Some(pg) = a.pages.get(a.page) {
            let (cl, cr) = col(cw, a.dpi);
            if shift.is_none() && dirty.top < p(ROWS_TOP) {
            let mut title_right = cr;
            if a.page == APPS_PAGE && !GetDlgItem(hwnd, APPS_FILTER).is_null() {
                let (box_r, ed) = search_rect(cw, a.dpi);
                title_right = box_r.left - p(12);
                shape(mem, box_r, t.card, rd(12));
                home::mark(mem, glyphs::SEARCH, false, (box_r.left + p(18)) as f32, ((box_r.top + box_r.bottom) / 2) as f32, p(17) as f32, t.dim);
                if ed.left - box_r.left > p(40) {
                    let label = t!("Поиск", "Search", ja: "検索", pt: "Buscar", zh: "搜索", cs: "Hledat", es: "Buscar", de: "Suche", fr: "Rechercher", tr: "Ara", tw: "搜尋", ko: "검색");
                    text(mem, small, label, RECT { left: box_r.left + p(34), right: ed.left - p(3), ..box_r }, t.dim, DT_LEFT);
                }
                shape(mem, RECT { left: box_r.left + p(6), top: box_r.bottom - p(2), right: box_r.right - p(6), ..box_r }, t.accent, 0);
            }
            // a Security sub-page keeps a way back to its cards; every other
            // page is reached from the sidebar, so it needs no back button
            let sec_sub = a.page == SECURITY_PAGE && !security::is_home();
            let mut head_left = cl;
            if sec_sub {
                let lit = home::FX.with_borrow_mut(|f| f.back());
                let b = home::back_rect(cw, a.dpi);
                shape(mem, b, mix(t.card, t.fg, 0.12 * lit), rd(40));
                let nudge = (p(3) as f32 * lit) as i32;
                home::mark(mem, glyphs::BACK, false, ((b.left + b.right) / 2 - nudge) as f32, ((b.top + b.bottom) / 2) as f32, p(18) as f32, t.fg);
                head_left = b.right + p(12);
            }
            let (ix, iy, is) = title_icon(cw, a.dpi, sec_sub);
            home::icon(mem, a.page, ix, iy, is, 1.0, t.square.then_some(t.accent));
            // where this page sits, then its name: the mockup's breadcrumb
            let group = winrust_common::settings_nav::legacy_page(a.page).map(|id| id.category().label()).unwrap_or("");
            let crumb = format!("{} \u{203A} {}", t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", cs: "Nastavení", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tr: "Ayarlar", tw: "設定", ko: "설정"), group);
            text(mem, small, &crumb, RECT { left: head_left + p(48), top: p(14), right: title_right, bottom: p(34) }, t.dim, DT_LEFT);
            text(mem, title, &pg.title, RECT { left: head_left + p(48), top: p(32), right: title_right, bottom: p(76) }, t.fg, DT_LEFT);
            }
            // rows scroll under the title: nothing is drawn above their top edge
            let saved = SaveDC(mem);
            IntersectClipRect(mem, side, band.0.max(rows_top), cw, band.1);
            let top_row = (target / ROW_H) as usize;
            let is_head = |i: usize| matches!(pg.rows.get(i), Some(Row::Header(_)));
            // the preview picture and the playing marks were read with the page
            // in the background; paint reads no file for them
            let shown = shown_picture();
            let arrange_sel = if a.page == 0 { display::snapshot_sel() } else { 0 }; // paint never enumerates displays
            for (i, row) in pg.rows.iter().enumerate().skip(((scroll - p(8)) / p(ROW_H).max(1)).max(0) as usize) {
                let y = p(ROWS_TOP + ROW_H * i as i32) - scroll;
                if y > band.1 {
                    break;
                }
                // rows slide up and fade in, one after another
                let ap = home::FX.with_borrow_mut(|f| f.appear(i.saturating_sub(top_row), 0.3));
                let y = y + ((1.0 - home::ease_out(ap)) * p(26) as f32) as i32;
                let r = RECT { left: cl, top: y, right: cr, bottom: y + p(ROW_H) };
                if r.bottom <= band.0 || (shift.is_none() && (r.bottom <= dirty.top || r.top >= dirty.bottom)) {
                    continue;
                }
                if let Row::Header(s) = row {
                    text(mem, section, s, RECT { left: cl + p(12), top: r.bottom - p(30), right: cr, bottom: r.bottom - p(8) }, t.dim, DT_LEFT);
                    home::veil(mem, r, t.bg, 1.0 - ap, 0);
                    continue;
                }
                // flat explorer rows: a hairline between them, a soft rounded
                // highlight under the pointer, no card around the group
                let first = i == 0 || is_head(i - 1);
                if !first && !matches!(row, Row::Styles(_) | Row::Themes(_) | Row::Templates(_) | Row::Photos(_) | Row::Swatches(_) | Row::ThemePreview(_) | Row::DockPreview(_) | Row::Note(_) | Row::Preview(1..)) {
                    shape(mem, RECT { left: r.left + p(12), top: r.top, right: r.right - p(12), bottom: r.top + 1 }, t.sep, 0);
                }
                if hover == Some(i) {
                    let k = home::FX.with_borrow_mut(|f| f.row_hover(hover));
                    shape(mem, inset(r, p(2)), mix(t.bg, t.hover, k), rd(10) * 2);
                }
                let inner = RECT { left: r.left + p(16), right: r.right - p(16), ..r };
                match row {
                    Row::Header(_) => {}
                    Row::Menu(e) => {
                        text(mem, body, &e.name, RECT { right: inner.right - p(60), ..inner }, t.fg, DT_LEFT);
                        switch(i, inner, r, Some(e.on));
                    }
                    Row::Startup(e) => {
                        let right = inner.right - p(60);
                        text(mem, body, &e.name, RECT { top: r.top + p(7), right, bottom: r.top + p(29), ..inner }, if e.on { t.fg } else { t.dim }, DT_LEFT);
                        let admin = if e.admin { format!(" \u{00B7} {}", t!("спросит права администратора", "asks for administrator rights", ja: "管理者権限を求めます", pt: "pede direitos de administrador", zh: "会请求管理员权限", es: "pide permisos de administrador", de: "fragt nach Administratorrechten", fr: "demande les droits d’administrateur", tr: "yönetici izni ister", tw: "會要求系統管理員權限", ko: "관리자 권한을 요청합니다")) } else { String::new() };
                        text(mem, small, &format!("{} \u{00B7} {}{}", e.source, e.detail, admin), RECT { top: r.top + p(27), right, bottom: r.bottom - p(7), ..inner }, t.dim, DT_LEFT);
                        switch(i, inner, r, Some(e.on));
                    }
                    Row::Optional(_, title, on) => {
                        text(mem, body, title, RECT { right: inner.right - p(60), ..inner }, t.fg, DT_LEFT);
                        switch(i, inner, r, Some(*on));
                    }
                    Row::Toggle { label, on, .. } => {
                        text(mem, body, label, inner, t.fg, DT_LEFT);
                        switch(i, inner, r, Some(*on));
                    }
                    Row::Switch(label, v, _) => {
                        text(mem, body, label, inner, if v.is_some() { t.fg } else { t.dim }, DT_LEFT);
                        switch(i, inner, r, *v);
                    }
                    Row::Info(label, value) => {
                        // the label keeps what it needs (up to half the row), the value gets the rest
                        let lw = text_width(mem, body, label).min((inner.right - inner.left) / 2);
                        text(mem, body, label, RECT { right: inner.left + lw, ..inner }, t.fg, DT_LEFT);
                        text(mem, body, value, RECT { left: inner.left + lw + p(16), ..inner }, t.dim, DT_RIGHT);
                    }
                    Row::Cycle(label, value, op) => {
                        text(mem, body, label, inner, if matches!(op, Op::Hidden) { t.accent } else { t.fg }, DT_LEFT);
                        let chev = !matches!(op, Op::Nop | Op::Hidden);
                        let vr = RECT { right: inner.right - if chev { p(22) } else { 0 }, ..inner };
                        let open = a.pick.as_ref().is_some_and(|pk| pk.row == i);
                        text(mem, body, value, vr, if open { t.accent } else { t.dim }, DT_RIGHT);
                        if chev {
                            // a list opens (chevron down, up while open); other rows act on a click
                            let g = if !listed_static(*op) { glyphs::CHEV_R } else if open { glyphs::CHEV_U } else { glyphs::CHEV_D };
                            home::mark(mem, g, false, (inner.right - p(8)) as f32, ((r.top + r.bottom) / 2) as f32, p(15) as f32, if open { t.accent } else { t.dim });
                        }
                    }
                    Row::Adapter(ad, open) => {
                        let lit = ad.up && ad.internet != Some(false);
                        home::mark(mem, if ad.wifi { glyphs::WIFI } else { glyphs::ETHERNET }, false, (inner.left + p(11)) as f32, ((r.top + r.bottom) / 2) as f32, p(20) as f32, if lit { t.accent } else { t.dim });
                        let tl = inner.left + p(34);
                        let st = ad.status();
                        let sw = text_width(mem, small, &st);
                        let right = inner.right - p(22) - sw - p(18);
                        text(mem, body, &ad.name, RECT { left: tl, top: r.top + p(7), right, bottom: r.top + p(29) }, t.fg, DT_LEFT);
                        text(mem, small, &ad.summary(), RECT { left: tl, top: r.top + p(27), right, bottom: r.bottom - p(7) }, t.dim, DT_LEFT);
                        let sr = RECT { right: inner.right - p(22), ..inner };
                        text(mem, small, &st, sr, t.dim, DT_RIGHT);
                        let dot = p(7);
                        let (dx, cy) = (sr.right - sw - p(8) - dot, (r.top + r.bottom) / 2);
                        let dc = match (ad.up, ad.internet) {
                            (false, _) => t.off,
                            (_, Some(true)) => winrust_common::style::GOOD,
                            (_, Some(false)) => winrust_common::style::WARN,
                            _ => t.accent,
                        };
                        shape(mem, RECT { left: dx, top: cy - dot / 2, right: dx + dot, bottom: cy - dot / 2 + dot }, dc, rd(dot));
                        home::mark(mem, if *open { glyphs::CHEV_D } else { glyphs::CHEV_R }, false, (inner.right - p(8)) as f32, ((r.top + r.bottom) / 2) as f32, p(15) as f32, t.dim);
                    }
                    Row::Wifi(nw, note) => {
                        let busy = a.connecting.as_ref().is_some_and(|c| c.0 == nw.ssid);
                        // signal: four rising bars, the lit ones in the text colour (accent when connected)
                        let (bw, gap, bh) = (p(3), p(2), p(14));
                        let (bx, by) = (inner.left + p(2), (r.top + r.bottom + bh) / 2);
                        for k in 0..4 {
                            let h = bh * (k + 1) / 4;
                            let lit = (k as u32) < bars(nw.quality);
                            let c = if !lit { t.off } else if nw.connected { t.accent } else { t.fg };
                            let x = bx + k * (bw + gap);
                            shape(mem, RECT { left: x, top: by - h, right: x + bw, bottom: by }, c, rd(2));
                        }
                        let tl = inner.left + p(34);
                        text(mem, body, &nw.ssid, RECT { left: tl, top: r.top + p(7), right: inner.right - p(52), bottom: r.top + p(29) }, t.fg, DT_LEFT);
                        let sub = if busy { t!("Подключение…", "Connecting…", ja: "接続中…", pt: "Conectando…", zh: "正在连接…", cs: "Připojování…", es: "Conectando…", de: "Verbindung wird hergestellt …", fr: "Connexion…", tr: "Bağlanıyor…", tw: "正在連線…", ko: "연결 중…").into() } else { note.clone() };
                        text(mem, small, &sub, RECT { left: tl, top: r.top + p(27), right: inner.right - p(52), bottom: r.bottom - p(7) }, if busy || nw.connected { t.accent } else { t.dim }, DT_LEFT);
                        if nw.connected {
                            home::mark(mem, glyphs::CHECK, false, (inner.right - p(10)) as f32, ((r.top + r.bottom) / 2) as f32, p(17) as f32, t.accent);
                        } else if nw.sec.is_none_or(|s| s.needs_key()) && nw.profile.is_none() {
                            home::mark(mem, glyphs::LOCK, false, (inner.right - p(10)) as f32, ((r.top + r.bottom) / 2) as f32, p(16) as f32, t.dim);
                        }
                    }
                    Row::Item(label, value, cmd) => {
                        let mut inner = inner;
                        if let Cmd::Uninstall(_, src) = cmd {
                            // the program's icon on the left, as in Windows' list
                            let sz = p(24);
                            let ic = program_icon(src, sz);
                            DrawIconEx(mem, inner.left, (inner.top + inner.bottom - sz) / 2, ic, sz, sz, 0, null_mut(), DI_NORMAL);
                            inner.left += sz + p(12);
                        }
                        if let Cmd::Video(v) = cmd {
                            let (w, h) = (p(64), p(36));
                            let top = (inner.top + inner.bottom - h) / 2;
                            picture(mem, RECT { left: inner.left, top, right: inner.left + w, bottom: top + h }, rd(8), (v.preview.clone(), None));
                            let chosen = is_chosen(&v.path);
                            let label_right = inner.right - if v.fav { p(54) } else { p(30) };
                            text(mem, body, label, RECT { left: inner.left + w + p(14), right: label_right, ..inner }, if chosen { t.accent } else { t.fg }, DT_LEFT);
                            if v.fav {
                                home::mark(mem, glyphs::STAR, true, (inner.right - p(34)) as f32, ((r.top + r.bottom) / 2) as f32, p(15) as f32, t.accent);
                            }
                            if chosen {
                                home::mark(mem, glyphs::CHECK, false, (inner.right - p(10)) as f32, ((r.top + r.bottom) / 2) as f32, p(17) as f32, t.accent);
                            }
                        } else {
                        let armed = a.armed.as_deref() == Some(label.as_str());
                        let lw = text_width(mem, body, label).min((inner.right - inner.left) * 3 / 5);
                        text(mem, body, label, RECT { right: inner.left + lw, ..inner }, if armed { winrust_common::style::BAD } else { t.fg }, DT_LEFT);
                        let value = if armed { t!("Нажмите ещё раз", "Click again to confirm", ja: "もう一度クリックして確認", pt: "Clique de novo para confirmar", zh: "再次点击确认", cs: "Klikněte znovu pro potvrzení", es: "Haz clic de nuevo para confirmar", de: "Zum Bestätigen erneut klicken", fr: "Cliquez à nouveau pour confirmer", tr: "Onaylamak için tekrar tıkla", tw: "再按一下確認", ko: "다시 클릭하여 확인").to_string() } else { value.clone() };
                        let ink = if armed { winrust_common::style::BAD } else if matches!(cmd, Cmd::Vpn(v) if v.on) || value == t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", cs: "Připojeno", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線", ko: "연결됨") { t.accent } else { t.dim };
                        text(mem, body, &value, RECT { left: inner.left + lw + p(16), right: inner.right - p(22), ..inner }, ink, DT_RIGHT);
                        home::mark(mem, glyphs::CHEV_R, false, (inner.right - p(8)) as f32, ((r.top + r.bottom) / 2) as f32, p(15) as f32, t.dim);
                        }
                    }
                    Row::Preview(k) => {
                        let top = r.top - p(ROW_H * *k as i32);
                        let (h, mid) = (p(ROW_H * 4 - 20), (r.left + r.right) / 2);
                        let w = (h * GetSystemMetrics(SM_CXSCREEN) / GetSystemMetrics(SM_CYSCREEN).max(1)).min(r.right - r.left - p(32));
                        let sv = SaveDC(mem);
                        IntersectClipRect(mem, r.left, r.top, r.right, r.bottom);
                        picture(mem, RECT { left: mid - w / 2, top: top + p(10), right: mid - w / 2 + w, bottom: top + p(10) + h }, rd(12), shown.clone());
                        RestoreDC(mem, sv);
                    }
                    Row::Note(s) => {
                        text(mem, small, s, RECT { left: inner.left, right: inner.right, top: r.top - p(14), bottom: r.bottom - p(14) }, t.dim, DT_LEFT);
                    }
                    Row::Styles(_) | Row::Themes(_) | Row::Templates(_) | Row::Photos(_) | Row::Swatches(_) | Row::ThemePreview(_) | Row::DockPreview(_) => {
                        // drawn whole in each of its two rows, clipped to it
                        let k = match row {
                            Row::Themes(k) => *k,
                            Row::Styles(k) | Row::Templates(k) | Row::Photos(k) | Row::Swatches(k) | Row::ThemePreview(k) | Row::DockPreview(k) => *k as u16,
                            _ => 0,
                        };
                        let top = r.top - p(ROW_H * (k % 2) as i32);
                        let sv = SaveDC(mem);
                        IntersectClipRect(mem, r.left, r.top, r.right, r.bottom);
                        if matches!(row, Row::Swatches(_)) {
                            look::swatches(mem, RECT { top, ..r }, small, &t, a.dpi);
                        } else if matches!(row, Row::ThemePreview(_)) {
                            look::theme_preview(mem, RECT { top, ..r }, small, &t, a.dpi);
                        } else if matches!(row, Row::DockPreview(_)) {
                            look::dock_preview(mem, RECT { top, ..r }, small, &t, a.dpi);
                        } else {
                            let w = (r.right - r.left) / look::GALLERY_COLS as i32;
                            for c in 0..look::GALLERY_COLS {
                                let x = r.left + w * c as i32;
                                let card_r = RECT { left: x, top, right: x + w, bottom: top + p(ROW_H * 2) };
                                let idx = k as usize / 2 * look::GALLERY_COLS + c;
                                if matches!(row, Row::Themes(_)) {
                                    look::theme_card(mem, card_r, idx, small, &t, a.dpi);
                                } else if matches!(row, Row::Templates(_)) {
                                    look::template_card(mem, card_r, idx, small, &t, a.dpi);
                                } else if matches!(row, Row::Photos(_)) {
                                    gallery::card(mem, card_r, idx, small, &t, a.dpi);
                                } else {
                                    look::card(mem, card_r, idx, small, &t, a.dpi);
                                }
                            }
                        }
                        RestoreDC(mem, sv);
                    }
                    Row::Arrange(k) => {
                        // the whole picture is drawn in every slot, clipped to it: scrolling shows the right part of it
                        let top = r.top - p(ROW_H * *k as i32);
                        let bx = RECT { left: r.left + p(16), top: top + p(10), right: r.right - p(16), bottom: top + p(ROW_H * 4) - p(10) };
                        let sv = SaveDC(mem);
                        IntersectClipRect(mem, r.left, r.top, r.right, r.bottom);
                        shape(mem, RECT { left: r.left, top, right: r.right, bottom: top + p(ROW_H * 4) }, t.card, 0);
                        let map = arr_map(&a.layout, bx);
                        let sel = arrange_sel;
                        for (j, m) in a.layout.iter().enumerate() {
                            let (x, y) = match &a.arr {
                                Some(d) if d.idx == j => d.cur,
                                _ => (m.x, m.y),
                            };
                            let (x0, y0) = map.dev(x, y);
                            let (x1, y1) = map.dev(x + m.w, y + m.h);
                            let mr = RECT { left: x0, top: y0, right: x1, bottom: y1 };
                            let dragging = a.arr.as_ref().is_some_and(|d| d.idx == j);
                            shape(mem, mr, if j == sel { t.accent } else { t.off }, rd(6));
                            shape(mem, inset(mr, p(2)), if j == sel { mix(t.accent, t.bg, if dragging { 0.0 } else { 0.25 }) } else { mix(t.card, t.fg, 0.1) }, rd(5));
                            text(mem, title, &(j + 1).to_string(), mr, if j == sel { rgb(255, 255, 255) } else { t.fg }, DT_CENTER);
                            if m.primary {
                                shape(mem, RECT { left: x0 + (x1 - x0) / 2 - p(14), top: y1 - p(10), right: x0 + (x1 - x0) / 2 + p(14), bottom: y1 - p(6) }, if j == sel { rgb(255, 255, 255) } else { t.dim }, rd(4));
                            }
                        }
                        RestoreDC(mem, sv);
                    }
                    Row::Mixer { label, sub, src, on, out, .. } => {
                        // one flat row per app, like the mockup: name and where
                        // it plays, its output choice, slider, meter, switch
                        let g = mixer_geom(inner, a.dpi, out.is_some());
                        let dimmed = *on == Some(false);
                        text(mem, body, label, RECT { left: inner.left, top: r.top + p(6), right: g.label_right, bottom: r.top + p(28) }, if dimmed { t.dim } else { t.fg }, DT_LEFT);
                        text(mem, small, sub, RECT { left: inner.left, top: r.top + p(27), right: g.label_right, bottom: r.bottom - p(5) }, t.dim, DT_LEFT);
                        if let (Some((name, _)), Some(btn)) = (out, g.out) {
                            let open = a.pick.as_ref().is_some_and(|pk| pk.row == i);
                            shape(mem, btn, if open { mix(t.card, t.accent, 0.16) } else { t.card }, rd(9) * 2);
                            text(mem, small, name, RECT { left: btn.left + p(10), right: btn.right - p(22), ..btn }, if open { t.accent } else { t.fg }, DT_LEFT);
                            home::mark(mem, if open { glyphs::CHEV_U } else { glyphs::CHEV_D }, false, (btn.right - p(12)) as f32, ((btn.top + btn.bottom) / 2) as f32, p(13) as f32, if open { t.accent } else { t.dim });
                        }
                        let (l, rt) = g.slider;
                        let v = audio::volume(*src);
                        let (cy, h) = ((r.top + r.bottom) / 2 - p(4), p(4));
                        shape(mem, RECT { left: l, top: cy - h / 2, right: rt, bottom: cy + h / 2 }, t.off, rd(h));
                        let x = l + ((rt - l) as f32 * v.unwrap_or(0.0)) as i32;
                        shape(mem, RECT { left: l, top: cy - h / 2, right: x, bottom: cy + h / 2 }, if dimmed { t.off } else { t.accent }, rd(h));
                        if v.is_some() {
                            shape(mem, RECT { left: x - p(10), top: cy - p(10), right: x + p(10), bottom: cy + p(10) }, t.sep, rd(20));
                            shape(mem, RECT { left: x - p(9), top: cy - p(9), right: x + p(9), bottom: cy + p(9) }, rgb(255, 255, 255), rd(18));
                        }
                        // the level meter under the slider: how loud it is right now
                        let peak = audio::peak_src(*src);
                        let my = cy + p(12);
                        shape(mem, RECT { left: l, top: my, right: rt, bottom: my + p(3) }, mix(t.bg, t.off, 0.55), rd(p(3)));
                        if peak > 0.01 && !dimmed {
                            shape(mem, RECT { left: l, top: my, right: l + ((rt - l) as f32 * peak) as i32, bottom: my + p(3) }, winrust_common::style::GOOD, rd(p(3)));
                        }
                        let pct = v.map_or("—".into(), |v| format!("{}%", (v * 100.0).round() as u32));
                        text(mem, small, &pct, RECT { left: l, top: r.top + p(2), right: rt, bottom: r.top + p(18) }, t.dim, DT_RIGHT);
                        switch(i, RECT { right: g.switch.right, ..inner }, r, *on);
                    }
                }
                home::veil(mem, r, t.bg, 1.0 - ap, 0);
            }
            RestoreDC(mem, saved);
            }
            // the floating bar at the bottom: a display change to confirm, a prompt, or a Wi-Fi message
            let (r, e) = bar(cw, ch, a.dpi);
            let rad = rd(14) * 2;
            if a.pending > 0 {
                shape(mem, r, t.accent, rad);
                let msg = tf!("Оставить этот режим? Enter: оставить, Esc или {} с: вернуть", "Keep this mode? Enter keeps it, Esc or {} s goes back", ja: "このモードを維持しますか? Enter で維持、Esc または {} 秒後に元に戻ります", pt: "Manter este modo? Enter mantém, Esc ou {} s volta ao anterior", zh: "保留此模式？按 Enter 保留，按 Esc 或 {} s 后还原", es: "¿Mantener este modo? Enter lo mantiene; Esc o {} s lo revierten", de: "Diesen Modus beibehalten? Enter behält ihn, Esc oder {} s kehrt zurück", fr: "Conserver ce mode ? Entrée pour le garder, Échap ou {} s pour revenir en arrière", tr: "Bu mod kalsın mı? Enter ile onayla; Esc veya {} sn sonra geri döner", tw: "要保留此模式嗎？按 Enter 保留，按 Esc 或等待 {} 秒後還原", a.pending);
                text(mem, body, &msg, RECT { left: r.left + p(18), right: r.right - p(18), ..r }, rgb(255, 255, 255), DT_LEFT);
            } else if let Some(pr) = &a.prompt {
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, 1), t.card, rad);
                shape(mem, inset(e, -p(2)), t.accent, rd(8) * 2);
                shape(mem, e, t.bg, rd(6) * 2);
                let ask = match pr {
                    Prompt::HotName => t!("Имя точки доступа", "Hotspot name", ja: "ホットスポット名", pt: "Nome do hotspot", zh: "热点名称", cs: "Název hotspotu", es: "Nombre del punto de acceso", de: "Name des Hotspots", fr: "Nom du point d’accès", tr: "Erişim noktası adı", tw: "熱點名稱", ko: "핫스폿 이름").into(),
                    Prompt::HotPass => t!("Новый пароль точки доступа (от 8 до 63 символов)", "New hotspot password (8 to 63 characters)", ja: "ホットスポットの新しいパスワード（8～63文字）", pt: "Nova senha do hotspot (8 a 63 caracteres)", zh: "新的热点密码（8 到 63 个字符）", cs: "Nové heslo hotspotu (8 až 63 znaků)", es: "Nueva contraseña del punto de acceso (8 a 63 caracteres)", de: "Neues Hotspot-Kennwort (8 bis 63 Zeichen)", fr: "Nouveau mot de passe du point d’accès (8 à 63 caractères)", tr: "Yeni erişim noktası parolası (8-63 karakter)", tw: "新的熱點密碼（8 到 63 個字元）", ko: "새 핫스폿 비밀번호(8~63자)").into(),
                    Prompt::WeatherPlace => t!("Город для погоды", "Weather city", ja: "天気の都市", pt: "Cidade do tempo", zh: "天气城市", cs: "Město pro počasí", es: "Ciudad del tiempo", de: "Stadt für Wetter", fr: "Ville météo", tr: "Hava durumu şehri", tw: "天氣城市", ko: "날씨 도시").into(),
                    Prompt::CountdownDate => t!("Дата события (ГГГГ-ММ-ДД)", "Event date (YYYY-MM-DD)", ja: "イベントの日付 (YYYY-MM-DD)", pt: "Data do evento (AAAA-MM-DD)", zh: "事件日期 (YYYY-MM-DD)", cs: "Datum události (RRRR-MM-DD)", es: "Fecha del evento (AAAA-MM-DD)", de: "Ereignisdatum (JJJJ-MM-TT)", fr: "Date de l'événement (AAAA-MM-JJ)", tr: "Etkinlik tarihi (YYYY-AA-GG)", tw: "事件日期 (YYYY-MM-DD)", ko: "이벤트 날짜 (YYYY-MM-DD)").into(),
                    Prompt::CountdownLabel => t!("Название события", "Event name", ja: "イベント名", pt: "Nome do evento", zh: "事件名称", cs: "Název události", es: "Nombre del evento", de: "Ereignisname", fr: "Nom de l'événement", tr: "Etkinlik adı", tw: "事件名稱", ko: "이벤트 이름").into(),
                    Prompt::TemplateName => t!("Название шаблона", "Template name", ja: "テンプレート名", pt: "Nome do modelo", zh: "模板名称", cs: "Název šablony", es: "Nombre de la plantilla", de: "Name der Vorlage", fr: "Nom du modèle", tr: "Şablon adı", tw: "範本名稱", ko: "템플릿 이름").into(),
                    Prompt::ThemeName => t!("Название темы", "Theme name", ja: "テーマ名", pt: "Nome do tema", zh: "主题名称", cs: "Název motivu", es: "Nombre del tema", de: "Name des Designs", fr: "Nom du thème", tr: "Tema adı", tw: "佈景主題名稱", ko: "테마 이름").into(),
                    Prompt::Ssid => t!("Имя скрытой сети", "Hidden network name", ja: "非表示のネットワーク名", pt: "Nome da rede oculta", zh: "隐藏网络名称", cs: "Název skryté sítě", es: "Nombre de la red oculta", de: "Name des ausgeblendeten Netzwerks", fr: "Nom du réseau masqué", tr: "Gizli ağ adı", tw: "隱藏網路名稱", ko: "숨겨진 네트워크 이름").into(),
                    Prompt::Proxy(false) => t!("Адрес прокси (пусто: убрать)", "Proxy address (empty: remove)", ja: "プロキシのアドレス（空欄で削除）", pt: "Endereço do proxy (vazio: remover)", zh: "代理地址（留空：移除）", cs: "Adresa proxy (prázdné: odebrat)", es: "Dirección del proxy (vacío: quitar)", de: "Proxy-Adresse (leer: entfernen)", fr: "Adresse du proxy (vide : supprimer)", tr: "Proxy adresi (boş bırak: kaldır)", tw: "Proxy 位址（留空：移除）", ko: "프록시 주소(비우면 제거)").into(),
                    Prompt::Proxy(true) => t!("Адрес автоматической настройки прокси (пусто: убрать)", "Automatic proxy address (empty: remove)", ja: "自動プロキシのアドレス（空欄で削除）", pt: "Endereço de proxy automático (vazio: remover)", zh: "自动代理地址（留空：移除）", cs: "Adresa automatického proxy (prázdné: odebrat)", es: "Dirección de proxy automático (vacío: quitar)", de: "Adresse für automatischen Proxy (leer: entfernen)", fr: "Adresse de proxy automatique (vide : supprimer)", tr: "Otomatik proxy adresi (boş bırak: kaldır)", tw: "自動 Proxy 位址（留空：移除）", ko: "자동 프록시 주소(비우면 제거)").into(),
                    Prompt::EapUser(n) => tf!("Имя пользователя для «{}» (домен\\имя)", "User name for \"{}\" (domain\\name)", ja: "「{}」のユーザー名 (ドメイン\\名前)", pt: "Nome de usuário para \"{}\" (domínio\\nome)", zh: "“{}”的用户名（域\\用户名）", es: "Nombre de usuario para «{}» (dominio\\nombre)", de: "Benutzername für „{}“ (Domäne\\Name)", fr: "Nom d’utilisateur pour « {} » (domain\\name)", tr: "\"{}\" için kullanıcı adı (etki alanı\\ad)", tw: "「{}」的使用者名稱（網域\\名稱）", n.ssid),
                    Prompt::EapPass(n, _) => tf!("Пароль «{}»", "Password for \"{}\"", ja: "「{}」のパスワード", pt: "Senha de \"{}\"", zh: "“{}”的密码", es: "Contraseña para «{}»", de: "Kennwort für „{}“", fr: "Mot de passe pour « {} »", tr: "\"{}\" için parola", tw: "「{}」的密碼", n.ssid),
                    Prompt::Key(n, true) => tf!("Пароль «{}» (пусто: открытая)", "Password for \"{}\" (empty: open)", ja: "「{}」のパスワード (空欄: オープン)", pt: "Senha de \"{}\" (vazio: aberta)", zh: "“{}”的密码（留空：开放网络）", es: "Contraseña para «{}» (vacía: red abierta)", de: "Kennwort für „{}“ (leer: offen)", fr: "Mot de passe pour « {} » (vide : réseau ouvert)", tr: "\"{}\" için parola (boş bırak: açık ağ)", tw: "「{}」的密碼（留空：開放式網路）", n.ssid),
                    Prompt::Key(n, false) => tf!("Пароль «{}»", "Password for \"{}\"", ja: "「{}」のパスワード", pt: "Senha de \"{}\"", zh: "“{}”的密码", es: "Contraseña para «{}»", de: "Kennwort für „{}“", fr: "Mot de passe pour « {} »", tr: "\"{}\" için parola", tw: "「{}」的密碼", n.ssid),
                    Prompt::Dns(_, adapter) => tf!("DNS для «{}» (через запятую)", "DNS for \"{}\" (comma separated)", ja: "「{}」の DNS（カンマ区切り）", pt: "DNS de \"{}\" (separado por vírgula)", zh: "“{}”的 DNS（逗号分隔）", cs: "DNS pro „{}“ (oddělené čárkou)", es: "DNS de «{}» (separado por comas)", de: "DNS für „{}“ (durch Kommas getrennt)", fr: "DNS de « {} » (séparés par des virgules)", tr: "\"{}\" için DNS (virgülle ayrılmış)", tw: "「{}」的 DNS（逗號分隔）", ko: "\"{}\"의 DNS(쉼표로 구분)", adapter),
                };
                let label = a.msg.clone().unwrap_or(ask);
                text(mem, body, &label, RECT { left: r.left + p(18), right: e.left - p(14), ..r }, if a.msg.is_some() { winrust_common::style::BAD } else { t.fg }, DT_LEFT);
            } else if let Some(m) = &a.msg {
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, 1), t.card, rad);
                let dot = p(8);
                let cy = (r.top + r.bottom) / 2;
                shape(mem, RECT { left: r.left + p(18), top: cy - dot / 2, right: r.left + p(18) + dot, bottom: cy + dot / 2 }, if a.connecting.is_some() { t.accent } else { t.dim }, rd(dot));
                text(mem, body, m, RECT { left: r.left + p(36), right: r.right - p(18), ..r }, t.fg, DT_LEFT);
            }
            // the open drop-down list: unfolds away from its row, items fade in, the current value has a check mark
            if let (Some((pr, n, down)), Some(pk)) = (pick_geom(a, cw, ch), a.pick.as_ref()) {
                // motion, radius, shadow and border width are the shared glass
                // tokens; at the default radius they are the old constants
                let g = winrust_common::style::glass_tokens();
                let k = (pk.t0.elapsed().as_secs_f32() / (g.motion_ms as f32 / 1000.0)).min(1.0);
                let k = k * k * (3.0 - 2.0 * k);
                let hh = ((pr.bottom - pr.top) as f32 * (0.35 + 0.65 * k)) as i32;
                let r = if down { RECT { bottom: pr.top + hh, ..pr } } else { RECT { top: pr.bottom - hh, ..pr } };
                let rad = rd(g.radius_large as i32) * 2;
                // the shadow mixes are tokens; the colour follows the paint
                // snapshot's own background and light/dark, as before
                let shadow = mix(t.bg, 0, if t.light { g.shadow_mix_light } else { g.shadow_mix_dark });
                shape(mem, RECT { left: r.left - p(g.shadow_spread_x), top: r.top + p(g.shadow_top), right: r.right + p(g.shadow_spread_x), bottom: r.bottom + p(g.shadow_bottom) }, shadow, rad + p(8));
                shape(mem, r, t.sep, rad);
                shape(mem, inset(r, g.border_width as i32), t.card, rad);
                let saved = SaveDC(mem);
                IntersectClipRect(mem, r.left, r.top + p(2), r.right, r.bottom - p(2));
                let off = if down { 0 } else { r.top - pr.top }; // unfolding upward: the items ride with the top edge
                for j in 0..n {
                    let idx = pk.top + j;
                    let ir = RECT { left: pr.left + p(6), top: pr.top + off + p(6 + PICK_ROW * j as i32), right: pr.right - p(6), bottom: pr.top + off + p(6 + PICK_ROW * (j as i32 + 1)) };
                    let ink = |c: u32| mix(t.card, c, k);
                    if pk.hover == Some(idx) {
                        shape(mem, ir, ink(t.hover), rd(g.radius as i32) * 2);
                    }
                    let sel = pk.cur == Some(idx);
                    text(mem, body, pk.items.get(idx).map_or("", String::as_str), RECT { left: ir.left + p(12), right: ir.right - p(36), ..ir }, ink(if sel { t.accent } else { t.fg }), DT_LEFT);
                    if sel {
                        home::mark(mem, glyphs::CHECK, false, (ir.right - p(18)) as f32, ((ir.top + ir.bottom) / 2) as f32, p(16) as f32, ink(t.accent));
                    }
                }
                // a thin scroll thumb when not everything fits
                let total = pk.items.len();
                if total > n {
                    let (th, tt) = (r.bottom - r.top - p(16), r.top + p(8));
                    let (a0, a1) = (tt + th * pk.top as i32 / total as i32, tt + th * (pk.top + n) as i32 / total as i32);
                    shape(mem, RECT { left: r.right - p(6), top: a0, right: r.right - p(3), bottom: a1 }, mix(t.card, t.dim, 0.6 * k), rd(3) * 2);
                }
                RestoreDC(mem, saved);
            }
            }
        });
        end_gp(); // the shared GDI+ graphics dies before its DC does
        BitBlt(dc, dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top, mem, dirty.left, dirty.top, SRCCOPY);
        SelectObject(mem, old);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
        // the next frame only while something moves, on a timer over the
        // same region: blocking here on DwmFlush held the window thread
        // until vblank and delayed the wheel input behind it, which was
        // the unresponsive scroll. Timer messages also yield to input, so
        // a burst of wheel steps coalesces into the newest target.
        // a scroll that has just stopped gets one full content frame
        // (hover, values that changed meanwhile)
        if home::FX.with_borrow(|f| f.moving()) {
            FRAME_RECT.with(|c| c.set(Some(dirty)));
            SetTimer(hwnd, FRAME_TIMER, 8, None);
        } else {
            FRAME_RECT.with(|c| c.set(None));
            if fast {
                SCROLLED.set(None);
                let side = nav::side_width(cw, APP.with_borrow(|a| a.dpi));
                InvalidateRect(hwnd, &RECT { left: side, top: 0, right: cw, bottom: ch }, 0);
            }
        }
        let took = paint_start.elapsed().as_micros() as u64;
        PAINT_STATS.with(|c| {
            let (frames, total, worst, fast_frames, fast_total) = c.get();
            c.set((frames + 1, total + took, worst.max(took), fast_frames + fast as u64, fast_total + if fast { took } else { 0 }));
        });
        PAINTING.with(|c| c.set(false));
    }
}

/// Centre and size of the icon beside a page's title (device px).
/// `back` is a Security sub-page, whose back button sits before the icon.
pub(super) fn title_icon(cw: i32, dpi: i32, back: bool) -> (f32, f32, f32) {
    let p = |v: i32| v * dpi / 96;
    let l = col(cw, dpi).0 + if back { p(52) } else { 0 };
    ((l + p(19)) as f32, p(44) as f32, p(38) as f32)
}

/// The flat sidebar: the search at the top, then every page at the same level
/// under a small group label. The open page has the explorer's soft highlight
/// and accent pill; a favorite carries a small star.
unsafe fn paint_sidebar(mem: HDC, a: &App, t: &Theme, cw: i32, ch: i32, dirty: RECT) {
    unsafe {
        let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
        let [body, _title, _icon, small, _section, _icon_s] = a.fonts;
        let rd = |v: i32| if t.square { 0 } else { p(v) };
        let side = nav::side_width(cw, a.dpi);
        shape(mem, RECT { left: 0, top: 0, right: side, bottom: ch }, t.side, 0);
        shape(mem, RECT { left: side - 1, top: 0, right: side, bottom: ch }, t.sep, 0);
        let searching = !a.nav_query.trim().is_empty();
        let scroll = p(a.side_scroll);
        let layout = nav::side_layout(&a.side_items, cw, a.dpi);
        // the lines scroll in the viewport below the reserved search band
        // only: clipped at its top, so no row ever paints under the search
        // box or sits half-covered by it
        let viewport_top = nav::side_viewport_top(a.dpi);
        let saved = SaveDC(mem);
        IntersectClipRect(mem, 0, viewport_top, side, ch);
        IntersectClipRect(mem, dirty.left, dirty.top, dirty.right, dirty.bottom);
        for (i, (item, r)) in a.side_items.iter().zip(layout.iter()).enumerate() {
            let r = RECT { top: r.top - scroll, bottom: r.bottom - scroll, ..*r };
            if r.bottom <= viewport_top || r.top > ch || r.bottom <= dirty.top || r.top >= dirty.bottom {
                continue;
            }
            match item {
                nav::SideItem::Group(label) => {
                    text(mem, small, label, RECT { left: r.left + p(10), top: r.bottom - p(24), right: r.right, bottom: r.bottom - p(4) }, t.dim, DT_LEFT);
                }
                nav::SideItem::Page { page, title, fav } => {
                    let active = !searching && *page == a.page;
                    let lit = home::FX.with_borrow_mut(|f| f.line(i, a.side_hover == Some(i)));
                    if active {
                        shape(mem, r, mix(t.card, t.accent, 0.16), rd(8) * 2);
                        shape(mem, RECT { left: r.left + p(2), top: r.top + p(8), right: r.left + p(5), bottom: r.bottom - p(8) }, t.accent, rd(3));
                    } else if lit > 0.0 {
                        shape(mem, r, mix(t.side, t.hover, lit), rd(8) * 2);
                    }
                    home::icon(mem, *page, (r.left + p(22)) as f32, ((r.top + r.bottom) / 2) as f32, p(22) as f32, 1.0, t.square.then_some(if active { t.accent } else { t.dim }));
                    let star_room = if *fav || a.side_hover == Some(i) { p(30) } else { p(8) };
                    text(mem, body, title, RECT { left: r.left + p(40), right: r.right - star_room, ..r }, if active { t.fg } else { mix(t.dim, t.fg, 0.55 + 0.45 * lit) }, DT_LEFT);
                    if *fav || a.side_hover == Some(i) {
                        home::mark(mem, glyphs::STAR, *fav, (r.right - p(16)) as f32, ((r.top + r.bottom) / 2) as f32, p(15) as f32, if *fav { t.accent } else { t.dim });
                    }
                }
            }
        }
        RestoreDC(mem, saved);
        // the reserved search band, painted over the viewport's top edge:
        // the pill with the vector magnifier, the field inside it
        let (box_r, _ed) = nav::search_rect(cw, a.dpi);
        if dirty.top < viewport_top {
            shape(mem, RECT { left: 0, top: 0, right: side, bottom: viewport_top }, t.side, 0);
            shape(mem, RECT { left: side - 1, top: 0, right: side, bottom: viewport_top }, t.sep, 0);
            shape(mem, box_r, t.sep, rd(12) * 2);
            shape(mem, RECT { left: box_r.left + 1, top: box_r.top + 1, right: box_r.right - 1, bottom: box_r.bottom - 1 }, t.card, rd(11) * 2);
            home::mark(mem, glyphs::SEARCH, false, (box_r.left + p(18)) as f32, ((box_r.top + box_r.bottom) / 2) as f32, p(17) as f32, t.dim);
        }
        // a thin scroll thumb while the pane can scroll
        let end = layout.last().map_or(0, |r| r.bottom);
        let max = ((end + 16 * a.dpi / 96 - ch) * 96 / a.dpi.max(1)).max(0);
        if max > 0 {
            let (top, h) = (viewport_top, ch - viewport_top - p(12));
            let total = max + (ch * 96 / a.dpi.max(1));
            let (y0, y1) = (top + h * a.side_scroll / total.max(1), top + h * (a.side_scroll + ch * 96 / a.dpi.max(1)) / total.max(1));
            shape(mem, RECT { left: side - p(6), top: y0, right: side - p(3), bottom: y1.max(y0 + p(24)) }, mix(t.side, t.dim, 0.55), rd(3));
        }
    }
}

/// The search results in the content area: flat rows, one per page, with where
/// the page sits under its name. Enter opens the picked row.
unsafe fn paint_search(mem: HDC, a: &App, t: &Theme, cw: i32, ch: i32, scroll: i32) {
    unsafe {
        let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
        let [body, title, _icon, small, _section, _icon_s] = a.fonts;
        let rd = |v: i32| if t.square { 0 } else { p(v) };
        let (cl, cr) = col(cw, a.dpi);
        let crumb = format!("{} \u{203A} {}", t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", cs: "Nastavení", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tr: "Ayarlar", tw: "設定", ko: "설정"), t!("Поиск", "Search", ja: "検索", pt: "Buscar", zh: "搜索", cs: "Hledat", es: "Buscar", de: "Suche", fr: "Rechercher", tr: "Ara", tw: "搜尋", ko: "검색"));
        text(mem, small, &crumb, RECT { left: cl + p(12), top: p(14), right: cr, bottom: p(34) }, t.dim, DT_LEFT);
        text(mem, title, &a.nav_query, RECT { left: cl + p(12), top: p(32), right: cr, bottom: p(76) }, t.fg, DT_LEFT);
        if a.search_hits.is_empty() {
            let none = t!("Ничего не нашлось. Попробуйте другое слово.", "Nothing found. Try another word.", ja: "見つかりませんでした。別の言葉でお試しください。", pt: "Nada encontrado. Tente outra palavra.", zh: "未找到任何内容。请换一个词试试。", cs: "Nic se nenašlo. Zkuste jiné slovo.", es: "No se encontró nada. Prueba con otra palabra.", de: "Nichts gefunden. Versuchen Sie ein anderes Wort.", fr: "Aucun résultat. Essayez un autre mot.", tr: "Bir şey bulunamadı. Başka bir kelime dene.", tw: "找不到任何內容。請換一個詞試試。", ko: "찾은 항목이 없습니다. 다른 단어를 입력해 보세요.");
            text(mem, body, none, RECT { left: cl + p(12), top: p(110), right: cr, bottom: p(150) }, t.dim, DT_LEFT);
            return;
        }
        let saved = SaveDC(mem);
        IntersectClipRect(mem, nav::side_width(cw, a.dpi), p(ROWS_TOP - 8), cw, ch);
        for (i, hit) in a.search_hits.iter().enumerate() {
            let y = p(ROWS_TOP + ROW_H * i as i32) - scroll;
            if y > ch {
                break;
            }
            let ap = home::FX.with_borrow_mut(|f| f.appear(i, 0.3));
            let y = y + ((1.0 - home::ease_out(ap)) * p(18) as f32) as i32;
            let r = RECT { left: cl, top: y, right: cr, bottom: y + p(ROW_H) };
            if r.bottom < p(ROWS_TOP - 8) {
                continue;
            }
            if i > 0 {
                shape(mem, RECT { left: r.left + p(12), top: r.top, right: r.right - p(12), bottom: r.top + 1 }, t.sep, 0);
            }
            let picked = a.focus == Some(i);
            let lit = home::FX.with_borrow_mut(|f| f.line(1000 + i, a.search_hover == Some(i) || picked));
            if picked {
                shape(mem, RECT { left: r.left + p(2), top: r.top + p(2), right: r.right - p(2), bottom: r.bottom - p(2) }, mix(t.card, t.accent, 0.16), rd(10) * 2);
                shape(mem, RECT { left: r.left + p(4), top: r.top + p(10), right: r.left + p(7), bottom: r.bottom - p(10) }, t.accent, rd(3));
            } else if lit > 0.0 {
                shape(mem, RECT { left: r.left + p(2), top: r.top + p(2), right: r.right - p(2), bottom: r.bottom - p(2) }, mix(t.bg, t.hover, lit), rd(10) * 2);
            }
            home::icon(mem, hit.page, (r.left + p(28)) as f32, ((r.top + r.bottom) / 2) as f32, p(28) as f32, 1.0, t.square.then_some(t.accent));
            text(mem, body, &hit.title, RECT { left: r.left + p(52), top: r.top + p(6), right: r.right - p(40), bottom: r.top + p(28) }, t.fg, DT_LEFT);
            text(mem, small, &hit.sub, RECT { left: r.left + p(52), top: r.top + p(27), right: r.right - p(40), bottom: r.bottom - p(5) }, t.dim, DT_LEFT);
            if hit.fav || a.search_hover == Some(i) {
                home::mark(mem, glyphs::STAR, hit.fav, (r.right - p(20)) as f32, ((r.top + r.bottom) / 2) as f32, p(16) as f32, if hit.fav { t.accent } else { t.dim });
            }
            home::veil(mem, r, t.bg, 1.0 - ap, 0);
        }
        RestoreDC(mem, saved);
    }
}

/// The floating bar at the bottom of the content column and, inside it, the text field of a prompt (device px).
pub(super) fn bar(cw: i32, ch: i32, dpi: i32) -> (RECT, RECT) {
    let p = |v: i32| v * dpi / 96;
    let (cl, cr) = col(cw, dpi);
    let w = (cr - cl).min(p(620));
    let l = cl + (cr - cl - w) / 2;
    let r = RECT { left: l, top: ch - p(78), right: l + w, bottom: ch - p(24) };
    let e = RECT { left: r.left + w * 11 / 20, top: r.top + p(12), right: r.right - p(12), bottom: r.bottom - p(12) };
    (r, e)
}
