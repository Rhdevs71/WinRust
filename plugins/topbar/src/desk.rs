//! Desktop widget cards: clock, month calendar, weather, sticky note, system monitor, a photo
//! slideshow and the drawn scene cards (sun/moon, vinyl, orbit, polaroid, plant, aquarium,
//! rocket, living weather), one small window each, only while switched on (a card that is off has no window and
//! no timer). A locked card is parented to the desktop's WorkerW so it sits behind the icons and
//! cannot be dragged; unlocking it (settings, or its right-click menu) brings it to the bottom of
//! the normal z-order so it can be moved and, for the note, typed in. The place is saved as a share
//! of its monitor, so it survives restarts and resolution changes. Cards follow the theme palette;
//! opacity, click-through, scale (70..=150%), shape (rounded/pill/square/round) and accent
//! (theme/blue/pink/green/amber/violet/mono) are per card.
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

/// The personalisation switch for a card (personal.txt, written by Settings).
/// Every card has one now; the bar-settings switch in topbar-widgets.txt also
/// shows it, and either one is enough. Placement, lock, monitor and opacity
/// always come from the card's own saved state, so dragging/locking works the
/// same whichever switch turned it on.
fn personal_on(kind: DeskWidget) -> bool {
    let cfg = crate::personal_ui::cfg();
    match kind {
        DeskWidget::Clock => cfg.widget_clock,
        DeskWidget::Calendar => cfg.widget_calendar,
        DeskWidget::Weather => cfg.widget_weather,
        DeskWidget::Agenda => cfg.widget_agenda,
        DeskWidget::Network => cfg.widget_network,
        DeskWidget::Note => cfg.widget_note,
        DeskWidget::System => cfg.widget_system,
        DeskWidget::Photo => cfg.widget_photo,
        DeskWidget::AnalogClock => cfg.widget_analog_clock,
        DeskWidget::Disk => cfg.widget_disk,
        DeskWidget::Music => cfg.widget_music,
        DeskWidget::Countdown => cfg.widget_countdown,
        DeskWidget::SunMoon => cfg.widget_sun_moon,
        DeskWidget::Vinyl => cfg.widget_vinyl,
        DeskWidget::Orbit => cfg.widget_orbit,
        DeskWidget::Polaroid => cfg.widget_polaroid,
        DeskWidget::Plant => cfg.widget_plant,
        DeskWidget::Aquarium => cfg.widget_aquarium,
        DeskWidget::Rocket => cfg.widget_rocket,
        DeskWidget::LivingWeather => cfg.widget_living_weather,
    }
}

/// A card's scale as a percent, clamped to the saved range (the parser clamps
/// too; this keeps a hand-built state honest as well).
fn card_pct(st: &DeskState) -> i32 {
    (st.scale as i32).clamp(70, 150)
}

/// The card's logical size at its own scale; the window and the painting both
/// use it, so a bigger card is the same drawing bigger, never stretched.
fn card_size(kind: DeskWidget, st: &DeskState) -> (i32, i32) {
    let (w, h) = kind.size();
    let pct = card_pct(st);
    ((w * pct + 50) / 100, (h * pct + 50) / 100)
}

thread_local! {
    /// The scale of the card being painted, so `s()` can size its insides.
    static PAINT_PCT: Cell<i32> = const { Cell::new(100) };
}

/// `sc()` at the card's own scale: every offset, radius and font inside a card
/// goes through here, which is what makes scale resize the whole drawing.
fn s(v: i32) -> i32 {
    (sc(v) as f32 * PAINT_PCT.with(|p| p.get()) as f32 / 100.0).round() as i32
}

/// The card's accent colour: the theme's own, or the chosen one. Mono is the
/// midpoint of text and background, so it stays grey in either theme.
fn accent_of(st: &DeskState) -> u32 {
    match st.accent {
        1 => rgb(56, 132, 255),
        2 => rgb(236, 72, 153),
        3 => rgb(34, 197, 94),
        4 => rgb(245, 158, 11),
        5 => rgb(139, 92, 246),
        6 => mix(pal().text, pal().bg, 0.45),
        _ => pal().accent,
    }
}

/// Text on a filled accent: dark on a light fill, white on a dark one.
fn on_color(c: u32) -> u32 {
    let lum = 0.299 * (c & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * ((c >> 16) & 255) as f32;
    if lum > 150.0 { rgb(24, 24, 28) } else { rgb(255, 255, 255) }
}

/// The card surface's corner diameter for its shape: rounded keeps the house
/// radius (rounder on glass), pill rounds the short side fully, square is
/// square, round is most of the way to a pill. The card's own choice wins
/// over the bar style, so this draws through `fill_card`, not `fill`.
fn shape_rad(st: &DeskState, cr: RECT, glass: bool) -> i32 {
    let short = (cr.right - cr.left).min(cr.bottom - cr.top);
    match st.shape {
        1 => short,
        2 => 0,
        3 => (short * 3 / 4).max(s(36)),
        _ => s(if glass { 26 } else { 18 }),
    }
}

/// A rounded rect fill that honours the card's shape even in a square bar
/// style (`fill` would flatten every radius there).
unsafe fn fill_card(dc: HDC, r: RECT, c: u32, rad: i32) {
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

/// Frosted-glass look for the cards: on with the frosted switch, or while any personal
/// widget switch is on (those widgets are the glass ones by definition).
fn glass_on() -> bool {
    let cfg = crate::personal_ui::cfg();
    cfg.macos_frosted_glass || cfg.any_widget()
}

/// What the cards were built from. Per-card scale/shape/accent ride inside
/// `c.serialize()`, so a style change alone rebuilds the cards too.
fn seen_key(c: &Cfg) -> String {
    let cfg = crate::personal_ui::cfg();
    format!(
        "{}|{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}|{}|{}|{}|{}|{}",
        c.serialize(),
        cfg.widget_clock as u8,
        cfg.widget_calendar as u8,
        cfg.widget_weather as u8,
        cfg.widget_agenda as u8,
        cfg.widget_network as u8,
        cfg.widget_note as u8,
        cfg.widget_system as u8,
        cfg.widget_photo as u8,
        cfg.widget_analog_clock as u8,
        cfg.widget_disk as u8,
        cfg.widget_music as u8,
        cfg.widget_countdown as u8,
        cfg.widget_sun_moon as u8,
        cfg.widget_vinyl as u8,
        cfg.widget_orbit as u8,
        cfg.widget_polaroid as u8,
        cfg.widget_plant as u8,
        cfg.widget_aquarium as u8,
        cfg.widget_rocket as u8,
        cfg.widget_living_weather as u8,
        cfg.macos_frosted_glass as u8,
        cfg.frost_intensity_pct,
        cfg.countdown_label,
        cfg.countdown_date,
        cfg.weather_place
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
    let (w, h) = card_size(kind, c.desk(kind));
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
            sc(14 * card_pct(c.desk(kind)) / 100),
            sc(44 * card_pct(c.desk(kind)) / 100),
            sc(w - 28 * card_pct(c.desk(kind)) / 100),
            sc(h - 58 * card_pct(c.desk(kind)) / 100),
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
    // animated scenes wake every second or two (and still repaint only when
    // their content string moved); the still ones once a minute
    let every = match kind {
        DeskWidget::Clock | DeskWidget::AnalogClock | DeskWidget::Vinyl | DeskWidget::Aquarium => 1000,
        DeskWidget::System | DeskWidget::Network | DeskWidget::Music | DeskWidget::Orbit | DeskWidget::LivingWeather => 2000,
        DeskWidget::Calendar | DeskWidget::Weather | DeskWidget::Agenda | DeskWidget::Disk | DeskWidget::Countdown | DeskWidget::SunMoon | DeskWidget::Plant | DeskWidget::Rocket => 60_000,
        DeskWidget::Photo | DeskWidget::Polaroid => 30_000,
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
    let (w, h) = card_size(kind, st);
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
                // the EDIT follows the card's scale, like the painted text under it
                let pct = card_pct(st);
                SetWindowPos(edit, null_mut(), sc(14 * pct / 100), sc(44 * pct / 100), (w - sc(28 * pct / 100)).max(1), (h - sc(58 * pct / 100)).max(1), SWP_NOACTIVATE | SWP_NOZORDER);
            }
        }
    }
    if kind == DeskWidget::Photo || kind == DeskWidget::Polaroid {
        load_photos(hwnd, kind);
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
        DeskWidget::AnalogClock => format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond),
        DeskWidget::Disk => disk_text(),
        DeskWidget::Music => music_text(),
        DeskWidget::Countdown => countdown_text(),
        DeskWidget::SunMoon => format!("{:02}:{:02}|{:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear),
        DeskWidget::Vinyl => music_text(), // the position in it is what spins the record
        DeskWidget::Orbit => {
            let (cpu, ram) = cpu_ram();
            format!("{cpu}|{ram}|{}", crate::quick::wall_ms() / 2000) // the satellites move on the same beat
        }
        DeskWidget::Polaroid => String::new(), // like Photo: the timer advances the picture
        DeskWidget::Plant => format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay), // it grows by the day
        DeskWidget::Aquarium => format!("{}", crate::quick::wall_ms() / 1000), // fish and bubbles step each second
        DeskWidget::Rocket => format!("{}|{:02}:{:02}", countdown_text(), t.wHour, t.wMinute),
        DeskWidget::LivingWeather => {
            if let Some(key) = weather_key(c) { crate::weather::ensure_fresh(&key); }
            let sky = match crate::weather::current() {
                Some((w, stale)) => format!("{:.0}°{}|{}|{}", w.temp, crate::widgetcfg::weather_label(w.code), w.place, stale),
                None if weather_key(c).is_none() => "no-place".into(),
                None => "waiting".into(),
            };
            // rain and snow fall on a two-second beat; a clear sky does not
            // need the repaint, but the beat is what the timer already runs at
            format!("{sky}|{}", crate::quick::wall_ms() / 2000)
        }
    }
}

