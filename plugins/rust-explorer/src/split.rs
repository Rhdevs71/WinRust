//! Fase 6: two-pane split view. The active pane is the window's one `State` (every existing
//! feature works on it unchanged); the inactive pane is a snapshot of the same fields plus its
//! own list window, painted from the snapshot. Clicking the other pane (or F6) swaps them, so
//! each pane navigates, searches and selects independently. Layout (on/off, ratio, the other
//! pane's folder) is saved in %APPDATA%\rust-explorer\split.txt and restored on open.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::cell::RefCell;

pub(super) struct PaneSnap {
    list: HWND,
    main_list: HWND,
    glist: HWND,
    grouped_icons: bool,
    collapsed: u8,
    hidden: [Vec<Row>; 8],
    dir: PathBuf,
    rows: Vec<Row>,
    labels: Vec<String>,
    thumbs: bool,
    ghiml: isize,
    tabs: Vec<PathBuf>,
    active: usize,
    hist: Hist,
    searching: Option<String>,
}

struct Split {
    on: bool,
    ratio: u16,
    right_active: bool,
    left: HWND,       // the original list (pane A, with the grouped-icon list)
    right: HWND,      // the second list (pane B)
    left_glist: HWND,
    other: Option<PaneSnap>,
}

thread_local! {
    static SPLIT: RefCell<Split> = const { RefCell::new(Split { on: false, ratio: 500, right_active: false, left: ptr::null_mut(), right: ptr::null_mut(), left_glist: ptr::null_mut(), other: None }) };
}

fn split_file() -> PathBuf {
    place_file().with_file_name("split.txt")
}

pub(super) fn is_on() -> bool {
    SPLIT.with_borrow(|s| s.on)
}

/// (left list, right list, left grouped list, ratio permille, right is active) for ui layout.
pub(super) fn layout_info() -> Option<(HWND, HWND, HWND, u16, bool)> {
    SPLIT.with_borrow(|s| s.on.then_some((s.left, s.right, s.left_glist, s.ratio, s.right_active)))
}

/// The folder of the inactive pane when `list` (as isize) is its list: drops land there.
pub(super) fn inactive_dir(list: isize) -> Option<PathBuf> {
    SPLIT.with_borrow(|s| {
        s.other.as_ref().filter(|o| s.on && (o.list as isize == list || o.main_list as isize == list)).map(|o| o.dir.clone())
    })
}

pub(super) fn other_dir() -> Option<PathBuf> {
    SPLIT.with_borrow(|s| s.other.as_ref().map(|o| o.dir.clone()))
}

/// Whether `list` is the inactive pane's list (its rows come from the snapshot).
pub(super) fn is_inactive(list: HWND) -> bool {
    SPLIT.with_borrow(|s| s.on && s.other.as_ref().is_some_and(|o| o.list == list || o.main_list == list))
}

fn save() {
    let lay = SPLIT.with_borrow(|s| fase6::SplitLayout {
        on: s.on,
        ratio_permille: s.ratio,
        other_dir: s.other.as_ref().map_or_else(String::new, |o| o.dir.to_string_lossy().into_owned()),
    });
    let f = split_file();
    if let Some(d) = f.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = fs::write(&f, lay.text());
}

/// Registers the two lists at window creation and restores a saved split layout.
pub(super) unsafe fn init(h: HWND, left: HWND, right: HWND, left_glist: HWND) {
    let lay = fase6::SplitLayout::parse(&fs::read_to_string(split_file()).unwrap_or_default());
    SPLIT.with_borrow_mut(|s| {
        s.left = left;
        s.right = right;
        s.left_glist = left_glist;
        s.ratio = lay.ratio_permille;
    });
    if lay.on && !desk() {
        let other = PathBuf::from(&lay.other_dir);
        turn_on(h, if other.is_dir() { other } else { cur_dir() });
    }
}

fn snapshot_of_state() -> PaneSnap {
    ST.with_borrow_mut(|st| PaneSnap {
        list: st.list,
        main_list: st.main_list,
        glist: st.glist,
        grouped_icons: st.grouped_icons,
        collapsed: st.collapsed,
        hidden: std::mem::take(&mut st.hidden),
        dir: st.dir.clone(),
        rows: std::mem::take(&mut st.rows),
        labels: std::mem::take(&mut st.labels),
        thumbs: st.thumbs,
        ghiml: st.ghiml,
        tabs: st.tabs.clone(),
        active: st.active,
        hist: std::mem::take(&mut st.hist),
        searching: ui::search_query(),
    })
}

