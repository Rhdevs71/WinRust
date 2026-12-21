//! Desktop widget cards: clock, month calendar, weather, sticky note, system monitor and a photo
//! slideshow, one small window each, only while switched on (a card that is off has no window and
//! no timer). A locked card is parented to the desktop's WorkerW so it sits behind the icons and
//! cannot be dragged; unlocking it (settings, or its right-click menu) brings it to the bottom of
//! the normal z-order so it can be moved and, for the note, typed in. The place is saved as a share
//! of its monitor, so it survives restarts and resolution changes. Cards follow the theme palette;
//! their opacity and click-through are per card.
use super::*;
use crate::widgetcfg::{Cfg, DESK_ALL, DeskState, DeskWidget, abs_to_rel, calendar_grid, next_photo, photo_files, rel_to_abs};

const CLASS: &str = "WinRustDeskWidget";
static WORKERW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

struct Card {
    kind: DeskWidget,
    hwnd: HWND,
    edit: HWND, // the note's EDIT child, null for the rest
    last: String, // what the last paint showed: a timer repaints only when this changes
    photo: usize,
    photos: Vec<String>,
    photo_dir: String,
}

thread_local! {
    static CARDS: RefCell<Vec<Card>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) }; // the cfg the cards were built from
}

/// The personalisation switch for a card (personal.txt, written by Settings), if it has one.
/// Note/System/Photo stay bar-settings only; the five macOS glass widgets have both switches
/// and either one shows the card. Placement, lock, monitor and opacity always come from the
/// card's own saved state, so dragging/locking works the same whichever switch turned it on.
fn personal_on(kind: DeskWidget) -> bool {
    let cfg = crate::personal_ui::cfg();
    match kind {
        DeskWidget::Clock => cfg.widget_clock,
        DeskWidget::Calendar => cfg.widget_calendar,
        DeskWidget::Weather => cfg.widget_weather,
        DeskWidget::Agenda => cfg.widget_agenda,
        DeskWidget::Network => cfg.widget_network,
        DeskWidget::Note | DeskWidget::System | DeskWidget::Photo => false,
    }
}

/// Frosted-glass look for the cards: on with the frosted switch, or while any personal
/// widget switch is on (those widgets are the glass ones by definition).
fn glass_on() -> bool {
    let cfg = crate::personal_ui::cfg();
    cfg.macos_frosted_glass || cfg.widget_clock || cfg.widget_calendar || cfg.widget_weather || cfg.widget_agenda || cfg.widget_network
}

fn seen_key(c: &Cfg) -> String {
    let cfg = crate::personal_ui::cfg();
    format!(
        "{}|{}{}{}{}{}|{}|{}",
        c.serialize(),
        cfg.widget_clock as u8,
        cfg.widget_calendar as u8,
        cfg.widget_weather as u8,
        cfg.widget_agenda as u8,
        cfg.widget_network as u8,
        cfg.macos_frosted_glass as u8,
        cfg.frost_intensity_pct
    )
}

/// Builds, removes and re-places the cards to match the choices. Called at start and after every
/// settings change; `sync_if_changed` covers hand edits of the file.
pub(crate) unsafe fn sync() {
    let c = crate::widgets::cfg();
    SEEN.with_borrow_mut(|s| *s = seen_key(&c));
    for kind in DESK_ALL {
        let st = *c.desk(kind);
        let at = CARDS.with_borrow(|v| v.iter().position(|k| k.kind == kind));
        match (st.on || personal_on(kind), at) {
            (true, None) => create(kind, &c),
            (false, Some(i)) => {
                let card = CARDS.with_borrow_mut(|v| v.remove(i));
                DestroyWindow(card.hwnd);
            }
            (true, Some(_)) => apply(kind, &st),
            (false, None) => {}
        }
    }
}

/// Once a second from the bar tick: a hand-edited choices file applies without a restart. The
/// comparison is one small string; nothing is rebuilt while it stands.
pub(crate) unsafe fn sync_if_changed() {
    let c = crate::widgets::cfg();
    if SEEN.with_borrow(|s| *s != seen_key(&c)) {
        sync();
    }
}

