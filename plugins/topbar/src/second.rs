//! topbar: a bar on every other monitor (#124), like Windows 11's: Start, the same pins and windows, the clock, and the
//! tray icons chosen for that monitor (#305). The system group stays on the primary one.
//! shortcut: always horizontal (a side bar is a plain strip here; the bottom dock is a pill here too, like the
//! primary one, and reserves by the same rule), no tooltips
//! or previews; a button with several windows steps through them. A right click opens the same menus as on the primary
//! bar (app menu, the bar menu, Start, the clock), over this bar at the click.
use super::*;
use super::workarea::{bar_rect, work};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HMONITOR, MONITORINFOEXW, MonitorFromPoint};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext};

thread_local! {
    static BARS: RefCell<Vec<(HWND, [i32; 4])>> = const { RefCell::new(Vec::new()) }; // window and its monitor (l, t, r, b)
    // the scale the rest of the bar (and the shared icon caches) run at, noted while a bar is drawn at its own monitor's scale
    static BASE: Cell<f32> = const { Cell::new(1.0) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    // icon caches of the other scales (scale in percent): the shared ones hold icons rendered at the main bar's pixel size,
    // and a 24 px icon stretched over 42 px is jagged, so each scale gets icons rendered at its own size
    static ICONS: RefCell<HashMap<i32, HashMap<String, HICON>>> = RefCell::new(HashMap::new());
    static HOT: Cell<(HWND, i32)> = const { Cell::new((null_mut(), NONE)) };
    static HIDDEN: RefCell<(u64, String)> = const { RefCell::new((0, String::new())) }; // (read at, the displays without a bar)
    static APPLIED: RefCell<Option<String>> = const { RefCell::new(None) }; // the list the bars and taskbars follow now
}

/// The displays without a taskbar (rust-settings' Display page writes the list), read at most once a second.
fn hidden() -> String {
    let now = unsafe { now_ms() };
    HIDDEN.with_borrow_mut(|(at, list)| {
        if now.saturating_sub(*at) > 1000 {
            (*at, *list) = (now, winrust_common::bar_displays::list());
        }
        list.clone()
    })
}

/// No taskbar on this display (`dev` is its GDI name, \\.\DISPLAY2). The main display is never asked.
fn hidden_display(list: &str, dev: &[u16]) -> bool {
    !list.is_empty() && winrust_common::bar_displays::monitor_key(dev).is_some_and(|k| winrust_common::bar_displays::listed(list, &k))
}

/// Explorer's taskbar `t` of another monitor sits on a display without a taskbar.
pub(crate) unsafe fn hidden_at(t: HWND) -> bool {
    let list = hidden();
    if list.is_empty() {
        return false;
    }
    let mut mi: MONITORINFOEXW = zeroed();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    GetMonitorInfoW(MonitorFromWindow(t, MONITOR_DEFAULTTONEAREST), &mut mi as *mut _ as *mut MONITORINFO) != 0
        && mi.monitorInfo.dwFlags & 1 == 0 // MONITORINFOF_PRIMARY
        && hidden_display(&list, &mi.szDevice)
}

/// A display was taken off or put back on the list: the bars follow, and Explorer's taskbar comes back on a display that is
/// back on the list while the bar keeps to the primary monitor. Once a second, from the bar's timer.
pub(crate) unsafe fn follow_hidden() {
    let list = hidden();
    if APPLIED.with_borrow(|a| a.as_ref() == Some(&list)) {
        return;
    }
    sync();
    let hide = ours_to_hide();
    for t in tray().into_iter().skip(1).filter(|t| !t.is_null() && !hide.contains(t)) {
        ShowWindow(t, SW_SHOWNA);
    }
    hide_taskbar_if_shown();
    refresh_windows(); // the buttons follow at once: that display's windows move to the primary bar or back to their own
}

/// The monitor of `id` (`mon_id`) has a bar of its own. False for one without a taskbar: its windows go on the primary bar.
pub(crate) fn has_bar(id: isize) -> bool {
    bars().iter().any(|(_, m)| ((m[0] as i64) << 32 | (m[1] as i64 & 0xffff_ffff)) as isize == id)
}

fn off_marker() -> PathBuf {
    appdata_file("topbar-primary-only.txt")
}

pub(crate) fn enabled() -> bool {
    !off_marker().exists()
}

pub(crate) fn set_enabled(on: bool) {
    let _ = if on { std::fs::remove_file(off_marker()) } else { std::fs::write(off_marker(), "1") };
    if !on {
        for &t in unsafe { tray() }.iter().skip(1).filter(|&&t| !unsafe { hidden_at(t) }) {
            unsafe { ShowWindow(t, SW_SHOWNA) }; // our bars go: explorer's own come back on those monitors (not on a display without a taskbar)
        }
    }
}

fn bars() -> Vec<(HWND, [i32; 4])> {
    BARS.with_borrow(|b| b.clone())
}

/// Whether `w` is the bar window of one of the other monitors.
pub(super) fn is_bar(w: HWND) -> bool {
    BARS.with_borrow(|b| b.iter().any(|&(h, _)| h == w))
}

fn rect([left, top, right, bottom]: [i32; 4]) -> RECT {
    RECT { left, top, right, bottom }
}

const PER_MONITOR_V2: isize = -4; // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
const SYSTEM_AWARE: isize = -2; // DPI_AWARENESS_CONTEXT_SYSTEM_AWARE: what the rest of the bar runs in

/// Runs `f` as the bar window `hwnd` of one monitor: per-monitor aware, so a pixel is a real pixel and `sc` scales by that
/// monitor's own DPI. The window used to be drawn at the primary monitor's scale and stretched by Windows, which made a
/// portrait monitor at 175 % soft and its icons and spacing differ from the main bar; drawn natively it is as sharp as that.
unsafe fn at_monitor<R>(hwnd: HWND, f: impl FnOnce() -> R) -> R {
    let ctx = SetThreadDpiAwarenessContext(PER_MONITOR_V2 as _);
    let dpi = GetDpiForWindow(hwnd);
    let scale = SCALE.replace(if dpi == 0 { SCALE.get() } else { dpi as f32 / 96.0 });
    if DEPTH.replace(DEPTH.get() + 1) == 0 {
        BASE.set(scale);
    }
    let out = f();
    DEPTH.set(DEPTH.get() - 1);
    SCALE.set(scale);
    SetThreadDpiAwarenessContext(ctx);
    out
}

/// The icon of a button at this monitor's own pixel size (`fallback`, the one the shared caches hold, when the scale is the
/// main bar's anyway or the shell has none): pins by their shortcut, running apps the way the main bar finds theirs.
unsafe fn crisp_icon(b: &Btn, fallback: HICON) -> HICON {
    let scale = SCALE.get();
    if (scale - BASE.get()).abs() < 0.01 {
        return fallback;
    }
    let key = (scale * 100.0).round() as i32;
    let ic = match b.pin {
        Some(p) => {
            let pin = PINS.with_borrow(|pins| pins.get(p).map(|p| (p.lnk.clone(), p.target.clone(), p.file_manager)));
            pin.map_or(null_mut(), |(lnk, target, file_manager)| {
                // the pin of a file manager that replaces Explorer takes its icon from that program, as `load_pins` does
                let lnk = if file_manager { wide(&target) } else { lnk };
                let name = format!("pin:{}", wstr_of(&lnk));
                if let Some(ic) = ICONS.with_borrow(|m| m.get(&key).and_then(|m| m.get(&name)).copied()) {
                    return ic;
                }
                let ic = lnk_icon(&lnk, &target);
                ICONS.with_borrow_mut(|m| m.entry(key).or_default().insert(name, ic));
                ic
            })
        }
        None => match b.wins.first() {
            Some(&w) => {
                // win_icon fills EXE_ICONS: lend it this scale's cache for the call
                let mut mine = ICONS.with_borrow_mut(|m| m.remove(&key)).unwrap_or_default();
                EXE_ICONS.with_borrow_mut(|e| std::mem::swap(e, &mut mine));
                let ic = win_icon(w, &win_aumid(w));
                EXE_ICONS.with_borrow_mut(|e| std::mem::swap(e, &mut mine));
                ICONS.with_borrow_mut(|m| m.insert(key, mine));
                ic
            }
            None => null_mut(),
        },
    };
    if ic.is_null() { fallback } else { ic }
}

/// Drops the icons of the other scales (the size or the theme changed).
pub(crate) unsafe fn clear_icons() {
    for (_, m) in ICONS.take() {
        for (_, ic) in m {
            if !ic.is_null() {
                DestroyIcon(ic);
            }
        }
    }
}

/// Runs `f` as the rest of the bar sees the screen (system DPI, the primary monitor's scale).
unsafe fn in_system<R>(f: impl FnOnce() -> R) -> R {
    let ctx = SetThreadDpiAwarenessContext(SYSTEM_AWARE as _);
    let out = f();
    SetThreadDpiAwarenessContext(ctx);
    out
}

/// The bar's rectangle on the monitor `m` (as the rest of the bar knows it) in real pixels: the window is per-monitor aware.
unsafe fn real_bar(m: [i32; 4]) -> [i32; 4] {
    let mon = MonitorFromPoint(POINT { x: (m[0] + m[2]) / 2, y: (m[1] + m[3]) / 2 }, MONITOR_DEFAULTTONEAREST);
    let ctx = SetThreadDpiAwarenessContext(PER_MONITOR_V2 as _);
    // asked as a per-monitor aware thread: a system-aware one is told the system DPI (96 here) for every monitor
    let (mut dx, mut dy) = (96u32, 96u32);
    GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let known = GetMonitorInfoW(mon, &mut mi) != 0;
    let scale = SCALE.replace(dx as f32 / 96.0);
    let (h, gap, min_w, pill) = (height(), dock_gap(), sc(720), dock());
    SCALE.set(scale);
    SetThreadDpiAwarenessContext(ctx);
    if known {
        let r = mi.rcMonitor;
        bar_on([r.left, r.top, r.right, r.bottom], h, at_top(), pill, gap, min_w)
    } else {
        bar_on(m, height(), at_top(), dock(), dock_gap(), sc(720))
    }
}

/// Every monitor but the primary one.
pub unsafe fn others() -> Vec<[i32; 4]> {
    monitors().into_iter().map(|(m, ..)| m).collect()
}

/// Every monitor but the primary one and its current work area, for the drift check in main.
pub(crate) unsafe fn work_areas() -> Vec<([i32; 4], [i32; 4])> {
    if !enabled() { return Vec::new(); }
    with_bar()
}

/// The other monitors that get a bar: all but the displays without a taskbar. (monitor rect, current work area)
unsafe fn with_bar() -> Vec<([i32; 4], [i32; 4])> {
    let list = hidden();
    monitors().into_iter().filter(|(.., dev)| !hidden_display(&list, dev)).map(|(m, w, _)| (m, w)).collect()
}

type Monitor = ([i32; 4], [i32; 4], [u16; 32]);

/// Every monitor but the primary one: (monitor rect, current work area, GDI name).
unsafe fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
        let mut mi: MONITORINFOEXW = zeroed();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) != 0 && mi.monitorInfo.dwFlags & 1 == 0 {
            // MONITORINFOF_PRIMARY
            let (r, w) = (mi.monitorInfo.rcMonitor, mi.monitorInfo.rcWork);
            (*(lp as *mut Vec<Monitor>)).push(([r.left, r.top, r.right, r.bottom], [w.left, w.top, w.right, w.bottom], mi.szDevice));
        }
        1
    }
    let mut v: Vec<Monitor> = Vec::new();
    EnumDisplayMonitors(null_mut(), null(), Some(each), &mut v as *mut _ as LPARAM);
    v
}

