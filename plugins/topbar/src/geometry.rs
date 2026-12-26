//! topbar: where the bar and its parts go: sides, floating mode, DPI scaling and widths.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

/// A corner radius in logical px, 0 in the square styles.
pub(super) fn rr(v: i32) -> i32 {
    if style().square() { 0 } else { sc(v) }
}

/// The bar sits at the top of the screen (by position setting or tiling theme).
pub(super) fn at_top() -> bool {
    !vert() && (i18n::style::side() == i18n::style::Side::Top || (style() == Style::Tiling && !dock()))
}

/// The bar stands on the left or right edge of the screen (its "width" is bar_h(), it spans the screen height).
pub(super) fn vert() -> bool {
    matches!(i18n::style::side(), i18n::style::Side::Left | i18n::style::Side::Right)
}

/// Whether the bottom-edge bar uses the floating layout (always for Dock and the macOS style; otherwise only when autohide and the option are on).
pub(super) fn floats(s: Style, side: i18n::style::Side, autohide: bool, enabled: bool) -> bool {
    side == i18n::style::Side::Bottom && (matches!(s, Style::Dock | Style::Mac) || (autohide && enabled))
}

pub(super) fn floating_bar() -> bool {
    !matches!(style(), Style::Dock | Style::Mac) && floats(style(), i18n::style::side(), i18n::style::autohide(), i18n::style::floating())
}

/// Whether the bottom-edge bar floats as a pill, by style and taskbar
/// type (Fokus 1C): the macOS style floats in type A (the icon shelf) and
/// type B (the wide pill with its own right group), and is a full strip
/// in type C whatever the floating switch says; every other style keeps
/// the old rule. Pure, so the three types are testable without a screen.
pub(super) fn dock_for(s: Style, side: i18n::style::Side, autohide: bool, floating: bool, ty: winrust_common::personal::TaskbarType) -> bool {
    use winrust_common::personal::TaskbarType;
    if s == Style::Mac {
        side == i18n::style::Side::Bottom && matches!(ty, TaskbarType::DockMenu | TaskbarType::WideDock)
    } else {
        floats(s, side, autohide, floating)
    }
}

/// The floating dock (a pill in the middle of the bottom edge).
pub(super) fn dock() -> bool {
    dock_for(style(), i18n::style::side(), i18n::style::autohide(), i18n::style::floating(), crate::personal_ui::taskbar_type())
}
/// The macOS style.
pub(super) fn mac() -> bool {
    style() == Style::Mac
}
/// The type-A shelf alone: macOS style, bottom edge, taskbar type A.
/// Types B and C are the pill/strip machines with a complete right
/// group, so nothing keyed on the shelf (icons-only layout, menu-bar
/// tray, stacks) may follow them.
pub(super) fn mac_dock_for(s: Style, side: i18n::style::Side, ty: winrust_common::personal::TaskbarType) -> bool {
    s == Style::Mac && side == i18n::style::Side::Bottom && ty == winrust_common::personal::TaskbarType::DockMenu
}
/// The macOS dock: a glass shelf as wide as its icons, magnifying under the pointer.
pub(super) fn mac_dock() -> bool {
    mac_dock_for(style(), i18n::style::side(), crate::personal_ui::taskbar_type())
}

/// The top menu bar is actually up: its own switch on, and no bar of
/// ours already standing at the top or on a side. The reserved top
/// strip, the tray host's rectangle and the tray popup's direction
/// follow this, never the style or the shelf.
pub(super) fn menu_bar_shown() -> bool {
    crate::personal_ui::menu_bar_on() && !at_top() && !vert()
}

/// A floating dock whose icons wave under the pointer: the macOS shelf, or the
/// floating pill (Hyprland-style) with dock magnification switched on. The
/// pill keeps its own look; only the wave (spread cells, grown window) is
/// shared, so a magnification switch that did nothing on the pill now waves.
pub(super) fn wave_dock() -> bool {
    // the type-A shelf waves by its own engine; a wide pill (type B or the
    // floating style) waves only with magnification switched on
    dock() && !vert() && !at_top() && (mac_dock() || (crate::personal_ui::magnification().is_some() && !show_labels())) // labeled cells do not wave: no stale spread/grow in the window size
}