/// CPU and RAM percent for the orbit card, recomputed at most every second
/// and a half and shared between the timer and the paint (a fresh baseline
/// on every ask would always read zero). Its own readings, so it never
/// disturbs the system card's or the bar pills' deltas.
fn cpu_ram() -> (u32, u32) {
    use std::sync::Mutex;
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

/// System-drive space for the disk card: (drive, free bytes, total bytes).
fn disk_space() -> (String, u64, u64) {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut());
    }
    (drive, free, total)
}

fn disk_text() -> String {
    let (drive, free, total) = disk_space();
    format!("{drive}|{free}|{total}")
}

/// The music card reads the shared media session (quick.rs). The WinRT read
/// itself runs on a worker, at most one at a time, like the island's poll:
/// the card's timer and paint only look at the last answer.
fn music_text() -> String {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if !BUSY.swap(true, Ordering::Relaxed) {
        let spawned = std::thread::Builder::new().name("desk-music".into()).spawn(|| {
            crate::quick::read_media();
            BUSY.store(false, Ordering::Relaxed);
        });
        if spawned.is_err() {
            BUSY.store(false, Ordering::Relaxed);
        }
    }
    match crate::quick::MEDIA.lock().ok().and_then(|m| m.clone()) {
        Some(m) if !m.title.is_empty() => {
            let pos = if m.playing { m.pos + (crate::quick::wall_ms().saturating_sub(m.at)) as i64 } else { m.pos };
            format!("{}|{}|{}|{}|{}", m.title, m.artist, m.playing as u8, pos.clamp(0, m.len.max(0)), m.len)
        }
        _ => String::new(),
    }
}

