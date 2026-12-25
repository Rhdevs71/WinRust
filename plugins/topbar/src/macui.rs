//! macOS surfaces: the thin menu bar (up only while its own switch is on —
//! taskbar type A sets it, Glass and types B/C do not, and no style forces
//! it; tray/language/status/clock live here while it is up),
//! Mission Control's window grid, Launchpad's app pages, Spotlight search, the
//! Stage Manager strip (opt-in only, even in the macOS style), dock folder stacks
//! and the genie minimise. A surface builds its window only
//! while switched on and destroys it when switched off, so off costs nothing. Passive
//! surfaces (menu bar, stage strip, genie) never take focus; the overlays the user
//! explicitly opened (Mission Control, Launchpad, Spotlight, a stack) take it for the
//! keyboard and hand it back on close. Everything hides over a fullscreen app.
//! Icons are drawn shapes or the apps' own icons; no emoji anywhere.
use super::*;
use winrust_common::personal::PersonalConfig;

pub(super) const MAC_KEY: u32 = WM_APP + 60; // posted by the keyboard hook: wp 0 mission, 1 launchpad, 2 spotlight
const CLASS: &str = "WinRustMacUi";
const MENU_H: i32 = 28;
const STAGE_W: i32 = 152;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Menu,
    Mission,
    Launchpad,
    Spotlight,
    Stage,
    Stack,
    Genie,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuAct {
    App,
    Mission,
    Launchpad,
    Spotlight,
    Stage,
    Tray(i32), // tray hit id: 0 = chevron, k + 1 = kept icon k (tray::tray_id)
    Bell,
    Lang,
    Wifi,
    Vol,
    Bat,
    Clock,
}

/// Whether a surface may open: its own switch alone, in every style and
/// taskbar type. The macOS style used to force Mission/Launchpad/
/// Spotlight on, which is how Glass (then Style::Mac, every macOS key 0)
/// grew a menu bar it never asked for. Stacks are the one structural
/// exception: only the type-A shelf has stack cells, so the switch is
/// honestly inert in types B and C.
fn surface_on(cfg: &PersonalConfig, kind: Kind) -> bool {
    match kind {
        Kind::Mission => cfg.macos_mission_control,
        Kind::Launchpad => cfg.macos_launchpad,
        Kind::Spotlight => cfg.macos_spotlight,
        Kind::Stage => cfg.macos_stage_manager,
        Kind::Stack => cfg.macos_dock_stacks && cfg.taskbar_type == winrust_common::personal::TaskbarType::DockMenu,
        _ => true,
    }
}

/// Whether the menu bar stands: its switch alone (plus no fullscreen app
/// and no bar of ours at the top or on a side to collide with).
fn want_menu(cfg: &PersonalConfig, fs: bool, at_top: bool, vert: bool) -> bool {
    cfg.macos_menu_bar && !fs && !at_top && !vert
}

enum Spot {
    App(String, Vec<u16>, bool),
    Window(HWND, String),
}

struct Genie {
    from: RECT,
    to: (f32, f32),
    t0: u64,
    icon: HICON,
    title: String,
}

#[derive(Default)]
struct Ui {
    menu: HWND,
    stage: HWND,
    overlay: HWND,
    kind: Option<Kind>, // the open overlay's kind
    prev_fg: HWND,
    // Mission Control / Stage Manager cards
    wins: Vec<HWND>,
    win_icons: Vec<HICON>, // copies, owned here, destroyed with the overlay
    file_icons: Vec<HICON>, // stack item icons, same ownership
    rects: Vec<RECT>,
    ids: Vec<Option<thumbs::Thumbnail>>,
    hover: Option<usize>,
    sel: usize,
    // Launchpad / Spotlight
    apps: Vec<(String, Vec<u16>, bool)>,
    query: String,
    page: usize,
    results: Vec<Spot>,
    // a dock stack
    stack_folder: PathBuf,
    stack_list: bool, // dock-group-view=list (Settings): one wide row per file
    files: Vec<(String, PathBuf)>,
    // Stage Manager groups: (app name, its windows)
    groups: Vec<(String, Vec<HWND>)>,
    group_rects: Vec<RECT>,
    group_ids: Vec<Option<thumbs::Thumbnail>>,
    stage_sig: String,
    stage_forced: bool,
    genie_hwnd: HWND,
    genie: Option<Genie>,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn cfg() -> PersonalConfig {
    personal_ui::cfg()
}

unsafe fn monitor_at_cursor() -> [i32; 4] {
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    crate::appmenu::monitors()
        .into_iter()
        .find(|m| pt.x >= m[0] && pt.x < m[2] && pt.y >= m[1] && pt.y < m[3])
        .unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)])
}

unsafe fn make(kind: Kind, x: i32, y: i32, w: i32, h: i32, activate: bool) -> HWND {
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        });
    }
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    if !activate {
        ex |= WS_EX_NOACTIVATE;
    }
    if kind == Kind::Genie {
        ex |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
    }
    let hwnd = CreateWindowExW(ex, wide(CLASS).as_ptr(), wide("WinRust").as_ptr(), WS_POPUP, x, y, w, h, null_mut(), null_mut(), GetModuleHandleW(null()), null());
    if !hwnd.is_null() {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, kind as isize);
        i18n::style::set_glass(hwnd, 0, None);
    }
    hwnd
}

fn kind_of(hwnd: HWND) -> Option<Kind> {
    match unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } {
        0 => Some(Kind::Menu),
        1 => Some(Kind::Mission),
        2 => Some(Kind::Launchpad),
        3 => Some(Kind::Spotlight),
        4 => Some(Kind::Stage),
        5 => Some(Kind::Stack),
        6 => Some(Kind::Genie),
        _ => None,
    }
}

/// Follows personal.txt: builds/destroys the passive surfaces, closes an overlay whose
/// switch went off. Called from the personalisation tick; a no-op while all is off.
pub(super) unsafe fn sync(cfg: &PersonalConfig) {
    let fs = FULLSCREEN.load(Relaxed);
    // menu bar: primary monitor, thin strip at the top; never over a top
    // bar of our own, and only while its own switch is on
    let want_menu = want_menu(cfg, fs, at_top(), vert());
    UI.with_borrow_mut(|ui| {
        if want_menu && !ui.menu.is_null() {
            SetWindowPos(ui.menu, HWND_TOPMOST, 0, 0, GetSystemMetrics(SM_CXSCREEN), sc(MENU_H), SWP_NOACTIVATE);
        }
        if want_menu && ui.menu.is_null() {
            let w = GetSystemMetrics(SM_CXSCREEN);
            ui.menu = make(Kind::Menu, 0, 0, w, sc(MENU_H), false);
            if !ui.menu.is_null() {
                SetTimer(ui.menu, 1, 1000, None);
                ShowWindow(ui.menu, SW_SHOWNOACTIVATE);
            }
        } else if !want_menu && !ui.menu.is_null() {
            DestroyWindow(ui.menu);
            ui.menu = null_mut();
        }
        // stage strip: created while on, shown only at the left edge (its timer decides)
        if cfg.macos_stage_manager && !fs && !ui.stage.is_null() {
            let top = if want_menu { sc(MENU_H) } else { 0 };
            SetWindowPos(ui.stage, HWND_TOPMOST, 0, top, sc(STAGE_W), GetSystemMetrics(SM_CYSCREEN) - top, SWP_NOACTIVATE);
        }
        if cfg.macos_stage_manager && !fs && ui.stage.is_null() {
            let top = if want_menu { sc(MENU_H) } else { 0 };
            ui.stage = make(Kind::Stage, 0, top, sc(STAGE_W), GetSystemMetrics(SM_CYSCREEN) - top, false);
            if !ui.stage.is_null() {
                SetTimer(ui.stage, 1, 200, None);
            }
            ui.stage_sig.clear();
        } else if (!cfg.macos_stage_manager || fs) && !ui.stage.is_null() {
            thumbs::unregister(ui.stage, &mut ui.group_ids);
            DestroyWindow(ui.stage);
            ui.stage = null_mut();
            ui.groups.clear();
            ui.group_rects.clear();
            ui.stage_sig.clear();
            ui.stage_forced = false;
        }
        if !cfg.macos_genie && !ui.genie_hwnd.is_null() {
            destroy_genie(ui);
        }
    });
    if want_menu {
        let menu = UI.with_borrow(|ui| ui.menu);
        if !menu.is_null() {
            menu_notch(menu);
        }
    }
    // an overlay whose switch went off closes like Esc
    let open = UI.with_borrow(|ui| ui.kind);
    let still_on = open.is_none_or(|kind| surface_on(cfg, kind));
    if !still_on {
        close_overlay(true);
    }
}

