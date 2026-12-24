//! Free-form desktop widgets: the window and paint side of
//! `winrust_common::widgetfree::Layout`. One window per switched-on widget,
//! placed anywhere on any monitor (permille place, per-monitor index), at
//! its own scale, tilt, shape, accent, opacity and stacking order. A locked
//! widget is parented to the desktop's WorkerW layer behind the icons and
//! cannot be dragged; an unlocked one (the default) drags by its whole card
//! and saves its place back. The WorkerW is cached: re-asking Progman to
//! spawn it on every sync made the desktop icons glitch/vanish until a
//! click forced DefView to repaint (owner, run144).
//! into the same `free=` lines of topbar-widgets.txt it was read from.
//!
//! Cost rule: a widget that is off has no window and no timer; a still
//! widget (note, or photo without its auto-change minutes) has a window
//! and no timer; a moving one wakes only
//! as often as its model says (`Free::timer_ms`), and not at all while a
//! fullscreen window covers the desktop. The card is rendered unrotated
//! into a bitmap and turned as one picture, so text, hands and photos tilt
//! together; the corners outside the shape are the layered window's colour
//! key, so nothing square shows around a pill or a tilted card.
use super::*;
use crate::widgetcfg::{calendar_grid, photo_files};
use winrust_common::style::glass::{GlassMaterial, glass_surface, glass_tokens};
use winrust_common::widgetfree::{ClockStyle, Free, Kind, Layout, digit_cells, hand_angles, place_abs, place_rel, rotated_bounds, word_clock, ROMAN};

const CLASS: &str = "WinRustFreeWidget";
const KEY: u32 = 0x00FF_00FF; // magenta colour key = transparent, as the wallpaper overlay uses
static WORKERW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

struct Win {
    id: u32,
    hwnd: HWND,
    last: String, // what the last paint showed: a timer repaints only on a change
    timer: u32,   // the wake interval now armed on the window, 0 = none
    photo: usize,
    photos: Vec<String>,
    photo_dir: String,
}

thread_local! {
    static WINS: RefCell<Vec<Win>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) }; // the free lines the windows were built from
    static PAINT_PCT: Cell<i32> = const { Cell::new(100) }; // the scale of the card being painted, for `s()`
}

/// `sc()` at the card's own scale: every offset, radius and font inside a
/// free widget goes through here, so scale resizes the whole drawing.
fn s(v: i32) -> i32 {
    (sc(v) as f32 * PAINT_PCT.with(|p| p.get()) as f32 / 100.0).round() as i32
}

fn layout() -> Layout {
    Layout::parse(&crate::widgets::cfg().free_lines.join("\n"))
}

fn playing() -> bool {
    crate::quick::MEDIA.lock().ok().and_then(|m| m.as_ref().map(|m| m.playing)).unwrap_or(false)
}

/// The wake interval a widget may have right now: its model's, and nothing
/// while a fullscreen window owns the screen (the bar's 1 s tick re-arms
/// it when the desktop is visible again).
fn wake_ms(w: &Free) -> u32 {
    if FULLSCREEN.load(Relaxed) { 0 } else { w.timer_ms(playing()) }
}

/// Builds, removes and re-places the windows to match the arrangement.
/// Called at start, from the personalisation tick and after a menu choice;
/// with no free widgets it destroys what is left and costs nothing.
pub(crate) unsafe fn sync() {
    let c = crate::widgets::cfg();
    SEEN.with_borrow_mut(|seen| *seen = c.free_lines.join("\n"));
    let lay = Layout::parse(&c.free_lines.join("\n"));
    let order: Vec<Free> = lay.paint_order().into_iter().cloned().collect();
    // windows whose widget went away or was switched off go first
    let gone: Vec<HWND> = WINS.with_borrow_mut(|v| {
        let mut gone = Vec::new();
        v.retain(|win| {
            let keep = order.iter().any(|w| w.id == win.id);
            if !keep {
                gone.push(win.hwnd);
            }
            keep
        });
        gone
    });
    for hwnd in gone {
        let was_parented = !GetParent(hwnd).is_null();
        DestroyWindow(hwnd);
        if was_parented {
            refresh_icons();
        }
    }
    // Place and parent each window first, touching neither when it is
    // already where the model says (apply). Stacking is enforced after,
    // and only when it is actually wrong: the old chain re-stacked every
    // widget on every sync starting at HWND_BOTTOM — behind Progman,
    // invisible — so saving a drag (save -> sync) made the dropped
    // widget vanish (run155).
    let mut created_free = false;
    for w in &order {
        let (hwnd, fresh) = match WINS.with_borrow(|v| v.iter().find(|win| win.id == w.id).map(|win| win.hwnd)) {
            Some(hwnd) => (hwnd, false),
            None => match create(w) {
                Some(hwnd) => (hwnd, true),
                None => continue,
            },
        };
        if fresh && !w.locked && !w.click_through {
            created_free = true; // a fresh widget starts at the desktop's bottom, not above the apps
        }
        apply(w, hwnd);
    }
    restack(&order, created_free);
}

/// Enforce the model's stacking (paint order = bottom to top) in each
/// layer, but only when the live z-order disagrees, a widget sits behind
/// the shell desktop, or one was just created. Restacking never moves a
/// window: unlocked widgets settle just above the shell desktop (never
/// HWND_BOTTOM, which is behind it), locked ones as WorkerW children.
unsafe fn restack(order: &[Free], created_free: bool) {
    let hwnd_of = |w: &Free| WINS.with_borrow(|v| v.iter().find(|win| win.id == w.id).map(|win| win.hwnd));
    for locked_layer in [false, true] {
        // desired top-to-bottom in this layer
        let want: Vec<HWND> = order
            .iter()
            .rev()
            .filter(|w| (w.locked || w.click_through) == locked_layer)
            .filter_map(hwnd_of)
            .collect();
        if want.is_empty() {
            continue;
        }
        if locked_layer && workerw().is_null() {
            continue; // no behind-the-icons layer: leave the z-order alone
        }
        // live top-to-bottom among our windows in this layer
        let mut live: Vec<HWND> = Vec::new();
        let mut w = if locked_layer { GetTopWindow(workerw()) } else { GetTopWindow(null_mut()) };
        while !w.is_null() {
            if want.contains(&w) {
                live.push(w);
            }
            w = GetWindow(w, GW_HWNDNEXT);
        }
        let behind = !locked_layer && want.iter().any(|h| crate::desk::behind_desktop(*h));
        if live == want && !behind && (locked_layer || !created_free) {
            continue; // already stacked as saved: leave the z-order alone
        }
        // highest z first: each settle/bottom puts the next one under it
        for hwnd in &want {
            if locked_layer {
                SetWindowPos(*hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
            } else {
                crate::desk::settle_above_desktop(*hwnd);
            }
        }
    }
}

/// Once a second from the bar tick: a hand-edited arrangement applies live,
/// and timers follow visibility and the music state (a paused track's
/// lyrics card has no timer; when it plays again this re-arms it). With no
/// widgets and no free lines this is one string compare.
pub(crate) unsafe fn sync_if_changed() {
    let lines = crate::widgets::cfg().free_lines.join("\n");
    if SEEN.with_borrow(|seen| *seen != lines) {
        sync();
        return;
    }
    // same arrangement: only the wake intervals can have moved
    let lay = Layout::parse(&lines);
    for w in lay.paint_order() {
        let want = wake_ms(w);
        let arm = WINS.with_borrow_mut(|v| match v.iter_mut().find(|win| win.id == w.id) {
            Some(win) if win.timer != want => {
                win.timer = want;
                Some(win.hwnd)
            }
            _ => None,
        });
        if let Some(hwnd) = arm {
            if want > 0 {
                SetTimer(hwnd, 1, want, None);
                InvalidateRect(hwnd, null(), 0); // the content may have moved while it slept
            } else {
                KillTimer(hwnd, 1);
            }
        }
    }
}

unsafe fn create(w: &Free) -> Option<HWND> {
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    }
    let (bw, bh) = rotated_bounds(w.px_size().0, w.px_size().1, w.rotation);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        wide(CLASS).as_ptr(),
        wide(w.kind.name()).as_ptr(),
        WS_POPUP,
        0,
        0,
        sc(bw),
        sc(bh),
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return None;
    }
    WINS.with_borrow_mut(|v| v.push(Win { id: w.id, hwnd, last: String::new(), timer: 0, photo: 0, photos: Vec::new(), photo_dir: String::new() }));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    Some(hwnd)
}

/// The desktop icon view (SHELLDLL_DefView), wherever Explorer put it.
unsafe fn defview() -> HWND {
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if !progman.is_null() {
        let def = FindWindowExW(progman, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            return def;
        }
    }
    static FOUND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    FOUND.store(0, Relaxed);
    unsafe extern "system" fn each(hwnd: HWND, _lp: LPARAM) -> i32 {
        let def = FindWindowExW(hwnd, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            FOUND.store(def as isize, Relaxed);
            return 0;
        }
        1
    }
    EnumWindows(Some(each), 0);
    FOUND.load(Relaxed) as HWND
}