fn height() -> i32 {
    // horizontal even under a side bar, at the chosen bar size like the primary bar's height
    if vert() { sc(BAR_H + [-6, 0, 8][i18n::style::bar_size() as usize % 3]) } else { bar_h() }
}

/// This bar's rectangle on monitor `m`: the floating dock is a centred
/// pill above the bottom edge here too (same 3/5 width and gap as the
/// primary pill), everything else is the full strip on its edge.
fn bar_on(m: [i32; 4], h: i32, top: bool, pill: bool, gap: i32, min_w: i32) -> [i32; 4] {
    if !pill {
        return bar_rect(m, h, top);
    }
    let mw = m[2] - m[0];
    let w = (mw * 3 / 5).max(min_w).min(mw);
    let x = m[0] + (mw - w) / 2;
    [x, m[3] - gap - h, x + w, m[3] - gap]
}

/// True when the bar has to place itself again: some other monitor's work area is not what its bar reserves (#601).
/// `primary` is the primary monitor's (reserved, current) work area, `None` when it could not be read.
pub(crate) unsafe fn drifted(primary: Option<([i32; 4], [i32; 4])>) -> bool {
    workarea::drifted(primary, &work_areas(), reserve_strip(height()), at_top())
}

/// Creates, moves or removes the bars to match the monitors and settings. Called whenever the main bar is placed.
/// One bar per monitor, in a stable order: a duplicated monitor rect
/// (mirrored/cloned enumeration) made two bars on one screen — the
/// double taskbar — and an enumeration order flip rebuilt every bar.
fn one_per_monitor(mut want: Vec<[i32; 4]>) -> Vec<[i32; 4]> {
    want.sort_unstable();
    want.dedup();
    want
}

pub(crate) unsafe fn sync() {
    APPLIED.set(Some(hidden()));
    let want: Vec<[i32; 4]> = if enabled() { one_per_monitor(with_bar().into_iter().map(|(m, _)| m).collect()) } else { Vec::new() };
    if bars().iter().map(|b| b.1).ne(want.iter().copied()) {
        release_except(&want); // monitors keeping a bar keep their reserved strip through the rebuild
        let hi = GetModuleHandleW(null());
        let class = wide("topbar_second");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
        // per-monitor aware (see `at_monitor`): made in that context, at the monitor's real top left, placed in real pixels below
        let ctx = SetThreadDpiAwarenessContext(PER_MONITOR_V2 as _);
        let made = want.iter().map(|&m| {
            let at = real_bar(m);
            (CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED, class.as_ptr(), null(), WS_POPUP, at[0], at[1], 1, 1, null_mut(), null_mut(), hi, null()), m)
        }).collect();
        SetThreadDpiAwarenessContext(ctx);
        BARS.set(made);
        for (w, _) in bars() {
            crate::dnd::register(w, true);
        }
    }
    for (w, m) in bars() {
        apply_opacity(w);
        let b = real_bar(m);
        let ctx = SetThreadDpiAwarenessContext(PER_MONITOR_V2 as _);
        SetWindowPos(w, HWND_TOPMOST, b[0], b[1], b[2] - b[0], b[3] - b[1], SWP_NOACTIVATE);
        SetThreadDpiAwarenessContext(ctx);
        // the pill's corners, as on the primary bar: a glass pill carries
        // the region (the accent would ghost), a plain one DWM rounding
        let corner = pill_corner();
        let dwm = DwmSetWindowAttribute(w, 33, &corner as *const i32 as _, 4) == 0;
        pill_region_h(w, b[2] - b[0], b[3] - b[1], dwm);
        set_work_area(rect(wanted_work(m)));
        InvalidateRect(w, null(), 0);
    }
    // one bar per monitor: Explorer's secondary taskbar must not come
    // back beside ours when a bar here is recreated
    hide_taskbar_if_shown();
    update(BAR.load(Relaxed) as HWND);
    crate::pet_roam::restack(); // bars (re)placed: the pet goes back above them
}

