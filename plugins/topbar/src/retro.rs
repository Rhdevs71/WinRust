//! topbar: the retro templates' bar painter (Meadow / Teal / Sunset, data in
//! `winrust_common::widgetfree::Retro`). Applying a template writes its
//! `retro-*` keys into personal.txt; this module reads them back (cached,
//! at most one file check a second) and paints what the numbers say: the
//! bar's own gradient with its bevel, the Start plate with its word, and the
//! clock's sunken plate. No retro key, or a style the template does not ride
//! on, paints exactly the bar as it always was — the feature is off by
//! absence, and costs one cached check a second while off.

use super::*;
use winrust_common::widgetfree::Retro;

thread_local! {
    // (checked-at tick, personal.txt stamp, the template in force)
    static CACHE: Cell<(u64, u64, Option<&'static Retro>)> = const { Cell::new((0, 0, None)) };
}

/// The retro template painting the bar right now: the `retro=` key names one
/// and the bar still wears the style that template rides on (picking another
/// style by hand ends the retro look instead of fighting it).
pub(super) fn active() -> Option<&'static Retro> {
    let now = unsafe { now_ms() };
    let (at, stamp, cached) = CACHE.get();
    if now.saturating_sub(at) < 1000 {
        return cached.filter(|r| style() == r.style() && !mac_dock() && retro_look_allows(r.key));
    }
    // one stat a second: personal.txt's mtime+len is the stamp; the file is
    // read only when it actually changed
    let path = winrust_common::style::data_file("personal.txt");
    let stamp_now = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| {
        let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        t.wrapping_mul(1_000_003) ^ m.len()
    });
    let found = if stamp_now == stamp && at != 0 {
        cached
    } else {
        path.and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| winrust_common::widgetfree::retro_from_text(&text))
    };
    CACHE.set((now, stamp_now, found));
    found.filter(|r| style() == r.style() && !mac_dock() && retro_look_allows(r.key))
}

/// The look marker rules identity (common::style): stale retro keys
/// under look=cartoon:/plain do not paint a retro bar over the cartoon
/// palette, and vice versa. Legacy state without the marker keeps the
/// keys' own say.
fn retro_look_allows(key: &str) -> bool {
    i18n::style::retro_allowed(i18n::style::active_look_identity().as_ref(), key)
}

/// Ink for status/clock text while a retro template paints: the
/// template's own text colour, never the palette a previous theme
/// left behind (dark Senja ink on Meadow's dark clock plate was
/// unreadable, run202). None = the palette's ink, as before.
pub(super) fn ink() -> Option<u32> {
    active().map(|r| cr(r.text))
}

/// The dimmer companion of `ink` (the date line under the clock).
pub(super) fn ink_dim() -> Option<u32> {
    active().map(|r| winrust_common::style::mix(cr(r.text), cr(r.bar_bottom), 0.35))
}

/// Extra width the Start button takes for its word, 0 without a labelled
/// retro template (a side bar keeps the plate but not the word: it would
/// have to read bottom-up). The layout reserves it, hit-testing follows.
pub(super) fn start_extra() -> i32 {
    match active() {
        Some(r) if r.start_label && !vert() && !wave_dock() => sc(54),
        _ => 0,
    }
}