/// Repaint the desktop icons after a widget joins/leaves the layer behind
/// them: correct at once, no click needed, invalidate-only so no flicker.
unsafe fn refresh_icons() {
    let def = defview();
    if !def.is_null() {
        RedrawWindow(def, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
}

/// The layer behind the icons, found once and cached while live+visible;
/// Progman is asked to spawn it (0x052C, 0xD/1) only on a cache miss.
/// Layout decision is `widgetcfg::desktop_layer` (classic next-WorkerW or
/// the Win11 24H2 WorkerW child of Progman); no layer = null and the
/// widget stays top-level at the z-order bottom.
unsafe fn workerw() -> HWND {
    let cached = WORKERW.load(Relaxed) as HWND;
    if !cached.is_null() && IsWindow(cached) != 0 && IsWindowVisible(cached) != 0 {
        return cached;
    }
    WORKERW.store(0, Relaxed);
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if progman.is_null() {
        return null_mut();
    }
    let mut result = 0usize;
    SendMessageTimeoutW(progman, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 200, &mut result);
    let child = FindWindowExW(progman, null_mut(), wide("WorkerW").as_ptr(), null());
    let def = defview();
    let host_class = if def.is_null() {
        String::new()
    } else {
        let host = GetParent(def);
        let mut cls = [0u16; 32];
        let n = if host.is_null() { 0 } else { GetClassNameW(host, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize };
        String::from_utf16_lossy(&cls[..n]).to_string()
    };
    let layer = match crate::widgetcfg::desktop_layer(&host_class, !child.is_null()) {
        crate::widgetcfg::DesktopLayer::ProgmanChild => child,
        crate::widgetcfg::DesktopLayer::Classic => {
            let host = GetParent(def);
            let mut next = FindWindowExW(null_mut(), host, wide("WorkerW").as_ptr(), null());
            if next.is_null() {
                next = host;
            }
            next
        }
        crate::widgetcfg::DesktopLayer::None => null_mut(),
    };
    if !layer.is_null() && IsWindowVisible(layer) != 0 {
        WORKERW.store(layer as isize, Relaxed);
        return layer;
    }
    null_mut()
}

/// Size, place, layer, opacity, click-through and timer from the model.
/// Stacking is restack()'s job, and only when it is wrong: this never
/// re-stacks, and a widget already within permille rounding (<=2 px) of
/// its saved place is not moved, so the save after a drag (save -> sync
/// -> apply) shows it exactly where it was dropped.
unsafe fn apply(w: &Free, hwnd: HWND) {
    let (bw, bh) = rotated_bounds(w.px_size().0, w.px_size().1, w.rotation);
    let (ww, wh) = (sc(bw), sc(bh));
    let mons = crate::appmenu::monitors();
    let m = mons.get(w.monitor).or_else(|| mons.first()).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let (sx, sy) = place_abs(m, (ww, wh), w.rx, w.ry);
    // locked (or click-through) goes behind the icons; unlocked is a normal
    // window at the desktop's bottom so it can be dragged. Parenting
    // changes only on a real transition, never on every sync.
    let parent = if w.locked || w.click_through { workerw() } else { null_mut() };
    let reparented = GetParent(hwnd) != parent;
    if reparented {
        SetParent(hwnd, parent);
    }
    let (x, y) = if parent.is_null() {
        (sx, sy)
    } else {
        let mut pr: RECT = zeroed();
        GetWindowRect(parent, &mut pr);
        (sx - pr.left, sy - pr.top)
    };
    let mut cur: RECT = zeroed();
    GetWindowRect(hwnd, &mut cur);
    let at_place = !reparented && (cur.left - sx).abs() <= 2 && (cur.top - sy).abs() <= 2;
    if at_place && cur.right - cur.left == ww && cur.bottom - cur.top == wh {
        // already shown where it is saved: touch neither place nor z-order
    } else if at_place {
        SetWindowPos(hwnd, null_mut(), 0, 0, ww, wh, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE);
    } else {
        SetWindowPos(hwnd, null_mut(), x, y, ww, wh, SWP_NOACTIVATE | SWP_NOZORDER);
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let want = if w.click_through { ex | WS_EX_TRANSPARENT as isize } else { ex & !(WS_EX_TRANSPARENT as isize) };
    if want != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }
    // the widget's opacity, thinned by the glass material when the look is
    // glass (the tokens decide how see-through a glass surface is)
    let tokens = glass_tokens();
    let material = if tokens.enabled { GlassMaterial::Glass } else { GlassMaterial::Solid };
    let surf = glass_surface(material, w.accent != 0, pal().line, pal().text, accent_of(w));
    let alpha = (w.opacity.clamp(20, 100) as u32 * surf.alpha as u32 / 100) as u8;
    SetLayeredWindowAttributes(hwnd, KEY, alpha, LWA_COLORKEY | LWA_ALPHA);
    let wake = wake_ms(w);
    WINS.with_borrow_mut(|v| {
        if let Some(win) = v.iter_mut().find(|win| win.id == w.id) {
            win.timer = wake;
        }
    });
    if wake > 0 {
        SetTimer(hwnd, 1, wake, None);
    } else {
        KillTimer(hwnd, 1);
    }
    if w.kind == Kind::Photo {
        load_photos(w, hwnd);
    }
    if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    if reparented {
        refresh_icons(); // icons repaint now, not on the next desktop click
    }
    InvalidateRect(hwnd, null(), 0);
}

fn accent_of(w: &Free) -> u32 {
    if w.accent == 0 { winrust_common::style::cartoon_tokens().map_or(pal().accent, |t| t.paw) } else { rgb((w.accent >> 16) as u8, (w.accent >> 8) as u8, w.accent as u8) }
}

fn widget_of(hwnd: HWND) -> Option<Free> {
    let id = WINS.with_borrow(|v| v.iter().find(|win| win.hwnd == hwnd).map(|win| win.id))?;
    layout().widgets.into_iter().find(|w| w.id == id)
}

/// Writes the arrangement back into topbar-widgets.txt, keeping every other
/// choice in the file, and makes the windows follow at once.
unsafe fn save(lay: &Layout) {
    let mut c = crate::widgets::cfg();
    c.free_lines = lay.text().lines().map(str::to_string).collect();
    crate::widgets::save_cfg(&c);
    sync();
}

/// After a drag: the monitor the widget ended on and its permille place on
/// it (snapped when the arrangement asks) go back to the file.
unsafe fn save_place(hwnd: HWND) {
    let Some(w) = widget_of(hwnd) else { return };
    if w.locked {
        return;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    let mons = crate::appmenu::monitors();
    let i = crate::desk::drop_monitor(&mons, r); // largest overlap, not the centre point
    let m = mons.get(i).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let mut lay = layout();
    let grid = if lay.snap { lay.grid } else { 0 };
    let (rx, ry) = place_rel(m, (r.right - r.left, r.bottom - r.top), r.left, r.top, grid);
    if let Some(widget) = lay.widgets.iter_mut().find(|x| x.id == w.id) {
        (widget.monitor, widget.rx, widget.ry) = (i, rx, ry);
    }
    save(&lay);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(w) = widget_of(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_PAINT => {
            paint(hwnd, &w);
            0
        }
        WM_TIMER => {
            if FULLSCREEN.load(Relaxed) {
                KillTimer(hwnd, 1); // hidden: no wake until the bar tick re-arms it
                WINS.with_borrow_mut(|v| {
                    if let Some(win) = v.iter_mut().find(|win| win.id == w.id) {
                        win.timer = 0;
                    }
                });
                return 0;
            }
            if w.kind == Kind::Photo && w.photo_mins > 0 {
                // the auto-change timer the owner set: next picture, and
                // only this widget wakes for it
                load_photos(&w, hwnd);
                let changed = WINS.with_borrow_mut(|v| match v.iter_mut().find(|win| win.id == w.id) {
                    Some(win) if win.photos.len() > 1 => {
                        win.photo = (win.photo + 1) % win.photos.len();
                        true
                    }
                    _ => false,
                });
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            let now = content(&w);
            let changed = WINS.with_borrow_mut(|v| {
                v.iter_mut().find(|win| win.id == w.id).is_some_and(|win| std::mem::replace(&mut win.last, now.clone()) != now)
            });
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_NCHITTEST => {
            if w.click_through {
                HTTRANSPARENT as LRESULT
            } else if w.locked {
                HTCLIENT as LRESULT // locked: no drag, the menu still works
            } else if w.kind == Kind::Music {
                // the whole card drags except the bottom transport strip,
                // whose thirds keep their clicks (prev / play / next)
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                let y = (lp >> 16) as i16 as i32;
                PAINT_PCT.with(|p| p.set(w.scale as i32));
                if y > r.bottom - s(44) { HTCLIENT as LRESULT } else { HTCAPTION as LRESULT }
            } else {
                // every other kind drags by its whole card, photo and note
                // included: double-click is next-picture / edit-note, so
                // arranging never fights the card's own action
                HTCAPTION as LRESULT
            }
        }
        WM_LBUTTONUP => {
            if w.kind == Kind::Note && w.locked && !w.click_through {
                // locked behind the icons a click still edits; unlocked the
                // card drags and double-click (or the menu) edits instead
                edit_note(hwnd, &w);
                return 0;
            }
            if !w.locked && !w.click_through {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                match w.kind {
                    Kind::Music => {
                        let mut r: RECT = zeroed();
                        GetClientRect(hwnd, &mut r);
                        let third = ((r.right - r.left) / 3).max(1);
                        crate::quick::media(if x < third { 0 } else if x < third * 2 { 1 } else { 2 });
                        InvalidateRect(hwnd, null(), 0);
                    }
                    Kind::Photo => {
                        let _ = y;
                        let changed = WINS.with_borrow_mut(|v| match v.iter_mut().find(|win| win.id == w.id) {
                            Some(win) if win.photos.len() > 1 => {
                                win.photo = (win.photo + 1) % win.photos.len();
                                true
                            }
                            _ => false,
                        });
                        if changed {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if !w.click_through {
                match w.kind {
                    Kind::Note => edit_note(hwnd, &w),
                    Kind::Photo => {
                        let changed = WINS.with_borrow_mut(|v| match v.iter_mut().find(|win| win.id == w.id) {
                            Some(win) if win.photos.len() > 1 => {
                                win.photo = (win.photo + 1) % win.photos.len();
                                true
                            }
                            _ => false,
                        });
                        if changed {
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_RBUTTONUP => {
            menu(hwnd, &w);
            0
        }
        WM_EXITSIZEMOVE => {
            // Save only: the widget stays exactly where it was dropped.
            // HWND_BOTTOM here put it behind Progman and it vanished
            // (run155); the save's sync restacks only if the model's
            // stacking is actually wrong, and then just above the shell
            // desktop, never behind it. No icon repaint is owed either:
            // an unlocked widget was never in the icons' layer.
            save_place(hwnd);
            0
        }
        WM_DISPLAYCHANGE => {
            sync(); // the same permille share of the (new) monitor size
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// The widget's own menu: lock, click-through, opacity, stacking, hide.
/// The same choices Settings writes, saved to the same lines.
unsafe fn menu(hwnd: HWND, w: &Free) {
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    let item = |id: usize, label: &str, on: bool| {
        AppendMenuW(m, MF_STRING | if on { MF_CHECKED } else { 0 }, id, wide(label).as_ptr());
    };
    item(1, t!("Закрепить (за значками)", "Lock (behind the icons)", ja: "固定（アイコンの後ろ）", pt: "Bloquear (atrás dos ícones)", zh: "锁定（图标后面）", cs: "Zamknout (za ikonami)", es: "Bloquear (detrás de los iconos)", de: "Sperren (hinter den Symbolen)", fr: "Verrouiller (derrière les icônes)", tr: "Kilitle (simgelerin arkasında)", tw: "鎖定（圖示後面）", ko: "잠금(아이콘 뒤)"), w.locked);
    if w.kind == Kind::Note {
        item(8, t!("Редактировать заметку…", "Edit note…", ja: "メモを編集…", pt: "Editar nota…", zh: "编辑便签…", cs: "Upravit poznámku…", es: "Editar nota…", de: "Notiz bearbeiten…", fr: "Modifier la note…", tr: "Notu düzenle…", tw: "編輯便條…", ko: "메모 편집…", id: "Edit catatan…"), false);
        AppendMenuW(m, MF_SEPARATOR, 0, null());
    }
    item(2, t!("Пропускать клики", "Click through", ja: "クリックを透過", pt: "Cliques atravessam", zh: "点击穿透", cs: "Kliknutí procházejí", es: "Los clics atraviesan", de: "Klicks durchlassen", fr: "Les clics traversent", tr: "Tıklamalar geçer", tw: "點擊穿透", ko: "클릭 통과"), w.click_through);
    item(3, t!("Прозрачнее", "More transparent", ja: "もっと透明に", pt: "Mais transparente", zh: "更透明", cs: "Průhlednější", es: "Más transparente", de: "Transparenter", fr: "Plus transparent", tr: "Daha saydam", tw: "更透明", ko: "더 투명하게"), false);
    item(4, t!("Плотнее", "Less transparent", ja: "もっと不透明に", pt: "Menos transparente", zh: "更不透明", cs: "Méně průhledné", es: "Menos transparente", de: "Weniger transparent", fr: "Moins transparent", tr: "Daha az saydam", tw: "更不透明", ko: "덜 투명하게"), false);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    item(6, t!("Выше остальных", "Bring forward", ja: "前面へ", pt: "Trazer para a frente", zh: "移到前面", cs: "Přesunout dopředu", es: "Traer al frente", de: "Nach vorne", fr: "Mettre devant", tr: "Öne getir", tw: "移到前面", ko: "앞으로 가져오기"), false);
    item(7, t!("Ниже остальных", "Send back", ja: "背面へ", pt: "Enviar para trás", zh: "移到后面", cs: "Přesunout dozadu", es: "Enviar atrás", de: "Nach hinten", fr: "Mettre derrière", tr: "Arkaya gönder", tw: "移到後面", ko: "뒤로 보내기"), false);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    item(9, t!("Прилипать к сетке", "Snap to grid when dragging", ja: "ドラッグ時にグリッドへ吸着", pt: "Encaixar na grade ao arrastar", zh: "拖动时对齐网格", cs: "Při tažení přichytit k mřížce", es: "Ajustar a la cuadrícula al arrastrar", de: "Beim Ziehen am Raster einrasten", fr: "Aligner sur la grille en glissant", tr: "Sürüklerken ızgaraya yapış", tw: "拖曳時對齊格線", ko: "드래그 시 격자에 맞추기", id: "Menempel ke kisi saat digeser"), layout().snap);
    item(5, t!("Скрыть виджет", "Hide this widget", ja: "ウィジェットを隠す", pt: "Ocultar widget", zh: "隐藏小组件", cs: "Skrýt widget", es: "Ocultar widget", de: "Widget ausblenden", fr: "Masquer le widget", tr: "Widget'ı gizle", tw: "隱藏小工具", ko: "위젯 숨기기"), false);
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, null_mut());
    DestroyMenu(m);
    if id == 0 {
        return;
    }
    if id == 8 {
        edit_note(hwnd, w);
        return;
    }
    let mut lay = layout();
    if id == 9 {
        lay.snap = !lay.snap;
        save(&lay);
        return;
    }
    let Some(widget) = lay.widgets.iter_mut().find(|x| x.id == w.id) else { return };
    match id {
        1 => widget.locked = !widget.locked,
        2 => widget.click_through = !widget.click_through,
        3 => widget.opacity = widget.opacity.saturating_sub(10).max(20),
        4 => widget.opacity = (widget.opacity + 10).min(100),
        5 => widget.on = false,
        6 => widget.z = (widget.z + 1).min(100),
        7 => widget.z = (widget.z - 1).max(-100),
        _ => return,
    }
    save(&lay);
}


// ---------- the note editor: click the card, type, it persists ----------

const NOTE_CLASS: &str = "WinRustFreeNoteEdit";
thread_local! {
    static NOTE_EDIT: Cell<(isize, isize, u32, bool)> = const { Cell::new((0, 0, 0, false)) }; // window, EDIT, widget id, saved
}

/// Opens the note's editor over the card: a glass window with a real
/// multiline EDIT in the card's colours, Save/Cancel, Esc cancels and
/// Ctrl+Enter saves. Saving writes the widget's own `text` back into
/// topbar-widgets.txt (the same lines Settings and the drag write), so
/// the words survive a restart and the next paint shows them. A note
/// that was showing the shared fixed-card text gets its own words from
/// the first save; the shared file is left alone.
unsafe fn edit_note(owner: HWND, w: &Free) {
    if NOTE_EDIT.with(|c| c.get().0) != 0 {
        let win = NOTE_EDIT.with(|c| c.get().0) as HWND;
        SetForegroundWindow(win);
        return; // one editor at a time, brought forward instead of doubled
    }
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(note_proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: wide(NOTE_CLASS).as_ptr(), ..zeroed() });
    }
    let mut r: RECT = zeroed();
    GetWindowRect(owner, &mut r);
    let (ww, wh) = (sc(360), sc(280));
    let work = {
        let mut wa: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0) != 0 { wa } else { RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) } }
    };
    let x = ((r.left + r.right - ww) / 2).clamp(work.left + sc(6), (work.right - ww - sc(6)).max(work.left));
    let y = ((r.top + r.bottom - wh) / 2).clamp(work.top + sc(6), (work.bottom - wh - sc(6)).max(work.top));
    let title = t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모", id: "Catatan");
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, wide(NOTE_CLASS).as_ptr(), wide(title).as_ptr(), WS_POPUP | WS_CAPTION | WS_SYSMENU, x, y, ww, wh, null_mut(), null_mut(), GetModuleHandleW(null()), null());
    if hwnd.is_null() {
        return;
    }
    // cartoon/square: no acrylic leaking across styles (the editor
    // paints its own solid colours either way)
    if winrust_common::style::cartoon_tokens().is_some() || style().square() {
        i18n::style::set_glass(hwnd, 0, None);
    } else {
        let tokens = glass_tokens();
        i18n::style::set_glass(hwnd, pal().bg, Some(tokens.blur_alpha));
    }
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    // ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN, capped at the layout's
    // own text cap so a save never silently truncates what was typed
    let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), wide(&note_of(w)).as_ptr(), WS_CHILD | WS_VISIBLE | WS_VSCROLL | 0x0004 | 0x0040 | 0x1000, sc(12), sc(12), (cr.right - sc(24)).max(1), (cr.bottom - sc(64)).max(1), hwnd, 1 as HMENU, GetModuleHandleW(null()), null());
    let save_label = t!("Сохранить", "Save", ja: "保存", pt: "Guardar", zh: "保存", cs: "Uložit", es: "Guardar", de: "Speichern", fr: "Enregistrer", tr: "Kaydet", tw: "儲存", ko: "저장", id: "Simpan");
    let cancel_label = t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "Vazgeç", tw: "取消", ko: "취소", id: "Batal");
    let bw = sc(104);
    CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(cancel_label).as_ptr(), WS_CHILD | WS_VISIBLE, cr.right - sc(12) - bw, cr.bottom - sc(44), bw, sc(32), hwnd, 3 as HMENU, GetModuleHandleW(null()), null());
    CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(save_label).as_ptr(), WS_CHILD | WS_VISIBLE | 0x0001 /* BS_DEFPUSHBUTTON */, cr.right - sc(20) - bw * 2, cr.bottom - sc(44), bw, sc(32), hwnd, 2 as HMENU, GetModuleHandleW(null()), null());
    if !edit.is_null() {
        SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, 2000, 0);
        SendMessageW(edit, WM_SETFONT, bar_fonts()[0] as WPARAM, 1); // the bar's own UI font, shared
        // caret at the end, ready to keep typing
        let len = GetWindowTextLengthW(edit);
        SendMessageW(edit, 0x00B1 /* EM_SETSEL */, len as WPARAM, len as LPARAM);
    }
    NOTE_EDIT.with(|c| c.set((hwnd as isize, edit as isize, w.id, false)));
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    if !edit.is_null() {
        SetFocus(edit);
    }
    // modal in effect: the bar's other windows keep painting through the
    // same loop, and the editor is the only thing that takes input focus
    let mut msg: MSG = zeroed();
    while NOTE_EDIT.with(|c| c.get().0) != 0 && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if msg.message == WM_QUIT {
            PostQuitMessage(msg.wParam as i32); // not ours to swallow
            break;
        }
        if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
            DestroyWindow(hwnd);
            break;
        }
        if msg.message == WM_KEYDOWN && msg.wParam == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) < 0 {
            note_save();
            break;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// Reads the EDIT and writes it into the widget's own text, then closes.
unsafe fn note_save() {
    let (win, edit, id, _) = NOTE_EDIT.with(|c| c.get());
    if win == 0 {
        return;
    }
    let mut buf = vec![0u16; 2100];
    let n = if edit != 0 { GetWindowTextW(edit as HWND, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize } else { 0 };
    let text: String = String::from_utf16_lossy(&buf[..n]).replace("\r\n", "\n").chars().take(2000).collect();
    let mut lay = layout();
    if let Some(widget) = lay.widgets.iter_mut().find(|x| x.id == id) {
        widget.text = text;
        save(&lay); // writes topbar-widgets.txt and re-syncs the windows
    }
    NOTE_EDIT.with(|c| c.set((win, edit, id, true)));
    DestroyWindow(win as HWND);
}

unsafe extern "system" fn note_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            match wp & 0xffff {
                2 => note_save(),
                3 => { DestroyWindow(hwnd); }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            // the EDIT in the glass card's colours, not stock white
            let dc = wp as HDC;
            SetTextColor(dc, pal().text);
            let want = mix(pal().bg, pal().hover, 0.55);
            SetBkColor(dc, want);
            thread_local! { static BRUSH: Cell<(u32, isize)> = const { Cell::new((0, 0)) }; }
            BRUSH.with(|b| {
                let (was, brush) = b.get();
                if was != want || brush == 0 {
                    if brush != 0 {
                        DeleteObject(brush as HGDIOBJ);
                    }
                    b.set((want, CreateSolidBrush(want) as isize));
                }
                b.get().1 as LRESULT
            })
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if NOTE_EDIT.with(|c| c.get().0) == hwnd as isize {
                NOTE_EDIT.with(|c| c.set((0, 0, 0, false)));
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------- honest data: the same sources the fixed cards read ----------

fn now_time() -> SYSTEMTIME {
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    t
}

/// The weather place: the bar's choice, then the personalisation place.
/// Neither set = nothing is fetched, and the card says so.
fn weather_key() -> Option<String> {
    crate::widgets::cfg().weather_key().or_else(|| {
        let place = crate::personal_ui::cfg().weather_place;
        (!place.trim().is_empty()).then(|| place.trim().to_string())
    })
}

fn agenda_lines() -> Vec<String> {
    let now = crate::rem::now();
    let mut out: Vec<String> = crate::rem::on_day((now.0, now.1, now.2))
        .into_iter()
        .filter(|r| (r.at.3, r.at.4) >= (now.3, now.4))
        .map(|r| format!("{:02}:{:02}  {}", r.at.3, r.at.4, r.text))
        .collect();
    if out.len() < 4 {
        let (mut y, mut m, mut d) = (now.0, now.1 as u32, now.2 as u32);
        if d < winrust_common::personal::days_in_month(y, m) {
            d += 1;
        } else if m < 12 {
            m += 1;
            d = 1;
        } else {
            y += 1;
            m = 1;
            d = 1;
        }
        for r in crate::rem::on_day((y, m as i32, d as i32)) {
            if out.len() >= 4 {
                break;
            }
            out.push(format!("{:02}:{:02}  {}", r.at.3, r.at.4, r.text));
        }
    }
    out.truncate(4);
    out
}

/// CPU and RAM percent, recomputed at most every second and a half and
/// shared between the timer and the paint; its own readings, so it never
/// disturbs the bar pills' or the fixed cards' deltas.
fn cpu_ram() -> (u32, u32) {
    use windows_sys::Win32::System::{SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX}, Threading::GetSystemTimes};
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u32, u32)>> = Mutex::new(None);
    let mut slot = WAS.lock().unwrap();
    if let Some((_, _, at, cpu, ram)) = *slot {
        if at.elapsed().as_millis() < 1500 {
            return (cpu, ram);
        }
    }
    let mut t: [FILETIME; 3] = unsafe { zeroed() };
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let now = (n(&t[0]), n(&t[1]) + n(&t[2]));
    let cpu = match *slot {
        Some((idle, total, _, _, _)) => crate::widgets::busy((idle, total), now) as u32,
        None => 0,
    };
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    *slot = Some((now.0, now.1, std::time::Instant::now(), cpu, m.dwMemoryLoad));
    (cpu, m.dwMemoryLoad)
}

/// Whole-computer throughput rates, recomputed at most once a second.
fn net_rates() -> (u64, u64) {
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u64, u64)>> = Mutex::new(None);
    let (rx, tx) = crate::widgets::net_octets();
    let now = std::time::Instant::now();
    let mut slot = WAS.lock().unwrap();
    match *slot {
        Some((_, _, at, d, u)) if now.duration_since(at).as_secs_f64() < 1.0 => (d, u),
        Some((r0, t0, at, _, _)) => {
            let secs = now.duration_since(at).as_secs_f64().max(0.001);
            let rates = ((rx.saturating_sub(r0) as f64 / secs) as u64, (tx.saturating_sub(t0) as f64 / secs) as u64);
            *slot = Some((rx, tx, now, rates.0, rates.1));
            rates
        }
        None => {
            *slot = Some((rx, tx, now, 0, 0));
            (0, 0)
        }
    }
}

/// (drive label, free bytes, total bytes) for the widget's own path when it
/// names one (`D:` or a folder), else the system drive.
fn disk_space(w: &Free) -> (String, u64, u64) {
    let own = w.text.trim();
    let root = if own.is_empty() {
        format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()))
    } else if own.ends_with('\\') {
        own.to_string()
    } else {
        format!("{own}\\")
    };
    let wide_root: Vec<u16> = root.encode_utf16().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide_root.as_ptr(), &mut free, &mut total, null_mut());
    }
    (root.trim_end_matches('\\').to_string(), free, total)
}

/// The shared media session, read on a worker at most one at a time (the
/// same pattern as the fixed music card); paint and timer only look at the
/// last answer.
fn media() -> Option<crate::quick::Media> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let due = {
        let mut last = LAST.lock().unwrap();
        let due = last.is_none_or(|at| at.elapsed().as_millis() >= 1000);
        if due {
            *last = Some(std::time::Instant::now());
        }
        due
    };
    if due && !BUSY.swap(true, Relaxed) {
        let spawned = std::thread::Builder::new().name("free-music".into()).spawn(|| {
            crate::quick::read_media();
            BUSY.store(false, Relaxed);
        });
        if spawned.is_err() {
            BUSY.store(false, Relaxed);
        }
    }
    crate::quick::MEDIA.lock().ok().and_then(|m| m.clone()).filter(|m| !m.title.is_empty())
}