/// A fullscreen app took the screen: every surface leaves it at once.
pub(super) unsafe fn fullscreen() {
    UI.with_borrow_mut(|ui| {
        if !ui.menu.is_null() {
            DestroyWindow(ui.menu);
            ui.menu = null_mut();
        }
        if !ui.stage.is_null() {
            thumbs::unregister(ui.stage, &mut ui.group_ids);
            DestroyWindow(ui.stage);
            ui.stage = null_mut();
            ui.stage_sig.clear();
        }
        destroy_genie(ui);
    });
    close_overlay(true);
}

unsafe fn destroy_genie(ui: &mut Ui) {
    if !ui.genie_hwnd.is_null() {
        DestroyWindow(ui.genie_hwnd);
        ui.genie_hwnd = null_mut();
    }
    if let Some(g) = ui.genie.take() {
        if !g.icon.is_null() {
            DestroyIcon(g.icon);
        }
    }
}

pub(super) unsafe fn key_action(wp: usize) {
    match wp {
        0 => toggle_mission(),
        1 => toggle_launchpad(),
        _ => toggle_spotlight(),
    }
}

fn overlay_open(kind: Kind) -> bool {
    UI.with_borrow(|ui| ui.kind == Some(kind) && !ui.overlay.is_null())
}

/// Closes the open overlay. `cancel` hands focus back to the window that had it.
unsafe fn close_overlay(cancel: bool) {
    let (hwnd, prev) = UI.with_borrow_mut(|ui| {
        if !ui.overlay.is_null() {
            thumbs::unregister(ui.overlay, &mut ui.ids);
        }
        let out = (ui.overlay, ui.prev_fg);
        ui.overlay = null_mut();
        ui.kind = None;
        ui.wins.clear();
        for ic in ui.win_icons.drain(..).chain(ui.file_icons.drain(..)) {
            if !ic.is_null() {
                DestroyIcon(ic);
            }
        }
        ui.rects.clear();
        ui.hover = None;
        ui.query.clear();
        ui.results.clear();
        ui.files.clear();
        out
    });
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
    if cancel && !prev.is_null() && IsWindow(prev) != 0 && IsWindowVisible(prev) != 0 {
        force_fg(prev);
    }
}

/// Opens an overlay window of `kind` on the cursor's monitor (or a given rect),
/// remembering the foreground window to hand focus back to.
unsafe fn open_overlay(kind: Kind, rect: [i32; 4]) -> HWND {
    close_overlay(false);
    let prev = GetForegroundWindow();
    let hwnd = make(kind, rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1], true);
    if hwnd.is_null() {
        return hwnd;
    }
    UI.with_borrow_mut(|ui| {
        ui.overlay = hwnd;
        ui.kind = Some(kind);
        ui.prev_fg = prev;
        ui.hover = None;
        ui.sel = 0;
        ui.page = 0;
        ui.query.clear();
    });
    ShowWindow(hwnd, SW_SHOW);
    force_fg(hwnd);
    SetFocus(hwnd);
    hwnd
}

// ---------- paint helpers ----------