/// Enlarge-in-place magnification on a plain horizontal bar (the Windows
/// look, full strip or labelled pill): cells and labels keep their places,
/// only the painted icon grows into extra window height above the bar.
/// The macOS shelf and the unlabelled pill already magnify through
/// `wave_dock`; a top/side bar has no room to grow into, so it stays out.
/// The inplace gate as a pure rule: a plain horizontal bar (the Glass
/// strip, type C, a labelled pill) magnifies in place; the shelf and
/// the unlabelled pill magnify through the wave instead.
pub(super) fn inplace_for(mac_dock: bool, vert: bool, at_top: bool, inplace_on: bool, labeled: bool, dock: bool) -> bool {
    !mac_dock && !vert && !at_top && inplace_on && (labeled || !dock)
}

pub(super) fn inplace_bar() -> bool {
    inplace_for(mac_dock(), vert(), at_top(), crate::personal_ui::magnification_inplace(), show_labels(), dock())
}

/// Extra window height magnification currently wants, whichever bar
/// shape is magnifying (0 at rest and wherever magnification is off).
pub(super) fn mag_grow_px() -> i32 {
    if wave_dock() || inplace_bar() { mac::grow_px() } else { 0 }
}

/// Screen x of a side bar's current left edge, slid away by the show/hide animation.
pub(super) unsafe fn bar_x() -> i32 {
    if i18n::style::side() == i18n::style::Side::Left { -bar_off() } else { GetSystemMetrics(SM_CXSCREEN) - bar_h() + bar_off() }
}

/// Top-left of the bar window now.
pub(super) unsafe fn bar_pos() -> (i32, i32) {
    if vert() { (bar_x(), 0) } else { (bar_x_w().0, bar_y()) }
}

/// Screen x of a popup of width `w` next to a side bar.
pub(super) unsafe fn side_x(w: i32) -> i32 {
    if i18n::style::side() == i18n::style::Side::Left { bar_h() + sc(8) } else { GetSystemMetrics(SM_CXSCREEN) - bar_h() - sc(8) - w }
}

/// Length of the bar's long axis: the screen height for a side bar, the width otherwise.
pub(super) unsafe fn axis_len() -> i32 {
    GetSystemMetrics(if vert() { SM_CYSCREEN } else { SM_CXSCREEN })
}

/// Gap under the floating dock.
pub(super) fn dock_gap() -> i32 {
    if mac_dock() { sc(4) } else if dock() { sc(8) } else { 0 }
}

/// The one strip rule for every monitor (primary and second bars alike),
/// from the same (style, side) pair: auto-hide and the floating pill
/// reserve nothing (maximized windows take the whole screen and the bar
/// slides/floats over them), the macOS dock keeps its shelf plus gap
/// unless it is set to float, every other bar keeps exactly its height.
/// `dock_pill` is `dock()` (already gated on the bottom edge, so a Dock
/// style moved to the top/side is a plain strip there and reserves it).
/// A cartoon (pet) theme keeps bar + gap, pill or shelf alike, while
/// the Floating bar switch is off: maximized windows sliding under the
/// cartoon pill cut the pet walking on it, hid the pill's outline and
/// covered the bottom input row. Floating on is the user's explicit
/// overlay choice and reserves nothing; auto-hide likewise gives the
/// whole screen back, because a hidden bar must not keep a strip.
/// `cartoon_or_dock` also covers Style::Dock without the exact cartoon
/// palette (a hand-edited colour must not silently turn the pet theme
/// back into an overlay), so the applied style, not a palette guess,
/// owns the reserve.
pub(super) fn reserve_for(autohide: bool, dock_pill: bool, mac_dock: bool, mac_floats: bool, cartoon_or_dock: bool, floating: bool, bar_px: i32, gap: i32) -> i32 {
    if autohide {
        0
    } else if cartoon_or_dock && !floating || mac_dock && !mac_floats {
        bar_px + gap
    } else if (mac_dock && mac_floats) || dock_pill {
        0
    } else {
        bar_px
    }
}

/// `reserve_for` at the current look, for a bar `bar_px` thick on its monitor.
pub(super) fn reserve_strip(bar_px: i32) -> i32 {
    reserve_for(i18n::style::autohide(), dock(), mac_dock(), mac_dock() && mac::floats(), i18n::style::active_cartoon().is_some() || style() == Style::Dock, i18n::style::floating(), bar_px, dock_gap())
}

/// Screen x and width of the bar: the whole screen, the dock, or a centered bar sized to its contents.
pub(super) unsafe fn bar_x_w() -> (i32, i32) {
    let cx = GetSystemMetrics(SM_CXSCREEN);
    if mac_dock() {
        let w = mac::width();
        ((cx - w) / 2, w)
    } else if dock() {
        let default_w = (cx * 3 / 5).max(sc(720));
        // the wave widens the pill symmetrically around its centre
        let w = fit::dock_width(cx, default_w, fit_content_w(), sc(720), sc(240)) + if wave_dock() { mac::spread_px() } else { 0 };
        (fit::centered_x(cx, w), w)
    } else if let Some(w) = fit_content_w() {
        let w = fit::fitted_width(cx, w, sc(240));
        (fit::centered_x(cx, w), w)
    } else {
        (0, cx)
    }
}