fn media_pos(m: &crate::quick::Media) -> i64 {
    let pos = if m.playing { m.pos + crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { m.pos };
    pos.clamp(0, m.len.max(0))
}

/// The countdown's (label, date): the widget's own text wins when it starts
/// with a `YYYY-MM-DD` date (`2027-01-01 New year`), else the
/// personalisation countdown Settings already holds.
fn countdown_of(w: &Free) -> (String, Option<(i32, u32, u32)>) {
    let text = w.text.trim();
    if let Some((date, label)) = text.split_once(char::is_whitespace) {
        if let Some(d) = winrust_common::personal::parse_countdown_date(date) {
            return (label.trim().to_string(), Some(d));
        }
    }
    if let Some(d) = winrust_common::personal::parse_countdown_date(text) {
        return (String::new(), Some(d));
    }
    let cfg = crate::personal_ui::cfg();
    (cfg.countdown_label.clone(), winrust_common::personal::parse_countdown_date(&cfg.countdown_date))
}

fn note_of(w: &Free) -> String {
    if !w.text.trim().is_empty() {
        return w.text.clone();
    }
    // no words of its own: the fixed note card's text, so the two agree
    std::fs::read_to_string(appdata_file("topbar-widget-note.txt")).unwrap_or_default().chars().take(4000).collect()
}

fn photo_dir_of(w: &Free) -> String {
    let own = w.text.trim();
    if own.is_empty() { crate::widgets::cfg().photo_dir.trim().to_string() } else { own.to_string() }
}

/// (Re)lists the photo folder when it changed; the listing is the only
/// folder walk, once per change. The picture changes on a click
/// (unlocked), when the folder does, or on the auto-change timer the
/// owner set (`photo_mins`, default 0 = no timer at all).
unsafe fn load_photos(w: &Free, hwnd: HWND) {
    let dir = photo_dir_of(w);
    let changed = WINS.with_borrow_mut(|v| {
        let Some(win) = v.iter_mut().find(|win| win.hwnd == hwnd) else { return false };
        if win.photo_dir == dir {
            return false;
        }
        win.photo_dir = dir.clone();
        win.photos = std::fs::read_dir(&dir)
            .map(|rd| photo_files(rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string())))
            .unwrap_or_default();
        win.photo = 0;
        true
    });
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
}