/// The work area a bar's monitor should have.
fn wanted_work(m: [i32; 4]) -> [i32; 4] {
    work(m, reserve_strip(height()), at_top())
}

/// Hidden under a fullscreen window of its monitor, and with auto-hide while the pointer is away.
pub(crate) unsafe fn update(main: HWND) {
    let list = bars();
    if list.is_empty() {
        return;
    }
    let covered = fullscreen_monitors(main);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    for (w, m) in list {
        let shown = IsWindowVisible(w) != 0;
        let b = bar_on(m, height(), at_top(), dock(), dock_gap(), sc(720));
        // the reveal strip is a few rows anywhere along this monitor's
        // edge (not the last pixel row, and not only under the pill:
        // a pointer at the edge beside the pill still asks for the bar)
        let edge = if at_top() { pt.y < m[1] + sc(4).max(2) } else { pt.y >= m[3] - sc(4).max(2) };
        let over = (pt.x >= m[0] && pt.x < m[2] && edge) || (shown && pt.x >= b[0] && pt.x < b[2] && pt.y >= b[1] && pt.y < b[3]);
        let hides = match i18n::style::autohide_mode() {
            i18n::style::AutoHide::Always => true,
            i18n::style::AutoHide::Smart => front_covers(w, b),
            i18n::style::AutoHide::Off => false,
        };
        // one reveal for every monitor: the pointer at this edge
        // wakes the primary bar too, and a primary bar that is up
        // (revealed at its edge) brings this one with it — Game's
        // auto-hide revealed only the primary live (run169)
        if over && hides {
            DESK_T.set(now_ms());
        }
        let primary_up = i18n::style::autohide_mode() == i18n::style::AutoHide::Always && !DESK_HIDE.load(Relaxed) && !FULLSCREEN.load(Relaxed);
        let show = second_show(covered.contains(&m), hides, over, fly::any_open(), primary_up);
        if show != shown {
            if show {
                SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                crate::pet_roam::restack(); // revealed over the pet: pet back on top
            } else {
                ShowWindow(w, SW_HIDE);
            }
        }
    }
}

/// Whether a second monitor's bar shows: never over its fullscreen
/// app; otherwise up while it does not hide, the pointer asks at its
/// edge, a flyout is open, or the primary bar is revealed.
fn second_show(covered: bool, hides: bool, over: bool, fly_open: bool, primary_up: bool) -> bool {
    !covered && (!hides || over || fly_open || primary_up)
}

pub(crate) unsafe fn invalidate() {
    for (w, _) in bars() {
        InvalidateRect(w, null(), 0);
    }
}

/// Removes the bars and gives their strips back: only the monitors a bar
/// here actually owned. A display without a bar (hidden, or Explorer's
/// own taskbar) keeps whatever work area its owner set; restoring every
/// other monitor used to hand those strips back over their owner.
pub(crate) unsafe fn release() {
    release_except(&[]);
}

unsafe fn release_except(keep: &[[i32; 4]]) {
    for (w, m) in BARS.take() {
        crate::dnd::unregister(w);
        DestroyWindow(w);
        if !keep.contains(&m) {
            set_work_area(rect(m));
        }
    }
}

/// Also for `--restore`: a killed bar's strips are still reserved.
pub(crate) unsafe fn restore_work_areas() {
    for m in others() {
        set_work_area(rect(m));
    }
}

/// (left of the first button, button width) for `n` buttons on a bar `w` wide whose right `side` pixels hold the tray
/// and the clock. Centred on the whole bar like the main one, pushed left only when the row would reach the right group;
/// keeping `side` free at both ends halved the room on a narrow (portrait) monitor and shrank every button.
fn row(w: i32, n: i32, gap: i32, min: i32, max: i32, side: i32, left: bool) -> (i32, i32) {
    let n = n.max(1);
    let room = (w - side - 2 * gap).max(1);
    let bw = ((room + gap) / n - gap).clamp(min, max);
    let used = n * (bw + gap) - gap;
    (if left { gap } else { ((w - used) / 2).min(w - side - gap - used).max(gap) }, bw)
}

/// (smallest, largest compact, largest labeled) button width in never-combine mode: the main bar's (`buttons::layout`),
/// so both follow the chosen bar size.
fn limits() -> (i32, i32, i32) {
    let s = i18n::style::bar_size() as usize % 3;
    (sc(16), sc(44 + [-6, 0, 8][s] + crate::spacing_delta()), sc(160 + [-12, 0, 20][s]))
}

/// The status group's width here: wifi + volume + battery with its
/// percent (or AC), the same cells the primary bar reserves — this
/// bar carried none of them, so the indicators vanished on monitor 2.
fn status_w() -> i32 {
    // the primary bar's whole right group, language included: ENG was
    // missing here while AC/wifi/volume showed (poin 6)
    sc(lang_slot() + SYS_WIFI + SYS_VOL + SYS_BAT + SYS_END)
}

/// The right group's width: the clock, the status group, the chevron
/// and the `kept` tray icons this monitor shows (what `tray_x` draws).
fn side_w(kept: usize) -> i32 {
    clock_w() + status_w() + (kept as i32 + 1) * sc(TRAY_W)
}

/// A button is about 1.5x the icon wide with a hair of air between buttons: tighter than Windows' 8 px padding so the row
/// stays compact while the icons themselves are large (24 px through the app icon size, see `icon_px`).
const BTN_W: i32 = 36; // button width, logical px
const BTN_GAP: i32 = 2; // gap between buttons, logical px

fn clock_w() -> i32 {
    // measured from the two lines actually painted (time over date),
    // never a fixed width a long locale date gets ellipsised in; a
    // pill reserves the corner inset its text is kept inside, or the
    // date spilled over the rounded end and ghosted (run169)
    clock_w_lines().max(sc(96)) + if dock() && !style().square() { sc(16) } else { 0 }
}

const CHEV: i32 = -20; // chooses the tray icons of this monitor
const TRAY_W: i32 = 28; // one tray cell, logical px

/// topbar-tray-monitors.txt: one "left,top<TAB>icon key" line per icon kept on a monitor.
fn kept(file: &str, monitor: [i32; 4]) -> Vec<String> {
    let id = format!("{},{}\t", monitor[0], monitor[1]);
    file.lines().filter_map(|l| l.strip_prefix(&id)).map(str::to_string).collect()
}

fn flipped(file: &str, monitor: [i32; 4], key: &str) -> String {
    let line = format!("{},{}\t{key}", monitor[0], monitor[1]);
    let mut v: Vec<&str> = file.lines().filter(|l| *l != line).collect();
    if v.len() == file.lines().count() {
        v.push(&line);
    }
    v.join("\n")
}

fn tray_file() -> PathBuf {
    appdata_file("topbar-tray-monitors.txt")
}

thread_local! {
    static KEPT: RefCell<Option<String>> = const { RefCell::new(None) }; // the file, read once: paint asks all the time
}

fn kept_file() -> String {
    KEPT.with_borrow_mut(|k| k.get_or_insert_with(|| std::fs::read_to_string(tray_file()).unwrap_or_default()).clone())
}

fn monitor_of(hwnd: HWND) -> [i32; 4] {
    bars().into_iter().find(|b| b.0 == hwnd).map_or([0; 4], |b| b.1)
}