/// Days from today to the countdown target (negative: it passed), with its label.
fn countdown_text() -> String {
    let cfg = crate::personal_ui::cfg();
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let days = winrust_common::personal::parse_countdown_date(&cfg.countdown_date).map(|(y, m, d)| {
        winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
    });
    format!("{}|{}|{}", cfg.countdown_label, cfg.countdown_date, days.map_or_else(|| "?".into(), |d| d.to_string()))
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
            if kind == DeskWidget::Photo || kind == DeskWidget::Polaroid {
                advance_photo(hwnd, kind);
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
                if y - r.top < sc(42 * card_pct(&st) / 100) { HTCAPTION as LRESULT } else { HTCLIENT as LRESULT }
            } else {
                HTCAPTION as LRESULT // the whole card is its own handle
            }
        }
        WM_LBUTTONUP if kind == DeskWidget::Music || kind == DeskWidget::Vinyl => {
            // unlocked card: left third previous, middle play/pause, right third next
            let st = *crate::widgets::cfg().desk(kind);
            if !st.locked && !st.click_through {
                let mut r: RECT = zeroed();
                GetClientRect(hwnd, &mut r);
                let x = (lp & 0xFFFF) as i16 as i32;
                let third = ((r.right - r.left) / 3).max(1);
                crate::quick::media(if x < third { 0 } else if x < third * 2 { 1 } else { 2 });
                InvalidateRect(hwnd, null(), 0);
            }
            0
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
/// Photo and Polaroid read the same folder; each keeps its own place in it.
unsafe fn load_photos(hwnd: HWND, kind: DeskWidget) {
    let dir = crate::widgets::cfg().photo_dir.trim().to_string();
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == kind) else { return false };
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

unsafe fn advance_photo(hwnd: HWND, kind: DeskWidget) {
    load_photos(hwnd, kind);
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == kind) else { return false };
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
    CreateFontW(-s(px).max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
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
    let st = *crate::widgets::cfg().desk(kind);
    PAINT_PCT.with(|v| v.set(card_pct(&st)));
    let acc = accent_of(&st);
    // the card follows the theme: its surface is the palette's, lifted a little toward hover.
    // A glass widget takes the frosted tint instead and a rounder corner; the layered
    // window's alpha (apply) is what lets the wallpaper through. A chosen accent
    // tints the surface toward itself; the theme accent leaves it as it was.
    let glass = glass_on();
    let base = if glass {
        let frost = winrust_common::personal::frosted_glass(crate::personal_ui::cfg().frost_intensity_pct, !style().light(), Some(winrust_common::personal::Rgb::from_colorref(acc)));
        mix(frost.tint.to_colorref(), p.hover, 0.25)
    } else {
        mix(p.bg, p.hover, 0.55)
    };
    let surface = if st.accent == 0 { base } else { mix(base, acc, 0.16) };
    let rad = shape_rad(&st, cr, glass);
    fill_card(dc, cr, surface, rad);
    if glass {
        // a hairline rim, the way a glass card catches the light; inset past
        // the curve so a pill or round card does not paint it over the edge
        let inset = (rad / 4).max(s(10));
        fill(dc, RECT { left: cr.left + inset, right: cr.right - inset, top: cr.top + s(1), bottom: cr.top + s(2) }, mix(surface, p.text, 0.35), s(2));
    }
    // pill and round cards curve away at the sides: the content steps in
    let pad = if matches!(st.shape, 1 | 3) { s(26) } else { s(14) };
    fill(dc, RECT { left: cr.left + pad, right: cr.left + pad + s(24), top: cr.top + s(12), bottom: cr.top + s(16) }, acc, s(4));
    let inner = RECT { left: cr.left + pad, right: cr.right - pad, top: cr.top + s(20), bottom: cr.bottom - if matches!(st.shape, 1 | 3) { s(24) } else { s(10) } };
    let title = match kind {
        DeskWidget::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        DeskWidget::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
        DeskWidget::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨"),
        DeskWidget::Note => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모"),
        DeskWidget::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
        DeskWidget::Photo => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진"),
        DeskWidget::Agenda => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정"),
        DeskWidget::Network => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
        DeskWidget::AnalogClock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        DeskWidget::Disk => t!("Диск", "Disk", ja: "ディスク", pt: "Disco", zh: "磁盘", cs: "Disk", es: "Disco", de: "Datenträger", fr: "Disque", tr: "Disk", tw: "磁碟", ko: "디스크"),
        DeskWidget::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"),
        DeskWidget::Countdown => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운"),
        DeskWidget::SunMoon => t!("Солнце и луна", "Sun & moon", ja: "太陽と月", pt: "Sol e lua", zh: "日月", cs: "Slunce a měsíc", es: "Sol y luna", de: "Sonne und Mond", fr: "Soleil et lune", tr: "Güneş ve ay", tw: "日月", ko: "해와 달"),
        DeskWidget::Vinyl => t!("Винил", "Vinyl", ja: "レコード", pt: "Vinil", zh: "黑胶", cs: "Vinyl", es: "Vinilo", de: "Vinyl", fr: "Vinyle", tr: "Plak", tw: "黑膠", ko: "바이닐"),
        DeskWidget::Orbit => t!("Орбита", "Orbit", ja: "軌道", pt: "Órbita", zh: "轨道", cs: "Orbita", es: "Órbita", de: "Orbit", fr: "Orbite", tr: "Yörünge", tw: "軌道", ko: "궤도"),
        DeskWidget::Polaroid => t!("Полароид", "Polaroid", ja: "ポラロイド", pt: "Polaroid", zh: "拍立得", cs: "Polaroid", es: "Polaroid", de: "Polaroid", fr: "Polaroid", tr: "Polaroid", tw: "拍立得", ko: "폴라로이드"),
        DeskWidget::Plant => t!("Растение", "Plant", ja: "植物", pt: "Planta", zh: "植物", cs: "Rostlina", es: "Planta", de: "Pflanze", fr: "Plante", tr: "Bitki", tw: "植物", ko: "식물"),
        DeskWidget::Aquarium => t!("Аквариум", "Aquarium", ja: "水槽", pt: "Aquário", zh: "鱼缸", cs: "Akvárium", es: "Acuario", de: "Aquarium", fr: "Aquarium", tr: "Akvaryum", tw: "魚缸", ko: "어항"),
        DeskWidget::Rocket => t!("Ракета", "Rocket", ja: "ロケット", pt: "Foguete", zh: "火箭", cs: "Raketa", es: "Cohete", de: "Rakete", fr: "Fusée", tr: "Roket", tw: "火箭", ko: "로켓"),
        DeskWidget::LivingWeather => t!("Живая погода", "Living weather", ja: "ライブ天気", pt: "Tempo vivo", zh: "动态天气", cs: "Živé počasí", es: "Tiempo vivo", de: "Lebendiges Wetter", fr: "Météo vivante", tr: "Canlı hava", tw: "動態天氣", ko: "살아있는 날씨"),
    };
    let title_c = if st.accent == 0 { p.dim } else { mix(acc, p.text, 0.2) };
    line(dc, title, RECT { top: cr.top + s(18), bottom: cr.top + s(40), ..inner }, title_c, 12, 600, DT_LEFT);
    let body = RECT { top: cr.top + s(42), ..inner };
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    match kind {
        DeskWidget::Clock => {
            line(dc, &format!("{:02}:{:02}", t.wHour, t.wMinute), RECT { bottom: body.top + s(56), ..body }, p.text, 44, 600, DT_LEFT);
            line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { top: body.top + s(56), bottom: body.top + s(80), ..body }, p.dim, 14, 400, DT_LEFT);
        }
        DeskWidget::Calendar => {
            let grid = calendar_grid(t.wYear as i32, t.wMonth as u32);
            let (cw, ch) = ((body.right - body.left) / 7, s(28));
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
                        fill(dc, RECT { left: r.left + s(3), right: r.right - s(3), top: r.top + s(2), bottom: r.bottom - s(2) }, acc, s(12));
                        line(dc, &day.to_string(), r, on_color(acc), 13, 600, DT_CENTER);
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
                    line(dc, &format!("{:.0}°", w.temp), RECT { bottom: body.top + s(52), ..body }, p.text, 40, 600, DT_LEFT);
                    let label = crate::widgetcfg::weather_label(w.code);
                    let sub = if stale {
                        format!("{label} · {}", t!("данные устарели", "stale"))
                    } else {
                        format!("{label} · {}", w.place)
                    };
                    line(dc, &sub, RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    let msg = if weather_key(&c).is_none() {
                        t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
                    } else {
                        t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
                    };
                    line(dc, msg, RECT { bottom: body.top + s(40), ..body }, p.dim, 13, 400, DT_LEFT);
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
                let top = body.top + i as i32 * s(32);
                line(dc, row, RECT { top, bottom: top + s(32), ..body }, p.text, 19, 600, DT_LEFT);
            }
        }
        DeskWidget::Agenda => {
            let lines = agenda_lines();
            if lines.is_empty() {
                line(dc, t!("Ничего не запланировано", "Nothing scheduled", ja: "予定はありません", pt: "Nada agendado", zh: "没有安排", cs: "Nic naplánováno", es: "Nada programado", de: "Nichts geplant", fr: "Rien de prévu", tr: "Planlanmış bir şey yok", tw: "沒有安排", ko: "예정된 일정 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
                line(dc, t!("Напоминания из календаря появятся здесь", "Calendar reminders show up here", ja: "カレンダーのリマインダーがここに表示されます", pt: "Lembretes do calendário aparecem aqui", zh: "日历提醒会显示在这里", cs: "Připomínky z kalendáře se zobrazí zde", es: "Los recordatorios del calendario aparecen aquí", de: "Kalendererinnerungen erscheinen hier", fr: "Les rappels du calendrier apparaissent ici", tr: "Takvim hatırlatıcıları burada görünür", tw: "行事曆提醒會顯示在這裡", ko: "달력 알림이 여기에 표시됩니다"), RECT { top: body.top + s(32), bottom: body.top + s(60), ..body }, p.dim, 12, 400, DT_LEFT);
            } else {
                for (i, row) in lines.iter().enumerate() {
                    let top = body.top + i as i32 * s(34);
                    fill(dc, RECT { left: body.left, right: body.left + s(4), top: top + s(6), bottom: top + s(24) }, acc, s(4));
                    line(dc, row, RECT { left: body.left + s(12), top, bottom: top + s(32), ..body }, p.text, 14, 500, DT_LEFT);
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
            line(dc, &head, RECT { bottom: body.top + s(30), ..body }, p.text, 15, 600, DT_LEFT);
            let rates = network_text();
            let mut parts = rates.split('|');
            let _ = parts.next();
            let (down, up) = (parts.next().unwrap_or("0"), parts.next().unwrap_or("0"));
            line(dc, &format!("\u{2193} {down}   \u{2191} {up}"), RECT { top: body.top + s(34), bottom: body.top + s(66), ..body }, p.text, 19, 600, DT_LEFT);
            line(dc, t!("Всего по компьютеру", "Whole computer total", ja: "パソコン全体の合計", pt: "Total do computador", zh: "整机总计", cs: "Celkem za počítač", es: "Total del equipo", de: "Gesamt für den Computer", fr: "Total de l'ordinateur", tr: "Bilgisayar toplamı", tw: "整機總計", ko: "컴퓨터 전체 합계"), RECT { top: body.top + s(66), bottom: body.top + s(90), ..body }, p.dim, 12, 400, DT_LEFT);
        }
        DeskWidget::AnalogClock => paint_analog(dc, body, &t, acc),
        DeskWidget::Disk => {
            let (drive, free, total) = disk_space();
            let used = total.saturating_sub(free);
            let pct = if total > 0 { (used as u128 * 100 / total as u128) as i32 } else { 0 };
            let gb = |v: u64| format!("{:.0} GB", v as f64 / 1_000_000_000.0);
            line(dc, &format!("{drive}  {pct}%"), RECT { bottom: body.top + s(36), ..body }, p.text, 24, 600, DT_LEFT);
            let bar = RECT { left: body.left, right: body.right, top: body.top + s(44), bottom: body.top + s(54) };
            fill(dc, bar, mix(p.bg, p.text, 0.16), s(5));
            fill(dc, RECT { right: bar.left + (bar.right - bar.left) * pct.clamp(0, 100) / 100, ..bar }, acc, s(5));
            line(dc, &tf!("{} свободно из {}", "{} free of {}", ja: "{} 中 {} 空き", pt: "{} livres de {}", zh: "{} 可用，共 {}", cs: "{} volných z {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} / {} boş", tw: "{} 可用，共 {}", ko: "{} 중 {} 사용 가능", gb(free), gb(total)), RECT { top: body.top + s(60), bottom: body.top + s(84), ..body }, p.dim, 13, 400, DT_LEFT);
        }
        DeskWidget::Music => paint_music(dc, body, acc),
        DeskWidget::Countdown => {
            let cfg = crate::personal_ui::cfg();
            let label = if cfg.countdown_label.trim().is_empty() { t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").to_string() } else { cfg.countdown_label.clone() };
            match winrust_common::personal::parse_countdown_date(&cfg.countdown_date) {
                Some((y, m, d)) => {
                    let days = winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
                    let big = if days > 0 {
                        tf!("{} дн.", "{} days", ja: "{} 日", pt: "{} dias", zh: "{} 天", cs: "{} dní", es: "{} días", de: "{} Tage", fr: "{} jours", tr: "{} gün", tw: "{} 天", ko: "{}일", days)
                    } else if days == 0 {
                        t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd'hui", tr: "Bugün", tw: "今天", ko: "오늘").to_string()
                    } else {
                        tf!("{} дн. назад", "{} days ago", ja: "{} 日前", pt: "há {} dias", zh: "{} 天前", cs: "před {} dny", es: "hace {} días", de: "vor {} Tagen", fr: "il y a {} jours", tr: "{} gün önce", tw: "{} 天前", ko: "{}일 전", -days)
                    };
                    line(dc, &big, RECT { bottom: body.top + s(48), ..body }, p.text, 34, 600, DT_LEFT);
                    line(dc, &format!("{label} · {:04}-{:02}-{:02}", y, m, d), RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    line(dc, &label, RECT { bottom: body.top + s(32), ..body }, p.text, 16, 600, DT_LEFT);
                    line(dc, t!("Укажите дату в настройках", "Set a date in Settings", ja: "設定で日付を指定", pt: "Defina uma data nas Configurações", zh: "在设置中选择日期", cs: "Nastavte datum v Nastavení", es: "Elige una fecha en Configuración", de: "Datum in den Einstellungen wählen", fr: "Choisissez une date dans les Paramètres", tr: "Ayarlarda tarih seçin", tw: "在設定中選擇日期", ko: "설정에서 날짜 선택"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 13, 400, DT_LEFT);
                }
            }
        }
        DeskWidget::Photo => paint_photo(dc, body, kind),
        DeskWidget::SunMoon => paint_sun_moon(dc, body, &t, acc, surface),
        DeskWidget::Vinyl => paint_vinyl(dc, body, acc),
        DeskWidget::Orbit => paint_orbit(dc, body, acc),
        DeskWidget::Polaroid => paint_polaroid(dc, body, &t, acc),
        DeskWidget::Plant => paint_plant(dc, body, &t, acc),
        DeskWidget::Aquarium => paint_aquarium(dc, body, acc),
        DeskWidget::Rocket => paint_rocket(dc, body, &t, acc),
        DeskWidget::LivingWeather => paint_living_weather(dc, body, acc),
    }
    EndPaint(hwnd, &ps);
}

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// The analog clock: a vector face, ticks and three hands (no image, no font glyph).
unsafe fn paint_analog(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (cx, cy) = ((body.left + body.right) / 2, (body.top + body.bottom) / 2);
    let r = ((body.right - body.left).min(body.bottom - body.top) / 2 - s(6)).max(s(20)) as f32;
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let pen = |c: u32, w: f32| {
        let mut pen: *mut GpPen = null_mut();
        if GdipCreatePen1(argb(c), w, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            pen
        } else {
            null_mut()
        }
    };
    let ring = pen(mix(p.bg, p.text, 0.35), (s(2) as f32).max(1.5));
    if !ring.is_null() {
        GdipDrawArc(g, ring, cx as f32 - r, cy as f32 - r, r * 2.0, r * 2.0, 0.0, 360.0);
        GdipDeletePen(ring);
    }
    let tick = pen(p.dim, (s(2) as f32).max(1.0));
    if !tick.is_null() {
        for i in 0..12 {
            let a = i as f32 * std::f32::consts::TAU / 12.0;
            let (inner, outer) = if i % 3 == 0 { (r * 0.82, r * 0.94) } else { (r * 0.88, r * 0.94) };
            GdipDrawLine(g, tick, cx as f32 + a.sin() * inner, cy as f32 - a.cos() * inner, cx as f32 + a.sin() * outer, cy as f32 - a.cos() * outer);
        }
        GdipDeletePen(tick);
    }
    let hand = |turns: f32, len: f32, c: u32, w: f32| {
        let pen = pen(c, w);
        if !pen.is_null() {
            let a = turns * std::f32::consts::TAU;
            GdipDrawLine(g, pen, cx as f32, cy as f32, cx as f32 + a.sin() * len, cy as f32 - a.cos() * len);
            GdipDeletePen(pen);
        }
    };
    hand(((t.wHour % 12) as f32 + t.wMinute as f32 / 60.0) / 12.0, r * 0.52, p.text, (s(5) as f32).max(2.5));
    hand((t.wMinute as f32 + t.wSecond as f32 / 60.0) / 60.0, r * 0.76, p.text, (s(3) as f32).max(1.8));
    hand(t.wSecond as f32 / 60.0, r * 0.84, acc, (s(1) as f32).max(1.0));
    let dot = s(5).max(3);
    fill(dc, RECT { left: cx - dot, top: cy - dot, right: cx + dot, bottom: cy + dot }, acc, dot * 2);
    GdipDeleteGraphics(g);
}

/// The music card: title, artist, progress and vector transport marks.
/// Clicking the unlocked card's thirds is previous / play-pause / next.
unsafe fn paint_music(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let m = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone());
    match m.filter(|m| !m.title.is_empty()) {
        Some(m) => {
            line(dc, &m.title, RECT { bottom: body.top + s(30), ..body }, p.text, 17, 600, DT_LEFT);
            line(dc, &m.artist, RECT { top: body.top + s(30), bottom: body.top + s(52), ..body }, p.dim, 13, 400, DT_LEFT);
            if m.len > 0 {
                let pos = if m.playing { m.pos + crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { m.pos };
                let part = (pos.clamp(0, m.len) as f32 / m.len as f32).clamp(0.0, 1.0);
                let bar = RECT { left: body.left, right: body.right, top: body.top + s(58), bottom: body.top + s(64) };
                fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * part) as i32, ..bar }, acc, s(3));
            }
            // transport marks: bars + triangles drawn as shapes, never glyphs
            let cy = body.bottom - s(16);
            let third = (body.right - body.left) / 3;
            let tri = |cx: i32, dir: i32, c: u32| {
                let pts = [POINT { x: cx - dir * s(7), y: cy - s(8) }, POINT { x: cx - dir * s(7), y: cy + s(8) }, POINT { x: cx + dir * s(8), y: cy }];
                let b = CreateSolidBrush(c);
                let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
                Polygon(dc, pts.as_ptr(), 3);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                DeleteObject(b);
            };
            let prev_cx = body.left + third / 2;
            fill(dc, RECT { left: prev_cx - s(10), top: cy - s(8), right: prev_cx - s(7), bottom: cy + s(8) }, p.dim, 0);
            tri(prev_cx + s(3), -1, p.dim);
            let mid_cx = body.left + third + third / 2;
            if m.playing {
                fill(dc, RECT { left: mid_cx - s(8), top: cy - s(9), right: mid_cx - s(3), bottom: cy + s(9) }, p.text, s(2));
                fill(dc, RECT { left: mid_cx + s(3), top: cy - s(9), right: mid_cx + s(8), bottom: cy + s(9) }, p.text, s(2));
            } else {
                tri(mid_cx, 1, p.text);
            }
            let next_cx = body.left + third * 2 + third / 2;
            tri(next_cx - s(3), 1, p.dim);
            fill(dc, RECT { left: next_cx + s(7), top: cy - s(8), right: next_cx + s(10), bottom: cy + s(8) }, p.dim, 0);
        }
        None => {
            line(dc, t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
            line(dc, t!("Музыка из любого приложения появится здесь", "Music from any app shows up here", ja: "どのアプリの音楽もここに表示されます", pt: "Música de qualquer app aparece aqui", zh: "任何应用的音乐都会显示在这里", cs: "Hudba z jakékoli aplikace se zobrazí zde", es: "La música de cualquier app aparece aquí", de: "Musik aus jeder App erscheint hier", fr: "La musique de toute app apparaît ici", tr: "Her uygulamanın müziği burada görünür", tw: "任何應用程式的音樂都會顯示在這裡", ko: "모든 앱의 음악이 여기에 표시됩니다"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 12, 400, DT_LEFT);
        }
    }
}

/// The current picture of a photo card (Photo or Polaroid), drawn cover-fit
/// into `r`; the file name back for a caption, None when there is no picture
/// to draw (no folder, empty folder, or a file GDI+ cannot read).
unsafe fn draw_photo(dc: HDC, r: RECT, kind: DeskWidget) -> Option<String> {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipSetInterpolationMode, GpGraphics, GpImage, InterpolationModeHighQualityBicubic};
    let (dir, name) = CARDS.with_borrow(|v| {
        v.iter()
            .find(|k| k.kind == kind)
            .map(|k| (k.photo_dir.clone(), k.photos.get(k.photo).cloned()))
            .unwrap_or_default()
    });
    let name = name?;
    let path = std::path::Path::new(&dir).join(&name);
    let mut img: *mut GpImage = null_mut();
    if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) != 0 || img.is_null() {
        return None;
    }
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    let mut g: *mut GpGraphics = null_mut();
    let mut drawn = false;
    if iw > 0 && ih > 0 && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        // cover the rect, cropping the longer side, never stretching
        let (bw, bh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let scale = (bw / iw as f32).max(bh / ih as f32);
        let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
        GdipDrawImageRectI(g, img, r.left + ((bw - dw) / 2.0) as i32, r.top + ((bh - dh) / 2.0) as i32, dw as i32, dh as i32);
        GdipDeleteGraphics(g);
        drawn = true;
    }
    GdipDisposeImage(img);
    drawn.then_some(name)
}

unsafe fn paint_photo(dc: HDC, body: RECT, kind: DeskWidget) {
    if draw_photo(dc, body, kind).is_none() {
        let c = crate::widgets::cfg();
        let msg = if c.photo_dir.trim().is_empty() {
            t!("Укажите папку в настройках панели", "Set a folder in the bar settings")
        } else {
            t!("В папке нет фото", "No photos in that folder")
        };
        line(dc, msg, RECT { bottom: body.top + s(40), ..body }, pal().dim, 13, 400, DT_LEFT);
    }
}

// ---------- drawn scene cards: vector shapes only, no image, no font glyph ----------

/// A filled ellipse in `r` (GDI+, so a square bar style cannot flatten it).
unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        fill(dc, r, c, (r.right - r.left).min(r.bottom - r.top));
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

/// An ellipse outline (or one arc of it: degrees clockwise from the right).
unsafe fn arc(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, from: f32, sweep: f32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if rx <= 0 || ry <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawArc(g, pen, (cx - rx) as f32, (cy - ry) as f32, (rx * 2) as f32, (ry * 2) as f32, from, sweep);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn ring(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, c: u32, w: i32) {
    arc(dc, cx, cy, rx, ry, 0.0, 360.0, c, w);
}

/// A round-capped line segment.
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

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    let pts: Vec<POINT> = pts.iter().map(|&(x, y)| POINT { x, y }).collect();
    let b = CreateSolidBrush(c);
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
    Polygon(dc, pts.as_ptr(), pts.len() as i32);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(b);
}

/// A cloud: three puffs over a flat base, centred on (cx, cy), `w` wide.
unsafe fn cloud(dc: HDC, cx: i32, cy: i32, w: i32, c: u32) {
    disc(dc, cx - w / 4, cy, w / 4, c);
    disc(dc, cx, cy - w / 8, w / 3, c);
    disc(dc, cx + w / 4, cy, w / 4, c);
    fill(dc, RECT { left: cx - w / 2, right: cx + w / 2, top: cy, bottom: cy + w / 5 }, c, w / 5);
}

/// A stable scatter for stars, drops and bubbles: same scene every repaint,
/// only the phase the caller adds moves it.
fn scatter(i: u32, span: i32) -> i32 {
    if span <= 0 {
        return 0;
    }
    ((i.wrapping_mul(2654435761) >> 9) % span as u32) as i32
}

/// Sun by day, moon by night, riding the same arc across the card; the
/// position is the local hour, so the card is a clock you read by the sky.
unsafe fn paint_sun_moon(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32, surface: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let hour = t.wHour as f32 + t.wMinute as f32 / 60.0;
    let day = (6.0..18.0).contains(&hour);
    let frac = if day { (hour - 6.0) / 12.0 } else { ((hour + 24.0 - 18.0) % 24.0) / 12.0 };
    let dusk = (frac.min(1.0 - frac) * 4.0).clamp(0.0, 1.0); // 0 at the horizon, 1 high up
    let sky = if day {
        mix(mix(surface, rgb(255, 166, 88), 0.45), mix(surface, rgb(110, 180, 255), 0.45), dusk)
    } else {
        mix(mix(surface, rgb(88, 70, 140), 0.4), mix(surface, rgb(16, 24, 64), 0.55), dusk)
    };
    fill(dc, body, sky, s(16));
    if !day {
        for i in 0..26 {
            let (x, y) = (body.left + s(8) + scatter(i, bw - s(16)), body.top + s(6) + scatter(i + 40, bh * 2 / 3));
            disc(dc, x, y, if i % 5 == 0 { s(2).max(2) } else { 1 }, mix(sky, rgb(255, 255, 255), 0.75));
        }
    }
    let horizon = body.bottom - s(24);
    // the arc the orb rides, dotted
    for i in 0..=16 {
        let f = i as f32 / 16.0;
        let (x, y) = (body.left + s(18) + ((bw - s(36)) as f32 * f) as i32, horizon - ((bh - s(52)) as f32 * (f * std::f32::consts::PI).sin()) as i32);
        disc(dc, x, y, 1, mix(sky, p.text, 0.35));
    }
    let ox = body.left + s(18) + ((bw - s(36)) as f32 * frac) as i32;
    let oy = horizon - ((bh - s(52)) as f32 * (frac * std::f32::consts::PI).sin()) as i32;
    if day {
        let sun = mix(rgb(255, 176, 32), acc, 0.15);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0 + t.wMinute as f32 * 0.02;
            seg(dc, ox + (a.cos() * s(17) as f32) as i32, oy + (a.sin() * s(17) as f32) as i32, ox + (a.cos() * s(24) as f32) as i32, oy + (a.sin() * s(24) as f32) as i32, sun, s(3).max(2));
        }
        disc(dc, ox, oy, s(14), sun);
        disc(dc, ox - s(4), oy - s(4), s(5), mix(sun, rgb(255, 255, 255), 0.45));
    } else {
        let moon = mix(rgb(240, 238, 220), acc, 0.1);
        disc(dc, ox, oy, s(13), moon);
        disc(dc, ox + s(7), oy - s(4), s(11), sky); // the shadow that makes the crescent
        disc(dc, ox - s(5), oy + s(4), s(2).max(2), mix(moon, sky, 0.35));
    }
    // hills and the ground the arc lands on
    let hill = mix(sky, rgb(52, 140, 84), if day { 0.55 } else { 0.3 });
    oval(dc, RECT { left: body.left - bw / 4, right: body.left + bw / 2, top: horizon - s(6), bottom: body.bottom + s(30) }, hill);
    oval(dc, RECT { left: body.right - bw / 2, right: body.right + bw / 4, top: horizon - s(2), bottom: body.bottom + s(30) }, mix(hill, sky, 0.25));
    let ink = on_color(sky);
    line(dc, &format!("{:02}:{:02}", t.wHour, t.wMinute), RECT { left: body.right - s(96), right: body.right - s(10), top: body.bottom - s(34), bottom: body.bottom - s(6) }, ink, 22, 600, DT_RIGHT);
    line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { left: body.left + s(10), right: body.left + s(110), top: body.bottom - s(28), bottom: body.bottom - s(6) }, mix(ink, sky, 0.25), 12, 500, DT_LEFT);
}

/// A record that turns while music plays (33 rpm, stepped by the one-second
/// timer), its label in the card's accent, tonearm down on the groove.
unsafe fn paint_vinyl(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let m = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone()).filter(|m| !m.title.is_empty());
    let r = (bw / 2 - s(10)).min((bh - s(82)) / 2).max(s(30)); // room under the record for title, artist and the bar
    let (cx, cy) = ((body.left + body.right) / 2, body.top + r + s(4));
    let vinyl = mix(rgb(16, 16, 20), p.text, 0.1);
    disc(dc, cx + s(3), cy + s(4), r, mix(p.bg, p.text, 0.12)); // the shadow under the record
    disc(dc, cx, cy, r, vinyl);
    for k in 0..4 {
        ring(dc, cx, cy, r - s(8) - k * s(9), r - s(8) - k * s(9), mix(vinyl, rgb(255, 255, 255), 0.14), 1);
    }
    // a light sheen across the grooves
    arc(dc, cx, cy, r - s(5), r - s(5), 200.0, 55.0, mix(vinyl, rgb(255, 255, 255), 0.35), s(3).max(2));
    let pos = m.as_ref().map_or(0, |m| if m.playing { m.pos + crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { m.pos });
    let angle = pos as f32 / 1000.0 * std::f32::consts::TAU * 0.55; // 33 rpm
    disc(dc, cx, cy, r / 3, acc);
    ring(dc, cx, cy, r / 3, r / 3, mix(acc, rgb(255, 255, 255), 0.35), 1);
    // the label's notch and dot are what the eye sees turning
    seg(dc, cx, cy, cx + (angle.cos() * (r / 3) as f32) as i32, cy + (angle.sin() * (r / 3) as f32) as i32, on_color(acc), s(3).max(2));
    disc(dc, cx + (angle.cos() * (r / 5) as f32) as i32, cy + (angle.sin() * (r / 5) as f32) as i32, s(4).max(3), on_color(acc));
    disc(dc, cx, cy, s(5).max(3), mix(p.bg, p.text, 0.3));
    // tonearm: pivot at the corner, needle on the outer groove while playing
    let (px, py) = (body.right - s(16), body.top + s(14));
    let drop: f32 = if m.as_ref().is_some_and(|m| m.playing) { 0.0 } else { -0.35 };
    let na = -0.7 + drop;
    let (nx, ny) = (cx + (na.cos() * (r - s(6)) as f32) as i32, cy + (na.sin() * (r - s(6)) as f32) as i32);
    seg(dc, px, py, nx, ny, mix(p.dim, p.text, 0.4), s(4).max(2));
    disc(dc, px, py, s(9), mix(p.bg, p.text, 0.25));
    disc(dc, px, py, s(4).max(3), acc);
    disc(dc, nx, ny, s(5).max(3), mix(p.dim, p.text, 0.4));
    let text_top = cy + r + s(10);
    match m {
        Some(m) => {
            line(dc, &m.title, RECT { top: text_top, bottom: text_top + s(26), ..body }, p.text, 16, 600, DT_CENTER);
            line(dc, &m.artist, RECT { top: text_top + s(26), bottom: text_top + s(46), ..body }, p.dim, 12, 400, DT_CENTER);
            if m.len > 0 {
                let part = (pos.clamp(0, m.len) as f32 / m.len as f32).clamp(0.0, 1.0);
                let bar = RECT { left: body.left + s(16), right: body.right - s(16), top: body.bottom - s(16), bottom: body.bottom - s(10) };
                fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * part) as i32, ..bar }, acc, s(3));
            }
        }
        None => {
            line(dc, t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음"), RECT { top: text_top, bottom: text_top + s(26), ..body }, p.dim, 14, 500, DT_CENTER);
            line(dc, t!("Музыка из любого приложения появится здесь", "Music from any app shows up here", ja: "どのアプリの音楽もここに表示されます", pt: "Música de qualquer app aparece aqui", zh: "任何应用的音乐都会显示在这里", cs: "Hudba z jakékoli aplikace se zobrazí zde", es: "La música de cualquier app aparece aquí", de: "Musik aus jeder App erscheint hier", fr: "La musique de toute app apparaît ici", tr: "Her uygulamanın müziği burada görünür", tw: "任何應用程式的音樂都會顯示在這裡", ko: "모든 앱의 음악이 여기에 표시됩니다"), RECT { top: text_top + s(26), bottom: text_top + s(48), ..body }, p.dim, 11, 400, DT_CENTER);
        }
    }
}