fn apply_snap(mut snap: PaneSnap) {
    // thumbnail indexes belong to the shared image list, which the other pane's loads may
    // have emptied since: ask for the pictures again instead of showing wrong ones
    for r in snap.rows.iter_mut().chain(snap.hidden.iter_mut().flatten()) {
        if r.thumb >= 0 {
            r.thumb = -2;
        }
    }
    ui::set_search(snap.searching.clone());
    ST.with_borrow_mut(|st| {
        st.list = snap.list;
        st.main_list = snap.main_list;
        st.glist = snap.glist;
        st.grouped_icons = snap.grouped_icons;
        st.collapsed = snap.collapsed;
        st.hidden = snap.hidden;
        st.dir = snap.dir;
        st.rows = snap.rows;
        st.labels = snap.labels;
        st.thumbs = snap.thumbs;
        st.ghiml = snap.ghiml;
        st.tabs = snap.tabs;
        st.active = snap.active;
        st.hist = snap.hist;
    });
}

/// The active pane is drawn with a client edge, the inactive one without: which pane the
/// address bar, tabs and keys belong to is visible at a glance.
unsafe fn mark_active() {
    let (left, right, right_active, on) = SPLIT.with_borrow(|s| (s.left, s.right, s.right_active, s.on));
    for (list, active) in [(left, on && !right_active), (right, on && right_active)] {
        if list.is_null() {
            continue;
        }
        let ex = GetWindowLongW(list, GWL_EXSTYLE) as u32;
        let want = if active { ex | WS_EX_CLIENTEDGE } else { ex & !WS_EX_CLIENTEDGE };
        if want != ex {
            SetWindowLongW(list, GWL_EXSTYLE, want as i32);
            SetWindowPos(list, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
}

unsafe fn relayout(h: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    ui::layout_children(cr.right, cr.bottom);
    mark_active();
    ui::status_dirty(h);
}

unsafe fn turn_on(h: HWND, other_dir: PathBuf) {
    let right = SPLIT.with_borrow(|s| s.right);
    if right.is_null() {
        return;
    }
    let rows = rows_of(&other_dir).unwrap_or_default();
    let n = rows.len();
    let snap = PaneSnap {
        list: right,
        main_list: right,
        glist: ptr::null_mut(), // pane B has no grouped-icon list: grouped folders show as details there
        grouped_icons: false,
        collapsed: 0,
        hidden: std::array::from_fn(|_| Vec::new()),
        dir: other_dir.clone(),
        rows,
        labels: vec![],
        thumbs: false,
        ghiml: 0,
        tabs: vec![other_dir],
        active: 0,
        hist: Hist::default(),
        searching: None,
    };
    SPLIT.with_borrow_mut(|s| {
        s.on = true;
        s.right_active = false;
        s.other = Some(snap);
    });
    ShowWindow(right, SW_SHOW);
    put(right, LVM_DELETEALLITEMS, 0, 0);
    put(right, LVM_SETITEMCOUNT, n, 0);
    relayout(h);
    save();
}

unsafe fn turn_off(h: HWND) {
    // the left pane becomes the window again, whichever side was active
    if SPLIT.with_borrow(|s| s.right_active) {
        swap(h, false);
    }
    let right = SPLIT.with_borrow(|s| s.right);
    SPLIT.with_borrow_mut(|s| {
        s.on = false;
        s.other = None;
    });
    if !right.is_null() {
        ShowWindow(right, SW_HIDE);
    }
    relayout(h);
    save();
}

pub(super) unsafe fn toggle(h: HWND) {
    if desk() {
        return;
    }
    if is_on() {
        turn_off(h);
    } else {
        turn_on(h, cur_dir());
    }
}

/// Swaps the active and inactive panes. `focus` puts the keyboard in the newly active pane.
pub(super) unsafe fn swap(h: HWND, focus: bool) {
    if !is_on() {
        return;
    }
    cancel_search(); // a running search belongs to the pane that started it; its hits stay shown there
    let cur = snapshot_of_state();
    let other = SPLIT.with_borrow_mut(|s| {
        s.right_active = !s.right_active;
        s.other.replace(cur)
    });
    let Some(other) = other else { return };
    apply_snap(other);
    let (list, dir, edit, tab, active) = ST.with_borrow(|st| (st.list, st.dir.clone(), st.edit, st.tab, st.active));
    THUMBS.store(ST.with_borrow(|st| st.thumbs), Relaxed);
    SetWindowTextW(h, w(&address_text(&dir)).as_ptr());
    SetWindowTextW(edit, w(&address_text(&dir)).as_ptr());
    tab_text(tab, active, &label(&dir), false);
    shellwin::navigated(&dir);
    ui::nav_dirty();
    relayout(h);
    if focus {
        SetFocus(list);
    }
    save();
}

/// A click/focus landed on the inactive pane: it becomes the active one first, then the
/// click is handled against its rows. True when a swap happened.
pub(super) unsafe fn activate_if_inactive(h: HWND, list: HWND) -> bool {
    if !is_inactive(list) {
        return false;
    }
    swap(h, true);
    true
}

/// F6: switch panes. Ctrl+Shift+[ / ]: move the divider, saved.
pub(super) unsafe fn switch_pane(h: HWND) {
    if is_on() {
        swap(h, true);
    }
}

pub(super) unsafe fn nudge_ratio(h: HWND, delta_permille: i32) {
    if !is_on() {
        return;
    }
    SPLIT.with_borrow_mut(|s| s.ratio = (s.ratio as i32 + delta_permille).clamp(200, 800) as u16);
    relayout(h);
    save();
}

/// Copy/move the selection into the other pane's folder, through the job queue.
pub(super) unsafe fn to_other_pane(h: HWND, move_it: bool) {
    let Some(dest) = other_dir() else { return };
    let (_, dir, paths) = selected();
    if paths.is_empty() || this_pc(&dest) || zipx::split_zip(&dest).is_some() {
        return;
    }
    if dest == dir {
        warn(h, t!("Вторая панель показывает ту же папку", "The other pane shows the same folder", ja: "もう一方のパネルも同じフォルダーです", pt: "O outro painel mostra a mesma pasta", zh: "另一个窗格显示的是同一文件夹", es: "El otro panel muestra la misma carpeta", de: "Das andere Fenster zeigt denselben Ordner", fr: "L’autre volet affiche le même dossier", tr: "Diğer bölme aynı klasörü gösteriyor", tw: "另一個窗格顯示的是同一資料夾"));
        return;
    }
    match real_paths(&paths) {
        Ok(paths) => {
            if move_it && paths.iter().all(|p| jobs::same_volume(p, &dest)) && !jobs::clashes(&paths, &dest) {
                move_to(h, &paths, &dest); // same drive: a rename, with undo
            } else {
                jobs::copy(h as isize, paths, dest, move_it);
            }
        }
        Err(e) => warn(h, &e),
    }
}

/// Paint data for the inactive pane (LVN_GETDISPINFO of its list): text and icon from the
/// snapshot, details columns. Returns false when `list` is not the inactive pane.
pub(super) unsafe fn inactive_dispinfo(list: HWND, lp: LPARAM) -> bool {
    let it = &mut (*(lp as *mut NMLVDISPINFOW)).item;
    let found = SPLIT.with_borrow(|s| {
        let o = s.other.as_ref().filter(|o| s.on && (o.list == list || o.main_list == list))?;
        let r = o.rows.get(usize::try_from(it.iItem).ok()?)?;
        Some((o.dir.clone(), r.name.clone(), r.dir, r.time, r.size, r.hdr, this_pc(&o.dir)))
    });
    let Some((dir, name, is_dir, time, size, hdr, drives)) = found else { return false };
    if it.mask & LVIF_TEXT != 0 && it.cchTextMax > 0 {
        let text = if drives {
            ui::drive_text(&name, it.iSubItem)
        } else if hdr {
            if it.iSubItem == 0 { name[1..].to_string() } else { String::new() }
        } else {
            match it.iSubItem {
                0 => {
                    let p = Path::new(&name);
                    if p.is_absolute() { p.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned()) } else { name.clone() }
                }
                1 => date_text(time),
                2 => {
                    let p = Path::new(&name);
                    if p.is_absolute() { p.parent().map_or(String::new(), |d| d.to_string_lossy().into_owned()) } else { type_text(&name, is_dir) }
                }
                _ if size == SIZE_UNKNOWN => String::new(),
                _ => size_text(size),
            }
        };
        let u: Vec<u16> = text.encode_utf16().take(it.cchTextMax as usize - 1).collect();
        ptr::copy_nonoverlapping(u.as_ptr(), it.pszText, u.len());
        *it.pszText.add(u.len()) = 0;
    }
    if it.mask & LVIF_IMAGE != 0 {
        it.iImage = if hdr { I_IMAGENONE } else { paint_icon(list, &dir, usize::try_from(it.iItem).unwrap_or(0), &name, is_dir).0 };
    }
    true
}

/// Re-reads the inactive pane's folder (a job may have copied/moved/deleted into it).
pub(super) unsafe fn refresh_other() {
    let (list, dir) = SPLIT.with_borrow(|s| match &s.other {
        Some(o) if s.on => (o.list, o.dir.clone()),
        _ => (ptr::null_mut(), PathBuf::new()),
    });
    if list.is_null() || SPLIT.with_borrow(|s| s.other.as_ref().is_some_and(|o| o.searching.is_some())) {
        return; // search hits are not a folder listing to re-read
    }
    let Some(rows) = rows_of(&dir) else { return };
    let n = rows.len();
    SPLIT.with_borrow_mut(|s| {
        if let Some(o) = s.other.as_mut() {
            o.rows = rows;
            o.labels = vec![];
        }
    });
    put(list, LVM_SETITEMCOUNT, n, 2);
    InvalidateRect(list, ptr::null(), 0);
}