/// Indices into TAPPS of the running icons this bar shows.
fn icons(hwnd: HWND) -> Vec<usize> {
    let keys = kept(&kept_file(), monitor_of(hwnd));
    TAPPS.with_borrow(|t| (0..t.len()).filter(|&i| !t[i].hidden && keys.contains(&t[i].key)).collect())
}

/// Left edge of tray cell `k` (the chevron is the leftmost, k = 0) on a bar `width` wide with `n` icons.
fn tray_x(width: i32, n: usize, k: usize) -> i32 {
    width - clock_w() - status_w() - (n as i32 + 1 - k as i32) * sc(TRAY_W)
}

fn tray_icon_bounds(client: RECT, count: usize, slot: usize) -> RECT {
    let size = sc(crate::tray::tray_px());
    let left = tray_x(client.right, count, slot + 1) + (sc(TRAY_W) - size) / 2;
    let top = client.bottom / 2 - size / 2;
    RECT { left, top, right: left + size, bottom: top + size }
}

pub(super) unsafe fn tray_icon_rects(index: usize) -> Vec<(HWND, RECT)> {
    // asked as the rest of the bar sees the screen: the callers turn these client rectangles into screen ones that way
    in_system(|| bars().into_iter().filter_map(|(window, _)| {
        if IsWindowVisible(window) == 0 { return None; }
        let shown = icons(window);
        let slot = shown.iter().position(|&i| i == index)?;
        let mut client = RECT::default();
        (GetClientRect(window, &mut client) != 0)
            .then_some((window, tray_icon_bounds(client, shown.len(), slot)))
    }).collect())
}

unsafe fn choose(hwnd: HWND) {
    let monitor = monitor_of(hwnd);
    let keys = kept(&kept_file(), monitor);
    let all: Vec<(String, String)> = TAPPS.with_borrow(|t| t.iter().filter(|x| !x.hidden).map(|x| (x.key.clone(), x.tip.lines().next().unwrap_or("").trim().to_string())).collect());
    let items = all.iter().map(|(key, tip)| fly::MItem::new(if tip.is_empty() { key.clone() } else { tip.clone() }).on(keys.contains(key))).collect();
    let head = (null_mut(), "\u{E7F4}", t!("Значки на этом мониторе", "Icons on this monitor", ja: "このモニターのアイコン", pt: "Ícones neste monitor", zh: "此显示器上的图标", es: "Iconos en este monitor", de: "Symbole auf diesem Monitor", fr: "Icônes sur cet écran", tr: "Bu ekrandaki simgeler", tw: "此顯示器上的圖示").to_string(), t!("Нажмите, чтобы показать или убрать", "Click to show or hide", ja: "クリックで表示 / 非表示", pt: "Clique para mostrar ou ocultar", zh: "点击显示或隐藏", es: "Haz clic para mostrar u ocultar", de: "Klicken zum Ein- oder Ausblenden", fr: "Cliquez pour afficher ou masquer", tr: "Göstermek veya gizlemek için tıkla", tw: "按一下以顯示或隱藏").to_string());
    let mut b: RECT = zeroed();
    GetWindowRect(hwnd, &mut b);
    fly::menu((b.left + b.right) / 2, Some(head), items, move |i| {
        if let Some((key, _)) = all.get(i) {
            let new = flipped(&kept_file(), monitor, key);
            let _ = std::fs::write(tray_file(), &new);
            KEPT.set(Some(new));
            invalidate();
        }
    });
    fly::move_to_bar(fly::Kind::Menu, hwnd, at_top());
}

/// The BTNS indices this bar shows, Start first.
unsafe fn shown(w: HWND) -> Vec<usize> {
    if crate::opt(crate::Opt::OwnMonitor) == 0 {
        return (0..BTNS.with_borrow(|b| b.len())).collect();
    }
    let m = crate::mon_id(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST));
    BTNS.with_borrow(|b| {
        let own = |i: &usize| b[*i].mon == m;
        // Start, then pins with no window here (their primary entry launches), then this monitor's buttons
        let idle = |i: &usize| *i > 0 && b[*i].mon == 0 && b[*i].pin.is_some() && !b.iter().any(|o| o.mon == m && o.pin == b[*i].pin);
        std::iter::once(0).chain((0..b.len()).filter(idle)).chain((0..b.len()).filter(own)).collect()
    })
}

/// Lead row width here (search pill/icon, Task View, trash): the same
/// keys the primary bar carries, at this bar's button cell. This bar
/// had no lead row at all, so Glass's search pill never appeared on
/// monitor 2 however correctly it was configured (run202).
fn lead_cell() -> i32 {
    sc(BTN_W)
}

fn lead_w() -> i32 {
    let n = lead_keys().len() as i32;
    if n == 0 { 0 } else { n * (lead_cell() + sc(BTN_GAP)) }
}

/// One folder stack's cell here: folder over its label, label room
/// included ("Downloads" must not ellipsise).
fn stack_cell2() -> i32 {
    sc(76)
}

/// Width the folder stacks take here, divider included (0 = none).
/// Stacks existed only on the primary dock; monitor 2 got a generic
/// pill without Downloads in the macOS template (run202).
fn stacks_w2() -> i32 {
    let n = crate::mac::stacks().len() as i32;
    if n == 0 { 0 } else { n * stack_cell2() + sc(13) }
}

/// Which lead key sits at `x` (lead row starts at `left`), if any. Pure.
fn lead_hit(x: i32, left: i32, cell: i32, gap: i32, keys: &[i32]) -> Option<i32> {
    if x < left || cell <= 0 {
        return None;
    }
    let slot = ((x - left) / (cell + gap)) as usize;
    keys.get(slot).copied().filter(|_| x < left + slot as i32 * (cell + gap) + cell)
}

/// Which stack index sits at `x` (cells start at `left`), if any. Pure.
fn stack_hit(x: i32, left: i32, cell: i32, n: usize) -> Option<usize> {
    if x < left || cell <= 0 {
        return None;
    }
    let i = ((x - left) / cell) as usize;
    (i < n).then_some(i)
}

/// Each button's (x, width) on a bar `width` wide that shows `kept` tray icons. Reserving room for up to 8 tray icons
/// of the whole tray here, as before, squeezed the buttons on bars that show only a few of them.
unsafe fn slots(width: i32, list: &[usize], kept: usize) -> Vec<(i32, i32)> {
    let gap = sc(BTN_GAP);
    // the dock pills painted left of the tray are reserved here, or the
    // row runs under them and their click rects steal button clicks
    let dw = crate::dock_widgets::dock_widgets_width(false);
    // a labelled retro Start plate is wider here too, reserved in the
    // row like the primary bar, or the word clipped on monitor 2
    let extra = crate::retro::start_extra();
    let side = side_w(kept) + extra + stacks_w2() + if dw > 0 { dw + sc(12) } else { 0 };
    let lead = lead_w();
    if !crate::uncombine() {
        let (x0, bw) = row(width - lead, list.len() as i32, gap, sc(16), sc(BTN_W + crate::spacing_delta()), side, i18n::style::align_left());
        let x0 = x0 + lead;
        return (0..list.len()).map(|slot| if slot == 0 && list.first() == Some(&0) { (x0, bw + extra) } else { (x0 + slot as i32 * (bw + gap) + extra, bw) }).collect();
    }
    let own = crate::opt(crate::Opt::OwnMonitor) != 0;
    let labeled: Vec<bool> = BTNS.with_borrow(|btns| {
        list.iter()
            .map(|&i| i > 0 && btns.get(i).is_some_and(|b| !(own && b.mon == 0) && !b.wins.is_empty()))
            .collect()
    });
    let labeled_n = labeled.iter().filter(|&&on| on).count() as i32;
    let compact_n = labeled.len() as i32 - labeled_n;
    let avail = (width - lead - side - 2 * gap).max(1);
    let (icon_min, icon_max, label_max) = limits();
    let (bw, lw) = crate::compute_widths(avail, gap, compact_n, labeled_n, icon_min, icon_max, label_max, false);
    let row_w = compact_n * bw + labeled_n * lw + (labeled.len() as i32 - 1).max(0) * gap;
    let right_limit = width - side - gap - row_w;
    let mut cur = if i18n::style::align_left() { gap + lead } else { ((width - row_w) / 2).min(right_limit).max(gap + lead) };
    labeled
        .into_iter()
        .enumerate()
        .map(|(slot, on)| {
            let w_i = if on { lw } else { bw } + if slot == 0 && list.first() == Some(&0) { extra } else { 0 };
            let out = (cur, w_i);
            cur += w_i + gap;
            out
        })
        .collect()
}