unsafe fn create(kind: DeskWidget, c: &Cfg) {
    static REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    }
    let (w, h) = kind.size();
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        wide(CLASS).as_ptr(),
        wide(kind.name()).as_ptr(),
        WS_POPUP,
        0,
        0,
        sc(w),
        sc(h),
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    // the note is typed in, so it gets a real EDIT child (only reachable while unlocked)
    let edit = if kind == DeskWidget::Note {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide(&note_text()).as_ptr(),
            WS_CHILD | WS_VISIBLE | 0x0004 | 0x0040 | WS_VSCROLL /* ES_MULTILINE | ES_AUTOVSCROLL */,
            sc(14),
            sc(44),
            sc(w - 28),
            sc(h - 58),
            hwnd,
            1 as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    } else {
        null_mut()
    };
    CARDS.with_borrow_mut(|v| v.push(Card { kind, hwnd, edit, last: String::new(), photo: 0, photos: Vec::new(), photo_dir: String::new() }));
    // each card wakes only as often as its content can change; the note never (typing drives it)
    let every = match kind {
        DeskWidget::Clock => 1000,
        DeskWidget::System => 2000,
        DeskWidget::Calendar | DeskWidget::Weather | DeskWidget::Agenda => 60_000,
        DeskWidget::Network => 2000,
        DeskWidget::Photo => 30_000,
        DeskWidget::Note => 0,
    };
    if every > 0 {
        SetTimer(hwnd, 1, every, None);
    }
    apply(kind, c.desk(kind));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    send_behind(hwnd, c.desk(kind));
    InvalidateRect(hwnd, null(), 0);
}

/// Size, place, opacity and click-through from the saved state.
unsafe fn apply(kind: DeskWidget, st: &DeskState) {
    let Some(hwnd) = card_hwnd(kind) else { return };
    let (w, h) = kind.size();
    let (w, h) = (sc(w), sc(h));
    let mons = crate::appmenu::monitors();
    let m = mons.get(st.monitor).or_else(|| mons.first()).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let (x, y) = rel_to_abs(m, (w, h), st.rx, st.ry);
    // a card parented to the desktop takes coordinates in the desktop's own space
    let (x, y) = match desktop_parent(hwnd) {
        Some(parent) => {
            let mut pr: RECT = zeroed();
            GetWindowRect(parent, &mut pr);
            (x - pr.left, y - pr.top)
        }
        None => (x, y),
    };
    SetWindowPos(hwnd, HWND_BOTTOM, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let want = if st.click_through { ex | WS_EX_TRANSPARENT as isize } else { ex & !(WS_EX_TRANSPARENT as isize) };
    if want != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }
    let alpha = if glass_on() {
        winrust_common::personal::frosted_glass(crate::personal_ui::cfg().frost_intensity_pct, !style().light(), None).alpha
    } else {
        (st.opacity as u32 * 255 / 100) as u8
    };
    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    if kind == DeskWidget::Note {
        if let Some(edit) = CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.edit)) {
            if !edit.is_null() {
                // locked behind the icons the painted text shows; the EDIT (white by default) only
                // exists on screen while the card can actually be typed in
                ShowWindow(edit, if !st.locked && !st.click_through { SW_SHOW } else { SW_HIDE });
            }
        }
    }
    if kind == DeskWidget::Photo {
        load_photos(hwnd);
    }
    send_behind(hwnd, st);
    InvalidateRect(hwnd, null(), 0);
}

fn card_hwnd(kind: DeskWidget) -> Option<HWND> {
    CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.hwnd))
}

fn kind_of(hwnd: HWND) -> Option<DeskWidget> {
    CARDS.with_borrow(|v| v.iter().find(|k| k.hwnd == hwnd).map(|k| k.kind))
}

/// The desktop window the icons live in front of (the WorkerW behind SHELLDLL_DefView), when
/// Explorer's desktop is there. Without it (rust-explorer's desktop, no Explorer) there is no
/// behind-the-icons layer to join and the card stays at the bottom of the normal z-order.
unsafe fn workerw() -> HWND {
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if progman.is_null() {
        return null_mut();
    }
    let mut result = 0usize;
    SendMessageTimeoutW(progman, 0x052C, 0, 0, SMTO_ABORTIFHUNG, 200, &mut result);
    WORKERW.store(0, Relaxed);
    unsafe extern "system" fn each(hwnd: HWND, _lp: LPARAM) -> i32 {
        let def = FindWindowExW(hwnd, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            // the WorkerW right after the one holding the icons is the layer behind them
            let mut next = FindWindowExW(null_mut(), hwnd, wide("WorkerW").as_ptr(), null());
            if next.is_null() {
                next = hwnd;
            }
            WORKERW.store(next as isize, Relaxed);
            return 0;
        }
        1
    }
    EnumWindows(Some(each), 0);
    WORKERW.load(Relaxed) as HWND
}