unsafe fn font(px: i32, weight: i32) -> HFONT {
    CreateFontW(-sc(px), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
}

unsafe fn line(dc: HDC, s: &str, r: RECT, c: u32, px: i32, weight: i32, flags: u32) {
    let f = font(px, weight);
    let old = SelectObject(dc, f);
    winrust_common::dwrite::draw_text(dc, s, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    DeleteObject(f);
}

/// A frosted card: theme surface lifted toward hover, with a hairline rim.
unsafe fn glass_card(dc: HDC, r: RECT, rad: i32) {
    let p = pal();
    fill(dc, r, mix(p.bg, p.hover, 0.65), rad);
    fill(dc, RECT { left: r.left + sc(8), right: r.right - sc(8), top: r.top + 1, bottom: r.top + 2 }, mix(p.bg, p.text, 0.30), sc(2));
}

/// Dimmed backdrop for the full-screen overlays.
unsafe fn backdrop(dc: HDC, cr: RECT) {
    let p = pal();
    fill(dc, cr, mix(p.bg, rgb(0, 0, 0), if style().light() { 0.18 } else { 0.45 }), 0);
}

/// Placeholder tile for an app whose icon has not landed yet: a rounded tile in the
/// accent with the app's first letter. A drawn shape, never an emoji.
unsafe fn placeholder(dc: HDC, cx: i32, cy: i32, s: i32, name: &str) {
    let p = pal();
    let r = RECT { left: cx - s / 2, top: cy - s / 2, right: cx + s / 2, bottom: cy + s / 2 };
    fill(dc, r, mix(p.accent, p.bg, 0.25), sc(14));
    let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    line(dc, &letter, r, on_accent(), 26, 600, DT_CENTER);
}

fn contains(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn search_text() -> &'static str {
    t!("Поиск", "Search", ja: "検索", pt: "Pesquisar", zh: "搜索", cs: "Hledat", es: "Buscar", de: "Suchen", fr: "Rechercher", tr: "Ara", tw: "搜尋", ko: "검색")
}

fn no_results_text() -> &'static str {
    t!("Ничего не найдено", "No results", ja: "結果なし", pt: "Sem resultados", zh: "无结果", cs: "Žádné výsledky", es: "Sin resultados", de: "Keine Ergebnisse", fr: "Aucun résultat", tr: "Sonuç yok", tw: "無結果", ko: "결과 없음")
}

// ---------- menu bar ----------

/// Left items of the menu bar: the active app, then the switched-on surfaces.
/// Only real actions are shown; a surface that is off is not a dead label.
unsafe fn menu_items() -> Vec<(String, MenuAct)> {
    let cfg = cfg();
    let fg = GetForegroundWindow();
    let app = if fg.is_null() {
        "WinRust".to_string()
    } else {
        let name = mac::real_name(&exe_of(fg), fg, "");
        if name.is_empty() { win_title(fg) } else { name }
    };
    let mut items = vec![(app, MenuAct::App)];
    if surface_on(&cfg, Kind::Mission) {
        items.push(("Mission Control".into(), MenuAct::Mission));
    }
    if surface_on(&cfg, Kind::Launchpad) {
        items.push(("Launchpad".into(), MenuAct::Launchpad));
    }
    if surface_on(&cfg, Kind::Spotlight) {
        items.push(("Spotlight".into(), MenuAct::Spotlight));
    }
    if surface_on(&cfg, Kind::Stage) {
        items.push(("Stage Manager".into(), MenuAct::Stage));
    }
    items
}

/// The status cells of the menu bar's right end, left to right, with
/// their widths: language, network, volume (drawn speaker + percent),
/// battery (drawn battery + percent, AC where there is no battery).
/// A missing volume endpoint or language switched off drops its cell;
/// wifi and battery are always reserved. `unit` is one scaled px, the
/// text widths are measured by the caller. Pure, so the complete
/// indicator set of type A is testable without a screen.
fn menu_status_widths(lang_w: i32, vol_text_w: Option<i32>, bat_text_w: i32, unit: i32) -> Vec<(MenuAct, i32)> {
    let mut cells = Vec::new();
    if lang_w > 0 {
        cells.push((MenuAct::Lang, lang_w));
    }
    cells.push((MenuAct::Wifi, 28 * unit));
    // measured text plus real slack: a cell exactly the measured width
    // ellipsised the volume percent live ("3..." for 30%, run169)
    if let Some(w) = vol_text_w {
        cells.push((MenuAct::Vol, 24 * unit + w + 10 * unit));
    }
    // the battery cell is always there: percent, or AC on a desktop
    cells.push((MenuAct::Bat, 30 * unit + bat_text_w + 10 * unit));
    cells
}

/// The menu bar's cells as they stand right now: left items, then the
/// tray, the bell, the language, the status group and the clock at the
/// right end — the same complete indicator set the pill and the strip
/// carry in their own right group, so type A loses nothing.
/// Paint and click both lay out fresh from this one function — the old
/// click path trusted rects cached at the last paint, so a longer app
/// name, a toggled surface or a wider clock silently moved every hit
/// target away from what was drawn.
unsafe fn menu_layout(dc: HDC, cr: RECT) -> Vec<(RECT, MenuAct, String)> {
    let measure = |label: &str, px: i32, weight: i32| {
        let f = font(px, weight);
        let w = text_size(dc, f, label).0;
        DeleteObject(f);
        w
    };
    let cell = |left: i32, right: i32| RECT { left, top: sc(2), right, bottom: cr.bottom - sc(2) };
    // right side first, so the left items know where they must stop
    let clock = mac::clock_line();
    let clock_w = measure(&clock, 13, 500) + sc(12);
    let clock_r = cell(cr.right - sc(8) - clock_w, cr.right - sc(8));
    let (pct, _ac) = BAT.get();
    let (vol, muted) = VOL.get();
    let vol_label = if vol >= 0 { format!("{}%", if muted { 0 } else { vol }) } else { String::new() };
    let bat_text = bat_label(pct, _ac);
    let status = menu_status_widths(
        sc(lang_slot()),
        (!vol_label.is_empty()).then(|| measure(&vol_label, 12, 400)),
        measure(&bat_text, 12, 400),
        sc(1).max(1),
    );
    let status_w: i32 = status.iter().map(|(_, w)| w).sum();
    let status_r = cell(clock_r.left - sc(6) - status_w, clock_r.left - sc(6));
    let bell_w = if mac::bell_w() <= 0 { 0 } else if mac::bell_notes() > 0 { sc(44) } else { sc(30) };
    let bell_r = cell(status_r.left - bell_w, status_r.left);
    let tray_n = tray::tray_count() as i32;
    let tray_r = cell(bell_r.left - tray_n * sc(24), bell_r.left);
    let mut cells: Vec<(RECT, MenuAct, String)> = Vec::new();
    let mut x = sc(14);
    for (label, act) in menu_items() {
        let bold = act == MenuAct::App;
        let tw = measure(&label, 13, if bold { 700 } else { 400 });
        let r = cell(x - sc(6), x + tw + sc(6));
        if !cells.is_empty() && r.right > tray_r.left - sc(12) {
            break; // the tray/status/clock side keeps its room
        }
        cells.push((r, act, label));
        x += tw + sc(22);
    }
    let has_chevron = tray::chevron_shown();
    for k in 0..tray_n {
        let left = tray_r.left + k * sc(24);
        cells.push((cell(left, left + sc(24)), MenuAct::Tray(tray::tray_id(k, has_chevron)), String::new()));
    }
    if bell_w > 0 {
        cells.push((bell_r, MenuAct::Bell, String::new()));
    }
    let mut sx = status_r.left;
    for (act, w) in status {
        let label = match act {
            MenuAct::Vol => vol_label.clone(),
            MenuAct::Bat => bat_text.clone(),
            _ => String::new(),
        };
        cells.push((cell(sx, sx + w), act, label));
        sx += w;
    }
    cells.push((clock_r, MenuAct::Clock, clock));
    cells
}

/// The island sits in the menu bar as its notch: the menu window's
/// region is cut around the island's pill, so the two never paint
/// over each other (the island pill covered the menu's centre live,
/// run169) and clicks in the notch reach the island. The island
/// keeps its own placement (island.rs renders at the top edge);
/// this only stops the menu claiming the same pixels. Re-asserted
/// on the menu's 1 s tick, cached so an unchanged shape costs no
/// region churn while the island expands and shrinks.
unsafe fn menu_notch(hwnd: HWND) {
    thread_local! { static NOTCH: Cell<(isize, Option<(i32, i32, i32, i32)>)> = const { Cell::new((0, None)) } }
    let island = FindWindowW(wide("topbar_island").as_ptr(), null());
    let mut shape = None;
    if !island.is_null() && IsWindowVisible(island) != 0 {
        let (mut ir, mut mr) = (RECT::default(), RECT::default());
        if GetWindowRect(island, &mut ir) != 0 && GetWindowRect(hwnd, &mut mr) != 0 && ir.top < mr.bottom && ir.bottom > mr.top && ir.left < mr.right && ir.right > mr.left {
            shape = Some((ir.left - mr.left - sc(2), ir.top - mr.top - sc(2), ir.right - mr.left + sc(2), ir.bottom - mr.top + sc(2)));
        }
    }
    if NOTCH.replace((hwnd as isize, shape)) == (hwnd as isize, shape) {
        return; // same menu window, same notch: nothing to re-apply
    }
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    match shape {
        None => {
            SetWindowRgn(hwnd, null_mut(), 1);
        }
        Some((l, t, r, b)) => {
            let full = CreateRectRgn(0, 0, cr.right, cr.bottom);
            let rad = (b - t).min(cr.bottom + sc(4));
            let cut = CreateRoundRectRgn(l, t, r + 1, b + 1, rad, rad);
            CombineRgn(full, full, cut, RGN_DIFF);
            DeleteObject(cut);
            SetWindowRgn(hwnd, full, 1); // the system owns the region
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn paint_menu(hwnd: HWND) {
    let _perf = crate::perf::span(winrust_common::perf::Surface::Bar);
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    fill(dc, cr, mix(p.bg, p.hover, 0.45), 0);
    fill(dc, RECT { left: 0, right: cr.right, top: cr.bottom - 1, bottom: cr.bottom }, mix(p.bg, p.text, 0.22), 0);
    let mid = cr.bottom / 2;
    for (r, act, label) in menu_layout(dc, cr) {
        match act {
            MenuAct::Tray(0) => chevron(dc, (r.left + r.right) / 2, mid, icon_sc(5), 180.0, p.text),
            MenuAct::Tray(id) => {
                let icon = tray::bar_idx().get((id - 1) as usize).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| x.icon)));
                if let Some(icon) = icon.filter(|i| !i.is_null()) {
                    let size = sc(16);
                    DrawIconEx(dc, (r.left + r.right - size) / 2, mid - size / 2, icon, size, size, 0, null_mut(), DI_NORMAL);
                }
            }
            MenuAct::Bell => {
                draw_vec_icon(dc, VecIcon::Bell, (r.left + r.right) / 2, mid, sc(16), p.text);
                let notes = mac::bell_notes();
                if notes > 0 {
                    line(dc, &notes.to_string(), RECT { left: (r.left + r.right) / 2 + sc(7), right: r.right + sc(6), top: 0, bottom: cr.bottom }, p.dim, 11, 600, DT_LEFT);
                }
            }
            MenuAct::Lang => paint_language(dc, RECT { left: r.left, top: 0, right: r.right, bottom: cr.bottom }, p.text),
            MenuAct::Wifi => net_icon_fit(dc, (r.left + r.right) / 2, mid, sc(15)),
            MenuAct::Vol => {
                let (vol, muted) = VOL.get();
                draw_vec_icon(dc, speaker_icon(vol, muted), r.left + sc(12), mid, sc(17), if muted { BAD } else { p.text });
                line(dc, &label, RECT { left: r.left + sc(24), right: r.right, top: 0, bottom: cr.bottom }, p.dim, 12, 400, DT_LEFT);
            }
            MenuAct::Bat => {
                let (pct, ac) = BAT.get();
                let col = if pct < 0 { p.dim } else if ac { GOOD } else if pct <= 15 { BAD } else { p.text };
                draw_battery(dc, r.left + sc(15), mid, sc(24), sc(12), pct.max(0), ac, col, mix(p.bg, p.hover, 0.45));
                line(dc, &label, RECT { left: r.left + sc(30), right: r.right, top: 0, bottom: cr.bottom }, p.dim, 12, 400, DT_LEFT);
            }
            MenuAct::Clock => line(dc, &label, RECT { left: r.left + sc(6), right: r.right, top: 0, bottom: cr.bottom }, p.text, 13, 500, DT_LEFT),
            _ => {
                let bold = act == MenuAct::App;
                line(dc, &label, RECT { left: r.left + sc(6), right: r.right - sc(6), top: 0, bottom: cr.bottom }, p.text, 13, if bold { 700 } else { 400 }, DT_LEFT);
            }
        }
    }
    EndPaint(hwnd, &ps);
}

unsafe fn menu_click(hwnd: HWND, x: i32, y: i32, left: bool) {
    let _perf = crate::perf::span(winrust_common::perf::Surface::Bar);
    // fresh rects at click time, never the last paint's (see menu_layout)
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let dc = CreateCompatibleDC(null_mut());
    let cells = menu_layout(dc, cr);
    DeleteDC(dc);
    let hit = cells.into_iter().find(|(r, _, _)| contains(*r, x, y));
    liquid::note(&format!("menu click {x},{y} left {left} -> {:?}", hit.as_ref().map(|(r, a, _)| (*a, r.left, r.right))));
    match hit.map(|(r, a, _)| (r, a)) {
        Some((_, MenuAct::App)) if left => {
            let fg = GetForegroundWindow();
            if !fg.is_null() {
                bring(fg);
            }
        }
        Some((_, MenuAct::Mission)) if left => toggle_mission(),
        Some((_, MenuAct::Launchpad)) if left => toggle_launchpad(),
        Some((_, MenuAct::Spotlight)) if left => toggle_spotlight(),
        Some((_, MenuAct::Stage)) if left => toggle_stage(),
        Some((_, MenuAct::Tray(0))) => {
            if left {
                fly_toggle();
            } else {
                choose_shown();
            }
        }
        Some((_, MenuAct::Tray(id))) => {
            let ti = tray::bar_idx().get((id - 1) as usize).and_then(|&i| TAPPS.with_borrow(|t| t.get(i).map(|x| (x.hwnd, x.uid, x.cb, x.ver))));
            ti.into_iter().for_each(|ti| tray_click(ti, left));
        }
        // panels opened from the menu bar drop from under it, not from
        // the dock at the bottom of the screen
        Some((_, MenuAct::Bell)) if left => {
            fly::toggle(fly::Kind::Cal);
            fly::move_to_bar(fly::Kind::Cal, hwnd, true);
        }
        // the language cell switches the layout itself (right click goes
        // back); the picker menu anchors at the bar's language cell,
        // which the shelf does not have, so it cannot open from here
        Some((_, MenuAct::Lang)) => next_lang(BAR.load(Relaxed) as HWND, !left),
        Some((_, MenuAct::Wifi | MenuAct::Vol | MenuAct::Bat)) if left => {
            fly::toggle(fly::Kind::Quick);
            fly::move_to_bar(fly::Kind::Quick, hwnd, true);
        }
        Some((r, MenuAct::Clock)) => {
            if left {
                fly::toggle(fly::Kind::Cal);
                fly::move_to_bar(fly::Kind::Cal, hwnd, true);
            } else {
                clock_menu((r.left + r.right) / 2);
                fly::move_menu((r.left + r.right) / 2, hwnd, true);
            }
        }
        _ => {}
    }
}

// ---------- Stage Manager ----------

pub(super) unsafe fn toggle_stage() {
    if !cfg().macos_stage_manager || FULLSCREEN.load(Relaxed) {
        return;
    }
    sync(&cfg());
    UI.with_borrow_mut(|ui| {
        ui.stage_forced = !ui.stage_forced;
        if ui.stage_forced && !ui.stage.is_null() {
            stage_refresh(ui);
            ShowWindow(ui.stage, SW_SHOWNOACTIVATE);
            InvalidateRect(ui.stage, null(), 0);
        }
    });
}

/// Groups from the bar's own buttons (already grouped by app): every app but the one
/// in front, first eight. The strip never moves or resizes the user's windows; it is
/// a switcher, clicking a group brings that app's windows forward.
unsafe fn stage_groups() -> Vec<(String, Vec<HWND>)> {
    let fg = GetForegroundWindow();
    let mut out: Vec<(String, Vec<HWND>)> = Vec::new();
    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().enumerate().skip(1) {
            if b.wins.is_empty() || b.wins.contains(&fg) || out.len() >= 8 {
                continue;
            }
            let name = mac::label(i as i32);
            out.push((if name.is_empty() { win_title(b.wins[0]) } else { name }, b.wins.clone()));
        }
    });
    out
}