/// CPU and RAM as two satellites around a planet in the card's accent; the
/// busier the CPU, the faster its satellite goes round.
unsafe fn paint_orbit(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let (cpu, ram) = cpu_ram();
    for i in 0..22 {
        disc(dc, body.left + s(6) + scatter(i + 7, bw - s(12)), body.top + s(4) + scatter(i + 90, bh * 3 / 5), 1, mix(p.bg, p.text, 0.4));
    }
    let (cx, cy) = ((body.left + body.right) / 2, body.top + bh * 2 / 5);
    let (rx1, ry1, rx2, ry2) = (bw / 2 - s(14), s(52), bw / 2 - s(38), s(36));
    ring(dc, cx, cy, rx1, ry1, mix(p.bg, acc, 0.45), s(2).max(1));
    ring(dc, cx, cy, rx2, ry2, mix(p.bg, p.text, 0.3), 1);
    // the planet's own ring, behind it first and in front after
    arc(dc, cx, cy, s(52), s(15), 180.0, 180.0, mix(acc, p.text, 0.3), s(4).max(2));
    disc(dc, cx, cy, s(34), acc);
    disc(dc, cx - s(11), cy - s(12), s(13), mix(acc, rgb(255, 255, 255), 0.35));
    arc(dc, cx, cy, s(30), s(30), 25.0, 70.0, mix(acc, rgb(0, 0, 0), 0.18), s(5).max(2));
    arc(dc, cx, cy, s(52), s(15), 0.0, 180.0, mix(acc, p.text, 0.3), s(4).max(2));
    let secs = (crate::quick::wall_ms() % 3_600_000) as f32 / 1000.0; // an hour of phase, float-precise
    let sat = |angle: f32, rx: i32, ry: i32, c: u32| {
        let (x, y) = (cx + (angle.cos() * rx as f32) as i32, cy + (angle.sin() * ry as f32) as i32);
        fill(dc, RECT { left: x - s(13), right: x - s(5), top: y - s(3), bottom: y + s(3) }, mix(c, p.bg, 0.35), s(2)); // solar panel
        fill(dc, RECT { left: x + s(5), right: x + s(13), top: y - s(3), bottom: y + s(3) }, mix(c, p.bg, 0.35), s(2));
        disc(dc, x, y, s(6).max(4), c);
        disc(dc, x, y, s(2).max(2), on_color(c));
    };
    sat(secs * (0.25 + cpu as f32 / 90.0), rx1, ry1, acc);
    sat(-secs * (0.15 + ram as f32 / 220.0) + 2.4, rx2, ry2, mix(acc, p.text, 0.55));
    // the readings under the scene, as bars
    let rows = [("CPU", cpu, acc), ("RAM", ram, mix(acc, p.text, 0.45))];
    for (i, (name, pct, c)) in rows.iter().enumerate() {
        let top = body.bottom - s(58) + i as i32 * s(30);
        line(dc, &format!("{name} {pct}%"), RECT { left: body.left + s(4), right: body.left + s(92), top, bottom: top + s(24) }, p.text, 14, 600, DT_LEFT);
        let bar = RECT { left: body.left + s(96), right: body.right - s(4), top: top + s(8), bottom: top + s(15) };
        fill(dc, bar, mix(p.bg, p.text, 0.16), s(4));
        fill(dc, RECT { right: bar.left + (bar.right - bar.left) * (*pct as i32).clamp(0, 100) / 100, ..bar }, *c, s(4));
    }
}