unsafe fn desktop_parent(hwnd: HWND) -> Option<HWND> {
    let p = GetParent(hwnd);
    (!p.is_null()).then_some(p)
}

/// Locked (or click-through) cards go behind the desktop icons; an unlocked card stays a normal
/// window at the very bottom so it can be dragged and typed in without covering other windows.
unsafe fn send_behind(hwnd: HWND, st: &DeskState) {
    if st.locked || st.click_through {
        let w = workerw();
        if !w.is_null() && GetParent(hwnd) != w {
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            let mut pr: RECT = zeroed();
            GetWindowRect(w, &mut pr);
            SetParent(hwnd, w);
            SetWindowPos(hwnd, HWND_BOTTOM, r.left - pr.left, r.top - pr.top, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
            return;
        }
        if !w.is_null() {
            SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
            return;
        }
    } else if !GetParent(hwnd).is_null() {
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        SetParent(hwnd, null_mut());
        SetWindowPos(hwnd, HWND_BOTTOM, r.left, r.top, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
        return;
    }
    SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
}

/// After a drag: the monitor the card ended on and its share of that monitor go back to the file.
unsafe fn save_place(kind: DeskWidget, hwnd: HWND) {
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    let mons = crate::appmenu::monitors();
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let i = mons.iter().position(|m| cx >= m[0] && cx < m[2] && cy >= m[1] && cy < m[3]).unwrap_or(0);
    let m = mons.get(i).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let (rx, ry) = abs_to_rel(m, (r.right - r.left, r.bottom - r.top), r.left, r.top);
    let mut c = crate::widgets::cfg();
    let st = c.desk_mut(kind);
    (st.monitor, st.rx, st.ry) = (i, rx, ry);
    crate::widgets::save_cfg(&c);
}

fn note_file() -> PathBuf {
    appdata_file("topbar-widget-note.txt")
}

fn note_text() -> String {
    std::fs::read_to_string(note_file()).unwrap_or_default().chars().take(4000).collect()
}

unsafe fn save_note(edit: HWND) {
    let mut b = vec![0u16; 4096];
    let n = GetWindowTextW(edit, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    let _ = std::fs::write(note_file(), String::from_utf16_lossy(&b[..n]));
}

/// The text a card shows now; the timer compares it with the last paint and repaints on a change
/// only, so a clock card wakes once a second and paints once a minute.
fn content(kind: DeskWidget, c: &Cfg) -> String {
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    match kind {
        DeskWidget::Clock => format!("{:02}:{:02}\n{:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear),
        DeskWidget::Calendar => format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay),
        DeskWidget::Weather => {
            if let Some(key) = weather_key(c) { crate::weather::ensure_fresh(&key); }
            match crate::weather::current() {
                Some((w, stale)) => format!("{:.0}°{}|{}|{}", w.temp, crate::widgetcfg::weather_label(w.code), w.place, stale),
                None if weather_key(c).is_none() => "no-place".into(),
                None => "waiting".into(),
            }
        }
        DeskWidget::Agenda => agenda_lines().join("\n"),
        DeskWidget::Network => network_text(),
        DeskWidget::Note => note_text(),
        DeskWidget::System => system_text(),
        DeskWidget::Photo => String::new(), // the picture itself is the content; its timer advances it
    }
}

/// The weather place: the bar's own choice wins, then the personalisation place
/// (Settings writes it to personal.txt). Neither set = nothing is fetched.
fn weather_key(c: &Cfg) -> Option<String> {
    c.weather_key().or_else(|| {
        let place = crate::personal_ui::cfg().weather_place;
        (!place.trim().is_empty()).then(|| place.trim().to_string())
    })
}

/// Today's and tomorrow's reminders still ahead, from the calendar's own reminder list
/// (the only agenda source the bar has). Empty stays empty: the card says so.
fn agenda_lines() -> Vec<String> {
    let now = crate::rem::now();
    let today = (now.0, now.1, now.2);
    let mut out: Vec<String> = crate::rem::on_day(today)
        .into_iter()
        .filter(|r| (r.at.3, r.at.4) >= (now.3, now.4))
        .map(|r| format!("{:02}:{:02}  {}", r.at.3, r.at.4, r.text))
        .collect();
    if out.len() < 4 {
        // tomorrow, via the civil-date arithmetic in the model (no locale involved)
        let days = winrust_common::personal::days_from_civil(now.0, now.1 as u32, now.2 as u32) + 1;
        let (mut y, mut m, mut d) = (now.0, now.1 as u32, now.2 as u32);
        // walk at most a month boundary: one day forward from a real date
        let dim = winrust_common::personal::days_in_month(y, m);
        if d < dim {
            d += 1;
        } else if m < 12 {
            m += 1;
            d = 1;
        } else {
            y += 1;
            m = 1;
            d = 1;
        }
        debug_assert_eq!(winrust_common::personal::days_from_civil(y, m, d), days);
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

/// Network card: the connection in use and the machine's total throughput. There is no
/// per-app byte counter Windows hands out without tracing, so the card shows the total
/// and says so instead of inventing a per-app split.
fn network_text() -> String {
    use std::sync::Mutex;
    // (last counters, when, last rates): paint and the timer both ask, and a fresh
    // baseline on every ask would always read zero, so rates are recomputed at most
    // once a second and shared between the two callers
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u64, u64)>> = Mutex::new(None);
    let (rx, tx) = crate::widgets::net_octets();
    let now = std::time::Instant::now();
    let (down, up) = {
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
    };
    format!("{:?}|{}|{}", crate::net(), crate::widgets::rate(down), crate::widgets::rate(up))
}

/// CPU/RAM/network for the system card. Its own last readings, so it never disturbs the bar
/// pills' deltas; read only while the card is on, every two seconds.
fn system_text() -> String {
    use std::sync::Mutex;
    use windows_sys::Win32::System::{SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX}, Threading::GetSystemTimes};
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u64, u64)>> = Mutex::new(None);
    let mut t: [FILETIME; 3] = unsafe { zeroed() };
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let cpu_now = (n(&t[0]), n(&t[1]) + n(&t[2]));
    let (rx, tx) = crate::widgets::net_octets();
    let now = std::time::Instant::now();
    let was = WAS.lock().unwrap().replace((cpu_now.0, cpu_now.1, now, rx, tx));
    let (cpu, down, up) = match was {
        Some((idle, total, at, r0, t0)) if now > at => {
            let secs = (now - at).as_secs_f64();
            (
                crate::widgets::busy((idle, total), cpu_now),
                (rx.saturating_sub(r0) as f64 / secs) as u64,
                (tx.saturating_sub(t0) as f64 / secs) as u64,
            )
        }
        _ => (0, 0, 0),
    };
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    format!("CPU {cpu}%\nRAM {}%\n\u{2193}{} \u{2191}{}", m.dwMemoryLoad, crate::widgets::rate(down), crate::widgets::rate(up))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(kind) = kind_of(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_PAINT => {
            paint(hwnd, kind);
            0
        }
        WM_TIMER => {
            let c = crate::widgets::cfg();
            if kind == DeskWidget::Photo {
                advance_photo(hwnd, &c);
            } else {
                let now = content(kind, &c);
                let changed = CARDS.with_borrow_mut(|v| {
                    v.iter_mut().find(|k| k.kind == kind).is_some_and(|k| std::mem::replace(&mut k.last, now.clone()) != now)
                });
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_NCHITTEST => {
            let st = *crate::widgets::cfg().desk(kind);
            if st.click_through {
                HTTRANSPARENT as LRESULT
            } else if st.locked {
                HTCLIENT as LRESULT // locked: no drag
            } else if kind == DeskWidget::Note {
                // the title strip drags the note; the EDIT below it keeps its clicks
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                let y = (lp >> 16) as i16 as i32;
                if y - r.top < sc(42) { HTCAPTION as LRESULT } else { HTCLIENT as LRESULT }
            } else {
                HTCAPTION as LRESULT // the whole card is its own handle
            }
        }
        WM_RBUTTONUP => {
            menu(hwnd, kind);
            0
        }
        WM_EXITSIZEMOVE => {
            save_place(kind, hwnd);
            0
        }
        WM_DISPLAYCHANGE => {
            let c = crate::widgets::cfg();
            apply(kind, c.desk(kind)); // same share of the (new) monitor size
            0
        }
        WM_CTLCOLOREDIT => {
            // the note's EDIT in the card's colours, not stock white
            let dc = wp as HDC;
            SetTextColor(dc, pal().text);
            SetBkColor(dc, mix(pal().bg, pal().hover, 0.55));
            thread_local! { static BRUSH: Cell<(u32, isize)> = const { Cell::new((0, 0)) }; }
            let want = mix(pal().bg, pal().hover, 0.55);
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
        WM_COMMAND if wp >> 16 == 0x0300 /* EN_CHANGE */ => {
            if let Some(edit) = CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.edit)) {
                if !edit.is_null() {
                    save_note(edit);
                }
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

/// The card's own menu: lock, click-through, opacity, hide. The same choices as the settings rows.
unsafe fn menu(hwnd: HWND, kind: DeskWidget) {
    let c = crate::widgets::cfg();
    let st = *c.desk(kind);
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    let item = |id: usize, label: &str, on: bool| {
        AppendMenuW(m, MF_STRING | if on { MF_CHECKED } else { 0 }, id, wide(label).as_ptr());
    };
    item(1, t!("Закрепить (за значками)", "Lock (behind the icons)", ja: "固定（アイコンの後ろ）", pt: "Bloquear (atrás dos ícones)", zh: "锁定（图标后面）", cs: "Zamknout (za ikonami)", es: "Bloquear (detrás de los iconos)", de: "Sperren (hinter den Symbolen)", fr: "Verrouiller (derrière les icônes)", tr: "Kilitle (simgelerin arkasında)", tw: "鎖定（圖示後面）", ko: "잠금(아이콘 뒤)"), st.locked);
    item(2, t!("Пропускать клики", "Click through", ja: "クリックを透過", pt: "Cliques atravessam", zh: "点击穿透", cs: "Kliknutí procházejí", es: "Los clics atraviesan", de: "Klicks durchlassen", fr: "Les clics traversent", tr: "Tıklamalar geçer", tw: "點擊穿透", ko: "클릭 통과"), st.click_through);
    item(3, t!("Прозрачнее", "More transparent", ja: "もっと透明に", pt: "Mais transparente", zh: "更透明", cs: "Průhlednější", es: "Más transparente", de: "Transparenter", fr: "Plus transparent", tr: "Daha saydam", tw: "更透明", ko: "더 투명하게"), false);
    item(4, t!("Плотнее", "Less transparent", ja: "もっと不透明に", pt: "Menos transparente", zh: "更不透明", cs: "Méně průhledné", es: "Menos transparente", de: "Weniger transparent", fr: "Moins transparent", tr: "Daha az saydam", tw: "更不透明", ko: "덜 투명하게"), false);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    item(5, t!("Скрыть виджет", "Hide this widget", ja: "ウィジェットを隠す", pt: "Ocultar widget", zh: "隐藏小组件", cs: "Skrýt widget", es: "Ocultar widget", de: "Widget ausblenden", fr: "Masquer le widget", tr: "Widget'ı gizle", tw: "隱藏小工具", ko: "위젯 숨기기"), false);
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, null_mut());
    DestroyMenu(m);
    if id == 0 {
        return;
    }
    let mut c = crate::widgets::cfg();
    let st = c.desk_mut(kind);
    match id {
        1 => st.locked = !st.locked,
        2 => st.click_through = !st.click_through,
        3 => st.opacity = st.opacity.saturating_sub(10).max(30),
        4 => st.opacity = (st.opacity + 10).min(100),
        5 => {
            st.on = false;
            crate::personal_ui::hide_widget(kind); // the personal switch too, else it stays
        }
        _ => return,
    }
    crate::widgets::save_cfg(&c);
}

/// (Re)lists the photo folder when it changed; the listing is the only folder walk, once per change.
unsafe fn load_photos(hwnd: HWND) {
    let dir = crate::widgets::cfg().photo_dir.trim().to_string();
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == DeskWidget::Photo) else { return false };
        if card.photo_dir == dir {
            return false;
        }
        card.photo_dir = dir.clone();
        card.photos = std::fs::read_dir(&dir)
            .map(|rd| photo_files(rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned())))
            .unwrap_or_default();
        card.photo = 0;
        true
    });
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn advance_photo(hwnd: HWND, _c: &Cfg) {
    load_photos(hwnd);
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == DeskWidget::Photo) else { return false };
        match next_photo(card.photo, card.photos.len()) {
            Some(n) if n != card.photo => {
                card.photo = n;
                true
            }
            _ => false,
        }
    });
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
}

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