/// Natural width needed by the current buttons and the controls to their right.
pub(super) unsafe fn fit_content_w() -> Option<i32> {
    if !fit::keep_natural_widths(opt(Opt::FitContent) != 0, floating_bar()) || vert() {
        return None;
    }
    let size = i18n::style::bar_size() as usize % 3;
    let label_max = sc(160 + [-12, 0, 20][size]);
    let start_left = i18n::style::start_left();
    let gap = sc(4);
    let (compact_n, labeled_n) = if show_labels() {
        let n = primary_n();
        BTNS.with_borrow(|buttons| {
            let labeled: Vec<bool> = buttons.iter().take(n).enumerate().map(|(i, b)| i > 0 && !b.wins.is_empty()).collect();
            let labeled_n = labeled.iter().filter(|&&on| on).count() as i32;
            let idle_pins = labeled.iter().skip(1).filter(|&&on| !on).count() as i32;
            (lead_keys().len() as i32 + i32::from(!start_left) + idle_pins, labeled_n)
        })
    } else {
        ((primary_n() as i32 + lead_keys().len() as i32 - i32::from(start_left)).max(0), 0)
    };
    // An icon-only button is drawn at `icon_px() + 2 * sc(8)` (`layout()`'s pitch), not at the bar-size icon slot:
    // the icon size setting moves that number, and reserving the fixed slot left the row wider than the bar — the
    // last buttons ran under the tray chevron and the widget pills (#540). This applies to compact buttons even when
    // labels are enabled; labeled buttons are accounted for separately by `labeled_n` and `label_max` below.
    let compact_w = fit::compact_width(icon_px(), icon_air());
    let left = sc(GEAR_X.0)
        + if start_left { compact_w + gap } else { 0 }
        + if opt(Opt::NoGear) == 0 { sc(GEAR_X.1 + 6) } else { 0 };
    let bell = mac::bell_w();
    let right = sc(6) + clock_w() + if bell > 0 { bell + sc(4) } else { 0 } + sc(32) * power_keys().len() as i32
        + sc(4) + sys_w() + widgets::width() + sc(24) * tray_count() as i32 + sc(16)
        + (apps_clearance() - sc(8)).max(0); // the dock extras' zone, so a fit pill widens instead of covering buttons
    Some(fit::content_width(compact_n, labeled_n, gap, compact_w, label_max, left, right))
}

/// Width of the dock extras painted just left of the tray (countdown/habit
/// pills + dock pet), 0 on a side bar (the pills stack in its free length
/// there and the pet is not painted). Layout must reserve this: painting
/// them over the row's last buttons is what turning them on used to do.
pub(super) fn dock_extras_w() -> i32 {
    if vert() {
        0
    } else {
        let pet = crate::pet_roam::dock_pet_width();
        // the pet's slot plus air: at its bare 46 px the animal was
        // squeezed against the divider and the pill's end (cut tail/
        // ears); the reserve, not the painter, owns the room
        crate::dock_widgets::dock_widgets_width(true) + if pet > 0 { pet + sc(18) } else { 0 }
    }
}

/// The dock pet's painted width inside its reserve (0 = off).
pub(super) fn dock_pet_reserve() -> i32 {
    let pet = crate::pet_roam::dock_pet_width();
    if pet > 0 && !vert() { pet + sc(18) } else { 0 }
}

/// How far left of the tray (`Layout::apps.0`) the app row must end: the
/// usual air, plus the extras' zone and its hairline when they are on.
pub(super) fn apps_clearance() -> i32 {
    let e = dock_extras_w();
    if e > 0 { e + sc(13) } else { sc(8) }
}

/// Screen y of the bar's current top edge, slid away by the show/hide animation.
pub(super) unsafe fn bar_y() -> i32 {
    // a magnified dock/bar grows upward from its resting top edge
    let grow = mag_grow_px();
    if at_top() { -bar_off() } else { bar_top() - grow + bar_off() }
}

/// Screen y of a popup of height `h` next to the bar: above it, or below it when the bar is at the top.
pub(super) unsafe fn pop_y(h: i32) -> i32 {
    if vert() { GetSystemMetrics(SM_CYSCREEN) - sc(8) - h } else if at_top() { bar_h() + sc(8) } else { bar_top() - sc(8) - h }
}