unsafe fn stage_refresh(ui: &mut Ui) {
    if ui.stage.is_null() {
        return;
    }
    // signature from window handles only: names (version-info reads) are resolved
    // once per actual change, not on every 200 ms watch tick
    let fg = GetForegroundWindow();
    let sig = BTNS.with_borrow(|btns| {
        btns.iter()
            .skip(1)
            .filter(|b| !b.wins.is_empty() && !b.wins.contains(&fg))
            .take(8)
            .map(|b| b.wins.iter().map(|w| (*w as usize).to_string()).collect::<Vec<_>>().join(","))
            .collect::<Vec<_>>()
            .join("|")
    });
    if sig == ui.stage_sig {
        return;
    }
    let groups = stage_groups();
    ui.stage_sig = sig;
    thumbs::unregister(ui.stage, &mut ui.group_ids);
    let mut cr: RECT = zeroed();
    GetClientRect(ui.stage, &mut cr);
    let card_h = sc(104);
    ui.group_rects = (0..groups.len())
        .map(|i| RECT { left: sc(10), top: sc(10) + i as i32 * (card_h + sc(10)), right: cr.right - sc(10), bottom: sc(10) + i as i32 * (card_h + sc(10)) + card_h })
        .filter(|r| r.bottom <= cr.bottom - sc(6))
        .collect();
    let wins: Vec<HWND> = groups.iter().take(ui.group_rects.len()).map(|(_, w)| w[0]).collect();
    ui.group_ids = thumbs::register(ui.stage, &wins, &ui.group_rects);
    ui.groups = groups;
    InvalidateRect(ui.stage, null(), 0);
}

/// The strip's 200 ms watch, only while Stage Manager is on: show at the left edge or
/// while forced, hide when the pointer leaves, refresh when the front app changes.
unsafe fn stage_tick(hwnd: HWND) {
    if FULLSCREEN.load(Relaxed) {
        ShowWindow(hwnd, SW_HIDE);
        return;
    }
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mut wr: RECT = zeroed();
    GetWindowRect(hwnd, &mut wr);
    let over = pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom;
    UI.with_borrow_mut(|ui| {
        if over || pt.x <= sc(4) || ui.stage_forced {
            stage_refresh(ui);
            if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        } else if IsWindowVisible(hwnd) != 0 {
            ui.stage_forced = false;
            ShowWindow(hwnd, SW_HIDE);
        }
    });
}

unsafe fn paint_stage(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    fill(dc, cr, mix(p.bg, p.hover, 0.40), 0);
    UI.with_borrow(|ui| {
        for (i, (name, wins)) in ui.groups.iter().enumerate() {
            let Some(r) = ui.group_rects.get(i) else { break };
            glass_card(dc, *r, sc(14));
            let ic = icon_of(wins[0]);
            if !ic.is_null() {
                DrawIconEx(dc, r.left + sc(8), r.top + sc(6), ic, sc(18), sc(18), 0, null_mut(), DI_NORMAL);
            }
            line(dc, name, RECT { left: r.left + sc(32), top: r.top + sc(4), right: r.right - sc(8), bottom: r.top + sc(28) }, p.text, 12, 600, DT_LEFT);
            if wins.len() > 1 {
                line(dc, &format!("+{}", wins.len() - 1), RECT { left: r.right - sc(34), top: r.bottom - sc(24), right: r.right - sc(8), bottom: r.bottom - sc(4) }, p.dim, 11, 600, DT_RIGHT);
            }
        }
        if ui.groups.is_empty() {
            line(dc, no_results_text(), RECT { left: sc(12), top: sc(12), right: cr.right - sc(12), bottom: sc(40) }, p.dim, 12, 400, DT_LEFT);
        }
    });
    EndPaint(hwnd, &ps);
}

unsafe fn stage_click(x: i32, y: i32) {
    let wins = UI.with_borrow(|ui| {
        ui.group_rects
            .iter()
            .position(|r| contains(*r, x, y))
            .and_then(|i| ui.groups.get(i).map(|(_, w)| w.clone()))
    });
    if let Some(wins) = wins {
        for w in wins.iter().rev() {
            bring(*w);
        }
        UI.with_borrow_mut(|ui| {
            ui.stage_forced = false;
            ui.stage_sig.clear();
        });
    }
}

// ---------- Mission Control ----------