unsafe fn paint(hwnd: HWND, kind: DeskWidget) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let p = pal();
    // the card follows the theme: its surface is the palette's, lifted a little toward hover.
    // A glass widget takes the frosted tint instead and a rounder corner; the layered
    // window's alpha (apply) is what lets the wallpaper through.
    let glass = glass_on();
    let surface = if glass {
        let frost = winrust_common::personal::frosted_glass(crate::personal_ui::cfg().frost_intensity_pct, !style().light(), Some(winrust_common::personal::Rgb::from_colorref(p.accent)));
        mix(frost.tint.to_colorref(), p.hover, 0.25)
    } else {
        mix(p.bg, p.hover, 0.55)
    };
    fill(dc, cr, surface, if glass { sc(26) } else { sc(18) });
    if glass {
        // a hairline rim, the way a glass card catches the light
        fill(dc, RECT { left: cr.left + sc(10), right: cr.right - sc(10), top: cr.top + sc(1), bottom: cr.top + sc(2) }, mix(surface, p.text, 0.35), sc(2));
    }
    fill(dc, RECT { left: cr.left + sc(14), right: cr.left + sc(38), top: cr.top + sc(12), bottom: cr.top + sc(16) }, p.accent, sc(4));
    let inner = RECT { left: cr.left + sc(14), right: cr.right - sc(14), top: cr.top + sc(20), bottom: cr.bottom - sc(10) };
    let title = match kind {
        DeskWidget::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        DeskWidget::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
        DeskWidget::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨"),
        DeskWidget::Note => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모"),
        DeskWidget::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
        DeskWidget::Photo => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진"),
        DeskWidget::Agenda => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정"),
        DeskWidget::Network => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
    };
    line(dc, title, RECT { top: cr.top + sc(18), bottom: cr.top + sc(40), ..inner }, p.dim, 12, 600, DT_LEFT);
    let body = RECT { top: cr.top + sc(42), ..inner };
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    match kind {
        DeskWidget::Clock => {
            line(dc, &format!("{:02}:{:02}", t.wHour, t.wMinute), RECT { bottom: body.top + sc(56), ..body }, p.text, 44, 600, DT_LEFT);
            line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { top: body.top + sc(56), bottom: body.top + sc(80), ..body }, p.dim, 14, 400, DT_LEFT);
        }
        DeskWidget::Calendar => {
            let grid = calendar_grid(t.wYear as i32, t.wMonth as u32);
            let (cw, ch) = ((body.right - body.left) / 7, sc(28));
            for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
                let r = RECT { left: body.left + i as i32 * cw, right: body.left + (i as i32 + 1) * cw, top: body.top, bottom: body.top + ch };
                line(dc, d, r, p.dim, 11, 600, DT_CENTER);
            }
            for (w, week) in grid.iter().enumerate() {
                for (d, day) in week.iter().enumerate() {
                    let Some(day) = day else { continue };
                    let r = RECT {
                        left: body.left + d as i32 * cw,
                        right: body.left + (d as i32 + 1) * cw,
                        top: body.top + (w as i32 + 1) * ch,
                        bottom: body.top + (w as i32 + 2) * ch,
                    };
                    if *day == t.wDay as u32 {
                        fill(dc, RECT { left: r.left + sc(3), right: r.right - sc(3), top: r.top + sc(2), bottom: r.bottom - sc(2) }, p.accent, sc(12));
                        line(dc, &day.to_string(), r, on_accent(), 13, 600, DT_CENTER);
                    } else {
                        line(dc, &day.to_string(), r, p.text, 13, 400, DT_CENTER);
                    }
                }
            }
        }
        DeskWidget::Weather => {
            let c = crate::widgets::cfg();
            match crate::weather::current() {
                Some((w, stale)) => {
                    line(dc, &format!("{:.0}°", w.temp), RECT { bottom: body.top + sc(52), ..body }, p.text, 40, 600, DT_LEFT);
                    let label = crate::widgetcfg::weather_label(w.code);
                    let sub = if stale {
                        format!("{label} · {}", t!("данные устарели", "stale"))
                    } else {
                        format!("{label} · {}", w.place)
                    };
                    line(dc, &sub, RECT { top: body.top + sc(52), bottom: body.top + sc(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    let msg = if weather_key(&c).is_none() {
                        t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
                    } else {
                        t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
                    };
                    line(dc, msg, RECT { bottom: body.top + sc(40), ..body }, p.dim, 13, 400, DT_LEFT);
                }
            }
        }
        DeskWidget::Note => {
            // the EDIT child covers the body while unlocked; locked, the text is painted here
            let st = *crate::widgets::cfg().desk(kind);
            if st.locked || st.click_through {
                let f = font(14, 400);
                let old = SelectObject(dc, f);
                winrust_common::dwrite::draw_text(dc, &note_text(), body, p.text, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);
                SelectObject(dc, old);
                DeleteObject(f);
            }
        }
        DeskWidget::System => {
            for (i, row) in system_text().lines().enumerate() {
                let top = body.top + i as i32 * sc(32);
                line(dc, row, RECT { top, bottom: top + sc(32), ..body }, p.text, 19, 600, DT_LEFT);
            }
        }
        DeskWidget::Agenda => {
            let lines = agenda_lines();
            if lines.is_empty() {
                line(dc, t!("Ничего не запланировано", "Nothing scheduled", ja: "予定はありません", pt: "Nada agendado", zh: "没有安排", cs: "Nic naplánováno", es: "Nada programado", de: "Nichts geplant", fr: "Rien de prévu", tr: "Planlanmış bir şey yok", tw: "沒有安排", ko: "예정된 일정 없음"), RECT { bottom: body.top + sc(32), ..body }, p.dim, 14, 400, DT_LEFT);
                line(dc, t!("Напоминания из календаря появятся здесь", "Calendar reminders show up here", ja: "カレンダーのリマインダーがここに表示されます", pt: "Lembretes do calendário aparecem aqui", zh: "日历提醒会显示在这里", cs: "Připomínky z kalendáře se zobrazí zde", es: "Los recordatorios del calendario aparecen aquí", de: "Kalendererinnerungen erscheinen hier", fr: "Les rappels du calendrier apparaissent ici", tr: "Takvim hatırlatıcıları burada görünür", tw: "行事曆提醒會顯示在這裡", ko: "달력 알림이 여기에 표시됩니다"), RECT { top: body.top + sc(32), bottom: body.top + sc(60), ..body }, p.dim, 12, 400, DT_LEFT);
            } else {
                for (i, row) in lines.iter().enumerate() {
                    let top = body.top + i as i32 * sc(34);
                    fill(dc, RECT { left: body.left, right: body.left + sc(4), top: top + sc(6), bottom: top + sc(24) }, p.accent, sc(4));
                    line(dc, row, RECT { left: body.left + sc(12), top, bottom: top + sc(32), ..body }, p.text, 14, 500, DT_LEFT);
                }
            }
        }
        DeskWidget::Network => {
            let head = match crate::net() {
                crate::Link::Wifi(q) => tf!("Wi-Fi · сигнал {q}%", "Wi-Fi · signal {q}%", ja: "Wi-Fi · 信号 {q}%", pt: "Wi-Fi · sinal {q}%", zh: "Wi-Fi · 信号 {q}%", cs: "Wi-Fi · signál {q} %", es: "Wi-Fi · señal {q}%", de: "Wi-Fi · Signal {q} %", fr: "Wi-Fi · signal {q} %", tr: "Wi-Fi · sinyal %{q}", tw: "Wi-Fi · 訊號 {q}%", ko: "Wi-Fi · 신호 {q}%"),
                crate::Link::NoInternet(q) => tf!("Wi-Fi · сигнал {q}%, интернета нет", "Wi-Fi · signal {q}%, no internet", ja: "Wi-Fi · 信号 {q}%、インターネットなし", pt: "Wi-Fi · sinal {q}%, sem internet", zh: "Wi-Fi · 信号 {q}%，无网络", cs: "Wi-Fi · signál {q} %, bez internetu", es: "Wi-Fi · señal {q}%, sin internet", de: "Wi-Fi · Signal {q} %, kein Internet", fr: "Wi-Fi · signal {q} %, pas d'internet", tr: "Wi-Fi · sinyal %{q}, internet yok", tw: "Wi-Fi · 訊號 {q}%，無網路", ko: "Wi-Fi · 신호 {q}%, 인터넷 없음"),
                crate::Link::Cable => t!("Интернет по кабелю", "Internet over a cable", ja: "有線接続", pt: "Internet por cabo", zh: "有线网络", cs: "Internet přes kabel", es: "Internet por cable", de: "Internet über Kabel", fr: "Internet par câble", tr: "Kablolu internet", tw: "有線網路", ko: "유선 인터넷").into(),
                crate::Link::Offline => t!("Нет подключения", "Not connected", ja: "未接続", pt: "Sem conexão", zh: "未连接", cs: "Bez připojení", es: "Sin conexión", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線", ko: "연결 안 됨").into(),
            };
            line(dc, &head, RECT { bottom: body.top + sc(30), ..body }, p.text, 15, 600, DT_LEFT);
            let rates = network_text();
            let mut parts = rates.split('|');
            let _ = parts.next();
            let (down, up) = (parts.next().unwrap_or("0"), parts.next().unwrap_or("0"));
            line(dc, &format!("\u{2193} {down}   \u{2191} {up}"), RECT { top: body.top + sc(34), bottom: body.top + sc(66), ..body }, p.text, 19, 600, DT_LEFT);
            line(dc, t!("Всего по компьютеру", "Whole computer total", ja: "パソコン全体の合計", pt: "Total do computador", zh: "整机总计", cs: "Celkem za počítač", es: "Total del equipo", de: "Gesamt für den Computer", fr: "Total de l'ordinateur", tr: "Bilgisayar toplamı", tw: "整機總計", ko: "컴퓨터 전체 합계"), RECT { top: body.top + sc(66), bottom: body.top + sc(90), ..body }, p.dim, 12, 400, DT_LEFT);
        }
        DeskWidget::Photo => paint_photo(dc, body),
    }
    EndPaint(hwnd, &ps);
}

unsafe fn paint_photo(dc: HDC, body: RECT) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipSetInterpolationMode, GpGraphics, GpImage, InterpolationModeHighQualityBicubic};
    let c = crate::widgets::cfg();
    let (dir, name) = CARDS.with_borrow(|v| {
        v.iter()
            .find(|k| k.kind == DeskWidget::Photo)
            .map(|k| (k.photo_dir.clone(), k.photos.get(k.photo).cloned()))
            .unwrap_or_default()
    });
    let Some(name) = name else {
        let msg = if c.photo_dir.trim().is_empty() {
            t!("Укажите папку в настройках панели", "Set a folder in the bar settings")
        } else {
            t!("В папке нет фото", "No photos in that folder")
        };
        line(dc, msg, RECT { bottom: body.top + sc(40), ..body }, pal().dim, 13, 400, DT_LEFT);
        return;
    };
    let path = std::path::Path::new(&dir).join(&name);
    let mut img: *mut GpImage = null_mut();
    if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) != 0 || img.is_null() {
        line(dc, &name, RECT { bottom: body.top + sc(40), ..body }, pal().dim, 13, 400, DT_LEFT);
        return;
    }
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    let mut g: *mut GpGraphics = null_mut();
    if iw > 0 && ih > 0 && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        // cover the body, cropping the longer side, never stretching
        let (bw, bh) = ((body.right - body.left) as f32, (body.bottom - body.top) as f32);
        let scale = (bw / iw as f32).max(bh / ih as f32);
        let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
        GdipDrawImageRectI(g, img, body.left + ((bw - dw) / 2.0) as i32, body.top + ((bh - dh) / 2.0) as i32, dw as i32, dh as i32);
        GdipDeleteGraphics(g);
    }
    GdipDisposeImage(img);
}