/// CLOCK, CHEV, TAPP + the icon's place on this bar, a button index (0 = Start) or NONE.
unsafe fn hit(w: HWND, x: i32) -> i32 {
    let mut r: RECT = zeroed();
    GetClientRect(w, &mut r);
    if x >= r.right - clock_w() {
        return CLOCK;
    }
    let sx = r.right - clock_w() - status_w();
    if x >= sx {
        let d = x - sx;
        let lw = sc(lang_slot());
        return if d < lw { LANG } else if d < lw + sc(SYS_WIFI) { WIFI_I } else if d < lw + sc(SYS_WIFI + SYS_VOL) { VOL_I } else { BAT_I };
    }
    let n_icons = icons(w).len();
    if x >= tray_x(r.right, n_icons, 0) {
        let k = ((x - tray_x(r.right, n_icons, 0)) / sc(TRAY_W).max(1)) as usize;
        return if k == 0 { CHEV } else { TAPP + k as i32 - 1 };
    }
    if let Some(k) = lead_hit(x, sc(BTN_GAP), lead_cell(), sc(BTN_GAP), lead_keys()) {
        return k;
    }
    let list = shown(w);
    let cells = slots(r.right, &list, n_icons);
    if let Some((idx, _)) = cells.iter().enumerate().find(|&(_, &(sx, sw))| x >= sx && x < sx + sw) {
        return list[idx] as i32;
    }
    // folder stacks after the apps, before the tray (reserved in slots)
    let stacks = crate::mac::stacks();
    if !stacks.is_empty() {
        let start = cells.last().map_or(sc(BTN_GAP) + lead_w(), |&(sx, sw)| sx + sw) + sc(13);
        if let Some(i) = stack_hit(x, start, stack_cell2(), stacks.len()) {
            return STACK - i as i32;
        }
    }
    NONE
}

/// `hit` for where the pointer is right now: a drag over the bar sends it no mouse messages (dnd.rs).
pub(super) unsafe fn button_at_cursor(hwnd: HWND) -> i32 {
    at_monitor(hwnd, || {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        ScreenToClient(hwnd, &mut p);
        hit(hwnd, p.x)
    })
}

