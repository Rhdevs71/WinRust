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
    // Mission/Launchpad/Spotlight double-buffer: `buf` is what reaches the
    // screen, `scene` caches the base frame without the hover/selection
    // highlight, so a hover change blits two cells instead of repainting
    // the whole monitor. Both bitmaps are freed on close: a closed
    // overlay holds no screen-sized bitmap (Fokus 1F poin 9/10).
    buf_dc: HDC,
    buf_bmp: HBITMAP,
    buf_old: HGDIOBJ,
    scene_dc: HDC,
    scene_bmp: HBITMAP,
    scene_old: HGDIOBJ,
    buf_w: i32,
    buf_h: i32,
    scene_dirty: bool,
    scene_pal: (u32, u32, u32, u32, u32),
    // when the overlay opened and how many transient focus steals it may
    // still shrug off (see killfocus_closes)
    opened_at: u64,
    refocus_left: u8,
    // the click that opened this overlay is still held (a dock stack
    // opens on button-down): its release is not a pick, and a focus
    // steal while it is held is not a click away
    opening_down: bool,
    // icon timer state: which cells still show a placeholder, and for how
    // many ticks that set has not changed (the timer then stops itself)
    icon_missing: Vec<usize>,
    icon_stale: u8,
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
        ui.icon_missing.clear();
        ui.icon_stale = 0;
        ui.refocus_left = 0;
        ui.opening_down = false;
        free_bufs(ui);
        out
    });
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
    if cancel && !prev.is_null() && IsWindow(prev) != 0 && IsWindowVisible(prev) != 0 {
        force_fg(prev);
    }
}

/// Creates an overlay window of `kind` on the cursor's monitor (or a given
/// rect), still hidden, remembering the foreground window to hand focus
/// back to. The caller fills in its data first and then calls
/// `show_overlay`: the first frame the user sees is already the real one
/// (catalogue cache, thumbnails registered), never a blank card that a
/// slow rebuild or a focus steal can close before it is ever painted —
/// that was Spotlight "not appearing" and Launchpad closing by itself.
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
        ui.scene_dirty = true;
        ui.opened_at = now_ms();
        ui.refocus_left = 3;
        ui.opening_down = GetAsyncKeyState(VK_LBUTTON as i32) < 0;
        ui.icon_missing.clear();
        ui.icon_stale = 0;
    });
    hwnd
}

/// Shows a filled overlay, takes focus and paints the first frame
/// synchronously, so it is on screen before anything can steal focus back.
unsafe fn show_overlay(hwnd: HWND) {
    ShowWindow(hwnd, SW_SHOW);
    force_fg(hwnd);
    SetFocus(hwnd);
    UpdateWindow(hwnd);
}

/// Whether a focus loss closes the overlay. A mouse button held down is
/// the user clicking away: close. A focus steal in the first moments
/// after opening with no button down is the previous app (or the shell)
/// reasserting itself before our first frame settled — Spotlight and
/// Launchpad used to vanish that way — so shrug off a few of those and
/// take focus back. After that, losing focus closes like Esc.
fn killfocus_closes(age_ms: u64, button_down: bool, refocus_left: u8, opening_held: bool) -> bool {
    if opening_held {
        return false; // the opening click itself, not a click away
    }
    if button_down {
        return true;
    }
    !(age_ms < 1500 && refocus_left > 0)
}