/// The same photo folder as the Photo card, on instant-film paper: white
/// frame, fat bottom strip with the file's name as the caption, tape on top.
unsafe fn paint_polaroid(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let fw = bw.min(bh * 5 / 6);
    let fh = (fw * 6 / 5).min(bh);
    let (fx, fy) = ((body.left + body.right - fw) / 2, body.top + (bh - fh) / 2);
    let frame = RECT { left: fx, top: fy, right: fx + fw, bottom: fy + fh };
    fill(dc, RECT { left: fx + s(4), top: fy + s(5), right: fx + fw + s(4), bottom: fy + fh + s(5) }, mix(p.bg, p.text, 0.18), s(6));
    fill(dc, frame, rgb(250, 248, 242), s(6));
    let photo = RECT { left: fx + s(11), top: fy + s(11), right: fx + fw - s(11), bottom: fy + fh - s(48) };
    let caption = match draw_photo(dc, photo, DeskWidget::Polaroid) {
        Some(name) => name.rsplit_once('.').map_or(name.clone(), |(stem, _)| stem.to_string()),
        None => {
            // no picture yet: a little painted landscape holds the place
            fill(dc, photo, mix(rgb(140, 200, 245), p.bg, 0.15), s(4));
            disc(dc, photo.right - s(34), photo.top + s(30), s(15), rgb(255, 196, 64));
            cloud(dc, photo.left + s(48), photo.top + s(34), s(64), rgb(255, 255, 255));
            poly(dc, &[(photo.left, photo.bottom), (photo.left + (photo.right - photo.left) / 3, photo.top + (photo.bottom - photo.top) / 2), (photo.left + (photo.right - photo.left) * 2 / 3, photo.bottom)], mix(rgb(72, 150, 96), p.bg, 0.1));
            poly(dc, &[(photo.left + (photo.right - photo.left) / 3, photo.bottom), (photo.right - s(30), photo.top + (photo.bottom - photo.top) * 3 / 5), (photo.right, photo.bottom)], mix(rgb(52, 128, 84), p.bg, 0.1));
            let c = crate::widgets::cfg();
            if c.photo_dir.trim().is_empty() {
                t!("Укажите папку в настройках панели", "Set a folder in the bar settings").to_string()
            } else {
                t!("В папке нет фото", "No photos in that folder").to_string()
            }
        }
    };
    // tape across the top, a pin in the accent through it
    fill(dc, RECT { left: fx + fw / 2 - s(34), right: fx + fw / 2 + s(34), top: fy - s(7), bottom: fy + s(9) }, mix(acc, rgb(255, 255, 255), 0.55), s(3));
    disc(dc, fx + fw / 2, fy + s(1), s(6).max(4), acc);
    disc(dc, fx + fw / 2 - s(2), fy - s(1), s(2).max(2), mix(acc, rgb(255, 255, 255), 0.5));
    let ink = rgb(66, 60, 54);
    line(dc, &caption, RECT { left: fx + s(12), right: fx + fw - s(12), top: fy + fh - s(46), bottom: fy + fh - s(20) }, ink, 14, 500, DT_CENTER);
    line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { left: fx + s(12), right: fx + fw - s(12), top: fy + fh - s(22), bottom: fy + fh - s(4) }, mix(ink, rgb(250, 248, 242), 0.4), 11, 400, DT_CENTER);
}