/// Height in px a popup next to the bar can take without leaving the screen (8 px kept free at both ends).
pub(super) unsafe fn pop_room() -> i32 {
    let sh = GetSystemMetrics(SM_CYSCREEN);
    if vert() { sh - sc(16) } else if at_top() { sh - bar_h() - sc(16) } else { bar_top() - sc(16) }
}

pub(super) fn display_scale() -> f32 {
    let s = SCALE.get();
    if (s - 1.0).abs() > 0.001 {
        s
    } else {
        f32::from_bits(SCALE_BITS.load(Relaxed))
    }
}

pub(super) fn sc(v: i32) -> i32 {
    (v as f32 * display_scale()) as i32
}

/// Taskbar symbols use the chosen size; slots and hit targets stay unchanged.
pub(super) fn icon_sc(v: i32) -> i32 {
    if mac_dock() {
        return ((v as f32 * mac::side().1 * display_scale()).round() as i32).max(1); // the Oxid dock: by its height
    }
    sc((v as f32 * i18n::style::icon_size() as f32 / 100.0).round() as i32).max(1)
}

pub(super) fn bar_h() -> i32 {
    if mac_dock() {
        return mac::bar_height();
    }
    let d = [-6, 0, 8][i18n::style::bar_size() as usize % 3]; // small / normal / large
    if vert() { sc(60 + d) } else { sc(BAR_H + d) }
}

pub(super) fn lang_slot() -> i32 {
    // topbar-no-lang.txt = 1: no label, and no slot for it either (paint() and the hit test then skip it).
    if opt(Opt::NoLang) != 0 {
        return 0;
    }
    // A single CJK layout indicator needs less room than a three-letter tag.
    if !vert() && !has_icon() && LANG_LABEL.with_borrow(|s| s.chars().count() == 1) { 28 } else { SYS_LANG }
}

/// The width of the right group: exactly what paint() draws at those offsets. A wider slot was a hole between the
/// volume icon and the clock (and a click on empty space opened the battery panel).
pub(super) fn sys_w() -> i32 {
    if mac_dock() {
        return unsafe { mac::status().0.w }; // the Oxid dock lays the group out by its symbols' ink
    }
    // the battery cell is always reserved (icon + percent, or AC on a
    // desktop): a group that shrank without a battery read as the
    // indicator missing, and the row jumped when one appeared
    sc(lang_slot() + SYS_WIFI + SYS_VOL + SYS_BAT + SYS_END)
}

/// Width and height of `s` in the font `f` of `dc`.
pub(super) unsafe fn text_size(dc: HDC, f: HFONT, s: &str) -> (i32, i32) {
    SelectObject(dc, f);
    winrust_common::dwrite::measure_text(dc, s, 0, DT_SINGLELINE | DT_NOPREFIX)
}

/// The clock cell: the wider of the time and the date in the bar's own fonts (the ones it paints them with), with the
/// same air on both sides, so a narrow clock ("9:05") and a wide date sit the same in it.
pub(super) fn clock_w() -> i32 {
    unsafe {
        let [f_txt, f_small, _, f_bold] = bar_fonts();
        let dc = CreateCompatibleDC(null_mut());
        if mac_dock() {
            let w = text_size(dc, f_txt, &mac::clock_line()).0 + 2 * sc(10);
            DeleteDC(dc);
            return w;
        }
        let (tm, dt) = clock_texts();
        let w = clock_cell_w(text_size(dc, f_bold, &tm).0, text_size(dc, f_small, &dt).0);
        DeleteDC(dc);
        w
    }
}

/// The two-line clock cell measured the same way, for a bar that always
/// paints time over date (a second monitor's, even under the type-A
/// shelf whose own clock is one line in the menu bar): a fixed width
/// ellipsised a long locale date there.
pub(super) fn clock_w_lines() -> i32 {
    unsafe {
        let [_, f_small, _, f_bold] = bar_fonts();
        let dc = CreateCompatibleDC(null_mut());
        let (tm, dt) = clock_texts();
        let w = clock_cell_w(text_size(dc, f_bold, &tm).0, text_size(dc, f_small, &dt).0);
        DeleteDC(dc);
        w
    }
}

/// The cell of the clock: the wider of its two lines plus the same air on both sides.
pub(super) fn clock_cell_w(tw: i32, dw: i32) -> i32 {
    (tw.max(dw) + 2 * sc(CLOCK_PAD)).max(sc(CLOCK_MIN))
}