/// What the card shows now, as one string: the timer compares it with the
/// last paint and repaints only on a change, so a minute clock wakes every
/// five seconds and paints once a minute.
fn content(w: &Free) -> String {
    let t = now_time();
    match w.kind {
        Kind::Clock => {
            if w.clock.ticks_seconds() {
                format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
            } else {
                format!("{:02}:{:02} {:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear)
            }
        }
        Kind::Calendar => format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay),
        Kind::Weather => {
            if let Some(key) = weather_key() {
                crate::weather::ensure_fresh(&key);
            }
            match crate::weather::current() {
                Some((wx, stale)) => format!("{:.0}|{}|{}|{}", wx.temp, wx.code, wx.place, stale),
                None if weather_key().is_none() => "no-place".into(),
                None => "waiting".into(),
            }
        }
        Kind::Note => note_of(w),
        Kind::System => {
            let (cpu, ram) = cpu_ram();
            let (down, up) = net_rates();
            format!("{cpu}|{ram}|{}|{}", crate::widgets::rate(down), crate::widgets::rate(up))
        }
        Kind::Disk => {
            let (drive, free, total) = disk_space(w);
            format!("{drive}|{free}|{total}")
        }
        Kind::Network => {
            let (down, up) = net_rates();
            format!("{:?}|{}|{}", crate::net(), crate::widgets::rate(down), crate::widgets::rate(up))
        }
        Kind::Music | Kind::Lyrics => match media() {
            // the position in whole seconds: the karaoke sweep and the
            // progress bar move on the 250 ms timer, the repaint follows
            Some(m) => format!("{}|{}|{}|{}", m.title, m.artist, m.playing as u8, media_pos(&m) / 250),
            None => String::new(),
        },
        Kind::Photo => {
            let at = WINS.with_borrow(|v| v.iter().find(|win| win.id == w.id).map_or(0, |win| win.photo));
            format!("{}|{at}", photo_dir_of(w))
        }
        Kind::Agenda => agenda_lines().join("\n"),
        Kind::Countdown => {
            let (label, date) = countdown_of(w);
            format!("{label}|{date:?}|{}-{}-{}", t.wYear, t.wMonth, t.wDay)
        }
    }
}

// ---------- paint ----------

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

unsafe fn font(px: i32, weight: i32) -> HFONT {
    CreateFontW(-s(px).max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
}

unsafe fn line(dc: HDC, text: &str, r: RECT, c: u32, px: i32, weight: i32, flags: u32) {
    let f = font(px, weight);
    let old = SelectObject(dc, f);
    winrust_common::dwrite::draw_text(dc, text, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    DeleteObject(f);
}

/// A rounded-rect fill honouring the widget's own shape even in a square
/// bar style (`fill` would flatten every radius there).
unsafe fn fill_shape(dc: HDC, r: RECT, c: u32, rad: i32) {
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// The corner diameter for the widget's shape: rounded follows the glass
/// tokens' large radius, pill rounds the short side fully, square is
/// square, round is most of the way to a pill.
fn shape_rad(w: &Free, cr: RECT) -> i32 {
    let short = (cr.right - cr.left).min(cr.bottom - cr.top);
    match w.shape {
        1 => short,
        2 => 0,
        3 => (short * 3 / 4).max(s(36)),
        _ => s(glass_tokens().radius_large.max(8) as i32 * 2),
    }
}

unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        fill_shape(dc, r, c, (r.right - r.left).min(r.bottom - r.top));
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    GdipFillEllipse(g, br as *mut GpBrush, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

unsafe fn disc(dc: HDC, cx: i32, cy: i32, r: i32, c: u32) {
    if r > 0 {
        oval(dc, RECT { left: cx - r, top: cy - r, right: cx + r, bottom: cy + r }, c);
    }
}

unsafe fn seg(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawLine(g, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn ring(dc: HDC, cx: i32, cy: i32, r: i32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if r <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawArc(g, pen, (cx - r) as f32, (cy - r) as f32, (r * 2) as f32, (r * 2) as f32, 0.0, 360.0);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    let pts: Vec<POINT> = pts.iter().map(|&(x, y)| POINT { x, y }).collect();
    let b = CreateSolidBrush(c);
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
    Polygon(dc, pts.as_ptr(), pts.len() as i32);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(b);
}

unsafe fn cloud(dc: HDC, cx: i32, cy: i32, w: i32, c: u32) {
    disc(dc, cx - w / 4, cy, w / 4, c);
    disc(dc, cx, cy - w / 8, w / 3, c);
    disc(dc, cx + w / 4, cy, w / 4, c);
    fill_shape(dc, RECT { left: cx - w / 2, right: cx + w / 2, top: cy, bottom: cy + w / 5 }, c, w / 5);
}

/// The weather mark, drawn: sun, cloud, rain, snow or storm by WMO code.
unsafe fn weather_mark(dc: HDC, cx: i32, cy: i32, code: i32, acc: u32) {
    let p = pal();
    let sun = rgb(245, 180, 60);
    match code {
        0 | 1 => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                seg(dc, cx + (a.sin() * s(22) as f32) as i32, cy - (a.cos() * s(22) as f32) as i32, cx + (a.sin() * s(30) as f32) as i32, cy - (a.cos() * s(30) as f32) as i32, sun, s(3));
            }
            disc(dc, cx, cy, s(16), sun);
        }
        2 => {
            disc(dc, cx - s(14), cy - s(12), s(12), sun);
            cloud(dc, cx + s(4), cy + s(6), s(56), mix(p.text, p.bg, 0.25));
        }
        71 | 73 | 75 | 77 | 85 | 86 => {
            cloud(dc, cx, cy - s(8), s(56), mix(p.text, p.bg, 0.25));
            for i in -1..=1 {
                disc(dc, cx + i * s(16), cy + s(18), s(3), p.text);
                disc(dc, cx + i * s(16) + s(8), cy + s(28), s(3), p.text);
            }
        }
        95 | 96 | 99 => {
            cloud(dc, cx, cy - s(10), s(56), mix(p.text, p.bg, 0.35));
            poly(dc, &[(cx + s(4), cy + s(8)), (cx - s(8), cy + s(26)), (cx, cy + s(26)), (cx - s(4), cy + s(40)), (cx + s(10), cy + s(20)), (cx + s(2), cy + s(20))], sun);
        }
        45 | 48 => {
            for i in 0..3 {
                let y = cy - s(14) + i * s(14);
                seg(dc, cx - s(26), y, cx + s(26), y, mix(p.text, p.bg, 0.4), s(4));
            }
        }
        _ => {
            // drizzle and rain; an unknown code still gets the cloud alone
            cloud(dc, cx, cy - s(8), s(56), mix(p.text, p.bg, 0.25));
            if code >= 51 {
                for i in -1..=1 {
                    seg(dc, cx + i * s(16), cy + s(14), cx + i * s(16) - s(4), cy + s(28), acc, s(3));
                }
            }
        }
    }
}

fn title_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        Kind::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
        Kind::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨"),
        Kind::Note => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모"),
        Kind::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
        Kind::Disk => t!("Диск", "Disk", ja: "ディスク", pt: "Disco", zh: "磁盘", cs: "Disk", es: "Disco", de: "Datenträger", fr: "Disque", tr: "Disk", tw: "磁碟", ko: "디스크"),
        Kind::Network => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
        Kind::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"),
        Kind::Lyrics => t!("Текст песни", "Lyrics", ja: "歌詞", pt: "Letra", zh: "歌词", cs: "Text písně", es: "Letra", de: "Songtext", fr: "Paroles", tr: "Şarkı sözü", tw: "歌詞", ko: "가사"),
        Kind::Photo => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진"),
        Kind::Agenda => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정"),
        Kind::Countdown => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운"),
    }
}

/// Renders the card unrotated into a bitmap, then turns the whole picture
/// by the widget's rotation into the window. Outside the shape (and
/// outside the tilted card) stays the colour key: transparent.
unsafe fn paint(hwnd: HWND, w: &Free) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let (cw, ch) = (sc(w.px_size().0), sc(w.px_size().1));
    PAINT_PCT.with(|p| p.set(w.scale as i32));
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, cw.max(1), ch.max(1));
    let old_bmp = SelectObject(mem, bmp);
    let key_brush = CreateSolidBrush(KEY);
    FillRect(mem, &RECT { left: 0, top: 0, right: cw, bottom: ch }, key_brush);
    DeleteObject(key_brush);
    paint_card(mem, RECT { left: 0, top: 0, right: cw, bottom: ch }, w);
    // the window itself: key everywhere, then the card (turned if asked)
    let key_brush = CreateSolidBrush(KEY);
    FillRect(dc, &cr, key_brush);
    DeleteObject(key_brush);
    let (cx, cy) = ((cr.right - cr.left) / 2, (cr.bottom - cr.top) / 2);
    if w.rotation == 0 {
        BitBlt(dc, cx - cw / 2, cy - ch / 2, cw, ch, mem, 0, 0, SRCCOPY);
    } else {
        use windows_sys::Win32::Graphics::GdiPlus::{
            GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipDrawImageRectI, GdipRotateWorldTransform, GdipSetInterpolationMode, GdipTranslateWorldTransform,
            GpBitmap, GpImage, InterpolationModeHighQualityBicubic, MatrixOrderAppend,
        };
        let mut g: *mut GpGraphics = null_mut();
        let mut img: *mut GpBitmap = null_mut();
        if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() && GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut img) == 0 && !img.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            // rotate first, then move to the centre: the card turns in place
            GdipRotateWorldTransform(g, w.rotation as f32, MatrixOrderAppend);
            GdipTranslateWorldTransform(g, cx as f32, cy as f32, MatrixOrderAppend);
            GdipDrawImageRectI(g, img as *mut GpImage, -cw / 2, -ch / 2, cw, ch);
            GdipDisposeImage(img as *mut GpImage);
            GdipDeleteGraphics(g);
        } else {
            BitBlt(dc, cx - cw / 2, cy - ch / 2, cw, ch, mem, 0, 0, SRCCOPY);
        }
    }
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

/// One card, unrotated, in `cr`: glass surface, shape clip, accent mark,
/// title, then the kind's own drawing in the body.
unsafe fn paint_card(dc: HDC, cr: RECT, w: &Free) {
    let p = pal();
    let acc = accent_of(w);
    let tokens = glass_tokens();
    let material = if tokens.enabled { GlassMaterial::Glass } else { GlassMaterial::Solid };
    let surf = glass_surface(material, w.accent != 0, p.line, p.text, acc);
    // solid rounded card by default; glass only when the glass tokens are
    // actually on (the owner's chosen look), never forced by the widget
    let cartoon = winrust_common::style::cartoon_tokens();
    let base = if tokens.enabled { mix(tokens.tint, p.hover, 0.25) } else { mix(p.bg, p.hover, 0.35) };
    let surface = cartoon.map_or(mix(base, acc, surf.tint_mix), |t| t.surface);
    let m = s(6);
    let cr = RECT { left: cr.left + m, top: cr.top + m, right: cr.right - m, bottom: cr.bottom - m };
    let rad = shape_rad(w, cr);
    if w.shape != 2 {
        fill_shape(dc, RECT { top: cr.top + s(3), bottom: cr.bottom + s(3), ..cr }, mix(p.bg, rgb(0, 0, 0), 0.45), rad);
    }
    // clip to the shape so a photo or a bar never paints square corners
    let clip = if rad <= 0 {
        CreateRectRgn(cr.left, cr.top, cr.right, cr.bottom)
    } else if w.shape == 3 {
        CreateEllipticRgn(cr.left, cr.top, cr.right, cr.bottom)
    } else {
        CreateRoundRectRgn(cr.left, cr.top, cr.right + 1, cr.bottom + 1, rad, rad)
    };
    SelectClipRgn(dc, clip);
    fill_shape(dc, cr, surface, rad);
    if tokens.enabled {
        // a hairline rim where the glass catches the light, inset past the curve
        let inset = (rad / 4).max(s(10));
        fill_shape(dc, RECT { left: cr.left + inset, right: cr.right - inset, top: cr.top + s(1), bottom: cr.top + s(2) }, mix(surface, p.text, tokens.highlight_mix + 0.25), s(2));
    }
    // pill and round cards curve away at the sides: the content steps in
    let pad = if matches!(w.shape, 1 | 3) { s(26) } else { s(14) };
    fill_shape(dc, RECT { left: cr.left + pad, right: cr.left + pad + s(24), top: cr.top + s(12), bottom: cr.top + s(16) }, acc, s(4));
    let inner = RECT { left: cr.left + pad, right: cr.right - pad, top: cr.top + s(20), bottom: cr.bottom - if matches!(w.shape, 1 | 3) { s(24) } else { s(10) } };
    let title_c = if w.accent == 0 { p.dim } else { mix(acc, p.text, 0.2) };
    line(dc, title_of(w.kind), RECT { top: cr.top + s(18), bottom: cr.top + s(40), ..inner }, title_c, 12, 600, DT_LEFT);
    let body = RECT { top: cr.top + s(42), ..inner };
    paint_kind(dc, body, w, acc, surface);
    SelectClipRgn(dc, null_mut());
    DeleteObject(clip);
    // the shape's own outline: always a hairline so the card edge reads on
    // any wallpaper, glass border colour when glass, lifted surface else
    let border = cartoon.map_or(if tokens.enabled { surf.border } else { mix(surface, p.text, 0.18) }, |t| t.outline);
    if border != surface {
        if w.shape == 3 {
            ring(dc, (cr.left + cr.right) / 2, (cr.top + cr.bottom) / 2, (cr.right - cr.left).min(cr.bottom - cr.top) / 2 - 1, border, 1);
        } else {
            ring_outline(dc, cr, rad, border);
        }
    }
}