/// One leaf: an almond of points from its base along `angle`.
unsafe fn leaf(dc: HDC, x: i32, y: i32, len: i32, angle: f32, c: u32) {
    let (dx, dy) = (angle.cos(), angle.sin());
    let (px, py) = (-dy, dx);
    let mut pts = Vec::with_capacity(10);
    for i in 0..=5 {
        let f = i as f32 / 5.0;
        let w = (f * std::f32::consts::PI).sin() * len as f32 * 0.22;
        pts.push((x + (dx * len as f32 * f + px * w) as i32, y + (dy * len as f32 * f + py * w) as i32));
    }
    for i in (0..5).rev() {
        let f = i as f32 / 5.0;
        let w = (f * std::f32::consts::PI).sin() * len as f32 * 0.22;
        pts.push((x + (dx * len as f32 * f - px * w) as i32, y + (dy * len as f32 * f - py * w) as i32));
    }
    poly(dc, &pts, c);
    seg(dc, x, y, x + (dx * len as f32) as i32, y + (dy * len as f32) as i32, mix(c, rgb(255, 255, 255), 0.3), 1);
}

/// A potted plant that grows through the year: a sprout in January, tall and
/// flowering by summer, the same every day it is looked at.
unsafe fn paint_plant(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let bh = body.bottom - body.top;
    let age = winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
        - winrust_common::personal::days_from_civil(t.wYear as i32, 1, 1);
    let growth = (age as f32 / 180.0).clamp(0.06, 1.0);
    // sun and a cloud keep it company
    let (sx, sy) = (body.right - s(30), body.top + s(26));
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        seg(dc, sx + (a.cos() * s(15) as f32) as i32, sy + (a.sin() * s(15) as f32) as i32, sx + (a.cos() * s(21) as f32) as i32, sy + (a.sin() * s(21) as f32) as i32, rgb(255, 190, 64), s(3).max(2));
    }
    disc(dc, sx, sy, s(12), rgb(255, 196, 64));
    cloud(dc, body.left + s(42), body.top + s(28), s(58), mix(p.bg, p.text, 0.22));
    let cx = (body.left + body.right) / 2;
    let pot_top = body.bottom - s(64);
    let stem_h = (bh as f32 * (0.16 + growth * 0.42)) as i32;
    let green = mix(rgb(46, 160, 84), acc, 0.18);
    // the stem, leaning a little as it climbs
    let mut prev = (cx, pot_top);
    for i in 1..=5 {
        let f = i as f32 / 5.0;
        let at = (cx + ((f * 2.2).sin() * s(7) as f32 * growth) as i32, pot_top - (stem_h as f32 * f) as i32);
        seg(dc, prev.0, prev.1, at.0, at.1, mix(green, rgb(0, 0, 0), 0.15), s(4).max(2));
        prev = at;
    }
    let pairs = 1 + (growth * 5.0) as i32;
    for i in 0..pairs {
        let f = 0.25 + 0.7 * i as f32 / pairs.max(1) as f32;
        let (lx, ly) = (cx + ((f * 2.2).sin() * s(7) as f32 * growth) as i32, pot_top - (stem_h as f32 * f) as i32);
        let len = s(26) + (growth * s(30) as f32) as i32 - i * s(3);
        leaf(dc, lx, ly, len.max(s(16)), -0.5 - f * 0.5, green);
        leaf(dc, lx, ly - s(4), len.max(s(16)), std::f32::consts::PI + 0.5 + f * 0.5, mix(green, rgb(255, 255, 255), 0.12));
    }
    if growth > 0.7 {
        // in flower: petals in the accent around an amber heart
        for i in 0..6 {
            let a = i as f32 * std::f32::consts::TAU / 6.0;
            disc(dc, prev.0 + (a.cos() * s(11) as f32) as i32, prev.1 + (a.sin() * s(11) as f32) as i32, s(8), mix(acc, rgb(255, 255, 255), 0.2));
        }
        disc(dc, prev.0, prev.1, s(7), rgb(255, 190, 64));
    } else {
        disc(dc, prev.0, prev.1, s(6).max(4), mix(green, rgb(255, 255, 255), 0.25)); // the bud
    }
    // the pot
    let terra = mix(rgb(192, 102, 70), acc, 0.15);
    poly(dc, &[(cx - s(40), pot_top), (cx + s(40), pot_top), (cx + s(30), body.bottom - s(18)), (cx - s(30), body.bottom - s(18))], terra);
    fill(dc, RECT { left: cx - s(46), right: cx + s(46), top: pot_top - s(10), bottom: pot_top + s(4) }, mix(terra, rgb(255, 255, 255), 0.14), s(4));
    oval(dc, RECT { left: cx - s(40), right: cx + s(40), top: pot_top - s(13), bottom: pot_top - s(3) }, rgb(92, 66, 48));
    seg(dc, body.left + s(8), body.bottom - s(16), body.right - s(8), body.bottom - s(16), mix(p.bg, p.text, 0.25), s(2).max(1));
    // how far through its growing year it is
    let bar = RECT { left: body.left + s(10), right: body.right - s(64), top: body.bottom - s(11), bottom: body.bottom - s(5) };
    fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
    fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * growth) as i32, ..bar }, green, s(3));
    line(dc, &format!("{:.0}%", growth * 100.0), RECT { left: body.right - s(58), right: body.right - s(4), top: body.bottom - s(16), bottom: body.bottom }, p.dim, 12, 600, DT_RIGHT);
}