pub(super) unsafe fn toggle_mission() {
    if overlay_open(Kind::Mission) {
        close_overlay(true);
        return;
    }
    if !surface_on(&cfg(), Kind::Mission) || FULLSCREEN.load(Relaxed) {
        return;
    }
    let mon = monitor_at_cursor();
    let hwnd = open_overlay(Kind::Mission, mon);
    if hwnd.is_null() {
        return;
    }
    let mut wins: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut wins as *mut _ as LPARAM);
    wins.retain(|&w| w != hwnd);
    let area = winrust_common::personal::Rect::new(sc(48), sc(64), mon[2] - mon[0] - sc(96), mon[3] - mon[1] - sc(128));
    let rects: Vec<RECT> = winrust_common::personal::mission_control_grid(wins.len(), area, sc(18))
        .into_iter()
        .map(|r| RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h })
        .collect();
    let ids = thumbs::register(hwnd, &wins, &rects);
    let win_icons: Vec<HICON> = wins
        .iter()
        .map(|&w| {
            let ic = icon_of(w);
            if ic.is_null() { null_mut() } else { CopyIcon(ic) }
        })
        .collect();
    UI.with_borrow_mut(|ui| {
        ui.wins = wins;
        ui.win_icons = win_icons;
        ui.rects = rects;
        ui.ids = ids;
    });
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn paint_mission(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    backdrop(dc, cr);
    let p = pal();
    line(dc, "Mission Control", RECT { left: sc(48), top: sc(14), right: cr.right - sc(48), bottom: sc(52) }, p.text, 22, 700, DT_LEFT);
    UI.with_borrow(|ui| {
        if ui.wins.is_empty() {
            line(dc, no_results_text(), RECT { left: sc(48), top: sc(80), right: cr.right - sc(48), bottom: sc(116) }, p.dim, 15, 400, DT_LEFT);
        }
        for (i, (&w, r)) in ui.wins.iter().zip(&ui.rects).enumerate() {
            let on = ui.hover == Some(i) || ui.sel == i;
            if on {
                fill(dc, RECT { left: r.left - sc(3), top: r.top - sc(3), right: r.right + sc(3), bottom: r.bottom + sc(3) }, p.accent, sc(16));
            }
            glass_card(dc, *r, sc(14));
            let ic = ui.win_icons.get(i).copied().unwrap_or(null_mut());
            if !ic.is_null() {
                DrawIconEx(dc, r.left + sc(10), r.top + sc(7), ic, sc(18), sc(18), 0, null_mut(), DI_NORMAL);
            }
            line(dc, &win_title(w), RECT { left: r.left + sc(34), top: r.top + sc(4), right: r.right - sc(10), bottom: r.top + sc(30) }, p.text, 13, 600, DT_LEFT);
        }
    });
    EndPaint(hwnd, &ps);
}

// ---------- Launchpad ----------

const LP_COLS: usize = 7;
const LP_ROWS: usize = 5;

pub(super) unsafe fn toggle_launchpad() {
    if overlay_open(Kind::Launchpad) {
        close_overlay(true);
        return;
    }
    if !surface_on(&cfg(), Kind::Launchpad) || FULLSCREEN.load(Relaxed) {
        return;
    }
    let mon = monitor_at_cursor();
    let hwnd = open_overlay(Kind::Launchpad, mon);
    if hwnd.is_null() {
        return;
    }
    UI.with_borrow_mut(|ui| ui.apps = fly::ranked_apps("", 700));
    SetTimer(hwnd, 1, 600, None); // icons land in the background; repaint as they arrive
    InvalidateRect(hwnd, null(), 0);
}

fn lp_cell(cr: RECT, index_in_page: usize) -> RECT {
    let (col, row) = winrust_common::personal::launchpad_cell(index_in_page, LP_COLS);
    let (gw, gh) = (cr.right - sc(160), cr.bottom - sc(220));
    let (cw, ch) = (gw / LP_COLS as i32, gh / LP_ROWS as i32);
    RECT {
        left: sc(80) + col as i32 * cw,
        top: sc(110) + row as i32 * ch,
        right: sc(80) + (col as i32 + 1) * cw,
        bottom: sc(110) + (row as i32 + 1) * ch,
    }
}

unsafe fn paint_launchpad(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    // double-buffered: the whole screen repainting straight to the window
    // (backdrop, then 35 icons, on every hover change and icon timer tick)
    // flickered and tore; draw off-screen and blit once
    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, cr.right.max(1), cr.bottom.max(1));
    let old_bmp = SelectObject(dc, bmp);
    backdrop(dc, cr);
    let p = pal();
    UI.with_borrow(|ui| {
        // search field, centred like the Mac's
        let field = RECT { left: cr.right / 2 - sc(170), top: sc(34), right: cr.right / 2 + sc(170), bottom: sc(74) };
        glass_card(dc, field, sc(20));
        mac::magnifier_pub(dc, field.left + sc(24), (field.top + field.bottom) / 2, sc(15), p.dim);
        let shown = if ui.query.is_empty() { search_text().to_string() } else { format!("{}|", ui.query) };
        line(dc, &shown, RECT { left: field.left + sc(44), top: field.top, right: field.right - sc(14), bottom: field.bottom }, if ui.query.is_empty() { p.dim } else { p.text }, 15, 400, DT_LEFT);
        let per_page = LP_COLS * LP_ROWS;
        let pages = winrust_common::personal::launchpad_pages(ui.apps.len(), per_page);
        let page = ui.page.min(pages.saturating_sub(1));
        for (slot, i) in winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page).into_iter().enumerate() {
            let (name, path, _) = &ui.apps[i];
            let r = lp_cell(cr, slot);
            if ui.hover == Some(i) || ui.sel == i {
                fill(dc, RECT { left: r.left + sc(6), top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, mix(p.bg, p.text, 0.14), sc(18));
            }
            let (cx, cy) = ((r.left + r.right) / 2, r.top + (r.bottom - r.top) / 2 - sc(16));
            let ic = fly::app_icon(path, sc(72));
            if ic.is_null() {
                placeholder(dc, cx, cy, sc(64), name);
            } else {
                mac::draw_icon(dc, ic, (cx - sc(32)) as f32, (cy - sc(32)) as f32, sc(64) as f32, 0.0);
            }
            line(dc, name, RECT { left: r.left + sc(4), top: cy + sc(38), right: r.right - sc(4), bottom: cy + sc(62) }, p.text, 13, 500, DT_CENTER);
        }
        if ui.apps.is_empty() {
            line(dc, no_results_text(), RECT { left: sc(80), top: sc(140), right: cr.right - sc(80), bottom: sc(180) }, p.dim, 15, 400, DT_CENTER);
        }
        // icons land in the background; once the page is fully dressed, stop repainting
        let dressed = winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page)
            .into_iter()
            .all(|i| !fly::app_icon(&ui.apps[i].1, sc(72)).is_null());
        if dressed && !ui.apps.is_empty() {
            KillTimer(hwnd, 1);
        }
        // page dots
        if pages > 1 {
            let total = pages as i32 * sc(18);
            for i in 0..pages {
                let cx = cr.right / 2 - total / 2 + i as i32 * sc(18) + sc(9);
                let cy = cr.bottom - sc(42);
                let d = if i == page { sc(9) } else { sc(7) };
                fill(dc, RECT { left: cx - d / 2, top: cy - d / 2, right: cx + d / 2, bottom: cy + d / 2 }, if i == page { p.text } else { p.dim }, d);
            }
        }
    });
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe fn launchpad_pick(index: usize) {
    let app = UI.with_borrow(|ui| ui.apps.get(index).cloned());
    if let Some((name, path, store)) = app {
        close_overlay(false);
        fly::launch_ranked(&name, &path, store);
    }
}

// ---------- Spotlight ----------

pub(super) unsafe fn toggle_spotlight() {
    if overlay_open(Kind::Spotlight) {
        close_overlay(true);
        return;
    }
    if !surface_on(&cfg(), Kind::Spotlight) || FULLSCREEN.load(Relaxed) {
        return;
    }
    let mon = monitor_at_cursor();
    let w = sc(640).min(mon[2] - mon[0] - sc(32));
    let x = mon[0] + (mon[2] - mon[0] - w) / 2;
    let h = sc(76 + 9 * 44 + 12).min(mon[3] - mon[1] - sc(32));
    let y = (mon[1] + (mon[3] - mon[1]) / 5).min(mon[3] - h - sc(16)).max(mon[1] + sc(8));
    let hwnd = open_overlay(Kind::Spotlight, [x, y, x + w, y + h]);
    if hwnd.is_null() {
        return;
    }
    SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(24), sc(24)), 1);
    spotlight_rebuild();
    SetTimer(hwnd, 1, 600, None);
    InvalidateRect(hwnd, null(), 0);
}