unsafe fn paint(hwnd: HWND) {
    let _perf = crate::perf::span(winrust_common::perf::Surface::Bar);
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let (alpha, tint_pct) = bar_material(hwnd);
    let dc = CreateCompatibleDC(wdc);
    // a floating pill is per-pixel in every material, opaque cartoon
    // included: alpha-only here BitBlt the square fill behind the pill
    // as a second strip on this monitor (double taskbar, poin 6)
    let pill = dock() && !style().square();
    layer(hwnd, alpha < 255 || pill);
    let (bmp, bits) = back_buffer(wdc, cr.right, cr.bottom, alpha < 255 || pill);
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, _, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_txt);
    // same material as the main bar: bar_material set the DWM acrylic
    // (tint alpha 0, compositor blur) and bar_glass_fill is the one
    // painted translucent layer; cartoon is solid cream with its outline
    let cartoon = i18n::style::cartoon_tokens();
    let base = bar_glass_fill().unwrap_or_else(|| if tint_pct > 0 { mix(pal().bg, pal().accent, tint_pct as f32 / 100.0) } else { pal().bg });
    // the same ground as the primary bar: a retro template's gradient
    // and bevel, a cartoon theme's paw backdrop, the style backdrop.
    // This bar painted flat pal().bg, so monitor 2 wore a different
    // look from monitor 1 — two taskbars, two themes (poin 6).
    if crate::retro::paint_ground(dc, cr) {
        // no backdrop over a retro ground: it could only draw the
        // cartoon paw trail here (run202 hybrid)
    } else {
        fill(dc, cr, base, 0);
        if cartoon.is_some() || bar_glass_fill().is_none() {
            winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
        }
    }
    // a floating pill here too: no straight rim line across its rounded
    // corners (that line plus the square fill was this bar's ghost
    // rectangle); the one rim is stroked round after the content and
    // present cuts the translucent background to the pill
    if !pill {
        let edge = if at_top() { cr.bottom - 1 } else { 0 };
        let rim = cartoon.map_or_else(|| if bar_glass_fill().is_some() { i18n::style::glass_tokens().rim } else { pal().line }, |t| t.outline);
        fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, rim, 0);
    }
    let bg = background(bits, cr.right, cr.bottom);

    let (top, bot) = (sc(4), cr.bottom - sc(4));
    let mid = (top + bot) / 2;
    let hot = if HOT.get().0 == hwnd { HOT.get().1 } else { NONE };
    let fg = GetForegroundWindow();
    let list = shown(hwnd);
    let kept = icons(hwnd);
    let slots = slots(cr.right, &list, kept.len());
    // the lead row (search pill/icon, Task View, trash), same keys and
    // look as the primary bar's lead row
    {
        let keys = lead_keys();
        let mut i = 0;
        while i < keys.len() {
            let k = keys[i];
            let run = keys[i..].iter().take_while(|&&x| x == k).count() as i32;
            let x = sc(BTN_GAP) + i as i32 * (lead_cell() + sc(BTN_GAP));
            let rc = RECT { left: x, top, right: x + run * lead_cell() + (run - 1) * sc(BTN_GAP), bottom: bot };
            if run > 1 {
                crate::mac::wash(dc, rc, 0.08 + if hot == k { 0.10 } else { 0.0 }, sc(16));
                SelectObject(dc, bar_fonts()[2]);
                text(dc, "\u{E721}", RECT { right: rc.left + sc(36), ..rc }, bar_ink_dim(), DT_CENTER);
                SelectObject(dc, f_txt);
                let label = fly::typed().filter(|q| !q.is_empty());
                text(dc, label.as_deref().unwrap_or(t!("Поиск", "Search", ja: "検索", pt: "Pesquisar", zh: "搜索", es: "Buscar", de: "Suche", fr: "Recherche", tr: "Ara", tw: "搜尋", ko: "검색", id: "Cari")), RECT { left: rc.left + sc(38), right: rc.right - sc(8), ..rc }, if label.is_some() { bar_ink() } else { bar_ink_dim() }, DT_LEFT);
            } else {
                if hot == k {
                    fill(dc, rc, pal().hover, sc(8));
                }
                SelectObject(dc, bar_fonts()[2]);
                text(dc, match k { SEARCH => "\u{E721}", TASKVIEW => "\u{E7C4}", _ => "\u{E74D}" }, rc, if hot == k { bar_ink() } else { bar_ink_dim() }, DT_CENTER);
            }
            i += run as usize;
        }
        SelectObject(dc, f_txt);
    }
    BTNS.with_borrow(|btns| {
        for (slot, &i) in list.iter().enumerate() {
            let Some(b) = btns.get(i) else { continue };
            let (x, bw) = slots[slot];
            let r = RECT { left: x, top, right: x + bw, bottom: bot };
            let away = crate::opt(crate::Opt::OwnMonitor) != 0 && b.mon == 0;
            let labeled = crate::uncombine() && i > 0 && !away && !b.wins.is_empty() && bw > sc(60);
            let act = !away && b.wins.contains(&fg);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w)));
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), sc(8));
            } else if act {
                fill(dc, r, mix(pal().active, pal().accent, 0.12), sc(8));
            } else if hot == i as i32 {
                fill(dc, r, pal().hover, sc(8));
            } else if labeled {
                fill(dc, r, mix(pal().bg, pal().text, 0.05), sc(8));
            }
            if i == 0 {
                if crate::retro::paint_start(dc, r, mid, if hot == 0 { 1.0 } else { 0.0 }, 0.0, f_bold) {
                    continue;
                }
                if let Some(t) = cartoon {
                    paw_mark(dc, (r.left + r.right) / 2, mid, sc(26), t.paw, t.outline);
                    continue;
                }
                // four tiles, about as large as the app icons
                let (t, g, cx) = (sc(10), sc(2).max(1), (r.left + r.right) / 2);
                for (dx, dy) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, pal().accent, sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic };
            let ic = crisp_icon(b, ic);
            if labeled {
                let isz = icon_px().min(labeled_icon_cap()).min((bot - top - sc(8)).max(sc(12)));
                let ix = x + sc(8);
                task_icon(dc, ic, ix, mid - isz / 2 - sc(1), isz, att, &b.wins);
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let tc = if act || att { pal().text } else if min { mix(pal().dim, pal().text, 0.3) } else { mix(pal().text, pal().dim, 0.15) };
                text(dc, &b.title, RECT { left: ix + isz + sc(6), top, right: x + bw - sc(8), bottom: bot - sc(2) }, tc, DT_LEFT);
                let pw = if act { sc(24) } else { sc(8) };
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                app_mark(dc, RECT { left: x + (bw - pw) / 2, top: bot - sc(4), right: x + (bw + pw) / 2, bottom: bot - sc(1) }, bw, &b.wins, col, act || att, false);
            } else {
                let isz = icon_px().min(bw - sc(6));
                task_icon(dc, ic, x + (bw - isz) / 2, mid - isz / 2 - sc(2), isz, att, &b.wins);
                if !away && !b.wins.is_empty() {
                    let pw = if act { sc(18) } else { sc(6) };
                    app_mark(dc, RECT { left: x + (bw - pw) / 2, top: bot - sc(4), right: x + (bw + pw) / 2, bottom: bot - sc(1) }, bw, &b.wins, if act || att { pal().accent } else { pal().dim }, act || att, false);
                }
            }
        }
    });

    // folder stacks after the apps: drawn folder + label, the painted
    // cell is the hit cell (stack_hit reads the same start)
    {
        let stacks = crate::mac::stacks();
        if !stacks.is_empty() {
            let start = slots.last().map_or(sc(BTN_GAP) + lead_w(), |&(sx, sw)| sx + sw) + sc(13);
            fill(dc, RECT { left: start - sc(7), top: mid - sc(9), right: start - sc(6), bottom: mid + sc(9) }, pal().line, 0);
            let tints = [rgb(96, 165, 250), rgb(52, 199, 123), rgb(250, 176, 96), rgb(196, 141, 250)];
            for (i, (_, label)) in stacks.iter().enumerate() {
                let x = start + i as i32 * stack_cell2();
                let rc = RECT { left: x, top, right: x + stack_cell2(), bottom: bot };
                if hot == STACK - i as i32 {
                    fill(dc, rc, pal().hover, sc(8));
                }
                crate::mac::folder_mark(dc, (x + stack_cell2() / 2) as f32, (mid - sc(7)) as f32, sc(24) as f32, tints[i % tints.len()]);
                SelectObject(dc, f_small);
                text(dc, label, RECT { left: x + sc(2), top: bot - sc(15), right: x + stack_cell2() - sc(2), bottom: bot }, bar_ink(), DT_CENTER);
            }
            SelectObject(dc, f_txt);
        }
    }
    let cell = |k: usize| {
        let left = tray_x(cr.right, kept.len(), k);
        RECT { left, top, right: left + sc(TRAY_W), bottom: bot }
    };
    if hot == CHEV {
        fill(dc, cell(0), pal().hover, sc(8));
    }
    text(dc, if at_top() { "⌄" } else { "⌃" }, cell(0), pal().dim, DT_CENTER);
    TAPPS.with_borrow(|t| {
        for (k, &i) in kept.iter().enumerate() {
            let r = cell(k + 1);
            if hot == TAPP + k as i32 {
                fill(dc, r, pal().hover, sc(8));
            }
            let bounds = tray_icon_bounds(cr, kept.len(), k);
            let size = bounds.right - bounds.left;
            icon_contrast::draw(dc, bounds.left, bounds.top, t[i].icon, size);
        }
    });

    // dock widgets on this display too, when the display mode allows it
    let dw = crate::dock_widgets::dock_widgets_width(false);
    let right = tray_x(cr.right, kept.len(), 0) - sc(6);
    if dw > 0 && right - dw > sc(60) {
        crate::dock_widgets::paint_dock_widgets(hwnd, false, dc, RECT { left: right - dw, top, right, bottom: bot }, crate::quick::wall_ms());
    } else {
        crate::dock_widgets::clear_rects(hwnd);
    }
    // the status group, left of the clock: language, wifi, volume,
    // battery — drawn after the paw backdrop, so ENG/AC stay readable
    // over the pattern (poin 6)
    {
        let sx = cr.right - clock_w() - status_w();
        if lang_slot() > 0 {
            if hot == LANG {
                fill(dc, RECT { left: sx, top, right: sx + sc(lang_slot()), bottom: bot }, pal().hover, sc(8));
            }
            paint_language(dc, RECT { left: sx, top, right: sx + sc(lang_slot()), bottom: bot }, bar_ink());
        }
        let sx = sx + sc(lang_slot());
        net_icon_fit_ink(dc, sx + sc(SYS_WIFI) / 2, mid, icon_sc(17), bar_ink());
        let (vol, muted) = VOL.get();
        draw_vec_icon(dc, speaker_icon(vol, muted), sx + sc(SYS_WIFI + SYS_VOL / 2), mid, icon_sc(19), if muted { BAD } else { bar_ink() });
        let (pct, ac) = BAT.get();
        let bx = sx + sc(SYS_WIFI + SYS_VOL);
        let col = if pct < 0 { pal().dim } else if ac { GOOD } else if pct <= 15 { BAD } else { pal().text };
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let by = mid - bh / 2;
        fill(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, col, sc(4));
        fill(dc, RECT { left: bx + sc(1), top: by + sc(1), right: bx + bw - sc(1), bottom: by + bh - sc(1) }, base, sc(3));
        battery_level(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, pct.max(0), ac, col);
        fill(dc, RECT { left: bx + bw + sc(1), top: by + sc(3), right: bx + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1));
        SelectObject(dc, f_txt);
        text(dc, &bat_label(pct, ac), RECT { left: bx + bw + sc(8), top, right: bx + bw + sc(8 + SYS_BAT_PCT), bottom: bot }, bar_ink(), DT_LEFT);
    }
    let cb = RECT { left: cr.right - clock_w(), top, right: cr.right - sc(6), bottom: bot };
    crate::retro::paint_clock_plate(dc, cb);
    if hot == CLOCK {
        fill(dc, cb, pal().hover, sc(8));
    }
    // both lines inside the pill's rounded end, never over its corner
    let inset = if pill { sc(16) } else { 0 };
    let tb = RECT { left: cb.left + sc(4), right: cb.right - inset, ..cb };
    let (tm, dt) = clock_texts();
    SelectObject(dc, f_bold);
    text(dc, &tm, RECT { top: tb.top + sc(1), bottom: mid + sc(1), ..tb }, bar_ink(), DT_CENTER);
    SelectObject(dc, f_small);
    text(dc, &dt, RECT { top: mid - sc(1), bottom: tb.bottom - sc(1), ..tb }, bar_ink_dim(), DT_CENTER);

    if pill {
        let surf = RECT { left: 1, top: 1, right: cr.right - 1, bottom: cr.bottom - 1 };
        if let Some(t) = cartoon {
            stroke_round(dc, surf, t.outline, cr.bottom - 2, sc(t.outline_width).max(2) as f32, 255);
        } else if bar_glass_fill().is_some() {
            let tokens = i18n::style::glass_tokens();
            specular(dc, surf, cr.bottom - 2, tokens.specular_alpha);
            stroke_round(dc, surf, tokens.rim, cr.bottom - 2, 1.0, tokens.rim_alpha);
        }
        set_pill_mask(Some((cr, cr.bottom / 2)));
    }
    present_done(hwnd, present(hwnd, wdc, dc, bits, &bg, cr, alpha));
    SelectObject(dc, of);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