/// Fish, bubbles and weeds behind glass; the scene steps once a second, so
/// the fish swim and the bubbles rise without a busy timer.
unsafe fn paint_aquarium(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let sec = ((crate::quick::wall_ms() / 1000) % 86_400) as i32; // a day of phase; the epoch itself overflows the pace maths
    let water = mix(rgb(36, 128, 198), p.bg, 0.28);
    fill(dc, body, water, s(14));
    // light falling through the water
    for i in 0..3 {
        let x = body.left + bw * (i + 1) / 4;
        poly(dc, &[(x - s(16), body.top), (x + s(4), body.top), (x + s(26), body.bottom), (x + s(2), body.bottom)], mix(water, rgb(255, 255, 255), 0.1));
    }
    // sand, rocks and a little castle
    oval(dc, RECT { left: body.left - s(20), right: body.right + s(20), top: body.bottom - s(26), bottom: body.bottom + s(26) }, mix(rgb(232, 204, 150), p.bg, 0.2));
    let rock = mix(p.bg, p.text, 0.35);
    oval(dc, RECT { left: body.left + s(16), right: body.left + s(58), top: body.bottom - s(30), bottom: body.bottom - s(8) }, rock);
    let castle = mix(rgb(196, 150, 120), acc, 0.12);
    let (kx, ky) = (body.right - s(64), body.bottom - s(52));
    fill(dc, RECT { left: kx, right: kx + s(40), top: ky, bottom: body.bottom - s(10) }, castle, s(3));
    fill(dc, RECT { left: kx - s(8), right: kx + s(6), top: ky - s(14), bottom: body.bottom - s(10) }, castle, s(3));
    fill(dc, RECT { left: kx + s(34), right: kx + s(48), top: ky - s(14), bottom: body.bottom - s(10) }, castle, s(3));
    poly(dc, &[(kx - s(10), ky - s(14)), (kx - s(1), ky - s(28)), (kx + s(8), ky - s(14))], acc);
    poly(dc, &[(kx + s(32), ky - s(14)), (kx + s(41), ky - s(28)), (kx + s(50), ky - s(14))], acc);
    oval(dc, RECT { left: kx + s(13), right: kx + s(27), top: ky + s(16), bottom: body.bottom - s(8) }, mix(castle, rgb(0, 0, 0), 0.35));
    // weeds swaying on the same beat as the fish
    for i in 0..5 {
        let x = body.left + s(24) + i * bw / 6 + scatter(i as u32 + 3, s(18));
        let h = s(44) + scatter(i as u32 + 11, s(30));
        let sway = ((sec + i) % 4 - 2) * s(2);
        let green = mix(rgb(44, 168, 96), water, 0.25);
        seg(dc, x, body.bottom - s(12), x + sway, body.bottom - s(12) - h / 2, green, s(4).max(2));
        seg(dc, x + sway, body.bottom - s(12) - h / 2, x - sway, body.bottom - s(12) - h, green, s(3).max(2));
        leaf(dc, x + sway, body.bottom - s(12) - h / 2, s(18), -0.9, green);
    }
    // three fish, each on its own lane and pace, turning at the glass
    let lanes = [(0.3f32, 26i32, acc), (0.55, 18, rgb(255, 150, 64)), (0.72, 32, mix(acc, rgb(255, 255, 255), 0.45))];
    for (i, (lane, pace, c)) in lanes.iter().enumerate() {
        let span = (bw - s(70)).max(1);
        let run = (sec * pace + i as i32 * 97).rem_euclid(span * 2);
        let (x, dir) = if run < span { (body.left + s(35) + run, 1) } else { (body.right - s(35) - (run - span), -1) };
        let y = body.top + (bh as f32 * lane) as i32 + ((sec + i as i32 * 2) % 4 - 2) * s(2);
        let (fw, fh) = (s(34), s(18));
        poly(dc, &[(x - dir * fw / 2, y), (x - dir * (fw / 2 + s(13)), y - fh / 2), (x - dir * (fw / 2 + s(13)), y + fh / 2)], mix(*c, water, 0.25));
        oval(dc, RECT { left: x - fw / 2, right: x + fw / 2, top: y - fh / 2, bottom: y + fh / 2 }, *c);
        seg(dc, x - dir * s(2), y - fh / 2 + s(2), x - dir * s(2), y + fh / 2 - s(2), mix(*c, rgb(255, 255, 255), 0.45), s(3).max(2));
        disc(dc, x + dir * s(10), y - s(3), s(3).max(2), rgb(20, 24, 32));
        disc(dc, x + dir * s(11), y - s(4), 1, rgb(255, 255, 255));
    }
    // bubbles on their way up
    for i in 0..12 {
        let x = body.left + s(14) + scatter(i + 31, bw - s(28));
        let rise = (sec * (10 + scatter(i, 8)) + scatter(i + 51, bh)).rem_euclid(bh.max(1));
        let y = body.bottom - s(14) - rise;
        ring(dc, x, y, s(3) + scatter(i + 71, s(4)), s(3) + scatter(i + 71, s(4)), mix(water, rgb(255, 255, 255), 0.65), 1);
    }
    // the surface, and the glass over it all
    let mut prev = (body.left + s(4), body.top + s(7));
    for i in 1..=12 {
        let x = body.left + s(4) + (bw - s(8)) * i / 12;
        let y = body.top + s(7) + if (i + sec) % 2 == 0 { s(2) } else { -s(2) };
        seg(dc, prev.0, prev.1, x, y, mix(water, rgb(255, 255, 255), 0.55), s(2).max(1));
        prev = (x, y);
    }
    seg(dc, body.left + s(18), body.bottom - s(16), body.left + s(64), body.top + s(12), mix(water, rgb(255, 255, 255), 0.3), s(5).max(2));
}