/// Results: apps by Start's own ranking, then open windows whose title matches.
/// An empty query shows the catalogue head and the front windows, like the Mac's
/// recent items — from real data, never invented.
unsafe fn spotlight_rebuild() {
    let query = UI.with_borrow(|ui| ui.query.clone());
    let mut results: Vec<Spot> = fly::ranked_apps(&query, 6).into_iter().map(|(n, p, s)| Spot::App(n, p, s)).collect();
    let mut wins: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut wins as *mut _ as LPARAM);
    let overlay = UI.with_borrow(|ui| ui.overlay);
    let mut scored: Vec<(i32, HWND, String)> = wins
        .into_iter()
        .filter(|&w| w != overlay)
        .filter_map(|w| {
            let title = win_title(w);
            if query.trim().is_empty() {
                Some((0, w, title))
            } else {
                winrust_common::personal::fuzzy_score(&query, &title).map(|s| (s, w, title))
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    results.extend(scored.into_iter().take(3).map(|(_, w, t)| Spot::Window(w, t)));
    UI.with_borrow_mut(|ui| {
        ui.results = results;
        ui.sel = 0;
        ui.hover = None;
    });
}

unsafe fn paint_spotlight(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    glass_card(dc, cr, sc(24));
    UI.with_borrow(|ui| {
        mac::magnifier_pub(dc, sc(34), sc(34), sc(20), p.dim);
        let shown = if ui.query.is_empty() { search_text().to_string() } else { format!("{}|", ui.query) };
        line(dc, &shown, RECT { left: sc(58), top: sc(8), right: cr.right - sc(20), bottom: sc(60) }, if ui.query.is_empty() { p.dim } else { p.text }, 21, 400, DT_LEFT);
        fill(dc, RECT { left: sc(18), right: cr.right - sc(18), top: sc(66), bottom: sc(67) }, mix(p.bg, p.text, 0.20), 0);
        if ui.results.is_empty() {
            line(dc, no_results_text(), RECT { left: sc(24), top: sc(84), right: cr.right - sc(24), bottom: sc(120) }, p.dim, 14, 400, DT_LEFT);
        }
        for (i, item) in ui.results.iter().enumerate() {
            let r = RECT { left: sc(10), top: sc(76) + i as i32 * sc(44), right: cr.right - sc(10), bottom: sc(76) + (i as i32 + 1) * sc(44) };
            if ui.sel == i || ui.hover == Some(i) {
                fill(dc, r, mix(p.accent, p.bg, 0.55), sc(12));
            }
            let (name, sub) = match item {
                Spot::App(name, path, _) => {
                    let ic = fly::app_icon(path, sc(40));
                    if ic.is_null() {
                        placeholder(dc, r.left + sc(28), (r.top + r.bottom) / 2, sc(30), name);
                    } else {
                        mac::draw_icon(dc, ic, (r.left + sc(12)) as f32, (r.top + sc(6)) as f32, sc(32) as f32, 0.0);
                    }
                    (name.clone(), t!("Приложение", "Application", ja: "アプリケーション", pt: "Aplicativo", zh: "应用程序", cs: "Aplikace", es: "Aplicación", de: "Programm", fr: "Application", tr: "Uygulama", tw: "應用程式", ko: "응용 프로그램"))
                }
                Spot::Window(w, title) => {
                    let ic = icon_of(*w);
                    if !ic.is_null() {
                        DrawIconEx(dc, r.left + sc(12), r.top + sc(6), ic, sc(32), sc(32), 0, null_mut(), DI_NORMAL);
                    }
                    (title.clone(), t!("Окно", "Window", ja: "ウィンドウ", pt: "Janela", zh: "窗口", cs: "Okno", es: "Ventana", de: "Fenster", fr: "Fenêtre", tr: "Pencere", tw: "視窗", ko: "창"))
                }
            };
            line(dc, &name, RECT { left: r.left + sc(56), top: r.top + sc(3), right: r.right - sc(120), bottom: r.top + sc(26) }, p.text, 14, 500, DT_LEFT);
            line(dc, sub, RECT { left: r.right - sc(116), top: r.top + sc(10), right: r.right - sc(14), bottom: r.bottom - sc(6) }, p.dim, 11, 400, DT_RIGHT);
        }
    });
    EndPaint(hwnd, &ps);
}

unsafe fn spotlight_pick(index: usize) {
    enum Pick {
        App(String, Vec<u16>, bool),
        Window(HWND),
    }
    let pick = UI.with_borrow(|ui| match ui.results.get(index) {
        Some(Spot::App(n, p, s)) => Some(Pick::App(n.clone(), p.clone(), *s)),
        Some(Spot::Window(w, _)) => Some(Pick::Window(*w)),
        None => None,
    });
    match pick {
        Some(Pick::App(name, path, store)) => {
            close_overlay(false);
            fly::launch_ranked(&name, &path, store);
        }
        Some(Pick::Window(w)) => {
            close_overlay(false);
            bring(w);
        }
        None => {}
    }
}

// ---------- dock stacks ----------

pub(super) unsafe fn toggle_stack(_index: usize, folder: PathBuf, cx: i32) {
    if overlay_open(Kind::Stack) {
        let same = UI.with_borrow(|ui| ui.stack_folder == folder);
        close_overlay(true);
        if same {
            return;
        }
    }
    if FULLSCREEN.load(Relaxed) {
        return;
    }
    let mut files: Vec<(String, PathBuf, std::time::SystemTime)> = std::fs::read_dir(&folder)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| {
                    let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    (e.file_name().to_string_lossy().into_owned(), e.path(), modified)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| b.2.cmp(&a.2)); // newest first, like a Mac stack
    files.truncate(48);
    let files: Vec<(String, PathBuf)> = files.into_iter().map(|(n, p, _)| (n, p)).collect();
    // Tepi dock groups: the Settings view choice drives the shared
    // group_layout model; grid keeps the classic 6-column stack.
    let list = i18n::style::data_file("personal.txt")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case("dock-group-view=list")));
    let (w, h) = if list {
        let lay = winrust_common::dock_groups::group_layout(
            winrust_common::dock_groups::GroupView::List, files.len().min(12), sc(360), sc(44), 0, sc(12), 1, 12);
        (lay.w, lay.h + sc(52))
    } else {
        let cols = 6i32;
        let rows = ((files.len() as i32 + cols - 1) / cols).clamp(1, 8);
        (cols * sc(104) + sc(24), rows * sc(108) + sc(76))
    };
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let x = (cx - w / 2).clamp(sc(8), (sw - w - sc(8)).max(sc(8)));
    let y = (bar_top() - mac::grow_px() - h - sc(14)).max(sc(8));
    let hwnd = open_overlay(Kind::Stack, [x, y, x + w, y + h]);
    if hwnd.is_null() {
        return;
    }
    SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(24), sc(24)), 1);
    let file_icons: Vec<HICON> = files
        .iter()
        .map(|(_, path)| if path.is_dir() { null_mut() } else { item_icon(&path.to_string_lossy(), sc(48)) })
        .collect();
    UI.with_borrow_mut(|ui| {
        ui.stack_list = list;
        ui.stack_folder = folder;
        ui.files = files;
        ui.file_icons = file_icons;
    });
    InvalidateRect(hwnd, null(), 0);
}

fn stack_cell(index: usize) -> RECT {
    if UI.with_borrow(|ui| ui.stack_list) {
        let (col, row) = winrust_common::dock_groups::cell_of(
            winrust_common::dock_groups::GroupView::List, index, 1);
        let _ = col;
        return RECT {
            left: sc(12),
            top: sc(52) + row as i32 * sc(44),
            right: sc(372),
            bottom: sc(52) + (row as i32 + 1) * sc(44),
        };
    }
    let (col, row) = ((index % 6) as i32, (index / 6) as i32);
    RECT {
        left: sc(12) + col * sc(104),
        top: sc(52) + row * sc(108),
        right: sc(12) + (col + 1) * sc(104),
        bottom: sc(52) + (row + 1) * sc(108),
    }
}