/// A rounded-rect outline (the card's border), drawn as a GDI+ path stroke.
unsafe fn ring_outline(dc: HDC, r: RECT, rad: i32, c: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::GdipDrawPath;
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let mut g: *mut GpGraphics = null_mut();
    if w <= 2.0 || h <= 2.0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let d = (rad as f32).min(w).min(h).max(0.0);
    let (x, y) = (r.left as f32 + 0.5, r.top as f32 + 0.5);
    let (w, h) = (w - 1.0, h - 1.0);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if d <= 0.0 {
        GdipAddPathArc(path, x, y, 1.0, 1.0, 180.0, 90.0);
        GdipAddPathArc(path, x + w - 1.0, y, 1.0, 1.0, 270.0, 90.0);
        GdipAddPathArc(path, x + w - 1.0, y + h - 1.0, 1.0, 1.0, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - 1.0, 1.0, 1.0, 90.0, 90.0);
    } else {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    }
    GdipClosePathFigure(path);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), 1.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawPath(g, pen, path);
        GdipDeletePen(pen);
    }
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

unsafe fn paint_kind(dc: HDC, body: RECT, w: &Free, acc: u32, surface: u32) {
    let p = pal();
    let t = now_time();
    match w.kind {
        Kind::Clock => paint_clock(dc, body, w, &t, acc, surface),
        Kind::Calendar => {
            let grid = calendar_grid(t.wYear as i32, t.wMonth as u32);
            let (cw, ch) = ((body.right - body.left) / 7, s(28));
            for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
                let r = RECT { left: body.left + i as i32 * cw, right: body.left + (i as i32 + 1) * cw, top: body.top, bottom: body.top + ch };
                line(dc, d, r, p.dim, 11, 600, DT_CENTER);
            }
            for (week_i, week) in grid.iter().enumerate() {
                for (d, day) in week.iter().enumerate() {
                    let Some(day) = day else { continue };
                    let r = RECT {
                        left: body.left + d as i32 * cw,
                        right: body.left + (d as i32 + 1) * cw,
                        top: body.top + (week_i as i32 + 1) * ch,
                        bottom: body.top + (week_i as i32 + 2) * ch,
                    };
                    if *day == t.wDay as u32 {
                        fill_shape(dc, RECT { left: r.left + s(3), right: r.right - s(3), top: r.top + s(2), bottom: r.bottom - s(2) }, acc, s(12));
                        line(dc, &day.to_string(), r, on_accent(), 13, 600, DT_CENTER);
                    } else {
                        line(dc, &day.to_string(), r, p.text, 13, 400, DT_CENTER);
                    }
                }
            }
        }
        Kind::Weather => match crate::weather::current() {
            Some((wx, stale)) => {
                weather_mark(dc, body.right - s(44), body.top + s(38), wx.code, acc);
                line(dc, &format!("{:.0}°", wx.temp), RECT { right: body.right - s(84), bottom: body.top + s(52), ..body }, p.text, 40, 600, DT_LEFT);
                let label = crate::widgetcfg::weather_label(wx.code);
                let sub = if stale {
                    format!("{label} · {}", t!("данные устарели", "stale", ja: "古いデータ", pt: "desatualizado", zh: "数据已过期", cs: "zastaralé", es: "desactualizado", de: "veraltet", fr: "périmé", tr: "güncel değil", tw: "資料已過期", ko: "오래된 데이터"))
                } else {
                    format!("{label} · {}", wx.place)
                };
                line(dc, &sub, RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
            }
            None => {
                let msg = if weather_key().is_none() {
                    t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
                } else {
                    t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
                };
                line(dc, msg, RECT { bottom: body.top + s(40), ..body }, p.dim, 13, 400, DT_LEFT);
            }
        },
        Kind::Note => {
            let text = note_of(w);
            if text.trim().is_empty() {
                line(dc, t!("Пустая заметка", "Empty note", ja: "空のメモ", pt: "Nota vazia", zh: "便签为空", cs: "Prázdná poznámka", es: "Nota vacía", de: "Leere Notiz", fr: "Note vide", tr: "Boş not", tw: "便條為空", ko: "빈 메모"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
            } else {
                let f = font(14, 400);
                let old = SelectObject(dc, f);
                winrust_common::dwrite::draw_text(dc, &text, body, p.text, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);
                SelectObject(dc, old);
                DeleteObject(f);
            }
        }
        Kind::System => {
            let (cpu, ram) = cpu_ram();
            let (down, up) = net_rates();
            for (i, (label, pct)) in [("CPU", cpu), ("RAM", ram)].iter().enumerate() {
                let top = body.top + i as i32 * s(34);
                line(dc, &format!("{label} {pct}%"), RECT { top, bottom: top + s(24), ..body }, p.text, 17, 600, DT_LEFT);
                let bar = RECT { left: body.left, right: body.right, top: top + s(26), bottom: top + s(32) };
                fill_shape(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill_shape(dc, RECT { right: bar.left + (bar.right - bar.left) * (*pct as i32).clamp(0, 100) / 100, ..bar }, acc, s(3));
            }
            line(dc, &format!("\u{2193}{}  \u{2191}{}", crate::widgets::rate(down), crate::widgets::rate(up)), RECT { top: body.top + s(72), bottom: body.top + s(96), ..body }, p.dim, 13, 400, DT_LEFT);
        }
        Kind::Disk => {
            let (drive, free, total) = disk_space(w);
            let used = total.saturating_sub(free);
            let pct = if total > 0 { (used as u128 * 100 / total as u128) as i32 } else { 0 };
            let gb = |v: u64| format!("{:.0} GB", v as f64 / 1_000_000_000.0);
            line(dc, &format!("{drive}  {pct}%"), RECT { bottom: body.top + s(36), ..body }, p.text, 24, 600, DT_LEFT);
            let bar = RECT { left: body.left, right: body.right, top: body.top + s(44), bottom: body.top + s(54) };
            fill_shape(dc, bar, mix(p.bg, p.text, 0.16), s(5));
            fill_shape(dc, RECT { right: bar.left + (bar.right - bar.left) * pct.clamp(0, 100) / 100, ..bar }, acc, s(5));
            line(dc, &tf!("{} свободно из {}", "{} free of {}", ja: "{} 中 {} 空き", pt: "{} livres de {}", zh: "{} 可用，共 {}", cs: "{} volných z {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} / {} boş", tw: "{} 可用，共 {}", ko: "{} 중 {} 사용 가능", gb(free), gb(total)), RECT { top: body.top + s(60), bottom: body.top + s(84), ..body }, p.dim, 13, 400, DT_LEFT);
        }
        Kind::Network => {
            let head = match crate::net() {
                crate::Link::Wifi(q) => tf!("Wi-Fi · сигнал {q}%", "Wi-Fi · signal {q}%", ja: "Wi-Fi · 信号 {q}%", pt: "Wi-Fi · sinal {q}%", zh: "Wi-Fi · 信号 {q}%", cs: "Wi-Fi · signál {q} %", es: "Wi-Fi · señal {q}%", de: "Wi-Fi · Signal {q} %", fr: "Wi-Fi · signal {q} %", tr: "Wi-Fi · sinyal %{q}", tw: "Wi-Fi · 訊號 {q}%", ko: "Wi-Fi · 신호 {q}%"),
                crate::Link::NoInternet(q) => tf!("Wi-Fi · сигнал {q}%, интернета нет", "Wi-Fi · signal {q}%, no internet", ja: "Wi-Fi · 信号 {q}%、インターネットなし", pt: "Wi-Fi · sinal {q}%, sem internet", zh: "Wi-Fi · 信号 {q}%，无网络", cs: "Wi-Fi · signál {q} %, bez internetu", es: "Wi-Fi · señal {q}%, sin internet", de: "Wi-Fi · Signal {q} %, kein Internet", fr: "Wi-Fi · signal {q} %, pas d'internet", tr: "Wi-Fi · sinyal %{q}, internet yok", tw: "Wi-Fi · 訊號 {q}%，無網路", ko: "Wi-Fi · 신호 {q}%, 인터넷 없음"),
                crate::Link::Cable => t!("Интернет по кабелю", "Internet over a cable", ja: "有線接続", pt: "Internet por cabo", zh: "有线网络", cs: "Internet přes kabel", es: "Internet por cable", de: "Internet über Kabel", fr: "Internet par câble", tr: "Kablolu internet", tw: "有線網路", ko: "유선 인터넷").into(),
                crate::Link::Offline => t!("Нет подключения", "Not connected", ja: "未接続", pt: "Sem conexão", zh: "未连接", cs: "Bez připojení", es: "Sin conexión", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線", ko: "연결 안 됨").into(),
            };
            // wifi arcs or a cable plug, drawn
            let (cx, cy) = (body.right - s(30), body.top + s(26));
            match crate::net() {
                crate::Link::Wifi(_) | crate::Link::NoInternet(_) => {
                    for i in 1..=3 {
                        let r = i * s(9);
                        let mut g: *mut GpGraphics = null_mut();
                        if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
                            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                            let mut pen: *mut GpPen = null_mut();
                            if GdipCreatePen1(argb(acc), (s(3) as f32).max(1.5), UnitPixel, &mut pen) == 0 && !pen.is_null() {
                                GdipSetPenStartCap(pen, LineCapRound);
                                GdipSetPenEndCap(pen, LineCapRound);
                                GdipDrawArc(g, pen, (cx - r) as f32, (cy - r) as f32, (r * 2) as f32, (r * 2) as f32, 215.0, 110.0);
                                GdipDeletePen(pen);
                            }
                            GdipDeleteGraphics(g);
                        }
                    }
                    disc(dc, cx, cy, s(3), acc);
                }
                crate::Link::Cable => {
                    fill_shape(dc, RECT { left: cx - s(12), right: cx + s(12), top: cy - s(10), bottom: cy + s(10) }, acc, s(4));
                    seg(dc, cx, cy + s(10), cx, cy + s(22), acc, s(3));
                }
                crate::Link::Offline => {
                    seg(dc, cx - s(12), cy - s(12), cx + s(12), cy + s(12), p.dim, s(3));
                    seg(dc, cx + s(12), cy - s(12), cx - s(12), cy + s(12), p.dim, s(3));
                }
            }
            line(dc, &head, RECT { right: body.right - s(64), bottom: body.top + s(30), ..body }, p.text, 15, 600, DT_LEFT);
            let (down, up) = net_rates();
            line(dc, &format!("\u{2193} {}   \u{2191} {}", crate::widgets::rate(down), crate::widgets::rate(up)), RECT { top: body.top + s(34), bottom: body.top + s(66), ..body }, p.text, 19, 600, DT_LEFT);
            line(dc, t!("Всего по компьютеру", "Whole computer total", ja: "パソコン全体の合計", pt: "Total do computador", zh: "整机总计", cs: "Celkem za počítač", es: "Total del equipo", de: "Gesamt für den Computer", fr: "Total de l'ordinateur", tr: "Bilgisayar toplamı", tw: "整機總計", ko: "컴퓨터 전체 합계"), RECT { top: body.top + s(66), bottom: body.top + s(90), ..body }, p.dim, 12, 400, DT_LEFT);
        }
        Kind::Music => paint_music(dc, body, acc),
        Kind::Lyrics => paint_lyrics_card(dc, body, w, acc),
        Kind::Photo => paint_photo(dc, body, w),
        Kind::Agenda => {
            let lines = agenda_lines();
            if lines.is_empty() {
                line(dc, t!("Ничего не запланировано", "Nothing scheduled", ja: "予定はありません", pt: "Nada agendado", zh: "没有安排", cs: "Nic naplánováno", es: "Nada programado", de: "Nichts geplant", fr: "Rien de prévu", tr: "Planlanmış bir şey yok", tw: "沒有安排", ko: "예정된 일정 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
                line(dc, t!("Напоминания из календаря появятся здесь", "Calendar reminders show up here", ja: "カレンダーのリマインダーがここに表示されます", pt: "Lembretes do calendário aparecem aqui", zh: "日历提醒会显示在这里", cs: "Připomínky z kalendáře se zobrazí zde", es: "Los recordatorios del calendario aparecen aquí", de: "Kalendererinnerungen erscheinen hier", fr: "Les rappels du calendrier apparaissent ici", tr: "Takvim hatırlatıcıları burada görünür", tw: "行事曆提醒會顯示在這裡", ko: "달력 알림이 여기에 표시됩니다"), RECT { top: body.top + s(32), bottom: body.top + s(60), ..body }, p.dim, 12, 400, DT_LEFT);
            } else {
                for (i, row) in lines.iter().enumerate() {
                    let top = body.top + i as i32 * s(34);
                    fill_shape(dc, RECT { left: body.left, right: body.left + s(4), top: top + s(6), bottom: top + s(24) }, acc, s(4));
                    line(dc, row, RECT { left: body.left + s(12), top, bottom: top + s(32), ..body }, p.text, 14, 500, DT_LEFT);
                }
            }
        }
        Kind::Countdown => {
            let (label, date) = countdown_of(w);
            let label = if label.trim().is_empty() {
                t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").to_string()
            } else {
                label
            };
            match date {
                Some((y, m, d)) => {
                    let days = winrust_common::personal::days_from_civil(y, m, d)
                        - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
                    let big = if days > 0 {
                        tf!("{} дн.", "{} days", ja: "{} 日", pt: "{} dias", zh: "{} 天", cs: "{} dní", es: "{} días", de: "{} Tage", fr: "{} jours", tr: "{} gün", tw: "{} 天", ko: "{}일", days)
                    } else if days == 0 {
                        t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd'hui", tr: "Bugün", tw: "今天", ko: "오늘").to_string()
                    } else {
                        tf!("{} дн. назад", "{} days ago", ja: "{} 日前", pt: "há {} dias", zh: "{} 天前", cs: "před {} dny", es: "hace {} días", de: "vor {} Tagen", fr: "il y a {} jours", tr: "{} gün önce", tw: "{} 天前", ko: "{}일 전", -days)
                    };
                    // a small rocket-free marker: a ring with the day count's
                    // share of a year swept in accent, drawn as an arc
                    let (cx, cy, r) = (body.right - s(34), body.top + s(34), s(26));
                    ring(dc, cx, cy, r, mix(p.bg, p.text, 0.2), s(5));
                    let share = (days.unsigned_abs() as f32 / 365.0).clamp(0.02, 1.0);
                    let mut g: *mut GpGraphics = null_mut();
                    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
                        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                        let mut pen: *mut GpPen = null_mut();
                        if GdipCreatePen1(argb(acc), (s(5) as f32).max(2.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
                            GdipSetPenStartCap(pen, LineCapRound);
                            GdipSetPenEndCap(pen, LineCapRound);
                            GdipDrawArc(g, pen, (cx - r) as f32, (cy - r) as f32, (r * 2) as f32, (r * 2) as f32, -90.0, 360.0 * share);
                            GdipDeletePen(pen);
                        }
                        GdipDeleteGraphics(g);
                    }
                    line(dc, &big, RECT { right: body.right - s(72), bottom: body.top + s(48), ..body }, p.text, 34, 600, DT_LEFT);
                    line(dc, &format!("{label} · {y:04}-{m:02}-{d:02}"), RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    line(dc, &label, RECT { bottom: body.top + s(32), ..body }, p.text, 16, 600, DT_LEFT);
                    line(dc, t!("Укажите дату в настройках", "Set a date in Settings", ja: "設定で日付を指定", pt: "Defina uma data nas Configurações", zh: "在设置中选择日期", cs: "Nastavte datum v Nastavení", es: "Elige una fecha en Configuración", de: "Datum in den Einstellungen wählen", fr: "Choisissez une date dans les Paramètres", tr: "Ayarlarda tarih seçin", tw: "在設定中選擇日期", ko: "설정에서 날짜 선택"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 13, 400, DT_LEFT);
                }
            }
        }
    }
}

/// The clock faces, all vector: analog variants differ in ticks and
/// numerals, the rest are their own drawings (flip cards, seven-segment
/// retro digits, the time in words).
unsafe fn paint_clock(dc: HDC, body: RECT, w: &Free, t: &SYSTEMTIME, acc: u32, surface: u32) {
    let p = pal();
    let (h, m, sec) = (t.wHour as u32, t.wMinute as u32, t.wSecond as u32);
    match w.clock {
        ClockStyle::AnalogClassic | ClockStyle::AnalogMinimal | ClockStyle::AnalogDots | ClockStyle::AnalogRoman => {
            let (cx, cy) = ((body.left + body.right) / 2, (body.top + body.bottom) / 2);
            let r = (((body.right - body.left).min(body.bottom - body.top) / 2) - s(8)).max(s(24)) as f32;
            if w.clock != ClockStyle::AnalogMinimal {
                ring(dc, cx, cy, r as i32, mix(p.bg, p.text, 0.35), s(2));
            }
            for i in 0..12 {
                let a = i as f32 * std::f32::consts::TAU / 12.0;
                let (sin, cos) = (a.sin(), a.cos());
                match w.clock {
                    ClockStyle::AnalogDots => {
                        let lit = i == (h % 12) as usize;
                        disc(dc, cx + (sin * r * 0.86) as i32, cy - (cos * r * 0.86) as i32, if lit { s(6) } else { s(3) }, if lit { acc } else { p.dim });
                    }
                    ClockStyle::AnalogRoman => {
                        let nr = r * 0.78;
                        let cell = s(30);
                        let (nx, ny) = (cx + (sin * nr) as i32, cy - (cos * nr) as i32);
                        line(dc, ROMAN[i], RECT { left: nx - cell, right: nx + cell, top: ny - s(11), bottom: ny + s(11) }, p.text, 15, 600, DT_CENTER);
                    }
                    ClockStyle::AnalogMinimal => {
                        if i % 3 == 0 {
                            seg(dc, cx + (sin * r * 0.84) as i32, cy - (cos * r * 0.84) as i32, cx + (sin * r * 0.96) as i32, cy - (cos * r * 0.96) as i32, p.dim, s(3));
                        }
                    }
                    _ => {
                        let (inner, outer) = if i % 3 == 0 { (r * 0.80, r * 0.94) } else { (r * 0.87, r * 0.94) };
                        seg(dc, cx + (sin * inner) as i32, cy - (cos * inner) as i32, cx + (sin * outer) as i32, cy - (cos * outer) as i32, p.dim, s(2));
                        if i % 3 == 0 {
                            let nr = r * 0.64;
                            let (nx, ny) = (cx + (sin * nr) as i32, cy - (cos * nr) as i32);
                            let label = if i == 0 { "12".to_string() } else { i.to_string() };
                            line(dc, &label, RECT { left: nx - s(16), right: nx + s(16), top: ny - s(11), bottom: ny + s(11) }, p.text, 15, 600, DT_CENTER);
                        }
                    }
                }
            }
            let (ha, ma, sa) = hand_angles(h, m, sec);
            let hand = |angle: f32, len: f32, c: u32, width: i32| {
                seg(dc, cx, cy, cx + (angle.sin() * len) as i32, cy - (angle.cos() * len) as i32, c, width);
            };
            hand(ha, r * 0.52, p.text, s(5));
            hand(ma, r * 0.76, p.text, s(3));
            if w.clock == ClockStyle::AnalogClassic {
                hand(sa, r * 0.84, acc, s(1));
            }
            disc(dc, cx, cy, s(5), acc);
        }
        ClockStyle::Digital | ClockStyle::DigitalSeconds | ClockStyle::Minimal => {
            let text = if w.clock == ClockStyle::DigitalSeconds {
                format!("{h:02}:{m:02}:{sec:02}")
            } else {
                format!("{h:02}:{m:02}")
            };
            let px = if w.clock == ClockStyle::Minimal { 34 } else if w.clock == ClockStyle::DigitalSeconds { 44 } else { 56 };
            line(dc, &text, RECT { top: body.top + s(30), bottom: body.top + s(30) + s(px + 18), ..body }, p.text, px, 600, DT_CENTER);
            line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { top: body.top + s(44) + s(px), bottom: body.top + s(72) + s(px), ..body }, p.dim, 14, 400, DT_CENTER);
            if w.clock != ClockStyle::Minimal {
                // the minute's share as a quiet bar under the date
                let bar = RECT { left: body.left + s(30), right: body.right - s(30), top: body.bottom - s(18), bottom: body.bottom - s(12) };
                fill_shape(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill_shape(dc, RECT { right: bar.left + (bar.right - bar.left) * m as i32 / 60, ..bar }, acc, s(3));
            }
        }
        ClockStyle::Word => {
            let words = word_text(h, m);
            let f = font(30, 600);
            let old = SelectObject(dc, f);
            winrust_common::dwrite::draw_text(dc, &words, RECT { top: body.top + s(24), bottom: body.bottom - s(36), ..body }, p.text, DT_CENTER | DT_VCENTER | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, old);
            DeleteObject(f);
            line(dc, &format!("{h:02}:{m:02}"), RECT { top: body.bottom - s(34), bottom: body.bottom - s(8), ..body }, p.dim, 14, 400, DT_CENTER);
        }
        ClockStyle::Flip => {
            // split-flap cards: one dark plate per digit, a seam across the middle
            let cells = digit_cells(h, m, sec);
            let gap = s(6);
            let cw = ((body.right - body.left) - gap * 8) / 6;
            let ch = (cw * 3 / 2).min(body.bottom - body.top - s(30));
            let top = body.top + ((body.bottom - body.top) - ch) / 2;
            let plate = mix(surface, p.text, 0.14);
            for (i, digit) in cells.iter().enumerate() {
                let x = body.left + gap + i as i32 * (cw + gap) + if i >= 2 { gap } else { 0 } + if i >= 4 { gap } else { 0 };
                let r = RECT { left: x, right: x + cw, top, bottom: top + ch };
                fill_shape(dc, r, plate, s(8));
                fill_shape(dc, RECT { top: top + ch / 2 - 1, bottom: top + ch / 2 + 1, ..r }, mix(plate, p.bg, 0.5), 0);
                line(dc, &digit.to_string(), r, p.text, 34, 600, DT_CENTER);
            }
        }
        ClockStyle::Retro => {
            // seven-segment digits on a dark plate, drawn segment by segment
            let plate_r = RECT { left: body.left, right: body.right, top: body.top + s(36), bottom: body.bottom - s(36) };
            fill_shape(dc, plate_r, rgb(18, 20, 16), s(10));
            let cells = digit_cells(h, m, sec);
            let lit = rgb(120, 230, 120);
            let dark = rgb(34, 48, 34);
            let dw = (plate_r.right - plate_r.left - s(40)) / 8;
            let dh = (plate_r.bottom - plate_r.top) * 3 / 5;
            let top = plate_r.top + ((plate_r.bottom - plate_r.top) - dh) / 2;
            for (i, digit) in cells.iter().enumerate() {
                let x = plate_r.left + s(20) + i as i32 * dw + if i >= 2 { dw / 2 } else { 0 } + if i >= 4 { dw / 2 } else { 0 };
                seven_seg(dc, x, top, dw * 3 / 4, dh, *digit, lit, dark);
            }
            for pair in 0..2 {
                let x = plate_r.left + s(20) + (pair * 2 + 2) * dw + pair * dw / 2 - dw / 4;
                disc(dc, x, top + dh / 3, s(3), lit);
                disc(dc, x, top + dh * 2 / 3, s(3), lit);
            }
        }
    }
}

/// The word clock's phrase, worded in every UI language: Russian and
/// English as before, Indonesian and the other ten in their own idiom
/// (German and Indonesian name the half hour by the hour coming, Czech
/// by the quarter, Turkish by "geçiyor/var"). Five-minute steps only,
/// matching `word_clock`.
fn word_text(hour: u32, minute: u32) -> String {
    word_text_in(hour, minute, i18n::lang())
}

fn word_text_in(hour: u32, minute: u32, lang: i18n::Lang) -> String {
    use i18n::Lang;
    let (mins, named, past) = word_clock(hour, minute);
    let idx = (named % 12) as usize; // 0 = twelve, 1..=11
    let next = ((named + 1) % 12) as usize;
    let step = ((mins / 5) as usize).min(5); // 30 has its own phrase in every language
    match lang {
        Lang::Ru => {
            // "пять минут одиннадцатого", "без пяти одиннадцать", "половина…"
            let genitive = ["двенадцатого", "первого", "второго", "третьего", "четвёртого", "пятого", "шестого", "седьмого", "восьмого", "девятого", "десятого", "одиннадцатого"];
            let nom = ["двенадцать", "час", "два", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять", "десять", "одиннадцать"];
            match (mins, past) {
                (0, _) => {
                    let word = match named { 1 => "час", 2..=4 => "часа", _ => "часов" };
                    if named == 1 { "час ровно".into() } else { format!("{} {word} ровно", nom[idx]) }
                }
                (30, true) => format!("половина {}", genitive[next]),
                (15, true) => format!("четверть {}", genitive[next]),
                (_, true) => {
                    let word = ["", "пять", "десять", "", "двадцать", "двадцать пять"][step];
                    format!("{word} минут {}", genitive[next])
                }
                (15, false) => format!("без четверти {}", nom[idx]),
                (_, false) => {
                    let word = ["", "пяти", "десяти", "", "двадцати", "двадцати пяти"][step];
                    format!("без {word} {}", nom[idx])
                }
            }
        }
        Lang::Id => {
            // "jam sepuluh lewat lima menit", "setengah sebelas" (10:30),
            // "jam sebelas kurang seperempat"
            let hours = ["dua belas", "satu", "dua", "tiga", "empat", "lima", "enam", "tujuh", "delapan", "sembilan", "sepuluh", "sebelas"];
            let word = ["", "lima", "sepuluh", "", "dua puluh", "dua puluh lima"][step];
            match (mins, past) {
                (0, _) => format!("jam {} tepat", hours[idx]),
                (30, true) => format!("setengah {}", hours[next]),
                (15, true) => format!("jam {} lewat seperempat", hours[idx]),
                (_, true) => format!("jam {} lewat {word} menit", hours[idx]),
                (15, false) => format!("jam {} kurang seperempat", hours[idx]),
                (_, false) => format!("jam {} kurang {word} menit", hours[idx]),
            }
        }
        Lang::Ja => {
            let hours = ["十二", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一"];
            let word = ["", "五分", "十分", "十五分", "二十分", "二十五分"][step];
            match (mins, past) {
                (0, _) => format!("{}時ちょうど", hours[idx]),
                (30, true) => format!("{}時半", hours[idx]),
                (_, true) => format!("{}時{word}", hours[idx]),
                (_, false) => format!("{}時{word}前", hours[idx]),
            }
        }
        Lang::Pt => {
            let hours = ["doze", "uma", "duas", "três", "quatro", "cinco", "seis", "sete", "oito", "nove", "dez", "onze"];
            let word = ["", "cinco", "dez", "", "vinte", "vinte e cinco"][step];
            match (mins, past) {
                (0, _) => format!("{} em ponto", hours[idx]),
                (15, true) => format!("{} e um quarto", hours[idx]),
                (30, true) => format!("{} e meia", hours[idx]),
                (_, true) => format!("{} e {word}", hours[idx]),
                (15, false) => format!("{} menos um quarto", hours[idx]),
                (_, false) => format!("{} menos {word}", hours[idx]),
            }
        }
        Lang::Zh | Lang::ZhTw => {
            let (hours, point, sharp, quarter, half, to): ([&str; 12], &str, &str, &str, &str, &str) = if lang == Lang::Zh {
                (["十二", "一", "两", "三", "四", "五", "六", "七", "八", "九", "十", "十一"], "点", "整", "一刻", "半", "差")
            } else {
                (["十二", "一", "兩", "三", "四", "五", "六", "七", "八", "九", "十", "十一"], "點", "整", "一刻", "半", "差")
            };
            let word = ["", "五分", "十分", "", "二十分", "二十五分"][step];
            match (mins, past) {
                (0, _) => format!("{}{point}{sharp}", hours[idx]),
                (15, true) => format!("{}{point}{quarter}", hours[idx]),
                (30, true) => format!("{}{point}{half}", hours[idx]),
                (_, true) => format!("{}{point}{word}", hours[idx]),
                (15, false) => format!("{}{point}{to}{quarter}", hours[idx]),
                (_, false) => format!("{}{point}{to}{word}", hours[idx]),
            }
        }
        Lang::Cs => {
            // "čtvrt na jedenáct" (10:15), "půl jedenácté" (10:30),
            // "tři čtvrtě na jedenáct" (10:45), "pět minut po desáté"
            let nom = ["dvanáct", "jedna", "dvě", "tři", "čtyři", "pět", "šest", "sedm", "osm", "devět", "deset", "jedenáct"];
            let acc = ["dvanáct", "jednu", "dvě", "tři", "čtyři", "pět", "šest", "sedm", "osm", "devět", "deset", "jedenáct"];
            let gen_forms = ["dvanácté", "jedné", "druhé", "třetí", "čtvrté", "páté", "šesté", "sedmé", "osmé", "deváté", "desáté", "jedenácté"];
            let word = ["", "pět", "deset", "", "dvacet", "dvacet pět"][step];
            match (mins, past) {
                (0, _) => format!("{} přesně", nom[idx]),
                (15, true) => format!("čtvrt na {}", acc[next]),
                (30, true) => format!("půl {}", gen_forms[next]),
                (_, true) => format!("{word} minut po {}", gen_forms[idx]),
                (15, false) => format!("tři čtvrtě na {}", acc[idx]),
                (_, false) => format!("{word} minut do {}", gen_forms[idx]),
            }
        }
        Lang::Es => {
            let hours = ["doce", "una", "dos", "tres", "cuatro", "cinco", "seis", "siete", "ocho", "nueve", "diez", "once"];
            let article = if named == 1 { "la" } else { "las" };
            let word = ["", "cinco", "diez", "", "veinte", "veinticinco"][step];
            match (mins, past) {
                (0, _) => format!("{article} {} en punto", hours[idx]),
                (15, true) => format!("{article} {} y cuarto", hours[idx]),
                (30, true) => format!("{article} {} y media", hours[idx]),
                (_, true) => format!("{article} {} y {word}", hours[idx]),
                (15, false) => format!("{article} {} menos cuarto", hours[idx]),
                (_, false) => format!("{article} {} menos {word}", hours[idx]),
            }
        }
        Lang::De => {
            // "fünf nach zehn", "halb elf" (10:30), "Viertel vor elf"
            let hours = ["zwölf", "eins", "zwei", "drei", "vier", "fünf", "sechs", "sieben", "acht", "neun", "zehn", "elf"];
            let word = ["", "fünf", "zehn", "", "zwanzig", "fünfundzwanzig"][step];
            match (mins, past) {
                (0, _) => format!("{} Uhr", if named == 1 { "ein" } else { hours[idx] }),
                (15, true) => format!("Viertel nach {}", hours[idx]),
                (30, true) => format!("halb {}", hours[next]),
                (_, true) => format!("{word} nach {}", hours[idx]),
                (15, false) => format!("Viertel vor {}", hours[idx]),
                (_, false) => format!("{word} vor {}", hours[idx]),
            }
        }
        Lang::Fr => {
            let hours = ["douze", "une", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "onze"];
            let heure = if named == 1 { "heure" } else { "heures" };
            let word = ["", "cinq", "dix", "", "vingt", "vingt-cinq"][step];
            match (mins, past) {
                (0, _) => format!("{} {heure} pile", hours[idx]),
                (15, true) => format!("{} {heure} et quart", hours[idx]),
                (30, true) => format!("{} {heure} et demie", hours[idx]),
                (_, true) => format!("{} {heure} {word}", hours[idx]),
                (15, false) => format!("{} {heure} moins le quart", hours[idx]),
                (_, false) => format!("{} {heure} moins {word}", hours[idx]),
            }
        }
        Lang::Tr => {
            // "onu beş geçiyor" (10:05), "on buçuk", "on bire çeyrek var"
            let nom = ["on iki", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz", "on", "on bir"];
            let acc = ["on ikiyi", "biri", "ikiyi", "üçü", "dördü", "beşi", "altıyı", "yediyi", "sekizi", "dokuzu", "onu", "on biri"];
            let dat = ["on ikiye", "bire", "ikiye", "üçe", "dörde", "beşe", "altıya", "yediye", "sekize", "dokuza", "ona", "on bire"];
            let word = ["", "beş", "on", "çeyrek", "yirmi", "yirmi beş"][step];
            match (mins, past) {
                (0, _) => format!("saat {}", nom[idx]),
                (30, true) => format!("{} buçuk", nom[idx]),
                (_, true) => format!("{} {word} geçiyor", acc[idx]),
                (_, false) => format!("{} {word} var", dat[idx]),
            }
        }
        Lang::Ko => {
            let hours = ["열두", "한", "두", "세", "네", "다섯", "여섯", "일곱", "여덟", "아홉", "열", "열한"];
            let word = ["", "오", "십", "십오", "이십", "이십오"][step];
            match (mins, past) {
                (0, _) => format!("{} 시 정각", hours[idx]),
                (30, true) => format!("{} 시 반", hours[idx]),
                (_, true) => format!("{} 시 {word} 분", hours[idx]),
                (_, false) => format!("{} 시 {word} 분 전", hours[idx]),
            }
        }
        Lang::En => {
            let hours = ["twelve", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven"];
            let word = ["", "five", "ten", "", "twenty", "twenty-five"][step];
            match (mins, past) {
                (0, _) => format!("{} o'clock", hours[idx]),
                (15, true) => format!("quarter past {}", hours[idx]),
                (30, true) => format!("half past {}", hours[idx]),
                (15, false) => format!("quarter to {}", hours[idx]),
                (_, true) => format!("{word} past {}", hours[idx]),
                (_, false) => format!("{word} to {}", hours[idx]),
            }
        }
    }
}

/// Which of the seven segments (a..g) a digit lights.
fn segments(digit: u8) -> [bool; 7] {
    match digit % 10 {
        0 => [true, true, true, true, true, true, false],
        1 => [false, true, true, false, false, false, false],
        2 => [true, true, false, true, true, false, true],
        3 => [true, true, true, true, false, false, true],
        4 => [false, true, true, false, false, true, true],
        5 => [true, false, true, true, false, true, true],
        6 => [true, false, true, true, true, true, true],
        7 => [true, true, true, false, false, false, false],
        8 => [true; 7],
        _ => [true, true, true, true, false, true, true],
    }
}

unsafe fn seven_seg(dc: HDC, x: i32, y: i32, w: i32, h: i32, digit: u8, lit: u32, dark: u32) {
    let on = segments(digit);
    let t = (w / 5).max(2); // segment thickness
    let mid = y + h / 2;
    let spans: [(i32, i32, i32, i32); 7] = [
        (x, y, x + w, y),                 // a: top
        (x + w, y, x + w, mid),           // b: upper right
        (x + w, mid, x + w, y + h),       // c: lower right
        (x, y + h, x + w, y + h),         // d: bottom
        (x, mid, x, y + h),               // e: lower left
        (x, y, x, mid),                   // f: upper left
        (x, mid, x + w, mid),             // g: middle
    ];
    for (i, (x1, y1, x2, y2)) in spans.iter().enumerate() {
        seg(dc, *x1, *y1, *x2, *y2, if on[i] { lit } else { dark }, t);
    }
}

/// Title, artist, progress and vector transport marks; clicking the
/// unlocked card's thirds is previous / play-pause / next.
unsafe fn paint_music(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    match media() {
        Some(m) => {
            // a vinyl disc that turns with the position, drawn
            let (cx, cy, r) = (body.left + s(34), body.top + s(34), s(30));
            disc(dc, cx, cy, r, rgb(24, 24, 28));
            ring(dc, cx, cy, r * 2 / 3, mix(p.text, p.bg, 0.55), s(1));
            disc(dc, cx, cy, r / 3, acc);
            let a = (media_pos(&m) as f32 / 1000.0) * std::f32::consts::TAU / 4.0;
            disc(dc, cx + (a.sin() * r as f32 * 0.8) as i32, cy - (a.cos() * r as f32 * 0.8) as i32, s(3), p.text);
            let text_r = RECT { left: body.left + s(76), ..body };
            line(dc, &m.title, RECT { bottom: body.top + s(30), ..text_r }, p.text, 17, 600, DT_LEFT);
            line(dc, &m.artist, RECT { top: body.top + s(30), bottom: body.top + s(52), ..text_r }, p.dim, 13, 400, DT_LEFT);
            if m.len > 0 {
                let part = (media_pos(&m) as f32 / m.len as f32).clamp(0.0, 1.0);
                let bar = RECT { left: body.left, right: body.right, top: body.top + s(58), bottom: body.top + s(64) };
                fill_shape(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill_shape(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * part) as i32, ..bar }, acc, s(3));
            }
            let cy = body.bottom - s(16);
            let third = (body.right - body.left) / 3;
            let tri = |cx: i32, dir: i32, c: u32| {
                poly(dc, &[(cx - dir * s(7), cy - s(8)), (cx - dir * s(7), cy + s(8)), (cx + dir * s(8), cy)], c);
            };
            let prev_cx = body.left + third / 2;
            fill_shape(dc, RECT { left: prev_cx - s(10), top: cy - s(8), right: prev_cx - s(7), bottom: cy + s(8) }, p.dim, 0);
            tri(prev_cx + s(3), -1, p.dim);
            let mid_cx = body.left + third + third / 2;
            if m.playing {
                fill_shape(dc, RECT { left: mid_cx - s(8), top: cy - s(9), right: mid_cx - s(3), bottom: cy + s(9) }, p.text, s(2));
                fill_shape(dc, RECT { left: mid_cx + s(3), top: cy - s(9), right: mid_cx + s(8), bottom: cy + s(9) }, p.text, s(2));
            } else {
                tri(mid_cx, 1, p.text);
            }
            let next_cx = body.left + third * 2 + third / 2;
            tri(next_cx - s(3), 1, p.dim);
            fill_shape(dc, RECT { left: next_cx + s(7), top: cy - s(8), right: next_cx + s(10), bottom: cy + s(8) }, p.dim, 0);
        }
        None => {
            line(dc, t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
            line(dc, t!("Музыка из любого приложения появится здесь", "Music from any app shows up here", ja: "どのアプリの音楽もここに表示されます", pt: "Música de qualquer app aparece aqui", zh: "任何应用的音乐都会显示在这里", cs: "Hudba z jakékoli aplikace se zobrazí zde", es: "La música de cualquier app aparece aquí", de: "Musik aus jeder App erscheint hier", fr: "La musique de toute app apparaît ici", tr: "Her uygulamanın müziği burada görünür", tw: "任何應用程式的音樂都會顯示在這裡", ko: "모든 앱의 음악이 여기에 표시됩니다"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 12, 400, DT_LEFT);
        }
    }
}

/// Karaoke from the widget's own words: a `.lrc` file path in its text, or
/// the text itself as lyrics. The media session gives the position but no
/// file path, so there is no honest way to find a track's `.lrc` beside it
/// from here; without words of its own the card says so plainly.
#[cfg(not(test))]
unsafe fn paint_lyrics_card(dc: HDC, body: RECT, w: &Free, acc: u32) {
    use winrust_common::live_wallpaper::Lrc;
    let text = w.text.trim();
    thread_local! {
        static CACHE: RefCell<Option<(String, Option<std::time::SystemTime>, Lrc)>> = const { RefCell::new(None) };
    }
    let stamp = if text.to_lowercase().ends_with(".lrc") {
        std::fs::metadata(text).and_then(|m| m.modified()).ok()
    } else {
        None
    };
    let lrc = CACHE.with(|c| {
        let mut slot = c.borrow_mut();
        if slot.as_ref().map(|(s, at, _)| (s.as_str(), *at)) != Some((text, stamp)) {
            let parsed = if text.to_lowercase().ends_with(".lrc") {
                std::fs::read_to_string(text).map(|s| Lrc::parse(&s)).unwrap_or_default()
            } else {
                Lrc::parse(text)
            };
            *slot = Some((text.to_string(), stamp, parsed));
        }
        slot.as_ref().map(|(_, _, l)| l.clone()).unwrap_or_default()
    });
    let m = media();
    let (title, pos) = match &m {
        Some(m) => (m.title.clone(), media_pos(m).max(0) as u32),
        None => (String::new(), 0),
    };
    // live lyrics window model: word sweep over the same local .lrc,
    // fixed shape (layout from config, never from line length)
    // translation row: a sibling "<name>.id.lrc" (or .translation.lrc)
    // beside the lyrics file, when the user keeps one; never fetched
    let translation = if text.to_lowercase().ends_with(".lrc") {
        let stem = &text[..text.len() - 4];
        [format!("{stem}.id.lrc"), format!("{stem}.translation.lrc")]
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .map(|t| Lrc::parse(&t))
    } else {
        None
    };
    let source = crate::lyrics_window::from_lrc(&lrc, translation.as_ref());
    let frame = crate::lyrics_window::frame_at(&source, pos);
    use winrust_common::live_wallpaper::LyricView;
    let view = match frame.state {
        crate::lyrics_window::FrameState::Empty => LyricView::None,
        crate::lyrics_window::FrameState::Plain => LyricView::Plain(&source.plain),
        crate::lyrics_window::FrameState::BeforeFirst => LyricView::BeforeFirst { next: &frame.current, starts_in_ms: frame.starts_in_ms },
        // the translation sits under the line (the next-line slot);
        // without one the next line shows, as before
        _ => LyricView::Line { index: frame.index.unwrap_or(0), current: &frame.current, next: frame.translation.as_deref().or(frame.next.as_deref()), progress: frame.sweep_frac },
    };
    crate::lyricwall::paint_lyrics(dc, body, &view, &title, acc);
}

#[cfg(test)]
unsafe fn paint_lyrics_card(_dc: HDC, _body: RECT, _w: &Free, _acc: u32) {}

/// The current picture, cover-fit into the body; a click (unlocked) steps
/// to the next. No folder or no pictures: the card says which.
unsafe fn paint_photo(dc: HDC, body: RECT, w: &Free) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipSetInterpolationMode, GpImage, InterpolationModeHighQualityBicubic};
    let p = pal();
    let (dir, name) = WINS.with_borrow(|v| {
        v.iter()
            .find(|win| win.id == w.id)
            .map(|win| (win.photo_dir.clone(), win.photos.get(win.photo).cloned()))
            .unwrap_or_default()
    });
    let drawn = name.and_then(|name| {
        let path = std::path::Path::new(&dir).join(&name);
        let mut img: *mut GpImage = null_mut();
        if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) != 0 || img.is_null() {
            return None;
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        GdipGetImageWidth(img, &mut iw);
        GdipGetImageHeight(img, &mut ih);
        let mut ok = false;
        let mut g: *mut GpGraphics = null_mut();
        if iw > 0 && ih > 0 && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            let (bw, bh) = ((body.right - body.left) as f32, (body.bottom - body.top) as f32);
            let scale = (bw / iw as f32).max(bh / ih as f32);
            let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
            GdipDrawImageRectI(g, img, body.left + ((bw - dw) / 2.0) as i32, body.top + ((bh - dh) / 2.0) as i32, dw as i32, dh as i32);
            GdipDeleteGraphics(g);
            ok = true;
        }
        GdipDisposeImage(img);
        ok.then_some(name)
    });
    match drawn {
        Some(name) => {
            // the file name on a quiet strip at the foot of the picture
            fill_shape(dc, RECT { left: body.left, right: body.right, top: body.bottom - s(24), bottom: body.bottom }, mix(p.bg, p.text, 0.08), s(6));
            line(dc, &name, RECT { left: body.left + s(10), right: body.right - s(10), top: body.bottom - s(24), bottom: body.bottom }, p.dim, 11, 400, DT_LEFT);
        }
        None => {
            let msg = if photo_dir_of(w).is_empty() {
                t!("Укажите папку в настройках", "Set a folder in Settings", ja: "設定でフォルダーを指定", pt: "Defina uma pasta nas Configurações", zh: "在设置中选择文件夹", cs: "Nastavte složku v Nastavení", es: "Elige una carpeta en Configuración", de: "Ordner in den Einstellungen wählen", fr: "Choisissez un dossier dans les Paramètres", tr: "Ayarlarda klasör seçin", tw: "在設定中選擇資料夾", ko: "설정에서 폴더 선택")
            } else {
                t!("В папке нет фото", "No photos in that folder", ja: "フォルダーに写真がありません", pt: "Sem fotos nessa pasta", zh: "该文件夹没有照片", cs: "Ve složce nejsou fotky", es: "No hay fotos en esa carpeta", de: "Keine Fotos in diesem Ordner", fr: "Aucune photo dans ce dossier", tr: "Bu klasörde fotoğraf yok", tw: "該資料夾沒有照片", ko: "이 폴더에 사진이 없습니다")
            };
            line(dc, msg, RECT { bottom: body.top + s(40), ..body }, p.dim, 13, 400, DT_LEFT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_monitor_is_the_largest_overlap() {
        let mons = [[0, 0, 1920, 1080], [1920, 0, 3840, 1080]];
        let r = RECT { left: 1800, right: 2200, top: 100, bottom: 400 };
        assert_eq!(crate::desk::drop_monitor(&mons, r), 1);
        let r = RECT { left: 100, right: 400, top: 100, bottom: 400 };
        assert_eq!(crate::desk::drop_monitor(&mons, r), 0);
    }

    #[test]
    fn seven_segments_light_the_right_bars() {
        assert_eq!(segments(8), [true; 7]);
        assert_eq!(segments(1), [false, true, true, false, false, false, false]);
        assert!(!segments(0)[6]); // no middle bar on a zero
        assert_eq!(segments(4), [false, true, true, false, false, true, true]);
        assert_eq!(segments(12), segments(2)); // a wild digit wraps, never panics
    }

    #[test]
    fn word_clock_phrases_are_words() {
        // Russian wording, asked for explicitly: the ambient language varies
        assert_eq!(word_text_in(10, 3, i18n::Lang::Ru), "пять минут одиннадцатого");
        assert_eq!(word_text_in(10, 30, i18n::Lang::Ru), "половина одиннадцатого");
        assert_eq!(word_text_in(10, 45, i18n::Lang::Ru), "без четверти одиннадцать");
        assert_eq!(word_text_in(11, 0, i18n::Lang::Ru), "одиннадцать часов ровно");
        assert_eq!(word_text_in(1, 0, i18n::Lang::Ru), "час ровно");
        assert_eq!(word_text_in(12, 58, i18n::Lang::Ru), "час ровно"); // rounded to the next hour
        // every other language words it too, Indonesian first
        use i18n::Lang;
        assert_eq!(word_text_in(10, 5, Lang::Id), "jam sepuluh lewat lima menit");
        assert_eq!(word_text_in(10, 30, Lang::Id), "setengah sebelas");
        assert_eq!(word_text_in(10, 45, Lang::Id), "jam sebelas kurang seperempat");
        assert_eq!(word_text_in(1, 0, Lang::Id), "jam satu tepat");
        assert_eq!(word_text_in(10, 5, Lang::En), "five past ten");
        assert_eq!(word_text_in(10, 30, Lang::De), "halb elf");
        assert_eq!(word_text_in(10, 45, Lang::De), "Viertel vor elf");
        assert_eq!(word_text_in(1, 0, Lang::De), "ein Uhr");
        assert_eq!(word_text_in(10, 15, Lang::Cs), "čtvrt na jedenáct");
        assert_eq!(word_text_in(10, 30, Lang::Cs), "půl jedenácté");
        assert_eq!(word_text_in(10, 45, Lang::Cs), "tři čtvrtě na jedenáct");
        assert_eq!(word_text_in(10, 5, Lang::Tr), "onu beş geçiyor");
        assert_eq!(word_text_in(10, 30, Lang::Tr), "on buçuk");
        assert_eq!(word_text_in(10, 45, Lang::Tr), "on bire çeyrek var");
        assert_eq!(word_text_in(10, 15, Lang::Fr), "dix heures et quart");
        assert_eq!(word_text_in(1, 30, Lang::Fr), "une heure et demie");
        assert_eq!(word_text_in(10, 45, Lang::Es), "las once menos cuarto");
        assert_eq!(word_text_in(1, 0, Lang::Es), "la una en punto");
        assert_eq!(word_text_in(10, 30, Lang::Pt), "dez e meia");
        assert_eq!(word_text_in(10, 5, Lang::Ja), "十時五分");
        assert_eq!(word_text_in(10, 30, Lang::Ja), "十時半");
        assert_eq!(word_text_in(10, 45, Lang::Zh), "十一点差一刻");
        assert_eq!(word_text_in(10, 30, Lang::ZhTw), "十點半");
        assert_eq!(word_text_in(10, 5, Lang::Ko), "열 시 오 분");
        assert_eq!(word_text_in(10, 55, Lang::Ko), "열한 시 오 분 전");
        // no language falls back to English words any more
        for lang in [Lang::Ja, Lang::Pt, Lang::Zh, Lang::Cs, Lang::Es, Lang::De, Lang::Fr, Lang::Tr, Lang::ZhTw, Lang::Ko, Lang::Id] {
            assert_ne!(word_text_in(10, 20, lang), word_text_in(10, 20, Lang::En), "{lang:?}");
        }
    }

    #[test]
    fn countdown_text_date_wins_over_the_shared_one() {
        let mut w = Free::new(1, Kind::Countdown);
        w.text = "2027-01-01 New year".into();
        assert_eq!(countdown_of(&w), ("New year".into(), Some((2027, 1, 1))));
        w.text = "2027-06-15".into();
        assert_eq!(countdown_of(&w).1, Some((2027, 6, 15)));
        w.text = "not a date".into();
        assert_eq!(countdown_of(&w).1, winrust_common::personal::parse_countdown_date(&crate::personal_ui::cfg().countdown_date));
    }
}