/// The countdown as a launch: the rocket sits on its pad while the day is
/// far off, lifts as it nears, and is away on the day itself.
unsafe fn paint_rocket(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let cfg = crate::personal_ui::cfg();
    let label = if cfg.countdown_label.trim().is_empty() {
        t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").to_string()
    } else {
        cfg.countdown_label.clone()
    };
    let days = winrust_common::personal::parse_countdown_date(&cfg.countdown_date).map(|(y, m, d)| {
        winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
    });
    for i in 0..24 {
        disc(dc, body.left + s(6) + scatter(i + 13, bw - s(12)), body.top + s(4) + scatter(i + 61, bh * 3 / 4), 1, mix(p.bg, p.text, 0.45));
    }
    // the planet it is leaving, along the bottom
    oval(dc, RECT { left: body.left - bw / 3, right: body.right + bw / 3, top: body.bottom - s(34), bottom: body.bottom + s(90) }, mix(rgb(64, 140, 220), p.bg, 0.25));
    oval(dc, RECT { left: body.left + s(10), right: body.left + s(70), top: body.bottom - s(26), bottom: body.bottom - s(6) }, mix(rgb(64, 180, 110), p.bg, 0.2));
    let lift = match days {
        None => 0,
        Some(d) if d > 30 => 0,
        Some(d) if d > 7 => s(10),
        Some(d) if d > 0 => s(24),
        Some(0) => s(44),
        Some(_) => s(58),
    };
    let cx = body.left + bw / 3;
    let base = body.bottom - s(30) - lift;
    let top = base - s(118);
    if lift > 0 {
        // flame and smoke, flickering by the minute the card wakes on
        let flick = if t.wMinute & 1 == 0 { s(30) } else { s(22) };
        poly(dc, &[(cx - s(11), base), (cx + s(11), base), (cx, base + flick + s(16))], rgb(255, 122, 40));
        poly(dc, &[(cx - s(6), base), (cx + s(6), base), (cx, base + flick)], rgb(255, 205, 80));
        for i in 0..5 {
            disc(dc, cx - s(26) + i * s(13), body.bottom - s(26) + scatter(i as u32 + 5, s(8)), s(9) + scatter(i as u32 + 9, s(7)), mix(p.bg, p.text, 0.3));
        }
    }
    // fins, body, nose, window
    poly(dc, &[(cx - s(14), base - s(34)), (cx - s(30), base), (cx - s(12), base)], acc);
    poly(dc, &[(cx + s(14), base - s(34)), (cx + s(30), base), (cx + s(12), base)], acc);
    oval(dc, RECT { left: cx - s(19), right: cx + s(19), top, bottom: base }, mix(rgb(245, 246, 250), p.bg, 0.12));
    poly(dc, &[(cx - s(15), top + s(30)), (cx, top - s(2)), (cx + s(15), top + s(30))], acc);
    disc(dc, cx, top + s(52), s(10), mix(rgb(90, 180, 245), p.bg, 0.1));
    ring(dc, cx, top + s(52), s(10), s(10), mix(p.bg, p.text, 0.4), s(3).max(2));
    disc(dc, cx - s(3), top + s(49), s(3).max(2), rgb(255, 255, 255));
    fill(dc, RECT { left: cx - s(19), right: cx + s(19), top: base - s(16), bottom: base - s(9) }, acc, s(3));
    if lift == 0 {
        // the pad and its tower while it waits
        seg(dc, cx - s(34), body.bottom - s(28), cx + s(34), body.bottom - s(28), mix(p.bg, p.text, 0.4), s(4).max(2));
        seg(dc, cx + s(30), body.bottom - s(28), cx + s(30), top + s(36), mix(p.bg, p.text, 0.35), s(3).max(2));
        seg(dc, cx + s(30), top + s(52), cx + s(18), top + s(52), mix(p.bg, p.text, 0.35), s(3).max(2));
        disc(dc, cx + s(30), top + s(32), s(3).max(2), rgb(255, 90, 80));
    }
    // the count itself, beside the rocket
    let tx = body.left + bw * 3 / 5;
    let tw = body.right - tx;
    match days {
        Some(d) => {
            let big = if d > 0 {
                tf!("{} дн.", "{} days", ja: "{} 日", pt: "{} dias", zh: "{} 天", cs: "{} dní", es: "{} días", de: "{} Tage", fr: "{} jours", tr: "{} gün", tw: "{} 天", ko: "{}일", d)
            } else if d == 0 {
                t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd'hui", tr: "Bugün", tw: "今天", ko: "오늘").to_string()
            } else {
                tf!("{} дн. назад", "{} days ago", ja: "{} 日前", pt: "há {} dias", zh: "{} 天前", cs: "před {} dny", es: "hace {} días", de: "vor {} Tagen", fr: "il y a {} jours", tr: "{} gün önce", tw: "{} 天前", ko: "{}일 전", -d)
            };
            line(dc, &big, RECT { left: tx, right: body.right, top: body.top + s(24), bottom: body.top + s(62) }, p.text, 26, 600, DT_LEFT);
            line(dc, &label, RECT { left: tx, right: body.right, top: body.top + s(64), bottom: body.top + s(88) }, p.dim, 13, 500, DT_LEFT);
            line(dc, &cfg.countdown_date, RECT { left: tx, right: body.right, top: body.top + s(88), bottom: body.top + s(110) }, p.dim, 12, 400, DT_LEFT);
            // fuel: how much of the last ninety days is already burned
            let fuel = (1.0 - d.max(0) as f32 / 90.0).clamp(0.0, 1.0);
            let bar = RECT { left: tx, right: tx + tw, top: body.top + s(122), bottom: body.top + s(130) };
            fill(dc, bar, mix(p.bg, p.text, 0.16), s(4));
            fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * fuel) as i32, ..bar }, acc, s(4));
        }
        None => {
            line(dc, &label, RECT { left: tx, right: body.right, top: body.top + s(24), bottom: body.top + s(52) }, p.text, 16, 600, DT_LEFT);
            line(dc, t!("Укажите дату в настройках", "Set a date in Settings", ja: "設定で日付を指定", pt: "Defina uma data nas Configurações", zh: "在设置中选择日期", cs: "Nastavte datum v Nastavení", es: "Elige una fecha en Configuración", de: "Datum in den Einstellungen wählen", fr: "Choisissez une date dans les Paramètres", tr: "Ayarlarda tarih seçin", tw: "在設定中選擇日期", ko: "설정에서 날짜 선택"), RECT { left: tx, right: body.right, top: body.top + s(54), bottom: body.top + s(96) }, p.dim, 12, 400, DT_LEFT);
        }
    }
}

/// The weather as a living scene: sun, cloud, falling rain or snow, storm
/// lightning, fog banks — from the same reading the Weather card shows.
unsafe fn paint_living_weather(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let bw = body.right - body.left;
    let phase = ((crate::quick::wall_ms() / 2000) % 3600) as i32;
    let scene = RECT { right: body.left + bw * 3 / 5, ..body };
    let (sw, sh) = (scene.right - scene.left, scene.bottom - scene.top);
    let (cx, cy) = ((scene.left + scene.right) / 2, scene.top + sh / 3);
    let sun = |dc: HDC, x: i32, y: i32, r: i32| {
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0 + phase as f32 * 0.15;
            seg(dc, x + (a.cos() * (r + s(5)) as f32) as i32, y + (a.sin() * (r + s(5)) as f32) as i32, x + (a.cos() * (r + s(13)) as f32) as i32, y + (a.sin() * (r + s(13)) as f32) as i32, rgb(255, 190, 64), s(4).max(2));
        }
        disc(dc, x, y, r, rgb(255, 196, 64));
        disc(dc, x - r / 3, y - r / 3, r / 3, mix(rgb(255, 196, 64), rgb(255, 255, 255), 0.5));
    };
    let rain = |dc: HDC, n: u32, c: u32| {
        for i in 0..n {
            let x = scene.left + s(12) + scatter(i + 17, sw - s(24));
            let y = cy + s(30) + (scatter(i + 41, sh / 3) + phase * s(16)).rem_euclid((sh / 3).max(1));
            seg(dc, x, y, x - s(4), y + s(13), c, s(3).max(2));
        }
    };
    match crate::weather::current() {
        Some((w, stale)) => {
            let grey = mix(p.bg, p.text, 0.45);
            match w.code {
                0 => sun(dc, cx, cy + s(8), s(30)),
                1 | 2 => {
                    sun(dc, cx - s(26), cy - s(12), s(22));
                    cloud(dc, cx + s(16), cy + s(18), s(96), mix(grey, rgb(255, 255, 255), 0.35));
                }
                45 | 48 => {
                    cloud(dc, cx, cy - s(6), s(96), grey);
                    for i in 0..4 {
                        let y = cy + s(34) + i * s(16);
                        let drift = if (i + phase) % 2 == 0 { s(8) } else { -s(8) };
                        seg(dc, scene.left + s(14) + drift, y, scene.right - s(14) + drift, y, mix(grey, p.bg, 0.3), s(5).max(2));
                    }
                }
                51..=57 => {
                    cloud(dc, cx, cy, s(104), grey);
                    rain(dc, 10, mix(rgb(90, 170, 245), p.bg, 0.2));
                }
                61..=67 | 80..=82 => {
                    cloud(dc, cx, cy, s(112), mix(grey, rgb(0, 0, 0), 0.12));
                    rain(dc, 18, rgb(80, 165, 250));
                }
                71..=77 | 85 | 86 => {
                    cloud(dc, cx, cy, s(104), mix(grey, rgb(255, 255, 255), 0.3));
                    for i in 0..14 {
                        let x = scene.left + s(12) + scatter(i + 23, sw - s(24));
                        let y = cy + s(30) + (scatter(i + 43, sh / 3) + phase * s(9)).rem_euclid((sh / 3).max(1));
                        disc(dc, x, y, s(3).max(2), mix(rgb(255, 255, 255), p.bg, 0.15));
                        seg(dc, x - s(5), y, x + s(5), y, mix(rgb(200, 225, 250), p.bg, 0.2), 1);
                        seg(dc, x, y - s(5), x, y + s(5), mix(rgb(200, 225, 250), p.bg, 0.2), 1);
                    }
                }
                95 | 96 | 99 => {
                    cloud(dc, cx, cy, s(116), mix(grey, rgb(0, 0, 0), 0.3));
                    rain(dc, 12, rgb(80, 165, 250));
                    poly(dc, &[(cx + s(4), cy + s(26)), (cx - s(14), cy + s(62)), (cx - s(1), cy + s(62)), (cx - s(10), cy + s(96)), (cx + s(20), cy + s(54)), (cx + s(6), cy + s(54))], rgb(255, 205, 60));
                }
                _ => cloud(dc, cx, cy + s(6), s(104), grey),
            }
            // a ground line the weather lands on, in the accent
            seg(dc, scene.left + s(8), scene.bottom - s(8), scene.right - s(8), scene.bottom - s(8), mix(acc, p.bg, 0.35), s(3).max(2));
            let tx = scene.right + s(8);
            line(dc, &format!("{:.0}°", w.temp), RECT { left: tx, right: body.right, top: body.top + s(14), bottom: body.top + s(66) }, p.text, 42, 600, DT_LEFT);
            let label = crate::widgetcfg::weather_label(w.code);
            let sub = if stale { format!("{label} · {}", t!("данные устарели", "stale")) } else { format!("{label} · {}", w.place) };
            line(dc, &sub, RECT { left: tx, right: body.right, top: body.top + s(70), bottom: body.top + s(104) }, p.dim, 13, 400, DT_LEFT);
        }
        None => {
            cloud(dc, cx, cy + s(6), s(104), mix(p.bg, p.text, 0.35));
            let c = crate::widgets::cfg();
            let msg = if weather_key(&c).is_none() {
                t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
            } else {
                t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
            };
            line(dc, msg, RECT { left: scene.right + s(8), right: body.right, top: body.top + s(30), bottom: body.top + s(80) }, p.dim, 13, 400, DT_LEFT);
        }
    }
}