unsafe fn paint_stack(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    glass_card(dc, cr, sc(24));
    UI.with_borrow(|ui| {
        let title = ui
            .stack_folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| ui.stack_folder.to_string_lossy().into_owned());
        mac::folder_mark(dc, sc(30) as f32, sc(26) as f32, sc(22) as f32, rgb(96, 165, 250));
        line(dc, &title, RECT { left: sc(52), top: sc(8), right: cr.right - sc(150), bottom: sc(44) }, p.text, 15, 700, DT_LEFT);
        line(
            dc,
            t!("Открыть папку", "Open folder", ja: "フォルダーを開く", pt: "Abrir pasta", zh: "打开文件夹", cs: "Otevřít složku", es: "Abrir carpeta", de: "Ordner öffnen", fr: "Ouvrir le dossier", tr: "Klasörü aç", tw: "開啟資料夾", ko: "폴더 열기"),
            RECT { left: cr.right - sc(146), top: sc(8), right: cr.right - sc(16), bottom: sc(44) },
            p.accent,
            13,
            600,
            DT_RIGHT,
        );
        if ui.files.is_empty() {
            line(
                dc,
                t!("Папка пуста", "This folder is empty", ja: "フォルダーは空です", pt: "Esta pasta está vazia", zh: "此文件夹为空", cs: "Složka je prázdná", es: "Esta carpeta está vacía", de: "Dieser Ordner ist leer", fr: "Ce dossier est vide", tr: "Bu klasör boş", tw: "此資料夾為空", ko: "폴더가 비어 있습니다"),
                RECT { left: sc(20), top: sc(64), right: cr.right - sc(20), bottom: sc(100) },
                p.dim,
                14,
                400,
                DT_LEFT,
            );
        }
        for (i, (name, path)) in ui.files.iter().enumerate() {
            let r = stack_cell(i);
            if ui.hover == Some(i) || ui.sel == i {
                fill(dc, RECT { left: r.left + sc(4), top: r.top + sc(2), right: r.right - sc(4), bottom: r.bottom - sc(2) }, mix(p.bg, p.text, 0.14), sc(14));
            }
            if ui.stack_list {
                if path.is_dir() {
                    mac::folder_mark(dc, (r.left + sc(24)) as f32, ((r.top + r.bottom) / 2) as f32, sc(30) as f32, rgb(96, 165, 250));
                } else {
                    let ic = ui.file_icons.get(i).copied().unwrap_or(null_mut());
                    if ic.is_null() {
                        placeholder(dc, r.left + sc(24), (r.top + r.bottom) / 2, sc(30), name);
                    } else {
                        mac::draw_icon(dc, ic, (r.left + sc(8)) as f32, (r.top + sc(6)) as f32, sc(32) as f32, 0.0);
                    }
                }
                line(dc, name, RECT { left: r.left + sc(52), top: r.top + sc(10), right: r.right - sc(8), bottom: r.bottom - sc(8) }, p.text, 13, 400, DT_LEFT);
                continue;
            }
            let cx = (r.left + r.right) / 2;
            if path.is_dir() {
                mac::folder_mark(dc, cx as f32, (r.top + sc(34)) as f32, sc(44) as f32, rgb(96, 165, 250));
            } else {
                let ic = ui.file_icons.get(i).copied().unwrap_or(null_mut());
                if ic.is_null() {
                    placeholder(dc, cx, r.top + sc(34), sc(44), name);
                } else {
                    mac::draw_icon(dc, ic, (cx - sc(24)) as f32, (r.top + sc(10)) as f32, sc(48) as f32, 0.0);
                }
            }
            line(dc, name, RECT { left: r.left + sc(4), top: r.top + sc(64), right: r.right - sc(4), bottom: r.top + sc(88) }, p.text, 11, 400, DT_CENTER);
        }
    });
    EndPaint(hwnd, &ps);
}

// ---------- genie ----------

/// The genie minimise: a glass card with the window's icon and title shrinks into its
/// dock button over ~360 ms. Cosmetic only — the caller minimises the real window
/// right after, focus is never taken, and the card is click-through.
pub(super) unsafe fn genie(w: HWND) {
    if !cfg().macos_genie || FULLSCREEN.load(Relaxed) || !mac_dock() || IsIconic(w) != 0 {
        return;
    }
    let mut from: RECT = zeroed();
    if GetWindowRect(w, &mut from) == 0 {
        return;
    }
    let l = bar_layout(BAR.load(Relaxed) as HWND);
    let index = BTNS.with_borrow(|b| b.iter().position(|b| b.wins.contains(&w)));
    let cx = match index {
        Some(i) => bar_x_w().0 + l.btn_pos(i as i32) + l.btn_width(i as i32) / 2,
        None => bar_x_w().0 + bar_x_w().1 / 2,
    };
    let icon = icon_of(w);
    let icon = if icon.is_null() { null_mut() } else { CopyIcon(icon) };
    UI.with_borrow_mut(|ui| {
        destroy_genie(ui);
        ui.genie = Some(Genie { from, to: (cx as f32, bar_top() as f32), t0: now_ms(), icon, title: win_title(w) });
        ui.genie_hwnd = make(Kind::Genie, from.left, from.top, from.right - from.left, from.bottom - from.top, false);
        if !ui.genie_hwnd.is_null() {
            SetLayeredWindowAttributes(ui.genie_hwnd, 0, 215, LWA_ALPHA);
            SetTimer(ui.genie_hwnd, 1, 16, None);
            ShowWindow(ui.genie_hwnd, SW_SHOWNOACTIVATE);
        }
    });
}

unsafe fn genie_tick(hwnd: HWND) {
    let done = UI.with_borrow_mut(|ui| {
        let Some(g) = &ui.genie else { return true };
        let t = now_ms().saturating_sub(g.t0) as f32 / 360.0;
        if t >= 1.0 {
            return true;
        }
        let frame = winrust_common::personal::genie_frame(
            winrust_common::personal::Rect::new(g.from.left, g.from.top, g.from.right - g.from.left, g.from.bottom - g.from.top),
            g.to,
            t,
        );
        let w = frame.top_width.max(sc(24) as f32) as i32;
        let h = frame.height.max(sc(18) as f32) as i32;
        SetWindowPos(hwnd, HWND_TOPMOST, frame.x as i32 - w / 2, frame.y as i32, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        SetLayeredWindowAttributes(hwnd, 0, (215.0 * frame.alpha) as u8, LWA_ALPHA);
        InvalidateRect(hwnd, null(), 0);
        false
    });
    if done {
        UI.with_borrow_mut(|ui| destroy_genie(ui));
    }
}

unsafe fn paint_genie(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    glass_card(dc, cr, sc(14));
    UI.with_borrow(|ui| {
        if let Some(g) = &ui.genie {
            if !g.icon.is_null() {
                let s = sc(36).min(cr.bottom - sc(8)).max(sc(12));
                DrawIconEx(dc, sc(12), (cr.bottom - s) / 2, g.icon, s, s, 0, null_mut(), DI_NORMAL);
            }
            line(dc, &g.title, RECT { left: sc(56), top: 0, right: cr.right - sc(12), bottom: cr.bottom }, p.text, 13, 600, DT_LEFT);
        }
    });
    EndPaint(hwnd, &ps);
}

// ---------- window procedure ----------

unsafe fn overlay_hover(kind: Kind, hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    UI.with_borrow(|ui| match kind {
        Kind::Mission => ui.rects.iter().position(|r| contains(*r, x, y)),
        Kind::Launchpad => {
            let per_page = LP_COLS * LP_ROWS;
            let page = ui.page.min(winrust_common::personal::launchpad_pages(ui.apps.len(), per_page).saturating_sub(1));
            winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page)
                .into_iter()
                .enumerate()
                .find(|(slot, _)| contains(lp_cell(cr, *slot), x, y))
                .map(|(_, i)| i)
        }
        Kind::Spotlight => (0..ui.results.len()).find(|&i| {
            contains(RECT { left: sc(10), top: sc(76) + i as i32 * sc(44), right: cr.right - sc(10), bottom: sc(76) + (i as i32 + 1) * sc(44) }, x, y)
        }),
        Kind::Stack => (0..ui.files.len()).find(|&i| contains(stack_cell(i), x, y)),
        _ => None,
    })
}

unsafe fn overlay_pick(kind: Kind, index: usize) {
    match kind {
        Kind::Mission => {
            let w = UI.with_borrow(|ui| ui.wins.get(index).copied());
            if let Some(w) = w {
                close_overlay(false);
                bring(w);
            }
        }
        Kind::Launchpad => launchpad_pick(index),
        Kind::Spotlight => spotlight_pick(index),
        Kind::Stack => {
            let path = UI.with_borrow(|ui| ui.files.get(index).map(|(_, p)| p.clone()));
            if let Some(path) = path {
                close_overlay(false);
                open(&wide(&path.to_string_lossy()));
            }
        }
        _ => {}
    }
}