/// Rows of a dock stack that fit in `room` px above the dock, chrome
/// (header + padding) included. A full Downloads stack is 8 rows =
/// 940 px at scale 1, taller than an 864 px screen: uncapped, its top
/// clamped to the screen edge and its bottom covered the dock, so the
/// release of the very click that opened it landed on a stack cell,
/// picked that file and closed the stack at once ("force close").
fn stack_fit_rows(room: i32, chrome: i32, row_h: i32, max_rows: i32) -> i32 {
    if row_h <= 0 {
        return 1;
    }
    ((room - chrome) / row_h).clamp(1, max_rows.max(1))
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

fn grow(r: RECT, d: i32) -> RECT {
    RECT { left: r.left - d, top: r.top - d, right: r.right + d, bottom: r.bottom + d }
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

// ---------- overlay double-buffer + scene cache ----------
//
// Mission Control and Spotlight used to paint straight to the screen
// (backdrop, then cards/rows, fullscreen invalidate on every hover
// change) and flickered; Launchpad already double-buffered and did not.
// All three now share this: the base scene (no hover/selection
// highlight) is drawn once into `scene`, a paint copies only the dirty
// rect scene -> buf, draws the highlight cells that touch it, and blits
// only that rect to the screen. Hovering therefore repaints two cells,
// a still overlay repaints nothing, and no half-drawn frame is visible.

unsafe fn free_bufs(ui: &mut Ui) {
    for (dc, bmp, old) in [(ui.buf_dc, ui.buf_bmp, ui.buf_old), (ui.scene_dc, ui.scene_bmp, ui.scene_old)] {
        if !dc.is_null() {
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
    ui.buf_dc = null_mut();
    ui.buf_bmp = null_mut();
    ui.buf_old = null_mut();
    ui.scene_dc = null_mut();
    ui.scene_bmp = null_mut();
    ui.scene_old = null_mut();
    ui.buf_w = 0;
    ui.buf_h = 0;
    ui.scene_dirty = true;
}

/// (Re)creates the two bitmaps at the overlay's size; a size change is the
/// only reason to reallocate, and it dirties the cached scene.
unsafe fn ensure_bufs(ui: &mut Ui, wdc: HDC, w: i32, h: i32) -> bool {
    if !ui.buf_dc.is_null() && ui.buf_w == w && ui.buf_h == h {
        return true;
    }
    free_bufs(ui);
    let make_buf = |ui: &mut Ui, scene: bool| -> bool {
        let dc = CreateCompatibleDC(wdc);
        let bmp = CreateCompatibleBitmap(wdc, w.max(1), h.max(1));
        if dc.is_null() || bmp.is_null() {
            if !dc.is_null() {
                DeleteDC(dc);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            return false;
        }
        let old = SelectObject(dc, bmp);
        if scene {
            ui.scene_dc = dc;
            ui.scene_bmp = bmp;
            ui.scene_old = old;
        } else {
            ui.buf_dc = dc;
            ui.buf_bmp = bmp;
            ui.buf_old = old;
        }
        true
    };
    if !make_buf(ui, false) || !make_buf(ui, true) {
        free_bufs(ui);
        return false;
    }
    ui.buf_w = w;
    ui.buf_h = h;
    ui.scene_dirty = true;
    true
}

/// The one geometry for a cell: paint, hit-testing and partial
/// invalidation all read this rect, so what is painted is what is
/// hovered and clicked (Mission's rect includes its highlight frame).
fn overlay_cell_rect(kind: Kind, cr: RECT, ui: &Ui, index: usize) -> Option<RECT> {
    match kind {
        Kind::Mission => ui.rects.get(index).map(|r| grow(*r, sc(3))),
        Kind::Launchpad => {
            let per_page = LP_COLS * LP_ROWS;
            let page = ui.page.min(winrust_common::personal::launchpad_pages(ui.apps.len(), per_page).saturating_sub(1));
            winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page)
                .into_iter()
                .position(|i| i == index)
                .map(|slot| lp_cell(cr, slot))
        }
        Kind::Spotlight => (index < ui.results.len()).then(|| spot_row_rect(cr, index)),
        Kind::Stack => (index < ui.files.len()).then(|| stack_cell(index)),
        _ => None,
    }
}

fn spot_row_rect(cr: RECT, index: usize) -> RECT {
    RECT { left: sc(10), top: sc(76) + index as i32 * sc(44), right: cr.right - sc(10), bottom: sc(76) + (index as i32 + 1) * sc(44) }
}

/// Invalidates just the given cells (old + new hover/selection), never
/// the whole overlay, when only the highlight moved.
unsafe fn invalidate_cells(kind: Kind, hwnd: HWND, cells: &[Option<usize>]) {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let rects: Vec<RECT> = UI.with_borrow(|ui| cells.iter().flatten().filter_map(|&i| overlay_cell_rect(kind, cr, ui, i)).collect());
    for r in rects {
        InvalidateRect(hwnd, &r, 0);
    }
}

/// Cells whose icon landed since the last timer tick: exactly those get
/// repainted, nothing else.
fn landed_cells(old_missing: &[usize], now_missing: &[usize]) -> Vec<usize> {
    old_missing.iter().copied().filter(|i| !now_missing.contains(i)).collect()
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
fn menu_status_widths(lang_w: i32, vol_text_w: Option<i32>, bat_text_w: i32, spotlight: bool, unit: i32) -> Vec<(MenuAct, i32)> {
    let mut cells = Vec::new();
    if lang_w > 0 {
        cells.push((MenuAct::Lang, lang_w));
    }
    // macOS order toward the clock: battery, wifi, volume, then the
    // Spotlight magnifier last before the date/time
    // the battery cell is always there: percent, or AC on a desktop
    cells.push((MenuAct::Bat, 30 * unit + bat_text_w + 10 * unit));
    cells.push((MenuAct::Wifi, 28 * unit));
    // measured text plus real slack: a cell exactly the measured width
    // ellipsised the volume percent live ("3..." for 30%, run169)
    if let Some(w) = vol_text_w {
        cells.push((MenuAct::Vol, 24 * unit + w + 10 * unit));
    }
    if spotlight {
        cells.push((MenuAct::Spotlight, 28 * unit));
    }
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
        surface_on(&cfg(), Kind::Spotlight),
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
            MenuAct::Spotlight => mac::magnifier_pub(dc, (r.left + r.right) / 2, mid, sc(15), p.text),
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
    show_overlay(hwnd);
}

/// One Mission card; `on` draws the accent frame the hit rect includes.
/// The live DWM thumbnail composites over the card body either way.
unsafe fn mission_cell(dc: HDC, ui: &Ui, i: usize, on: bool) {
    let (Some(&w), Some(r)) = (ui.wins.get(i), ui.rects.get(i)) else { return };
    let p = pal();
    if on {
        fill(dc, grow(*r, sc(3)), p.accent, sc(16));
    }
    glass_card(dc, *r, sc(14));
    let ic = ui.win_icons.get(i).copied().unwrap_or(null_mut());
    if !ic.is_null() {
        DrawIconEx(dc, r.left + sc(10), r.top + sc(7), ic, sc(18), sc(18), 0, null_mut(), DI_NORMAL);
    }
    line(dc, &win_title(w), RECT { left: r.left + sc(34), top: r.top + sc(4), right: r.right - sc(10), bottom: r.top + sc(30) }, p.text, 13, 600, DT_LEFT);
}

unsafe fn mission_scene(dc: HDC, cr: RECT, ui: &Ui) {
    backdrop(dc, cr);
    let p = pal();
    line(dc, "Mission Control", RECT { left: sc(48), top: sc(14), right: cr.right - sc(48), bottom: sc(52) }, p.text, 22, 700, DT_LEFT);
    if ui.wins.is_empty() {
        line(dc, no_results_text(), RECT { left: sc(48), top: sc(80), right: cr.right - sc(48), bottom: sc(116) }, p.dim, 15, 400, DT_LEFT);
    }
    for i in 0..ui.wins.len() {
        mission_cell(dc, ui, i, false);
    }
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
    arm_icon_timer(Kind::Launchpad, hwnd);
    show_overlay(hwnd);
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

/// One Launchpad cell; `on` draws the hover/selection plate behind it.
unsafe fn launchpad_cell(dc: HDC, cr: RECT, ui: &Ui, slot: usize, i: usize, on: bool) {
    let Some((name, path, _)) = ui.apps.get(i) else { return };
    let p = pal();
    let r = lp_cell(cr, slot);
    if on {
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

unsafe fn launchpad_scene(dc: HDC, cr: RECT, ui: &Ui) {
    backdrop(dc, cr);
    let p = pal();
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
        launchpad_cell(dc, cr, ui, slot, i, false);
    }
    if ui.apps.is_empty() {
        line(dc, no_results_text(), RECT { left: sc(80), top: sc(140), right: cr.right - sc(80), bottom: sc(180) }, p.dim, 15, 400, DT_CENTER);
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
    // results from the catalogue cache before the window is shown, so the
    // first painted frame is the real list, not an empty card
    spotlight_rebuild();
    arm_icon_timer(Kind::Spotlight, hwnd);
    show_overlay(hwnd);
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

/// One Spotlight row; `on` draws the selection plate behind it.
unsafe fn spotlight_row(dc: HDC, cr: RECT, ui: &Ui, i: usize, on: bool) {
    let Some(item) = ui.results.get(i) else { return };
    let p = pal();
    let r = spot_row_rect(cr, i);
    if on {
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

unsafe fn spotlight_scene(dc: HDC, cr: RECT, ui: &Ui) {
    let p = pal();
    glass_card(dc, cr, sc(24));
    mac::magnifier_pub(dc, sc(34), sc(34), sc(20), p.dim);
    let shown = if ui.query.is_empty() { search_text().to_string() } else { format!("{}|", ui.query) };
    line(dc, &shown, RECT { left: sc(58), top: sc(8), right: cr.right - sc(20), bottom: sc(60) }, if ui.query.is_empty() { p.dim } else { p.text }, 21, 400, DT_LEFT);
    fill(dc, RECT { left: sc(18), right: cr.right - sc(18), top: sc(66), bottom: sc(67) }, mix(p.bg, p.text, 0.20), 0);
    if ui.results.is_empty() {
        line(dc, no_results_text(), RECT { left: sc(24), top: sc(84), right: cr.right - sc(24), bottom: sc(120) }, p.dim, 14, 400, DT_LEFT);
    }
    for i in 0..ui.results.len() {
        spotlight_row(dc, cr, ui, i, false);
    }
}

// ---------- shared overlay paint + icon timer ----------

/// Paints Mission/Launchpad/Spotlight through the scene cache and the
/// back buffer; only the dirty rect reaches the screen.
unsafe fn paint_overlay(kind: Kind, hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let dirty = RECT {
        left: ps.rcPaint.left.max(cr.left),
        top: ps.rcPaint.top.max(cr.top),
        right: ps.rcPaint.right.min(cr.right),
        bottom: ps.rcPaint.bottom.min(cr.bottom),
    };
    let dirty = if dirty.right > dirty.left && dirty.bottom > dirty.top { dirty } else { cr };
    UI.with_borrow_mut(|ui| {
        if !ensure_bufs(ui, wdc, cr.right, cr.bottom) {
            // allocation failed: draw the scene straight to the window
            // rather than showing nothing (highlight included)
            match kind {
                Kind::Mission => mission_scene(wdc, cr, ui),
                Kind::Launchpad => launchpad_scene(wdc, cr, ui),
                _ => spotlight_scene(wdc, cr, ui),
            }
            draw_highlights(kind, wdc, cr, ui, cr);
            return;
        }
        let p = pal();
        if ui.scene_pal != (p.bg, p.text, p.accent, p.hover, p.dim) {
            ui.scene_pal = (p.bg, p.text, p.accent, p.hover, p.dim);
            ui.scene_dirty = true;
        }
        if ui.scene_dirty {
            let scene_dc = ui.scene_dc;
            match kind {
                Kind::Mission => mission_scene(scene_dc, cr, ui),
                Kind::Launchpad => launchpad_scene(scene_dc, cr, ui),
                _ => spotlight_scene(scene_dc, cr, ui),
            }
            ui.scene_dirty = false;
        }
        BitBlt(ui.buf_dc, dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top, ui.scene_dc, dirty.left, dirty.top, SRCCOPY);
        let buf_dc = ui.buf_dc;
        draw_highlights(kind, buf_dc, cr, ui, dirty);
        BitBlt(wdc, dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top, ui.buf_dc, dirty.left, dirty.top, SRCCOPY);
    });
    EndPaint(hwnd, &ps);
}

/// The hover/selection highlight cells that touch the dirty rect, drawn
/// over the cached scene (cell content redrawn on its plate).
unsafe fn draw_highlights(kind: Kind, dc: HDC, cr: RECT, ui: &Ui, dirty: RECT) {
    let mut cells: Vec<usize> = Vec::new();
    if ui.hover.is_some_and(|h| h != ui.sel) {
        cells.push(ui.hover.unwrap());
    }
    cells.push(ui.sel);
    for i in cells {
        let Some(r) = overlay_cell_rect(kind, cr, ui, i) else { continue };
        if !intersects(r, dirty) {
            continue;
        }
        match kind {
            Kind::Mission => mission_cell(dc, ui, i, true),
            Kind::Launchpad => {
                let per_page = LP_COLS * LP_ROWS;
                let page = ui.page.min(winrust_common::personal::launchpad_pages(ui.apps.len(), per_page).saturating_sub(1));
                if let Some(slot) = winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page).into_iter().position(|x| x == i) {
                    launchpad_cell(dc, cr, ui, slot, i, true);
                }
            }
            Kind::Spotlight => spotlight_row(dc, cr, ui, i, true),
            _ => {}
        }
    }
}

/// Which visible cells still show a placeholder icon, and whether the app
/// catalogue itself is still loading (empty list, empty query). Asking
/// also queues the missing icons in the background (fly::app_icon).
unsafe fn icon_state(kind: Kind) -> (Vec<usize>, bool) {
    UI.with_borrow(|ui| match kind {
        Kind::Launchpad => {
            let per_page = LP_COLS * LP_ROWS;
            let page = ui.page.min(winrust_common::personal::launchpad_pages(ui.apps.len(), per_page).saturating_sub(1));
            let missing = winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page)
                .into_iter()
                .filter(|&i| fly::app_icon(&ui.apps[i].1, sc(72)).is_null())
                .collect();
            (missing, ui.apps.is_empty() && ui.query.is_empty())
        }
        Kind::Spotlight => {
            let missing = ui
                .results
                .iter()
                .enumerate()
                .filter(|(_, item)| matches!(item, Spot::App(_, path, _) if fly::app_icon(path, sc(40)).is_null()))
                .map(|(i, _)| i)
                .collect();
            let pending = ui.query.is_empty() && !ui.results.iter().any(|item| matches!(item, Spot::App(..)));
            (missing, pending)
        }
        _ => (Vec::new(), false),
    })
}

/// Starts the icon timer only while something is actually still coming:
/// a fully dressed overlay has no timer and repaints nothing while still.
unsafe fn arm_icon_timer(kind: Kind, hwnd: HWND) {
    let (missing, pending) = icon_state(kind);
    UI.with_borrow_mut(|ui| {
        ui.icon_missing = missing.clone();
        ui.icon_stale = 0;
    });
    if pending || !missing.is_empty() {
        SetTimer(hwnd, 1, 600, None);
    } else {
        KillTimer(hwnd, 1);
    }
}

/// The 600 ms icon tick. It never closes the overlay and never repaints
/// blindly: only cells whose icon just landed are invalidated, and the
/// timer kills itself once everything is dressed, or after ~10 s with no
/// change (a broken shortcut's icon is not coming; the placeholder
/// stays, honestly, with no timer left running).
unsafe fn icon_timer(kind: Kind, hwnd: HWND) {
    // the catalogue was still loading at open: fill in when it lands
    let (_, pending) = icon_state(kind);
    if pending {
        let filled = match kind {
            Kind::Launchpad => {
                let apps = fly::ranked_apps("", 700);
                if apps.is_empty() {
                    false
                } else {
                    UI.with_borrow_mut(|ui| {
                        ui.apps = apps;
                        ui.scene_dirty = true;
                    });
                    true
                }
            }
            Kind::Spotlight => {
                spotlight_rebuild();
                let has_apps = UI.with_borrow(|ui| ui.results.iter().any(|item| matches!(item, Spot::App(..))));
                if has_apps {
                    UI.with_borrow_mut(|ui| ui.scene_dirty = true);
                }
                has_apps
            }
            _ => false,
        };
        if filled {
            arm_icon_timer(kind, hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
    }
    let (missing, pending) = icon_state(kind);
    let (landed, stale) = UI.with_borrow_mut(|ui| {
        let landed = landed_cells(&ui.icon_missing, &missing);
        if !landed.is_empty() {
            ui.icon_stale = 0;
        } else {
            // nothing landed this tick (icons or the catalogue itself):
            // count toward giving up instead of waking forever
            ui.icon_stale = ui.icon_stale.saturating_add(1);
        }
        ui.icon_missing = missing.clone();
        if !landed.is_empty() {
            ui.scene_dirty = true; // the cache still holds placeholders there
        }
        (landed, ui.icon_stale)
    });
    for i in landed {
        invalidate_cells(kind, hwnd, &[Some(i)]);
    }
    if (missing.is_empty() && !pending) || stale >= 16 {
        KillTimer(hwnd, 1);
    }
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
    let mut files: Vec<(String, PathBuf)> = files.into_iter().map(|(n, p, _)| (n, p)).collect();
    // Tepi dock groups: the Settings view choice drives the shared
    // group_layout model; grid keeps the classic 6-column stack.
    let list = i18n::style::data_file("personal.txt")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case("dock-group-view=list")));
    // the stack lives in the room above the dock (sc(14) gap, sc(8) at
    // the screen edge): cap its rows to that room and show only the
    // newest files that fit, never a card taller than the screen
    let room = bar_top() - mac::grow_px() - sc(14) - sc(8);
    let (w, h) = if list {
        let rows = stack_fit_rows(room, sc(76), sc(44), 12);
        files.truncate(rows as usize);
        let lay = winrust_common::dock_groups::group_layout(
            winrust_common::dock_groups::GroupView::List, files.len().min(12), sc(360), sc(44), 0, sc(12), 1, 12);
        (lay.w, lay.h + sc(52))
    } else {
        let cols = 6i32;
        let rows = ((files.len() as i32 + cols - 1) / cols).clamp(1, stack_fit_rows(room, sc(76), sc(108), 8));
        files.truncate((rows * cols) as usize);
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
    show_overlay(hwnd);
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

/// Hit-testing reads the same rects paint draws (overlay_cell_rect):
/// hovering a Mission thumbnail, a Launchpad cell or a Spotlight row is
/// hovering that cell, never "outside" — and hover alone never closes
/// anything; only a click outside, Esc, or a real focus loss does.
unsafe fn overlay_hover(kind: Kind, hwnd: HWND, x: i32, y: i32) -> Option<usize> {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    UI.with_borrow(|ui| {
        if kind == Kind::Launchpad {
            let per_page = LP_COLS * LP_ROWS;
            let page = ui.page.min(winrust_common::personal::launchpad_pages(ui.apps.len(), per_page).saturating_sub(1));
            return winrust_common::personal::launchpad_page_items(ui.apps.len(), per_page, page)
                .into_iter()
                .find(|&i| overlay_cell_rect(kind, cr, ui, i).is_some_and(|r| contains(r, x, y)));
        }
        let count = match kind {
            Kind::Mission => ui.wins.len(),
            Kind::Spotlight => ui.results.len(),
            Kind::Stack => ui.files.len(),
            _ => 0,
        };
        (0..count).find(|&i| overlay_cell_rect(kind, cr, ui, i).is_some_and(|r| contains(r, x, y)))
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
            if UI.with_borrow_mut(|ui| ui.query.pop()).is_some() {
                query_changed(kind, hwnd);
            }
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
            // only the cells whose highlight moved repaint; a clamped
            // arrow at the edge repaints nothing
            let (old_sel, old_hover, page_changed) = UI.with_borrow_mut(|ui| {
                let (old_sel, old_hover, old_page) = (ui.sel, ui.hover, ui.page);
                if count > 0 {
                    ui.sel = (ui.sel as i32 + step).clamp(0, count as i32 - 1) as usize;
                    ui.hover = None;
                    if kind == Kind::Launchpad {
                        ui.page = ui.sel / (LP_COLS * LP_ROWS);
                    }
                }
                (old_sel, old_hover, ui.page != old_page)
            });
            if page_changed {
                UI.with_borrow_mut(|ui| ui.scene_dirty = true);
                arm_icon_timer(kind, hwnd);
                InvalidateRect(hwnd, null(), 0);
            } else {
                invalidate_cells(kind, hwnd, &[Some(old_sel), old_hover]);
                let sel = UI.with_borrow(|ui| ui.sel);
                invalidate_cells(kind, hwnd, &[Some(sel)]);
            }
        }
        VK_PRIOR | VK_NEXT if kind == Kind::Launchpad => {
            let changed = UI.with_borrow_mut(|ui| {
                let pages = winrust_common::personal::launchpad_pages(ui.apps.len(), LP_COLS * LP_ROWS);
                let page = if vk == VK_PRIOR { ui.page.saturating_sub(1) } else { (ui.page + 1).min(pages.saturating_sub(1)) };
                let changed = page != ui.page;
                if changed {
                    ui.page = page;
                    ui.sel = ui.page * LP_COLS * LP_ROWS;
                    ui.hover = None;
                    ui.scene_dirty = true;
                }
                changed
            });
            if changed {
                arm_icon_timer(kind, hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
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
        _ => return,
    }
    // new list: the cached scene is stale and new icons may be coming
    UI.with_borrow_mut(|ui| ui.scene_dirty = true);
    arm_icon_timer(kind, hwnd);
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
                Kind::Mission | Kind::Launchpad | Kind::Spotlight => paint_overlay(kind, hwnd),
                Kind::Stage => paint_stage(hwnd),
                Kind::Stack => paint_stack(hwnd),
                Kind::Genie => paint_genie(hwnd),
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE if matches!(kind, Kind::Menu | Kind::Stage | Kind::Genie) => 3, // MA_NOACTIVATE
        WM_TIMER => {
            if wp == 2 {
                // one-shot: take focus back after a transient steal
                KillTimer(hwnd, 2);
                if UI.with_borrow(|ui| ui.overlay == hwnd) && GetForegroundWindow() != hwnd {
                    force_fg(hwnd);
                    SetFocus(hwnd);
                }
                return 0;
            }
            match kind {
                Kind::Menu => { menu_notch(hwnd); InvalidateRect(hwnd, null(), 0); }
                Kind::Stage => stage_tick(hwnd),
                Kind::Genie => genie_tick(hwnd),
                // icons landing; the tick itself decides what (if
                // anything) repaints and when the timer stops — it
                // never closes the overlay
                Kind::Launchpad | Kind::Spotlight => icon_timer(kind, hwnd),
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            // hover only moves the highlight between two cells; it
            // never closes the overlay, wherever the pointer goes
            let hit = overlay_hover(kind, hwnd, x, y);
            let old = UI.with_borrow_mut(|ui| std::mem::replace(&mut ui.hover, hit));
            if old != hit {
                invalidate_cells(kind, hwnd, &[old, hit]);
            }
            0
        }
        WM_LBUTTONDOWN => {
            // a fresh press supersedes the opening click: if its release
            // landed on the dock, the flag is stale and must not swallow
            // this press's release (the first real pick)
            UI.with_borrow_mut(|ui| ui.opening_down = false);
            0
        }
        WM_LBUTTONUP => {
            // the release of the click that opened this overlay (a dock
            // stack opens on button-down, under the pointer): not a pick
            if UI.with_borrow_mut(|ui| std::mem::take(&mut ui.opening_down)) {
                return 0;
            }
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
                    let changed = UI.with_borrow_mut(|ui| {
                        let pages = winrust_common::personal::launchpad_pages(ui.apps.len(), LP_COLS * LP_ROWS);
                        let page = if delta > 0 { ui.page.saturating_sub(1) } else { (ui.page + 1).min(pages.saturating_sub(1)) };
                        let changed = page != ui.page;
                        if changed {
                            ui.page = page;
                            ui.hover = None;
                            ui.scene_dirty = true;
                        }
                        changed
                    });
                    if changed {
                        arm_icon_timer(kind, hwnd);
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                Kind::Spotlight => {
                    let (old, sel) = UI.with_borrow_mut(|ui| {
                        let old = ui.sel;
                        if !ui.results.is_empty() {
                            let step = if delta > 0 { -1 } else { 1 };
                            ui.sel = (ui.sel as i32 + step).clamp(0, ui.results.len() as i32 - 1) as usize;
                        }
                        (old, ui.sel)
                    });
                    if old != sel {
                        invalidate_cells(kind, hwnd, &[Some(old), Some(sel)]);
                    }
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
                    let pushed = UI.with_borrow_mut(|ui| {
                        let room = ui.query.chars().count() < 80;
                        if room {
                            ui.query.push(c);
                        }
                        room
                    });
                    if pushed {
                        query_changed(kind, hwnd);
                    }
                }
            }
            0
        }
        WM_KILLFOCUS if matches!(kind, Kind::Mission | Kind::Launchpad | Kind::Spotlight | Kind::Stack) => {
            if UI.with_borrow(|ui| ui.overlay == hwnd) {
                let button_down = GetAsyncKeyState(VK_LBUTTON as i32) < 0 || GetAsyncKeyState(VK_RBUTTON as i32) < 0;
                let closes = UI.with_borrow_mut(|ui| {
                    // the opening click still held is not a click away;
                    // once released elsewhere the flag is spent
                    let opening_held = ui.opening_down && button_down;
                    if ui.opening_down && !button_down {
                        ui.opening_down = false;
                    }
                    let closes = killfocus_closes(now_ms().saturating_sub(ui.opened_at), button_down, ui.refocus_left, opening_held);
                    if !closes {
                        ui.refocus_left -= 1;
                    }
                    closes
                });
                if closes {
                    // clicked away (or a settled focus loss): close
                    // like Esc, without fighting for focus back
                    close_overlay(false);
                } else {
                    SetTimer(hwnd, 2, 120, None);
                }
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            KillTimer(hwnd, 2);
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
    fn transient_focus_steal_does_not_close_overlay() {
        // Spotlight/Launchpad vanishing right after opening: a steal in
        // the first moments with no button down is shrugged off a few
        // times; clicking away always closes, and so does a settled loss
        assert!(!killfocus_closes(200, false, 3, false));
        assert!(!killfocus_closes(1499, false, 1, false));
        assert!(killfocus_closes(200, true, 3, false), "click away closes at once");
        assert!(!killfocus_closes(200, true, 3, true), "the opening click still held is not a click away");
        assert!(killfocus_closes(200, false, 0, false), "refocus budget spent");
        assert!(killfocus_closes(1500, false, 3, false), "settled overlay yields focus");
        assert!(killfocus_closes(60_000, false, 3, false));
    }

    #[test]
    fn stack_rows_fit_above_the_dock() {
        // the live PC: 1536x864, dock top 818, so 796 px of room; a
        // 48-file Downloads stack wanted 8 rows (940 px, bottom over
        // the dock) and must cap at 6 rows / 36 files (724 px)
        assert_eq!(stack_fit_rows(796, 76, 108, 8), 6);
        assert!(6 * 108 + 76 <= 796 && 7 * 108 + 76 > 796);
        assert_eq!(stack_fit_rows(4000, 76, 108, 8), 8, "a tall screen keeps the full stack");
        assert_eq!(stack_fit_rows(100, 76, 108, 8), 1, "a short screen still shows one row");
        assert_eq!(stack_fit_rows(796, 76, 44, 12), 12, "the list view fits its twelve rows");
    }

    #[test]
    fn landed_cells_are_exactly_the_new_icons() {
        assert_eq!(landed_cells(&[1, 4, 9], &[4]), [1, 9]);
        assert_eq!(landed_cells(&[2], &[2]), Vec::<usize>::new(), "nothing landed, nothing repaints");
        assert_eq!(landed_cells(&[], &[3]), Vec::<usize>::new());
        assert_eq!(landed_cells(&[0, 1], &[]), [0, 1], "all dressed: timer stops");
    }

    #[test]
    fn hit_rect_is_the_painted_rect() {
        // Mission: the hit rect is the card plus its painted highlight
        // frame, so hovering the thumbnail or its frame is hovering the
        // card — never "outside" — while the gap between cards is out
        let mut ui = Ui::default();
        ui.rects = vec![RECT { left: 100, top: 100, right: 400, bottom: 300 }];
        ui.wins = vec![null_mut()];
        let cr = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let r = overlay_cell_rect(Kind::Mission, cr, &ui, 0).unwrap();
        assert!(contains(r, 250, 200), "thumbnail centre hits the card");
        assert!(contains(r, 100 - sc(3), 100 - sc(3)), "painted frame hits too");
        assert!(!contains(r, 100 - sc(3) - 1, 200), "the gap is outside");
        assert!(overlay_cell_rect(Kind::Mission, cr, &ui, 1).is_none());
        // Spotlight rows and Launchpad cells share the paint geometry
        ui.results = vec![Spot::Window(null_mut(), "x".into()), Spot::Window(null_mut(), "y".into())];
        assert_eq!(overlay_cell_rect(Kind::Spotlight, cr, &ui, 1).map(|r| (r.top, r.bottom)), Some((sc(76) + sc(44), sc(76) + 2 * sc(44))));
        ui.apps = (0..40).map(|i| (format!("app{i}"), Vec::new(), false)).collect();
        let cell = overlay_cell_rect(Kind::Launchpad, cr, &ui, 8).unwrap();
        let painted = lp_cell(cr, 8);
        assert_eq!((cell.left, cell.top, cell.right, cell.bottom), (painted.left, painted.top, painted.right, painted.bottom));
        assert!(overlay_cell_rect(Kind::Launchpad, cr, &ui, 39).is_none(), "off-page app has no cell");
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
        // language, then macOS order battery + wifi + volume + Spotlight
        let cells = menu_status_widths(36, Some(30), 30, true, 1);
        let acts: Vec<MenuAct> = cells.iter().map(|(a, _)| *a).collect();
        assert_eq!(acts, [MenuAct::Lang, MenuAct::Bat, MenuAct::Wifi, MenuAct::Vol, MenuAct::Spotlight]);
        assert!(cells.iter().all(|(_, w)| *w > 0));
        // percent cells carry slack past the measured text, so the
        // label is never ellipsised at its exact measured width
        assert!(cells[3].1 > 24 + 30 && cells[1].1 > 30 + 30);
        // the battery cell is always reserved (AC on a desktop); a
        // missing volume reading, language-off and Spotlight-off drop
        // only their own
        let acts: Vec<MenuAct> = menu_status_widths(0, None, 18, false, 1).iter().map(|(a, _)| *a).collect();
        assert_eq!(acts, [MenuAct::Bat, MenuAct::Wifi]);
    }
}