/// 0xRRGGBB (the template's own numbers) as a COLORREF.
fn cr(c: u32) -> u32 {
    rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// A vertical (or, on a side bar, horizontal) gradient in `r`, in bands
/// thin enough that no step shows. Square corners: the caller shapes it.
unsafe fn gradient(dc: HDC, r: RECT, top: u32, bottom: u32, vertical: bool) {
    let (span, _) = if vertical { (r.bottom - r.top, r.right - r.left) } else { (r.right - r.left, r.bottom - r.top) };
    if span <= 0 {
        return;
    }
    let bands = span.clamp(1, 48);
    for i in 0..bands {
        let (a, b) = (span * i / bands, span * (i + 1) / bands);
        let c = winrust_common::style::mix(cr(top), cr(bottom), (i as f32 + 0.5) / bands as f32);
        let band = if vertical {
            RECT { top: r.top + a, bottom: r.top + b, ..r }
        } else {
            RECT { left: r.left + a, right: r.left + b, ..r }
        };
        fill(dc, band, c, 0);
    }
}

/// The bar's ground under a retro template: its gradient, and the bevel —
/// a light edge where the light falls and a dark one opposite, the raised
/// plate the old bars were. Returns false when no template paints, so the
/// caller keeps its usual ground.
pub(super) unsafe fn paint_ground(dc: HDC, cr_rect: RECT) -> bool {
    let Some(r) = active() else { return false };
    gradient(dc, cr_rect, r.bar_top, r.bar_bottom, !vert());
    if r.bevel {
        let light = winrust_common::style::mix(cr(r.bar_top), rgb(255, 255, 255), 0.55);
        let dark = winrust_common::style::mix(cr(r.bar_bottom), rgb(0, 0, 0), 0.45);
        let t = sc(1).max(1);
        if vert() {
            // light on the screen-interior edge, dark against the screen edge
            let (lx, dx) = if i18n::style::side() == i18n::style::Side::Left {
                (cr_rect.right - t, cr_rect.left)
            } else {
                (cr_rect.left, cr_rect.right - t)
            };
            fill(dc, RECT { left: lx, right: lx + t, ..cr_rect }, light, 0);
            fill(dc, RECT { left: dx, right: dx + t, ..cr_rect }, dark, 0);
        } else {
            let (ly, dy) = if at_top() { (cr_rect.bottom - t, cr_rect.top) } else { (cr_rect.top, cr_rect.bottom - t) };
            fill(dc, RECT { top: ly, bottom: ly + t, ..cr_rect }, light, 0);
            fill(dc, RECT { top: dy, bottom: dy + t, ..cr_rect }, dark, 0);
        }
    }
    true
}

/// The Start plate under a retro template: its own gradient in a rounded
/// plate with the bevel, the four tiles on the left and — where the
/// template asks for it — the word beside them, in the user's language.
/// Returns false when no template paints (the caller draws the bare tiles).
/// `r` is the button's cell, already widened by `start_extra` when labelled.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn paint_start(dc: HDC, r: RECT, mid: i32, hover: f32, press: f32, f_semi: HFONT) -> bool {
    let Some(retro) = active() else { return false };
    let inset = sc(3);
    let plate = RECT { left: r.left + inset, top: r.top + inset, right: r.right - inset, bottom: r.bottom - inset };
    if plate.right - plate.left < sc(16) || plate.bottom - plate.top < sc(16) {
        return false;
    }
    // the plate: gradient bands clipped to its rounded shape by drawing the
    // shape first in the foot colour, then the bands inside its inset
    let rad = sc(retro.start_radius.clamp(0, 24)) * 2;
    fill(dc, plate, cr(retro.start_bottom), rad);
    let inner = RECT { left: plate.left + 1, top: plate.top + 1, right: plate.right - 1, bottom: plate.bottom - 1 };
    // the gradient bands are square; clip them to the plate's rounded shape
    let clip = CreateRoundRectRgn(plate.left, plate.top, plate.right + 1, plate.bottom + 1, rad, rad);
    if !clip.is_null() {
        SelectClipRgn(dc, clip);
    }
    gradient(dc, inner, retro.start_top, retro.start_bottom, true);
    if !clip.is_null() {
        SelectClipRgn(dc, null_mut());
        DeleteObject(clip);
    }
    if hover > 0.01 || press > 0.0 {
        // a wash toward white on hover, toward black on press, over the plate
        let wash = if press > 0.0 { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
        let k = (hover * 0.14 + press * 0.18).clamp(0.0, 0.3);
        let c = winrust_common::style::mix(cr(retro.start_top), wash, k);
        fill(dc, RECT { top: inner.top, bottom: inner.top + (inner.bottom - inner.top) / 2, ..inner }, c, rad);
    }
    if retro.bevel {
        let light = winrust_common::style::mix(cr(retro.start_top), rgb(255, 255, 255), 0.6);
        let dark = winrust_common::style::mix(cr(retro.start_bottom), rgb(0, 0, 0), 0.4);
        let t = sc(1).max(1);
        fill(dc, RECT { top: plate.top, bottom: plate.top + t, left: plate.left + rad / 2, right: plate.right - rad / 2 }, light, 0);
        fill(dc, RECT { top: plate.bottom - t, bottom: plate.bottom, left: plate.left + rad / 2, right: plate.right - rad / 2 }, dark, 0);
    }
    // the four tiles, left of centre when the word stands beside them
    let labelled = retro.start_label && !vert() && !wave_dock() && plate.right - plate.left > sc(64);
    let t = ((icon_sc(7) as f32) * (1.0 + 0.10 * hover) * (1.0 - 0.15 * press)) as i32;
    let g = sc(1).max(1);
    let cx = if labelled { plate.left + sc(18) } else { (plate.left + plate.right) / 2 };
    let ink = cr(retro.text);
    let tint = [
        winrust_common::style::mix(ink, cr(retro.start_top), 0.15),
        winrust_common::style::mix(ink, cr(retro.start_top), 0.35),
        winrust_common::style::mix(ink, cr(retro.start_top), 0.35),
        winrust_common::style::mix(ink, cr(retro.start_bottom), 0.25),
    ];
    for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
        let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
        fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(2));
    }
    if labelled {
        SelectObject(dc, f_semi);
        let word = t!("Пуск", "Start", ja: "開始", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작");
        text(dc, word, RECT { left: cx + t + sc(8), top: plate.top, right: plate.right - sc(4), bottom: plate.bottom }, ink, DT_LEFT);
    }
    true
}

/// The clock's sunken plate (the tray clock sat in a well on the old bars):
/// a darker ground with the bevel turned inward. No-op without the template
/// or its clock plate.
pub(super) unsafe fn paint_clock_plate(dc: HDC, r: RECT) {
    let Some(retro) = active() else { return };
    if !retro.clock_plate {
        return;
    }
    let inset = sc(3);
    let plate = RECT { left: r.left + inset, top: r.top + inset, right: r.right - inset, bottom: r.bottom - inset };
    if plate.right - plate.left < sc(24) || plate.bottom - plate.top < sc(14) {
        return;
    }
    let ground = winrust_common::style::mix(cr(retro.bar_bottom), rgb(0, 0, 0), 0.16);
    fill(dc, plate, ground, sc(4));
    if retro.bevel {
        // sunken: dark on top, light below — the bevel turned inward
        let dark = winrust_common::style::mix(cr(retro.bar_bottom), rgb(0, 0, 0), 0.5);
        let light = winrust_common::style::mix(cr(retro.bar_top), rgb(255, 255, 255), 0.45);
        let t = sc(1).max(1);
        fill(dc, RECT { top: plate.top, bottom: plate.top + t, ..plate }, dark, 0);
        fill(dc, RECT { top: plate.bottom - t, bottom: plate.bottom, ..plate }, light, 0);
    }
}
