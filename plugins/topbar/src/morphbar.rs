//! The morphing widget bar: a compact frosted pill in a corner that
//! morphs into a full-width frosted tile bar (profile tabs, music, drink
//! countdown, day ring, weather, dot-matrix clock, volume, counter,
//! countdown, habit, wallpapers). Opt-in (`dock-morph=1`); off = no
//! window, no timer, no polling. Data reuses the island/widget sources:
//! media from `quick::MEDIA`, weather from the half-hour cache, volume
//! from the bar's own reading. Brain in `winrust_common::dock_widgets`.

use super::*;
use winrust_common::dock_widgets::{self as dw, MorphToggle, Tile};
use crate::dock_widgets as pills;

const ANIM_TIMER: usize = 71;
const TICK_TIMER: usize = 72;
const CLASS: &str = "WinRustMorphBar";
const POP_CLASS: &str = "WinRustMorphPop";

thread_local! {
    static WIN: Cell<isize> = const { Cell::new(0) };
    static PROGRESS: Cell<f32> = const { Cell::new(0.0) };
    static TARGET: Cell<f32> = const { Cell::new(0.0) };
    static LAST_MS: Cell<u64> = const { Cell::new(0) };
    // hit rects from the last paint: (x1,y1,x2,y2, action, index)
    static HITS: RefCell<Vec<(i32, i32, i32, i32, u8, usize)>> = const { RefCell::new(Vec::new()) };
    static POP: Cell<(isize, u8)> = const { Cell::new((0, 0)) }; // hwnd, 1=habit calendar 2=wallpapers
    static POP_HITS: RefCell<Vec<(i32, i32, i32, i32, usize)>> = const { RefCell::new(Vec::new()) };
    static WP_CAT: Cell<usize> = const { Cell::new(0) };
    static THUMBS: RefCell<Vec<(String, usize)>> = const { RefCell::new(Vec::new()) }; // path -> GpImage*
}

fn work_area() -> (i32, i32, i32, i32) {
    unsafe {
        let mut r: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) != 0 {
            (r.left, r.top, r.right, r.bottom)
        } else {
            (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
        }
    }
}

fn place(hwnd: HWND) {
    let c = pills::cfg();
    let r = dw::morph_rect(PROGRESS.get(), work_area(), c.morph_corner, (sc(196), sc(46)), sc(84), sc(12));
    unsafe { SetWindowPos(hwnd, HWND_TOPMOST, r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOACTIVATE) };
}