/// Start and the calendar open next to this bar instead of the primary one.
unsafe fn panel(hwnd: HWND, kind: fly::Kind) {
    fly::toggle_click(kind);
    fly::move_to_bar(kind, hwnd, at_top());
}

unsafe fn press_button(hwnd: HWND, i: i32, msg: u32, wp: WPARAM) {
    match i {
        CLOCK if msg == WM_LBUTTONDOWN => panel(hwnd, fly::Kind::Cal),
        LANG if msg == WM_LBUTTONDOWN => next_lang(BAR.load(Relaxed) as HWND, false),
        WIFI_I | VOL_I | BAT_I if msg == WM_LBUTTONDOWN => panel(hwnd, fly::Kind::Quick),
        CHEV if msg == WM_LBUTTONDOWN => choose(hwnd),
        SEARCH if msg == WM_LBUTTONDOWN && lead_keys().iter().filter(|&&k| k == SEARCH).count() > 1 => panel(hwnd, fly::Kind::Start),
        SEARCH | TASKVIEW | TRASH if msg == WM_LBUTTONDOWN => click(i, true, false),
        h if (STACK - 3..=STACK).contains(&h) && msg == WM_LBUTTONDOWN => {
            let idx = (STACK - h) as usize;
            if let Some((folder, _)) = crate::mac::stacks().into_iter().nth(idx) {
                let (mut r, mut b): (RECT, RECT) = (zeroed(), zeroed());
                GetClientRect(hwnd, &mut r);
                GetWindowRect(hwnd, &mut b);
                let list = shown(hwnd);
                let cells = slots(r.right, &list, icons(hwnd).len());
                let start = cells.last().map_or(sc(BTN_GAP) + lead_w(), |&(sx, sw)| sx + sw) + sc(13);
                macui::toggle_stack(idx, folder, b.left + start + idx as i32 * stack_cell2() + stack_cell2() / 2);
            }
        }
        0 if msg == WM_LBUTTONDOWN => panel(hwnd, fly::Kind::Start),
        1.. => {
            if (shift_click(msg, wp) || (msg == WM_MBUTTONDOWN && crate::opt(crate::Opt::MidNew) != 0)) && let Some(button) = button_key(i) {
                launch_instance(button);
                return;
            }
            let mut wins = BTNS.with_borrow(|b| b.get(i as usize).map(|b| b.wins.clone())).unwrap_or_default();
            if crate::opt(crate::Opt::OwnMonitor) != 0 {
                wins.retain(|&w| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
            }
            match msg {
                // several windows: honor GroupClick if set, otherwise cycle (the list menu belongs to the primary bar)
                WM_LBUTTONDOWN if wins.len() > 1 => {
                    if !crate::click_group(&wins) {
                        let at = wins.iter().position(|&w| w == GetForegroundWindow());
                        let w = wins[at.map_or(0, |a| (a + 1) % wins.len())];
                        if IsIconic(w) != 0 {
                            ShowWindow(w, SW_RESTORE);
                        }
                        SetForegroundWindow(w);
                    }
                }
                // idle here but maybe open elsewhere: launch, and never touch that monitor's windows
                WM_LBUTTONDOWN | WM_MBUTTONDOWN if wins.is_empty() && crate::opt(crate::Opt::OwnMonitor) != 0 => {
                    if msg == WM_LBUTTONDOWN {
                        let pin = BTNS.with_borrow(|b| b.get(i as usize).and_then(|b| b.pin));
                        if let Some(l) = pin.and_then(|p| PINS.with_borrow(|v| v.get(p).map(|x| x.lnk.clone()))) {
                            crate::open(&l);
                        }
                    }
                }
                WM_LBUTTONDOWN => click(i, true, false),
                WM_MBUTTONDOWN => click(i, false, true),
                _ => {}
            }
        }
        _ => {}
    }
}

/// Screen x of the middle of button `i` on this bar, when the bar shows it.
unsafe fn button_cx(hwnd: HWND, i: i32) -> Option<i32> {
    let (mut r, mut b): (RECT, RECT) = (zeroed(), zeroed());
    if GetClientRect(hwnd, &mut r) == 0 || GetWindowRect(hwnd, &mut b) == 0 {
        return None;
    }
    let list = shown(hwnd);
    let slot = list.iter().position(|&x| x as i32 == i)?;
    let (sx, sw) = *slots(r.right, &list, icons(hwnd).len()).get(slot)?;
    Some(b.left + sx + sw / 2)
}

/// Right click on this bar: the primary bar's menus, opened over this bar at the click. What the click hit is looked up in
/// this bar's real pixels; the menu is made by the rest of the bar and then moved here (`fly::move_menu`).
unsafe fn right_click(hwnd: HWND, x: i32) {
    let (h, cx) = at_monitor(hwnd, || {
        let h = hit(hwnd, x);
        let mut b: RECT = zeroed();
        GetWindowRect(hwnd, &mut b);
        let cx = match h {
            CLOCK => b.right - clock_w() / 2,
            0.. => button_cx(hwnd, h).unwrap_or(b.left + x),
            _ => b.left + x,
        };
        (h, cx)
    });
    let top = at_top();
    in_system(|| {
        match h {
            NONE => fly::context_menu(cx),
            CHEV => return choose(hwnd),
            CLOCK => clock_menu(cx),
            0 => start_menu(cx),
            h if (STACK - 3..=STACK).contains(&h) => {
                if let Some((folder, _)) = crate::mac::stacks().into_iter().nth((STACK - h) as usize) {
                    open(&wide(&folder.to_string_lossy()));
                }
                return;
            }
            i if i > 0 => return app_menu_on(hwnd, i, Some((cx, hwnd, top))),
            _ => return, // a tray icon: its own menu comes from the icon itself on WM_RBUTTONUP
        }
        fly::move_menu(cx, hwnd, top);
    });
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xffff) as i16 as i32;
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) { dnd::bar_press(msg == WM_LBUTTONDOWN); }
    // the pointer's x is in this bar's real pixels: the buttons are looked up at its monitor's own scale
    let over = || at_monitor(hwnd, || hit(hwnd, x));
    match msg {
        WM_PAINT => at_monitor(hwnd, || paint(hwnd)),
        WM_DROPFILES => {
            let hd = wp as HDROP;
            let mut pt: POINT = zeroed();
            // The point is in this bar's real pixels, but the shell's own verdict (DragQueryPoint's result) compares it with the
            // client size at another scale: on a 175 % monitor every drop was called "outside". Judge it by the real client size.
            DragQueryPoint(hd, &mut pt);
            let (h, inside) = at_monitor(hwnd, || {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                (hit(hwnd, pt.x), dropopen::inside(r.right, r.bottom, pt.x, pt.y))
            });
            // Only app buttons gain a drop handler here. Never pin a miss or a drop over this bar's tray.
            let files = if inside && button_key(h).is_some() { pins::dropped_files(hd) } else { Vec::new() };
            DragFinish(hd);
            if !files.is_empty() {
                in_system(|| pins::drop_files(hwnd, h, files));
            }
        }
        WM_ERASEBKGND => return 1,
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let now = (hwnd, over());
            if HOT.replace(now) != now {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            HOT.set((null_mut(), NONE));
            InvalidateRect(hwnd, null(), 0);
        }
        WM_LBUTTONUP | WM_RBUTTONUP if (TAPP..TAPP + 64).contains(&over()) => {
            let k = (over() - TAPP) as usize;
            if let Some(&i) = icons(hwnd).get(k) {
                let t = TAPPS.with_borrow(|t| t.get(i).map(|x| (x.hwnd, x.uid, x.cb, x.ver)));
                in_system(|| t.into_iter().for_each(|t| tray_click(t, msg == WM_LBUTTONUP)));
            }
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
            let y = (lp >> 16) as i16 as i32;
            if msg == WM_LBUTTONDOWN && at_monitor(hwnd, || crate::dock_widgets::dock_widgets_click_at(hwnd, x, y, false)) {
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            let h = over();
            in_system(|| press_button(hwnd, h, msg, wp)); // what a click does belongs to the rest of the bar: its scale, its screen
            InvalidateRect(hwnd, null(), 0);
        }
        WM_RBUTTONDOWN => {
            let y = (lp >> 16) as i16 as i32;
            if at_monitor(hwnd, || crate::dock_widgets::dock_widgets_click_at(hwnd, x, y, true)) {
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            right_click(hwnd, x);
            InvalidateRect(hwnd, null(), 0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_at_the_monitors_edge() {
        let m = [1920, -200, 3840, 880]; // right of the primary, higher up
        assert_eq!(bar_rect(m, 40, false), [1920, 840, 3840, 880]);
        assert_eq!(bar_rect(m, 40, true), [1920, -200, 3840, -160]);
        assert_eq!(work(m, 40, false), [1920, -200, 3840, 840]);
        assert_eq!(work(m, 0, true), m); // auto-hide reserves nothing
    }

    #[test]
    fn the_dock_is_a_pill_here_too() {
        let m = [1920, 0, 3840, 1080];
        // centred 3/5 pill above the gap, like the primary dock
        assert_eq!(bar_on(m, 48, false, true, 8, 720), [2304, 1024, 3456, 1072]);
        // a narrow monitor: the minimum width, never past the monitor
        assert_eq!(bar_on([0, 0, 800, 600], 48, false, true, 8, 720), [40, 544, 760, 592]);
        assert_eq!(bar_on([0, 0, 640, 480], 48, false, true, 8, 720), [0, 424, 640, 472]);
        // not the dock: the full strip on its edge
        assert_eq!(bar_on(m, 48, false, false, 8, 720), [1920, 1032, 3840, 1080]);
        assert_eq!(bar_on(m, 48, true, false, 8, 720), [1920, 0, 3840, 48]);
    }

    #[test]
    fn reveal_is_shared_across_monitors() {
        assert!(second_show(false, true, false, false, true)); // primary revealed: this bar too (Game)
        assert!(second_show(false, true, true, false, false)); // pointer at this edge
        assert!(!second_show(false, true, false, false, false)); // auto-hidden everywhere
        assert!(!second_show(true, false, true, true, true)); // fullscreen on this monitor wins
        assert!(second_show(false, false, false, false, false)); // not hiding at all
    }

    #[test]
    fn one_bar_per_monitor_however_enumerated() {
        let (a, b) = ([1920, 0, 3840, 1080], [-1280, 0, 0, 1024]);
        assert_eq!(one_per_monitor(vec![a, b, a]), vec![b, a]);
        assert_eq!(one_per_monitor(vec![b, a]), one_per_monitor(vec![a, b]));
        assert!(one_per_monitor(Vec::new()).is_empty());
    }

    #[test]
    fn each_monitor_keeps_its_own_tray_icons() {
        let (a, b) = ([1920, 0, 3840, 1080], [-1280, 0, 0, 1024]);
        let f = flipped("", a, "steam");
        let f = flipped(&f, b, "discord");
        assert_eq!(kept(&f, a), ["steam"]);
        assert_eq!(kept(&f, b), ["discord"]);
        assert_eq!(kept(&flipped(&f, a, "steam"), a), Vec::<String>::new());
    }

    #[test]
    fn buttons_centered_and_shrinking() {
        assert_eq!(row(1000, 3, 4, 14, 44, 96, false), (430, 44));
        assert_eq!(row(1000, 3, 4, 14, 44, 96, true), (4, 44));
        let (x0, bw) = row(1000, 40, 4, 14, 44, 96, false);
        let used = 40 * (bw + 4) - 4;
        assert!(bw < 44 && x0 >= 4 && x0 + used <= 1000 - 96 - 4); // pushed left, clear of the tray and clock
    }

    #[test]
    fn lead_and_stack_cells_hit_where_they_paint() {
        // search pill = four SEARCH slots, then Task View
        let keys = [SEARCH, SEARCH, SEARCH, SEARCH, TASKVIEW];
        assert_eq!(lead_hit(2, 2, 36, 2, &keys), Some(SEARCH));
        assert_eq!(lead_hit(2 + 3 * 38 + 35, 2, 36, 2, &keys), Some(SEARCH));
        assert_eq!(lead_hit(2 + 4 * 38, 2, 36, 2, &keys), Some(TASKVIEW));
        assert_eq!(lead_hit(2 + 5 * 38, 2, 36, 2, &keys), None);
        assert_eq!(lead_hit(0, 2, 36, 2, &keys), None);
        // stacks: Downloads cell then the next, nothing past the last
        assert_eq!(stack_hit(500, 500, 76, 2), Some(0));
        assert_eq!(stack_hit(575, 500, 76, 2), Some(0));
        assert_eq!(stack_hit(576, 500, 76, 2), Some(1));
        assert_eq!(stack_hit(652, 500, 76, 2), None);
    }

    #[test]
    fn a_portrait_monitor_keeps_full_size_buttons() {
        // a 1440 px wide portrait monitor at 125 % next to a 150 % primary: 1728 px in the bar's 150 % space, 23 buttons,
        // BTN_W 36 -> 54, gap 2 -> 3, the clock 144 + the chevron 42 on the right. Keeping clock + 8 tray icons free at
        // both ends left 768 px for the row, so every button was 30 px.
        let (x0, bw) = row(1728, 23, 3, 24, 54, 144 + 42, false);
        assert_eq!(bw, 54);
        assert!(x0 >= 3 && x0 + 23 * (bw + 3) - 3 <= 1728 - 186 - 3);
        assert_eq!(row(1728, 60, 3, 24, 54, 144 + 42, false).1, 24); // a row that cannot fit stops at the smallest width
    }
}