unsafe fn overlay_key(kind: Kind, hwnd: HWND, vk: u16) {
    let count = UI.with_borrow(|ui| match kind {
        Kind::Mission => ui.wins.len(),
        Kind::Launchpad => ui.apps.len(),
        Kind::Spotlight => ui.results.len(),
        Kind::Stack => ui.files.len(),
        _ => 0,
    });
    match vk {
        VK_ESCAPE => close_overlay(true),
        VK_RETURN => {
            let sel = UI.with_borrow(|ui| ui.hover.unwrap_or(ui.sel));
            if count > 0 {
                overlay_pick(kind, sel.min(count - 1));
            }
        }
        VK_BACK if matches!(kind, Kind::Launchpad | Kind::Spotlight) => {
            UI.with_borrow_mut(|ui| {
                ui.query.pop();
            });
            query_changed(kind, hwnd);
        }
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
            let step = match (kind, vk) {
                (Kind::Launchpad, VK_LEFT) => -1,
                (Kind::Launchpad, VK_RIGHT) => 1,
                (Kind::Launchpad, VK_UP) => -(LP_COLS as i32),
                (Kind::Launchpad, VK_DOWN) => LP_COLS as i32,
                (Kind::Stack, VK_LEFT) => -1,
                (Kind::Stack, VK_RIGHT) => 1,
                (Kind::Stack, VK_UP) => -6,
                (Kind::Stack, VK_DOWN) => 6,
                (_, VK_LEFT) | (_, VK_UP) => -1,
                _ => 1,
            };
            UI.with_borrow_mut(|ui| {
                if count > 0 {
                    ui.sel = (ui.sel as i32 + step).clamp(0, count as i32 - 1) as usize;
                    ui.hover = None;
                    if kind == Kind::Launchpad {
                        ui.page = ui.sel / (LP_COLS * LP_ROWS);
                    }
                }
            });
            InvalidateRect(hwnd, null(), 0);
        }
        VK_PRIOR | VK_NEXT if kind == Kind::Launchpad => {
            UI.with_borrow_mut(|ui| {
                let pages = winrust_common::personal::launchpad_pages(ui.apps.len(), LP_COLS * LP_ROWS);
                ui.page = if vk == VK_PRIOR { ui.page.saturating_sub(1) } else { (ui.page + 1).min(pages.saturating_sub(1)) };
                ui.sel = ui.page * LP_COLS * LP_ROWS;
                ui.hover = None;
            });
            InvalidateRect(hwnd, null(), 0);
        }
        _ => {}
    }
}

unsafe fn query_changed(kind: Kind, hwnd: HWND) {
    match kind {
        Kind::Launchpad => {
            let query = UI.with_borrow(|ui| ui.query.clone());
            UI.with_borrow_mut(|ui| {
                ui.apps = fly::ranked_apps(&query, 700);
                ui.page = 0;
                ui.sel = 0;
                ui.hover = None;
            });
        }
        Kind::Spotlight => spotlight_rebuild(),
        _ => {}
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(kind) = kind_of(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_PAINT => {
            match kind {
                Kind::Menu => paint_menu(hwnd),
                Kind::Mission => paint_mission(hwnd),
                Kind::Launchpad => paint_launchpad(hwnd),
                Kind::Spotlight => paint_spotlight(hwnd),
                Kind::Stage => paint_stage(hwnd),
                Kind::Stack => paint_stack(hwnd),
                Kind::Genie => paint_genie(hwnd),
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE if matches!(kind, Kind::Menu | Kind::Stage | Kind::Genie) => 3, // MA_NOACTIVATE
        WM_TIMER => {
            match kind {
                Kind::Menu => { menu_notch(hwnd); InvalidateRect(hwnd, null(), 0); }
                Kind::Stage => stage_tick(hwnd),
                Kind::Genie => genie_tick(hwnd),
                Kind::Launchpad | Kind::Spotlight => { InvalidateRect(hwnd, null(), 0); } // icons landing
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            let hit = overlay_hover(kind, hwnd, x, y);
            let changed = UI.with_borrow_mut(|ui| std::mem::replace(&mut ui.hover, hit) != hit);
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            match kind {
                Kind::Menu => menu_click(hwnd, x, y, true),
                Kind::Stage => stage_click(x, y),
                Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack => {
                    // the stack's "Open folder" corner
                    if kind == Kind::Stack && y < sc(48) && x > {
                        let mut cr: RECT = zeroed();
                        GetClientRect(hwnd, &mut cr);
                        cr.right - sc(150)
                    } {
                        let folder = UI.with_borrow(|ui| ui.stack_folder.clone());
                        close_overlay(false);
                        open(&wide(&folder.to_string_lossy()));
                        return 0;
                    }
                    match overlay_hover(kind, hwnd, x, y) {
                        Some(i) => overlay_pick(kind, i),
                        None if matches!(kind, Kind::Mission | Kind::Launchpad) => close_overlay(true),
                        None => {}
                    }
                }
                Kind::Genie => {}
            }
            0
        }
        WM_RBUTTONUP if kind == Kind::Menu => {
            menu_click(hwnd, x, y, false); // tray icons keep their own menus up here too
            0
        }
        WM_RBUTTONUP if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            close_overlay(true);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16;
            match kind {
                Kind::Launchpad => {
                    UI.with_borrow_mut(|ui| {
                        let pages = winrust_common::personal::launchpad_pages(ui.apps.len(), LP_COLS * LP_ROWS);
                        ui.page = if delta > 0 { ui.page.saturating_sub(1) } else { (ui.page + 1).min(pages.saturating_sub(1)) };
                        ui.hover = None;
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                Kind::Spotlight => {
                    UI.with_borrow_mut(|ui| {
                        if !ui.results.is_empty() {
                            let step = if delta > 0 { -1 } else { 1 };
                            ui.sel = (ui.sel as i32 + step).clamp(0, ui.results.len() as i32 - 1) as usize;
                        }
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            overlay_key(kind, hwnd, wp as u16);
            0
        }
        WM_CHAR if matches!(kind, Kind::Launchpad | Kind::Spotlight) => {
            if let Some(c) = char::from_u32(wp as u32) {
                if !c.is_control() {
                    UI.with_borrow_mut(|ui| {
                        if ui.query.chars().count() < 80 {
                            ui.query.push(c);
                        }
                    });
                    query_changed(kind, hwnd);
                }
            }
            0
        }
        WM_KILLFOCUS if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            // clicked away: close like Esc, without fighting for focus back
            let open = UI.with_borrow(|ui| ui.overlay == hwnd);
            if open {
                close_overlay(false);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_follow_their_own_switches_only() {
        // cfg all zero: no surface, no menu — in any style or type. This
        // is the Glass leak reversed: Style::Mac used to force them on.
        let off = PersonalConfig::from_text("");
        for kind in [Kind::Mission, Kind::Launchpad, Kind::Spotlight, Kind::Stage, Kind::Stack] {
            assert!(!surface_on(&off, kind), "cfg 0 opens nothing");
        }
        assert!(!want_menu(&off, false, false, false), "cfg 0 has no menu bar");
        let on = PersonalConfig::from_text("macos-stage-manager=1\n");
        assert!(surface_on(&on, Kind::Stage));
        let on = PersonalConfig::from_text("macos-mission-control=1\nmacos-launchpad=1\nmacos-spotlight=1\nmacos-menu-bar=1\n");
        assert!(surface_on(&on, Kind::Mission) && surface_on(&on, Kind::Launchpad) && surface_on(&on, Kind::Spotlight));
        assert!(want_menu(&on, false, false, false));
        // the menu still yields to a fullscreen app and to our own top/side bar
        assert!(!want_menu(&on, true, false, false));
        assert!(!want_menu(&on, false, true, false));
        assert!(!want_menu(&on, false, false, true));
        // each surface is its own switch: one on does not light the rest
        let one = PersonalConfig::from_text("macos-mission-control=1\n");
        assert!(surface_on(&one, Kind::Mission));
        assert!(!surface_on(&one, Kind::Launchpad) && !surface_on(&one, Kind::Spotlight) && !want_menu(&one, false, false, false));
    }

    #[test]
    fn stacks_live_on_type_a_only() {
        for (ty, want) in [("a", true), ("b", false), ("c", false)] {
            let cfg = PersonalConfig::from_text(&format!("macos-dock-stacks=1\ntaskbar-type={ty}\n"));
            assert_eq!(surface_on(&cfg, Kind::Stack), want, "stacks in type {ty}");
        }
    }

    #[test]
    fn menu_status_cells_are_complete() {
        // language + wifi + volume icon/percent + battery icon/percent
        let cells = menu_status_widths(36, Some(30), 30, 1);
        let acts: Vec<MenuAct> = cells.iter().map(|(a, _)| *a).collect();
        assert_eq!(acts, [MenuAct::Lang, MenuAct::Wifi, MenuAct::Vol, MenuAct::Bat]);
        assert!(cells.iter().all(|(_, w)| *w > 0));
        // percent cells carry slack past the measured text, so the
        // label is never ellipsised at its exact measured width
        assert!(cells[2].1 > 24 + 30 && cells[3].1 > 30 + 30);
        // the battery cell is always reserved (AC on a desktop); a
        // missing volume reading and language-off drop only their own
        let acts: Vec<MenuAct> = menu_status_widths(0, None, 18, 1).iter().map(|(a, _)| *a).collect();
        assert_eq!(acts, [MenuAct::Wifi, MenuAct::Bat]);
    }
}