/// Called from the personalisation tick: window exists only while on.
pub(crate) unsafe fn sync() {
    let c = pills::cfg();
    let hwnd = WIN.get() as HWND;
    if !c.morph_on {
        if !hwnd.is_null() {
            close_pop();
            WIN.set(0);
            DestroyWindow(hwnd);
        }
        return;
    }
    if hwnd.is_null() {
        static REGISTERED: AtomicBool = AtomicBool::new(false);
        if !REGISTERED.swap(true, Relaxed) {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: wide(CLASS).as_ptr(), ..zeroed() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(pop_proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: wide(POP_CLASS).as_ptr(), ..zeroed() });
        }
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, wide(CLASS).as_ptr(), wide("WinRust").as_ptr(), WS_POPUP, 0, 0, sc(196), sc(46), null_mut(), null_mut(), GetModuleHandleW(null()), null());
        if hwnd.is_null() {
            return;
        }
        WIN.set(hwnd as isize);
        let tokens = i18n::style::glass_tokens();
        i18n::style::set_glass(hwnd, pal().bg, Some(tokens.blur_alpha));
        place(hwnd);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TICK_TIMER, 1000, None); // 1 s: clock/drink/volume, only while on
    } else {
        place(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

fn set_target(hwnd: HWND, target: f32) {
    if TARGET.get() == target && PROGRESS.get() == target {
        return;
    }
    TARGET.set(target);
    LAST_MS.set(crate::quick::wall_ms());
    unsafe { SetTimer(hwnd, ANIM_TIMER, 16, None) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(hwnd),
        WM_TIMER if wp == ANIM_TIMER => {
            let now = crate::quick::wall_ms();
            let dt = (now.saturating_sub(LAST_MS.get())) as f32 / 1000.0;
            LAST_MS.set(now);
            let next = dw::damp_progress(PROGRESS.get(), TARGET.get(), dt.min(0.1));
            PROGRESS.set(next);
            place(hwnd);
            InvalidateRect(hwnd, null(), 0);
            if next == TARGET.get() {
                KillTimer(hwnd, ANIM_TIMER); // settled: no timer left running
            }
        }
        WM_TIMER if wp == TICK_TIMER => {
            // hover mode collapses once the pointer leaves; the 1 s tick
            // also refreshes clock/drink/volume without extra polling
            if pills::cfg().morph_toggle == MorphToggle::Hover && TARGET.get() > 0.0 {
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let mut wr: RECT = zeroed();
                GetWindowRect(hwnd, &mut wr);
                if pt.x < wr.left || pt.x >= wr.right || pt.y < wr.top || pt.y >= wr.bottom {
                    set_target(hwnd, 0.0);
                }
            }
            if TARGET.get() > 0.0 && pills::cfg().profile().tiles.contains(&Tile::Music) {
                crate::quick::read_media();
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_MOUSEMOVE => {
            if pills::cfg().morph_toggle == MorphToggle::Hover {
                set_target(hwnd, 1.0);
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            click(hwnd, x, y);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_RBUTTONDOWN => { close_pop(); pills::open_settings(); }
        WM_MOUSEWHEEL => {
            // wheel anywhere on the bar is volume, like the island music tab
            let delta = ((wp >> 16) & 0xffff) as i16 as i32;
            add_volume(if delta > 0 { 2 } else { -2 });
            InvalidateRect(hwnd, null(), 0);
        }
        WM_DESTROY => {
            KillTimer(hwnd, ANIM_TIMER);
            KillTimer(hwnd, TICK_TIMER);
            if WIN.get() == hwnd as isize { WIN.set(0); }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

fn write_cfg(c: &dw::DockWidgets) {
    // same personal.txt contract Settings writes; unknown keys preserved
    if let Some(path) = winrust_common::style::data_file("personal.txt") {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        for (k, v) in c.to_pairs() {
            let line = format!("{k}={v}");
            match lines.iter_mut().find(|l| l.split('=').next().map(|x| x.trim()) == Some(k)) {
                Some(slot) => *slot = line,
                None => lines.push(line),
            }
        }
        let _ = std::fs::write(&path, lines.join("\n") + "\n");
    }
}

fn drink_anchor() -> u64 {
    std::fs::read_to_string(appdata_file("topbar-drink.txt")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

fn click(hwnd: HWND, x: i32, y: i32) {
    let hit = HITS.with_borrow(|v| v.iter().find(|h| x >= h.0 && x < h.2 && y >= h.1 && y < h.3).map(|h| (h.4, h.5)));
    let mut c = pills::cfg();
    match hit {
        // actions: 1 profile tab, 2 add profile, 3 drink reset, 4 counter +1,
        // 5 habit popover, 6 wallpapers popover, 7 music play/pause, 8 collapse
        Some((1, i)) => { c.profile_sel = i; write_cfg(&c); }
        Some((2, _)) if c.profiles.len() < 6 => {
            let name = format!("Profile {}", c.profiles.len() + 1);
            c.profiles.push(dw::Profile { name, tiles: Tile::ALL.to_vec(), countdown_sel: 0, habit_sel: 0 });
            c.profile_sel = c.profiles.len() - 1;
            write_cfg(&c);
        }
        Some((3, _)) => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let _ = std::fs::write(appdata_file("topbar-drink.txt"), now.to_string());
        }
        Some((4, _)) => { c.counter_value = (c.counter_value + 1).clamp(-999_999, 999_999); write_cfg(&c); }
        Some((5, _)) => unsafe { toggle_pop(hwnd, 1) },
        Some((6, _)) => unsafe { toggle_pop(hwnd, 2) },
        Some((7, _)) => crate::quick::media(0),
        Some((8, _)) => set_target(hwnd, 0.0),
        _ => {
            if c.morph_toggle == MorphToggle::Click {
                set_target(hwnd, if TARGET.get() > 0.0 { 0.0 } else { 1.0 });
            }
        }
    }
}

// ---------------------------------------------------------------- paint

const DIGITS: [&str; 11] = [
    "111101101101111", "010010010010010", "111001111100111", "111001111001111",
    "101101111001001", "111100111001111", "111100111101111", "111001010010010",
    "111101111101111", "111101111001111", "000010000010000", // 0-9, colon
];

unsafe fn dot_clock(dc: HDC, x: i32, y: i32, hh: u32, mm: u32, col: u32) {
    let step = sc(5).max(3);
    let dot = sc(2).max(1);
    let glyphs = [(hh / 10) as usize, (hh % 10) as usize, 10, (mm / 10) as usize, (mm % 10) as usize];
    let mut gx = x;
    for g in glyphs {
        for (i, on) in DIGITS[g].chars().enumerate() {
            if on == '1' {
                pills::disc(dc, gx + (i % 3) as i32 * step, y + (i / 3) as i32 * step, dot, col, 255);
            }
        }
        gx += step * 4;
    }
}

unsafe fn ring(dc: HDC, cx: i32, cy: i32, r: i32, frac: f32, col: u32) {
    pills::arc(dc, cx, cy, r, 0.0, 360.0, mix(pal().bg, pal().dim, 0.45), sc(3).max(2));
    pills::arc(dc, cx, cy, r, -90.0, 360.0 * frac.clamp(0.0, 1.0), col, sc(3).max(2));
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let c = pills::cfg();
    let tokens = i18n::style::glass_tokens();
    let progress = PROGRESS.get();
    let rad = sc(tokens.radius_large as i32).max(sc(14));
    // dark frosted body; the glow colour tints the accent when glow is on
    fill(dc, cr, mix(pal().bg, pal().text, 0.05), rad);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, _, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_txt);
    let (today, secs, hour) = pills::today();
    let minute = (secs % 3600) / 60;
    let glow = pills::glow_color(&c, crate::quick::wall_ms());
    let acc = glow.unwrap_or(pal().accent);
    let mut hits: Vec<(i32, i32, i32, i32, u8, usize)> = Vec::new();

    if progress < 0.55 {
        // compact pill: dot clock + profile name; click/hover morphs open
        if c.clock_dot {
            dot_clock(dc, cr.left + sc(16), cr.top + sc(11), hour, minute, acc);
        } else {
            SelectObject(dc, f_bold);
            text(dc, &format!("{hour:02}:{minute:02}"), RECT { left: cr.left + sc(14), top: cr.top + sc(8), right: cr.left + sc(86), bottom: cr.bottom - sc(6) }, pal().text, DT_LEFT);
            SelectObject(dc, f_txt);
        }
        text(dc, &c.profile().name, RECT { left: cr.right - sc(92), top: cr.top + sc(8), right: cr.right - sc(14), bottom: cr.bottom - sc(6) }, pal().dim, DT_RIGHT | DT_END_ELLIPSIS);
        HITS.with_borrow_mut(|v| *v = hits);
        SelectObject(dc, of);
        EndPaint(hwnd, &ps);
        return;
    }

    // expanded: profile tabs on the left, tiles across, collapse at right
    let mut x = cr.left + sc(12);
    for (i, p) in c.profiles.iter().enumerate() {
        let w = sc(64);
        let r = RECT { left: x, top: cr.top + sc(10), right: x + w, bottom: cr.top + sc(36) };
        if i == c.profile_sel {
            fill(dc, r, mix(pal().bg, acc, 0.22), sc(13));
        }
        text(dc, &p.name, RECT { left: r.left + sc(4), top: r.top + sc(3), right: r.right - sc(4), bottom: r.bottom }, if i == c.profile_sel { pal().text } else { pal().dim }, DT_CENTER | DT_END_ELLIPSIS);
        hits.push((r.left, r.top, r.right, r.bottom, 1, i));
        x += w + sc(4);
    }
    if c.profiles.len() < 6 {
        let r = RECT { left: x, top: cr.top + sc(10), right: x + sc(30), bottom: cr.top + sc(36) };
        text(dc, "+", r, pal().dim, DT_CENTER);
        hits.push((r.left, r.top, r.right, r.bottom, 2, 0));
        x += sc(34);
    }
    // collapse chevron, top-right
    let chev = RECT { left: cr.right - sc(38), top: cr.top + sc(8), right: cr.right - sc(10), bottom: cr.top + sc(34) };
    pills::seg(dc, chev.left + sc(6), chev.top + sc(8), chev.left + sc(14), chev.top + sc(16), pal().dim, sc(2).max(2));
    pills::seg(dc, chev.left + sc(14), chev.top + sc(16), chev.left + sc(22), chev.top + sc(8), pal().dim, sc(2).max(2));
    hits.push((chev.left, chev.top, chev.right, chev.bottom, 8, 0));

    let profile = c.profile().clone();
    let tile_w = sc(118);
    let mut tx = x + sc(8);
    let ty = cr.top + sc(44);
    let th = cr.bottom - ty - sc(8);
    for tile in &profile.tiles {
        if tx + tile_w > cr.right - sc(46) {
            break; // narrow screen: later tiles wait for a wider bar
        }
        let r = RECT { left: tx, top: ty, right: tx + tile_w, bottom: ty + th };
        fill(dc, r, mix(pal().bg, pal().text, 0.07), sc(12));
        let cx = r.left + sc(22);
        let cy = (r.top + r.bottom) / 2;
        let label_x = r.left + sc(42);
        SelectObject(dc, f_small);
        match tile {
            Tile::Music => {
                let media = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone());
                // play/pause triangle-or-bars, vector
                if media.as_ref().is_some_and(|m| m.playing) {
                    pills::seg(dc, cx - sc(4), cy - sc(7), cx - sc(4), cy + sc(7), acc, sc(3).max(2));
                    pills::seg(dc, cx + sc(4), cy - sc(7), cx + sc(4), cy + sc(7), acc, sc(3).max(2));
                } else {
                    pills::seg(dc, cx - sc(5), cy - sc(7), cx - sc(5), cy + sc(7), acc, sc(2).max(2));
                    pills::seg(dc, cx - sc(5), cy - sc(7), cx + sc(7), cy, acc, sc(2).max(2));
                    pills::seg(dc, cx - sc(5), cy + sc(7), cx + sc(7), cy, acc, sc(2).max(2));
                }
                let title = media.map(|m| if m.title.is_empty() { m.artist } else { m.title }).unwrap_or_default();
                let title = if title.is_empty() {
                    t!("Тишина", "Nothing playing", ja: "再生なし", pt: "Nada a tocar", zh: "未在播放", cs: "Nic nehraje", es: "Nada sonando", de: "Nichts läuft", fr: "Rien en lecture", tr: "Çalan yok", tw: "未在播放", ko: "재생 중 아님").to_string()
                } else { title };
                SelectObject(dc, f_txt);
                text(dc, &title, RECT { left: label_x, top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                hits.push((r.left, r.top, r.right, r.bottom, 7, 0));
            }
            Tile::Drink => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let (left, frac) = dw::drink_left(now, drink_anchor(), c.drink_mins);
                ring(dc, cx, cy, sc(12), frac, acc);
                SelectObject(dc, f_txt);
                let name = t!("Вода", "Drink water", ja: "水を飲む", pt: "Beber água", zh: "喝水", cs: "Napít se", es: "Beber agua", de: "Wasser trinken", fr: "Boire de l'eau", tr: "Su iç", tw: "喝水", ko: "물 마시기");
                text(dc, name, RECT { left: label_x, top: r.top + sc(2), right: r.right - sc(6), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                SelectObject(dc, f_small);
                text(dc, &format!("{}:{:02}", left / 60, left % 60), RECT { left: label_x, top: cy, right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT);
                hits.push((r.left, r.top, r.right, r.bottom, 3, 0));
            }
            Tile::Ring => {
                let frac = secs as f32 / 86400.0;
                ring(dc, cx, cy, sc(12), frac, acc);
                SelectObject(dc, f_bold);
                text(dc, &format!("{}%", (frac * 100.0).round() as i32), RECT { left: label_x, top: r.top + sc(4), right: r.right - sc(6), bottom: cy + sc(4) }, pal().text, DT_LEFT);
                SelectObject(dc, f_small);
                let name = t!("День", "of the day", ja: "1日の", pt: "do dia", zh: "今日已过", cs: "dne", es: "del día", de: "des Tages", fr: "de la journée", tr: "günün", tw: "今日已過", ko: "하루 중");
                text(dc, name, RECT { left: label_x, top: cy + sc(2), right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
            }
            Tile::Weather => {
                // sun disc + cloud arcs, vector; reading from the shared cache
                pills::disc(dc, cx - sc(4), cy - sc(5), sc(6), acc, 255);
                pills::arc(dc, cx + sc(3), cy + sc(4), sc(8), 180.0, 180.0, pal().dim, sc(2).max(2));
                SelectObject(dc, f_bold);
                let temp = crate::weather::current().map(|(w, _)| format!("{}°", w.temp.round() as i32)).unwrap_or_else(|| "—".into());
                text(dc, &temp, RECT { left: label_x, top: r.top + sc(4), right: r.right - sc(6), bottom: cy + sc(4) }, pal().text, DT_LEFT);
                SelectObject(dc, f_small);
                let place = crate::weather::current().map(|(w, stale)| if stale { format!("{} ·", w.place) } else { w.place }).unwrap_or_default();
                text(dc, &place, RECT { left: label_x, top: cy + sc(2), right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
            }
            Tile::Clock => {
                if c.clock_dot {
                    dot_clock(dc, r.left + sc(14), r.top + sc(7), hour, minute, acc);
                } else {
                    SelectObject(dc, f_bold);
                    text(dc, &format!("{hour:02}:{minute:02}"), RECT { left: r.left + sc(12), top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, pal().text, DT_LEFT);
                }
            }
            Tile::Volume => {
                // speaker wedge + level bars, vector
                pills::seg(dc, cx - sc(8), cy, cx - sc(2), cy - sc(7), acc, sc(2).max(2));
                pills::seg(dc, cx - sc(8), cy, cx - sc(2), cy + sc(7), acc, sc(2).max(2));
                pills::seg(dc, cx - sc(2), cy - sc(7), cx - sc(2), cy + sc(7), acc, sc(2).max(2));
                let (vol, muted) = VOL.get();
                for i in 0..4 {
                    let on = !muted && vol >= (i + 1) * 25;
                    pills::arc(dc, cx + sc(2), cy, sc(5 + i * 4), -50.0, 100.0, if on { acc } else { mix(pal().bg, pal().dim, 0.5) }, sc(2).max(1));
                }
                SelectObject(dc, f_bold);
                let v = if vol < 0 { "—".to_string() } else { format!("{vol}%") };
                text(dc, &v, RECT { left: label_x + sc(14), top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, pal().text, DT_LEFT);
            }
            Tile::Counter => {
                SelectObject(dc, f_bold);
                text(dc, &c.counter_value.to_string(), RECT { left: r.left + sc(12), top: r.top + sc(2), right: r.right - sc(6), bottom: cy + sc(4) }, acc, DT_LEFT | DT_END_ELLIPSIS);
                SelectObject(dc, f_small);
                let name = if c.counter_label.is_empty() {
                    t!("Счётчик", "Counter", ja: "カウンター", pt: "Contador", zh: "计数器", cs: "Počítadlo", es: "Contador", de: "Zähler", fr: "Compteur", tr: "Sayaç", tw: "計數器", ko: "카운터").to_string()
                } else { c.counter_label.clone() };
                text(dc, &name, RECT { left: r.left + sc(12), top: cy + sc(2), right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
                hits.push((r.left, r.top, r.right, r.bottom, 4, 0));
            }
            Tile::Countdown => {
                let cd = c.countdowns.get(profile.countdown_sel).or_else(|| c.countdowns.first());
                if let Some(cd) = cd {
                    ring(dc, cx, cy, sc(12), cd.progress(today), acc);
                    SelectObject(dc, f_txt);
                    text(dc, &cd.label, RECT { left: label_x, top: r.top + sc(2), right: r.right - sc(6), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                    SelectObject(dc, f_small);
                    let (days, hours) = cd.left(today, secs);
                    let left = if cd.reached(today) { "0".to_string() } else if days == 0 { format!("{hours}h") } else { format!("{days}d") };
                    text(dc, &left, RECT { left: label_x, top: cy, right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT);
                }
            }
            Tile::Habit => {
                let all = pills::habits(&c);
                if let Some(h) = all.get(profile.habit_sel).or_else(|| all.first()) {
                    let done = h.checked_today(today);
                    if done {
                        pills::disc(dc, cx, cy, sc(11), acc, 255);
                        pills::seg(dc, cx - sc(5), cy, cx - sc(1), cy + sc(4), pal().bg, sc(2).max(2));
                        pills::seg(dc, cx - sc(1), cy + sc(4), cx + sc(6), cy - sc(4), pal().bg, sc(2).max(2));
                    } else {
                        pills::arc(dc, cx, cy, sc(11), 0.0, 360.0, acc, sc(2).max(2));
                    }
                    SelectObject(dc, f_txt);
                    text(dc, &h.name, RECT { left: label_x, top: r.top + sc(2), right: r.right - sc(6), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                    SelectObject(dc, f_small);
                    let (_, _, _, _, checked) = h.month(today);
                    let (_, _, _, dim, _) = h.month(today);
                    text(dc, &format!("{checked}/{dim}"), RECT { left: label_x, top: cy, right: r.right - sc(6), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT);
                }
                hits.push((r.left, r.top, r.right, r.bottom, 5, 0));
            }
            Tile::Wallpapers => {
                // little picture frame: sun + hills, vector
                pills::arc(dc, cx, cy, sc(11), 0.0, 360.0, mix(pal().bg, pal().dim, 0.5), sc(2).max(2));
                pills::disc(dc, cx - sc(4), cy - sc(4), sc(3), acc, 255);
                pills::seg(dc, cx - sc(8), cy + sc(7), cx - sc(1), cy - sc(1), acc, sc(2).max(2));
                pills::seg(dc, cx - sc(1), cy - sc(1), cx + sc(8), cy + sc(7), acc, sc(2).max(2));
                SelectObject(dc, f_txt);
                let name = t!("Обои", "Wallpapers", ja: "壁紙", pt: "Papéis de parede", zh: "壁纸", cs: "Tapety", es: "Fondos", de: "Hintergründe", fr: "Fonds d'écran", tr: "Duvar kağıtları", tw: "桌布", ko: "배경화면");
                text(dc, name, RECT { left: label_x, top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
                hits.push((r.left, r.top, r.right, r.bottom, 6, 0));
            }
        }
        tx += tile_w + sc(8);
    }
    HITS.with_borrow_mut(|v| *v = hits);
    SelectObject(dc, of);
    EndPaint(hwnd, &ps);
}

// ---------------------------------------------------------------- popovers

fn close_pop() {
    let (h, _) = POP.get();
    if h != 0 {
        POP.set((0, 0));
        unsafe { DestroyWindow(h as HWND) };
    }
}

unsafe fn toggle_pop(bar: HWND, kind: u8) {
    let (h, was) = POP.get();
    close_pop();
    if h != 0 && was == kind {
        return;
    }
    let (w, hh) = if kind == 1 { (sc(340), sc(430)) } else { (sc(560), sc(430)) };
    let mut wr: RECT = zeroed();
    GetWindowRect(bar, &mut wr);
    let work = work_area();
    let x = (wr.right - w).clamp(work.0 + sc(6), (work.2 - w - sc(6)).max(work.0));
    let y = if wr.top > work.1 + (work.3 - work.1) / 2 { wr.top - hh - sc(8) } else { wr.bottom + sc(8) }
        .clamp(work.1 + sc(6), (work.3 - hh - sc(6)).max(work.1));
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, wide(POP_CLASS).as_ptr(), wide("WinRust").as_ptr(), WS_POPUP, x, y, w, hh, null_mut(), null_mut(), GetModuleHandleW(null()), null());
    if hwnd.is_null() {
        return;
    }
    POP.set((hwnd as isize, kind));
    let tokens = i18n::style::glass_tokens();
    i18n::style::set_glass(hwnd, pal().bg, Some(tokens.blur_alpha));
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn pop_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint_pop(hwnd),
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            pop_click(x, y);
            InvalidateRect(hwnd, null(), 0);
            let bar = WIN.get() as HWND;
            if !bar.is_null() { InvalidateRect(bar, null(), 0); }
        }
        WM_RBUTTONDOWN => { close_pop(); pills::open_settings(); }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => close_pop(),
        WM_ACTIVATE if (wp & 0xffff) == WA_INACTIVE as usize => close_pop(),
        WM_DESTROY => { if POP.get().0 == hwnd as isize { POP.set((0, 0)); } }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

fn wallpaper_paths(c: &dw::DockWidgets) -> Vec<String> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if !c.wallpaper_dir.is_empty() {
        roots.push(PathBuf::from(&c.wallpaper_dir));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        roots.push(PathBuf::from(&home).join("Pictures").join("Wallpapers"));
        roots.push(PathBuf::from(&home).join("Pictures"));
    }
    if let Some(pd) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(pd).join("WinRust").join("wallpapers"));
    }
    let mut out = Vec::new();
    for root in roots {
        collect_images(&root, 0, &mut out);
        if out.len() >= 300 { break; }
    }
    out.truncate(300);
    out
}

fn collect_images(dir: &std::path::Path, depth: u32, out: &mut Vec<String>) {
    if depth > 2 || out.len() >= 300 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            collect_images(&path, depth + 1, out);
        } else if let Some(s) = path.to_str() {
            out.push(s.to_string());
        }
        if out.len() >= 300 { return; }
    }
}

fn pop_click(x: i32, y: i32) {
    let (_, kind) = POP.get();
    let hit = POP_HITS.with_borrow(|v| v.iter().find(|h| x >= h.0 && x < h.2 && y >= h.1 && y < h.3).map(|h| h.4));
    let Some(i) = hit else { return };
    let c = pills::cfg();
    if kind == 1 {
        // calendar: only today toggles; past days are honest history
        if i == usize::MAX {
            let mut all = pills::habits(&c);
            let sel = c.profile().habit_sel.min(all.len().saturating_sub(1));
            if let Some(h) = all.get_mut(sel) {
                h.toggle(pills::today().0);
                pills::save_habits(&all);
            }
        }
    } else if i >= 1000 {
        WP_CAT.set(i - 1000);
    } else {
        // wallpaper grid: click applies at once through the shared path
        let cats = dw::wallpaper_categories(&wallpaper_paths(&c));
        if let Some(path) = cats.get(WP_CAT.get()).and_then(|(_, v)| v.get(i)) {
            winrust_common::wallpaper::set_for_monitor(None, std::path::Path::new(path));
        }
    }
}

unsafe fn thumb(dc: HDC, path: &str, r: RECT) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipLoadImageFromFile, GpGraphics, GpImage};
    let img = THUMBS.with_borrow_mut(|v| {
        if let Some((_, p)) = v.iter().find(|(s, _)| s == path) {
            return *p;
        }
        let mut img: *mut GpImage = null_mut();
        if GdipLoadImageFromFile(wide(path).as_ptr(), &mut img) != 0 || img.is_null() {
            return 0;
        }
        if v.len() >= 24 {
            let (_, old) = v.remove(0);
            GdipDisposeImage(old as *mut GpImage);
        }
        v.push((path.to_string(), img as usize));
        img as usize
    });
    if img == 0 {
        fill(dc, r, mix(pal().bg, pal().text, 0.10), sc(8));
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipDrawImageRectI(g, img as *mut GpImage, r.left, r.top, r.right - r.left, r.bottom - r.top);
        GdipDeleteGraphics(g);
    }
}

unsafe fn paint_pop(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let c = pills::cfg();
    let tokens = i18n::style::glass_tokens();
    fill(dc, cr, mix(pal().bg, pal().text, 0.04), sc(tokens.radius_large as i32).max(sc(12)));
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, _, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_bold);
    let (_, kind) = POP.get();
    let acc = pills::glow_color(&c, crate::quick::wall_ms()).unwrap_or(pal().accent);
    let mut hits: Vec<(i32, i32, i32, i32, usize)> = Vec::new();
    if kind == 1 {
        // habit calendar: month grid, checks, x/days, streak
        let all = pills::habits(&c);
        let sel = c.profile().habit_sel.min(all.len().saturating_sub(1));
        let title = t!("Привычки", "Habit tracker", ja: "習慣トラッカー", pt: "Hábitos", zh: "习惯追踪", cs: "Sledování návyků", es: "Hábitos", de: "Gewohnheiten", fr: "Habitudes", tr: "Alışkanlıklar", tw: "習慣追蹤", ko: "습관 추적");
        text(dc, title, RECT { left: sc(16), top: sc(10), right: cr.right - sc(16), bottom: sc(38) }, pal().text, DT_LEFT);
        if let Some(h) = all.get(sel) {
            let today = pills::today().0;
            let (y, m, first_wd, dim, checked) = h.month(today);
            SelectObject(dc, f_txt);
            text(dc, &format!("{} · {y}-{m:02}", h.name), RECT { left: sc(16), top: sc(40), right: cr.right - sc(110), bottom: sc(64) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
            text(dc, &format!("{checked}/{dim}"), RECT { left: cr.right - sc(110), top: sc(40), right: cr.right - sc(16), bottom: sc(64) }, acc, DT_RIGHT);
            let cell = sc(42);
            let gx = sc(16);
            let gy = sc(72);
            for day in 1..=dim {
                let idx = first_wd + day - 1;
                let (col, row) = ((idx % 7) as i32, (idx / 7) as i32);
                let r = RECT { left: gx + col * cell, top: gy + row * cell, right: gx + (col + 1) * cell - sc(4), bottom: gy + (row + 1) * cell - sc(4) };
                let date = dw::days_from_civil(y, m, day);
                let done = h.done.contains(&date);
                let is_today = date == today;
                fill(dc, r, if done { mix(pal().bg, acc, 0.30) } else { mix(pal().bg, pal().text, 0.06) }, sc(9));
                if is_today {
                    pills::arc(dc, (r.left + r.right) / 2, (r.top + r.bottom) / 2, sc(16), 0.0, 360.0, acc, sc(2).max(2));
                    hits.push((r.left, r.top, r.right, r.bottom, usize::MAX));
                }
                if done {
                    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2 + sc(6));
                    pills::seg(dc, cx - sc(6), cy, cx - sc(2), cy + sc(5), acc, sc(2).max(2));
                    pills::seg(dc, cx - sc(2), cy + sc(5), cx + sc(7), cy - sc(5), acc, sc(2).max(2));
                }
                SelectObject(dc, f_small);
                text(dc, &day.to_string(), RECT { left: r.left + sc(4), top: r.top + sc(2), right: r.right - sc(2), bottom: r.top + sc(18) }, if date > today { pal().dim } else { pal().text }, DT_LEFT);
                SelectObject(dc, f_txt);
            }
            let streak = h.streak(today);
            let s = tf!("Серия: {} дн.", "Streak: {} days", ja: "連続{}日", pt: "Sequência: {} dias", zh: "连续{}天", cs: "Série: {} dní", es: "Racha: {} días", de: "Serie: {} Tage", fr: "Série : {} jours", tr: "Seri: {} gün", tw: "連續{}天", ko: "연속 {}일", streak);
            text(dc, &s, RECT { left: sc(16), top: cr.bottom - sc(56), right: cr.right - sc(16), bottom: cr.bottom - sc(32) }, acc, DT_LEFT);
        }
        SelectObject(dc, f_small);
        let hint = t!("Клик по сегодняшнему дню — отметка", "Click today to check in", ja: "今日をクリックで記録", pt: "Clique em hoje para marcar", zh: "点击今天打卡", cs: "Kliknutím na dnešek označíte", es: "Clic en hoy para marcar", de: "Klick auf heute markiert", fr: "Cliquez sur aujourd'hui", tr: "Bugüne tıklayın", tw: "點擊今天打卡", ko: "오늘을 클릭해 체크");
        text(dc, hint, RECT { left: sc(16), top: cr.bottom - sc(28), right: cr.right - sc(16), bottom: cr.bottom - sc(6) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
    } else {
        // wallpapers: category tabs + thumbnail grid, click applies
        let title = t!("Обои", "Wallpapers", ja: "壁紙", pt: "Papéis de parede", zh: "壁纸", cs: "Tapety", es: "Fondos", de: "Hintergründe", fr: "Fonds d'écran", tr: "Duvar kağıtları", tw: "桌布", ko: "배경화면");
        text(dc, title, RECT { left: sc(16), top: sc(10), right: cr.right - sc(16), bottom: sc(38) }, pal().text, DT_LEFT);
        let cats = dw::wallpaper_categories(&wallpaper_paths(&c));
        SelectObject(dc, f_txt);
        if cats.is_empty() {
            let empty = t!("Положите картинки в «Изображения\\Wallpapers»", "Put pictures in Pictures\\Wallpapers", ja: "ピクチャ\\Wallpapers に画像を入れてください", pt: "Coloque imagens em Imagens\\Wallpapers", zh: "把图片放进“图片\\Wallpapers”", cs: "Vložte obrázky do Obrázky\\Wallpapers", es: "Pon imágenes en Imágenes\\Wallpapers", de: "Bilder in Bilder\\Wallpapers legen", fr: "Mettez des images dans Images\\Wallpapers", tr: "Resimleri Resimler\\Wallpapers içine koyun", tw: "把圖片放進「圖片\\Wallpapers」", ko: "사진\\Wallpapers에 이미지를 넣으세요");
            text(dc, empty, RECT { left: sc(16), top: sc(60), right: cr.right - sc(16), bottom: sc(110) }, pal().dim, DT_LEFT);
        }
        let mut x = sc(16);
        for (i, (name, _)) in cats.iter().enumerate() {
            let w = sc(96);
            if x + w > cr.right - sc(12) { break; }
            let r = RECT { left: x, top: sc(44), right: x + w, bottom: sc(72) };
            if i == WP_CAT.get() {
                fill(dc, r, mix(pal().bg, acc, 0.22), sc(12));
            }
            text(dc, name, RECT { left: r.left + sc(4), top: r.top + sc(4), right: r.right - sc(4), bottom: r.bottom }, if i == WP_CAT.get() { pal().text } else { pal().dim }, DT_CENTER | DT_END_ELLIPSIS);
            hits.push((r.left, r.top, r.right, r.bottom, 1000 + i));
            x += w + sc(6);
        }
        if let Some((_, files)) = cats.get(WP_CAT.get()) {
            let cols = 4usize;
            let gw = (cr.right - sc(32) - sc(8) * (cols as i32 - 1)) / cols as i32;
            let gh = gw * 9 / 16;
            for (i, path) in files.iter().take(16).enumerate() {
                let (col, row) = ((i % cols) as i32, (i / cols) as i32);
                let r = RECT { left: sc(16) + col * (gw + sc(8)), top: sc(84) + row * (gh + sc(8)), right: sc(16) + col * (gw + sc(8)) + gw, bottom: sc(84) + row * (gh + sc(8)) + gh };
                if r.bottom > cr.bottom - sc(10) { break; }
                thumb(dc, path, r);
                hits.push((r.left, r.top, r.right, r.bottom, i));
            }
        }
    }
    POP_HITS.with_borrow_mut(|v| *v = hits);
    SelectObject(dc, of);
    EndPaint(hwnd, &ps);
}