/// Screen y of the bar's top edge when it is in place (bottom of the primary monitor, or its top in the tiling style).
pub(super) unsafe fn bar_top() -> i32 {
    if at_top() { 0 } else { GetSystemMetrics(SM_CYSCREEN) - bar_h() - dock_gap() }
}

#[cfg(test)]
mod type_tests {
    use super::*;
    use i18n::style::Side;
    use winrust_common::personal::TaskbarType;

    #[test]
    fn macos_types_a_b_float_c_is_a_strip() {
        // A: the icon shelf; B: the wide pill; both float at the bottom only
        for ty in [TaskbarType::DockMenu, TaskbarType::WideDock] {
            assert!(dock_for(Style::Mac, Side::Bottom, false, false, ty), "{ty:?} floats at the bottom");
            assert!(!dock_for(Style::Mac, Side::Top, false, false, ty), "{ty:?} is a strip at the top");
            assert!(!dock_for(Style::Mac, Side::Left, false, false, ty), "{ty:?} is a strip on a side");
        }
        // C: a full strip, and the floating switch cannot pull it back
        assert!(!dock_for(Style::Mac, Side::Bottom, true, true, TaskbarType::Strip));
        // the shelf (icons only, stacks, menu-bar tray) is type A alone
        assert!(mac_dock_for(Style::Mac, Side::Bottom, TaskbarType::DockMenu));
        assert!(!mac_dock_for(Style::Mac, Side::Bottom, TaskbarType::WideDock));
        assert!(!mac_dock_for(Style::Mac, Side::Bottom, TaskbarType::Strip));
        assert!(!mac_dock_for(Style::Mac, Side::Top, TaskbarType::DockMenu));
    }

    #[test]
    fn glass_normal_style_is_a_plain_strip() {
        // Glass left Style::Mac (Fokus 1C): Normal + strip type never
        // floats, never is the shelf, whatever the switches say
        assert!(!dock_for(Style::Normal, Side::Bottom, false, false, TaskbarType::Strip));
        assert!(!mac_dock_for(Style::Normal, Side::Bottom, TaskbarType::DockMenu));
        // other styles keep the old floating rule in every type
        assert!(dock_for(Style::Dock, Side::Bottom, false, false, TaskbarType::Strip));
        assert!(dock_for(Style::Normal, Side::Bottom, true, true, TaskbarType::WideDock));
        assert!(!dock_for(Style::Normal, Side::Bottom, true, false, TaskbarType::WideDock));
    }

    #[test]
    fn inplace_magnification_runs_on_strips_not_the_shelf() {
        // Glass strip / type C: inplace on, unlabelled, not a dock
        assert!(inplace_for(false, false, false, true, false, false));
        // a labelled wide pill (type B with labels) too
        assert!(inplace_for(false, false, false, true, true, true));
        // the shelf and the unlabelled pill wave instead
        assert!(!inplace_for(true, false, false, true, false, true));
        assert!(!inplace_for(false, false, false, true, false, true));
        // off, top and side bars stay out
        assert!(!inplace_for(false, false, false, false, false, false));
        assert!(!inplace_for(false, false, true, true, false, false));
        assert!(!inplace_for(false, true, false, true, false, false));
    }

    #[test]
    fn reserve_strip_follows_the_type() {
        // (autohide, dock pill, mac dock, mac floats, cartoon/dock, floating, bar, gap)
        // A shelf keeps shelf + gap (unless set to float); B pill floats
        // over maximized windows; C strip and Glass reserve their height
        assert_eq!(reserve_for(false, true, true, false, false, false, 48, 4), 52);
        assert_eq!(reserve_for(false, true, true, true, false, false, 48, 4), 0);
        assert_eq!(reserve_for(false, true, false, false, false, false, 48, 8), 0);
        assert_eq!(reserve_for(false, false, false, false, false, false, 48, 0), 48);
        assert_eq!(reserve_for(true, false, false, false, false, false, 48, 0), 0);
        // a cartoon theme keeps bar + gap as pill, shelf or strip alike,
        // so maximized windows never slide under the pet's floor;
        // auto-hide alone still gives the whole screen back
        assert_eq!(reserve_for(false, true, false, false, true, false, 48, 8), 56);
        assert_eq!(reserve_for(false, true, true, true, true, false, 48, 4), 52);
        assert_eq!(reserve_for(false, false, false, false, true, false, 48, 0), 48);
        assert_eq!(reserve_for(true, true, false, false, true, false, 48, 8), 0);
        // Floating on is the explicit overlay choice in Dock & taskbar:
        // only then may the pet pill cover the bottom row again
        assert_eq!(reserve_for(false, true, false, false, true, true, 48, 8), 0);
    }
}
