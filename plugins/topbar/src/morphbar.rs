//! The morphing widget bar: a compact frosted pill in a corner that
//! morphs into a full-width frosted tile bar (profile tabs, music, drink
//! countdown, day ring, weather, dot-matrix clock, volume, counter,
//! countdown, habit, wallpapers; the volume tile opens the mixer
//! flyout). Opt-in (`dock-morph=1`); off = no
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
}

// Wallpaper thumbnails are decoded away from the bar, the same way
// Settings does it (`rust-settings --thumb`): paint only looks in the
// memory cache and draws a placeholder on a miss, one background worker
// answers from the shared disk cache or from a helper copy of this exe
// (`topbar --thumb`, 8 s timeout per file). A picture that hangs or
// crashes the decoder costs one placeholder and a week-long failure
// mark, never the bar; the bar process never decodes a full image.
type ThumbKey = (String, i32, i32); // path, box width, box height
static THUMB_CACHE: Mutex<Vec<(ThumbKey, Option<Vec<u8>>)>> = Mutex::new(Vec::new());
static THUMB_QUEUE: Mutex<Option<std::sync::mpsc::Sender<ThumbKey>>> = Mutex::new(None);
static THUMB_INFLIGHT: Mutex<Vec<ThumbKey>> = Mutex::new(Vec::new());
static POP_HWND: AtomicIsize = AtomicIsize::new(0); // for the worker's repaint
const THUMB_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
const THUMB_FAIL_KEEP: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);
const THUMB_CACHE_KEEP: usize = 48; // memory entries, oldest out first
const THUMB_MAX_PIXELS: i64 = 1_048_576; // a grid cell at any display scale, and no more

fn thumb_valid_box(w: i32, h: i32) -> bool {
    w > 0 && h > 0 && w <= 2048 && h <= 2048 && w as i64 * h as i64 <= THUMB_MAX_PIXELS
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

/// `r` shifted the shortest way clear of the bar's own rectangle (plus
/// `gap`): the work area alone does not keep the morph bar off the dock,
/// because the floating pill and auto-hide reserve no strip, so a bottom
/// morph bar expanded straight over the dock. No overlap, no move: a
/// compact corner pill beside the centred dock stays in its corner.
fn avoid_bar(r: (i32, i32, i32, i32), bar: (i32, i32, i32, i32), gap: i32) -> (i32, i32, i32, i32) {
    if r.0 >= bar.2 || r.2 <= bar.0 || r.1 >= bar.3 || r.3 <= bar.1 {
        return r;
    }
    let shifts = [(bar.0 - gap - r.2, 0), (bar.2 + gap - r.0, 0), (0, bar.1 - gap - r.3), (0, bar.3 + gap - r.1)];
    let (dx, dy) = *shifts.iter().min_by_key(|(x, y)| x.abs() + y.abs()).unwrap();
    (r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy)
}

/// The primary bar's resting rectangle, the one the morph bar must not cover.
unsafe fn bar_rect_now() -> (i32, i32, i32, i32) {
    if vert() {
        (bar_x(), 0, bar_x() + bar_h(), GetSystemMetrics(SM_CYSCREEN))
    } else if at_top() {
        (0, 0, GetSystemMetrics(SM_CXSCREEN), bar_h())
    } else {
        let (x, w) = bar_x_w();
        let grow = if wave_dock() { mac::grow_px() } else { 0 };
        (x, bar_top() - grow, x + w, bar_top() + bar_h())
    }
}

fn place(hwnd: HWND) {
    let c = pills::cfg();
    let r = dw::morph_rect(PROGRESS.get(), work_area(), c.morph_corner, (sc(196), sc(46)), sc(84), sc(12));
    let r = avoid_bar(r, unsafe { bar_rect_now() }, sc(8));
    // NOZORDER, not TOPMOST: the window is born topmost, and re-raising
    // it every animation frame put the morph bar over the island's live
    // activities (the island only re-tops on wake). Island wins ties.
    unsafe { SetWindowPos(hwnd, null_mut(), r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOACTIVATE | SWP_NOZORDER) };
    // corner region + accent follow size and look, only on a change:
    // the region is what stops the acrylic ghost rectangle at corners
    thread_local! { static SURFACE_KEY: Cell<(isize, i32, i32, i32, bool)> = const { Cell::new((0, 0, 0, 0, false)) } }
    let surf = pills::pill_surface();
    let key = (hwnd as isize, r.2 - r.0, r.3 - r.1, surf.rad, surf.outline.is_some());
    if SURFACE_KEY.with(|k| k.replace(key)) != key {
        unsafe { pills::apply_pill_surface(hwnd, r.2 - r.0, r.3 - r.1) };
    }
}

/// The bar moved (style/side/display): follow at once if the window
/// exists, instead of sitting over the dock until the next tick.
pub(crate) unsafe fn replace() {
    let hwnd = WIN.get() as HWND;
    if !hwnd.is_null() {
        place(hwnd);
    }
}

/// Called from the personalisation tick: window exists only while on.
pub(crate) unsafe fn sync() {
    let c = pills::cfg();
    let hwnd = WIN.get() as HWND;
    if !c.morph_on {
        if !hwnd.is_null() {
            close_pop();
            WIN.set(0);
            DestroyWindow(hwnd); // both timers die with the window
            PROGRESS.set(0.0);
            TARGET.set(0.0);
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
        place(hwnd); // applies the surface accent + corner region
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
        // 5 habit popover, 6 wallpapers popover, 7 music play/pause, 8 collapse,
        // 9 volume tile: the mixer flyout (outputs + one slider per app)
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
        Some((7, _)) => crate::quick::media(1), // play/pause, as the tile shows
        Some((8, _)) => set_target(hwnd, 0.0),
        Some((9, _)) => {
            close_pop();
            crate::fly::toggle(crate::fly::Kind::Mixer);
        }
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
    let progress = PROGRESS.get();
    // frosted body (solid cream under cartoon); glow tints the accent
    pills::paint_pill_surface(dc, cr);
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
        fill(dc, r, i18n::style::cartoon_tokens().map_or_else(|| mix(pal().bg, pal().text, 0.07), |t| t.paw_soft), sc(12));
        let cx = r.left + sc(22);
        let cy = (r.top + r.bottom) / 2;
        let label_x = r.left + sc(42);
        SelectObject(dc, f_small);
        match tile {
            Tile::Music => {
                let media = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone());
                // the session's real cover when it gave one (decoded and
                // cached by track in quick.rs); else the accent tile with
                // the play/pause glyph, vector — never fake artwork
                let side = (th - sc(12)).clamp(sc(20), sc(36));
                let art = RECT { left: r.left + sc(8), top: cy - side / 2, right: r.left + sc(8) + side, bottom: cy + side / 2 };
                fill(dc, art, mix(pal().bg, acc, 0.28), sc(8));
                let covered = media.as_ref().and_then(|m| m.cover.as_ref()).is_some_and(|c| crate::quick::draw_cover(dc, c, art, sc(8)));
                if !covered {
                    if media.as_ref().is_some_and(|m| m.playing) {
                        pills::seg(dc, cx - sc(4), cy - sc(7), cx - sc(4), cy + sc(7), acc, sc(3).max(2));
                        pills::seg(dc, cx + sc(4), cy - sc(7), cx + sc(4), cy + sc(7), acc, sc(3).max(2));
                    } else {
                        pills::seg(dc, cx - sc(5), cy - sc(7), cx - sc(5), cy + sc(7), acc, sc(2).max(2));
                        pills::seg(dc, cx - sc(5), cy - sc(7), cx + sc(7), cy, acc, sc(2).max(2));
                        pills::seg(dc, cx - sc(5), cy + sc(7), cx + sc(7), cy, acc, sc(2).max(2));
                    }
                } else if media.as_ref().is_some_and(|m| m.playing) {
                    // playing, over the cover's corner: two quiet bars
                    pills::seg(dc, art.right - sc(9), art.bottom - sc(11), art.right - sc(9), art.bottom - sc(4), pal().text, sc(2).max(2));
                    pills::seg(dc, art.right - sc(5), art.bottom - sc(11), art.right - sc(5), art.bottom - sc(4), pal().text, sc(2).max(2));
                }
                let title = media.map(|m| if m.title.is_empty() { m.artist } else { m.title }).unwrap_or_default();
                let title = if title.is_empty() {
                    t!("Тишина", "Nothing playing", ja: "再生なし", pt: "Nada a tocar", zh: "未在播放", cs: "Nic nehraje", es: "Nada sonando", de: "Nichts läuft", fr: "Rien en lecture", tr: "Çalan yok", tw: "未在播放", ko: "재생 중 아님").to_string()
                } else { title };
                SelectObject(dc, f_txt);
                text(dc, &title, RECT { left: art.right + sc(8), top: r.top + sc(4), right: r.right - sc(6), bottom: r.bottom - sc(4) }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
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
                hits.push((r.left, r.top, r.right, r.bottom, 9, 0)); // click: mixer flyout; wheel still steps the volume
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
        POP_HWND.store(0, Relaxed);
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
    POP_HWND.store(hwnd as isize, Relaxed);
    pills::apply_pill_surface(hwnd, w, hh);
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
        WM_DESTROY => {
            if POP.get().0 == hwnd as isize {
                POP.set((0, 0));
                POP_HWND.store(0, Relaxed);
            }
        }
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

/// Paint side: memory cache only. A miss queues the picture and draws
/// the placeholder; the worker repaints the popover when it lands.
unsafe fn thumb(dc: HDC, path: &str, r: RECT) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if !thumb_valid_box(w, h) {
        fill(dc, r, mix(pal().bg, pal().text, 0.10), sc(8));
        return;
    }
    let key: ThumbKey = (path.to_string(), w, h);
    let hit = THUMB_CACHE.lock().ok().and_then(|v| v.iter().find(|(k, _)| *k == key).map(|(_, px)| px.clone()));
    match hit {
        Some(Some(pixels)) => {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h; // top-down, the order the helper sends
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            StretchDIBits(dc, r.left, r.top, w, h, 0, 0, w, h, pixels.as_ptr() as *const _, &info, DIB_RGB_COLORS, SRCCOPY);
        }
        Some(None) => fill(dc, r, mix(pal().bg, pal().text, 0.10), sc(8)), // known bad: placeholder, no retry storm
        None => {
            thumb_request(key);
            fill(dc, r, mix(pal().bg, pal().text, 0.07), sc(8));
            // a quiet picture mark while it loads: sun + hills, vector
            let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            pills::disc(dc, cx - sc(8), cy - sc(6), sc(4), pal().dim, 255);
            pills::seg(dc, cx - sc(16), cy + sc(10), cx - sc(2), cy - sc(2), pal().dim, sc(2).max(2));
            pills::seg(dc, cx - sc(2), cy - sc(2), cx + sc(16), cy + sc(10), pal().dim, sc(2).max(2));
        }
    }
}

fn thumb_request(key: ThumbKey) {
    let fresh = THUMB_INFLIGHT.lock().is_ok_and(|mut v| {
        v.len() < 64 && !v.contains(&key) && {
            v.push(key.clone());
            true
        }
    });
    if !fresh {
        return;
    }
    let sent = THUMB_QUEUE.lock().ok().map(|mut q| {
        if q.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<ThumbKey>();
            // Builder, not spawn: a refused thread costs a placeholder
            if std::thread::Builder::new().name("morph-thumb".into()).spawn(move || thumb_worker(rx)).is_ok() {
                *q = Some(tx);
            }
        }
        let ok = q.as_ref().is_some_and(|tx| tx.send(key.clone()).is_ok());
        if !ok {
            *q = None; // a dead worker is started again by the next request
        }
        ok
    });
    if sent != Some(true) {
        thumb_forget(&key);
        thumb_store(key, None);
    }
}

fn thumb_forget(key: &ThumbKey) {
    if let Ok(mut v) = THUMB_INFLIGHT.lock() {
        v.retain(|k| k != key);
    }
}

fn thumb_store(key: ThumbKey, pixels: Option<Vec<u8>>) {
    if let Ok(mut v) = THUMB_CACHE.lock() {
        v.retain(|(k, _)| *k != key);
        v.push((key, pixels));
        while v.len() > THUMB_CACHE_KEEP {
            v.remove(0);
        }
    }
    let pop = POP_HWND.load(Relaxed) as HWND;
    if !pop.is_null() {
        unsafe { InvalidateRect(pop, null(), 0) };
    }
}

fn thumb_worker(rx: std::sync::mpsc::Receiver<ThumbKey>) {
    let mut helper = ThumbHelper::default();
    while let Ok(key) = rx.recv() {
        let pixels = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| thumb_make(&mut helper, &key))).unwrap_or(None);
        thumb_forget(&key);
        thumb_store(key, pixels);
    }
}

/// One picture: the shared disk cache first (the same folder and format
/// Settings' helper writes, so the two programs share thumbnails), the
/// helper when it has none, a failure mark when the helper cannot.
fn thumb_make(helper: &mut ThumbHelper, key: &ThumbKey) -> Option<Vec<u8>> {
    let (path, w, h) = (std::path::Path::new(&key.0), key.1, key.2);
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let stem = thumb_cache_dir()?.join(thumb_stem(path, meta.len(), stamp, w, h));
    if let Some(pixels) = thumb_read_cache(&stem.with_extension("bgra"), w, h) {
        return Some(pixels);
    }
    let fail = stem.with_extension("fail");
    if std::fs::metadata(&fail).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < THUMB_FAIL_KEEP)) {
        return None;
    }
    match helper.ask(path, w, h) {
        Some(pixels) => {
            thumb_write_cache(&stem.with_extension("bgra"), w, h, &pixels);
            let _ = std::fs::remove_file(&fail);
            Some(pixels)
        }
        None => {
            if let Some(dir) = fail.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&fail, b"");
            None
        }
    }
}

fn thumb_cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"WinRust\thumb-cache")).or_else(|| Some(std::env::temp_dir().join("WinRust-thumb-cache")))
}

/// The cache name of one file at one size — byte-identical to Settings'
/// stem, so a thumbnail either program made serves both.
fn thumb_stem(path: &std::path::Path, len: u64, stamp: u128, w: i32, h: i32) -> String {
    let text = format!("{}|{len}|{stamp}|{w}x{h}", path.to_string_lossy().to_lowercase());
    let hash = |seed: u64| {
        let mut x = seed;
        for &b in text.as_bytes() {
            x = (x ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        x ^ x >> 29
    };
    format!("{:016x}{:016x}", hash(0xcbf2_9ce4_8422_2325), hash(0x8422_2325_cbf2_9ce4))
}

fn thumb_read_cache(file: &std::path::Path, w: i32, h: i32) -> Option<Vec<u8>> {
    use std::io::Read;
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut data = Vec::with_capacity(12 + want);
    std::fs::File::open(file).ok()?.take((12 + want + 1) as u64).read_to_end(&mut data).ok()?;
    thumb_parse_cache(&data, w, h)
}

fn thumb_parse_cache(data: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if data.len() != 12 + want || &data[..4] != b"WRTH" {
        return None;
    }
    let side = |at: usize| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    (side(4) == w && side(8) == h).then(|| data[12..].to_vec())
}

fn thumb_write_cache(file: &std::path::Path, w: i32, h: i32, pixels: &[u8]) {
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let mut data = Vec::with_capacity(12 + pixels.len());
    data.extend_from_slice(b"WRTH");
    data.extend_from_slice(&w.to_le_bytes());
    data.extend_from_slice(&h.to_le_bytes());
    data.extend_from_slice(pixels);
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn thumb_write_frame(out: &mut impl std::io::Write, payload: &[u8]) -> std::io::Result<()> {
    out.write_all(&(payload.len() as u32).to_le_bytes())?;
    out.write_all(payload)?;
    out.flush()
}

fn thumb_read_frame(inp: &mut impl std::io::Read, cap: usize) -> Option<Vec<u8>> {
    let mut head = [0u8; 4];
    inp.read_exact(&mut head).ok()?;
    let len = u32::from_le_bytes(head) as usize;
    if len > cap {
        return None;
    }
    let mut payload = vec![0u8; len];
    inp.read_exact(&mut payload).ok()?;
    Some(payload)
}

/// A helper answer: one status byte, then exactly the box of pixels.
fn thumb_parse_answer(frame: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    match frame.split_first() {
        Some((0, pixels)) if pixels.len() == want => Some(pixels.to_vec()),
        _ => None,
    }
}

/// The helper copy of this exe, started on first use and again after a
/// hang or a crash. Only the worker thread touches it.
#[derive(Default)]
struct ThumbHelper {
    child: Option<std::process::Child>,
    answers: Option<std::sync::mpsc::Receiver<Option<Vec<u8>>>>,
}

impl ThumbHelper {
    fn ask(&mut self, path: &std::path::Path, w: i32, h: i32) -> Option<Vec<u8>> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let mut payload = Vec::with_capacity(8 + wide.len() * 2);
        payload.extend_from_slice(&w.to_le_bytes());
        payload.extend_from_slice(&h.to_le_bytes());
        for unit in wide {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        // a dead pipe is tried once more on a fresh helper; a timeout
        // (this file hangs the decoder) is not
        for attempt in 0..2 {
            if self.child.as_mut().is_some_and(|c| c.try_wait().is_ok_and(|done| done.is_some())) {
                self.stop();
            }
            if self.child.is_none() && !self.start() {
                return None;
            }
            let sent = self.child.as_mut().and_then(|c| c.stdin.as_mut()).is_some_and(|stdin| thumb_write_frame(stdin, &payload).is_ok());
            let answer = if sent { self.answers.as_ref().map(|rx| rx.recv_timeout(THUMB_TIMEOUT)) } else { None };
            match answer {
                Some(Ok(Some(frame))) => return thumb_parse_answer(&frame, w, h),
                Some(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => {
                    self.stop();
                    return None;
                }
                _ if attempt == 0 => self.stop(),
                _ => {
                    self.stop();
                    return None;
                }
            }
        }
        None
    }

    fn start(&mut self) -> bool {
        let Ok(exe) = std::env::current_exe() else { return false };
        let child = Command::new(exe)
            .arg("--thumb")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .creation_flags(NO_WINDOW)
            .spawn();
        let Ok(mut child) = child else { return false };
        let Some(mut out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::Builder::new().name("morph-thumb-reader".into()).spawn(move || loop {
            let frame = thumb_read_frame(&mut out, THUMB_MAX_PIXELS as usize * 4 + 1);
            let last = frame.is_none();
            if tx.send(frame).is_err() || last {
                return;
            }
        });
        if reader.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        self.answers = Some(rx);
        self.child = Some(child);
        true
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.answers = None;
    }
}

/// The helper itself (`topbar --thumb`): reads "box + path" frames from
/// stdin and answers each with the pixels or a failure byte, the same
/// protocol as `rust-settings --thumb`. GDI+ runs here, in this process,
/// and nowhere near the bar. Pictures only: a wallpaper grid cell has no
/// use for a video frame, and refusing it keeps the shell thumbnail
/// handler out of the bar's helper entirely.
pub(crate) fn run_thumb_helper() {
    let gdiplus = unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        windows_sys::Win32::Graphics::GdiPlus::GdiplusStartup(&mut token, &input, null_mut()) == 0
    };
    let (mut inp, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    while let Some(frame) = thumb_read_frame(&mut inp, 64 * 1024) {
        let answer = thumb_decode(&frame, gdiplus).map_or_else(|| vec![1], |mut pixels| {
            let mut framed = vec![0];
            framed.append(&mut pixels);
            framed
        });
        if thumb_write_frame(&mut out, &answer).is_err() {
            return;
        }
    }
}

/// One request frame to pixels: the picture cropped to fill the box.
fn thumb_decode(frame: &[u8], gdiplus: bool) -> Option<Vec<u8>> {
    if !gdiplus || frame.len() < 9 || frame.len() & 1 == 1 {
        return None;
    }
    let side = |at: usize| i32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
    let (w, h) = (side(0), side(4));
    if !thumb_valid_box(w, h) {
        return None;
    }
    use std::os::windows::ffi::OsStringExt;
    let wide_path: Vec<u16> = frame[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let path = PathBuf::from(std::ffi::OsString::from_wide(&wide_path));
    unsafe {
        use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectRectI, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipSetInterpolationMode, GpGraphics, GpImage, InterpolationModeHighQualityBicubic, UnitPixel};
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            if !screen.is_null() {
                ReleaseDC(null_mut(), screen);
            }
            return None;
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(mem);
            return None;
        }
        let old = SelectObject(mem, bmp);
        if old.is_null() || old as isize == -1 {
            DeleteObject(bmp as _);
            DeleteDC(mem);
            return None;
        }
        FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, GetSysColorBrush(COLOR_DESKTOP));
        let (mut img, mut g): (*mut GpImage, *mut GpGraphics) = (null_mut(), null_mut());
        let mut drawn = false;
        if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) == 0 && !img.is_null() {
            let (mut iw, mut ih) = (0u32, 0u32);
            GdipGetImageWidth(img, &mut iw);
            GdipGetImageHeight(img, &mut ih);
            // a decompression bomb is refused by its header size, before
            // GDI+ is asked to draw (and so decode) all of it
            let sane = iw > 0 && ih > 0 && iw <= 32768 && ih <= 32768 && (iw as u64) * (ih as u64) <= 67_108_864;
            if sane && GdipCreateFromHDC(mem, &mut g) == 0 && !g.is_null() {
                let (x, y, cw, ch) = winrust_common::live_wallpaper::fill_crop(iw as i32, ih as i32, w, h);
                let (cw, ch) = (cw.clamp(1, iw as i32 - x), ch.clamp(1, ih as i32 - y));
                GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                drawn = GdipDrawImageRectRectI(g, img, 0, 0, w, h, x, y, cw, ch, UnitPixel, null(), 0, null_mut()) == 0;
                GdipDeleteGraphics(g);
            }
            GdipDisposeImage(img);
        }
        let pixels = drawn.then(|| {
            let mut pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
            pixels
        });
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        pixels
    }
}

unsafe fn paint_pop(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let c = pills::cfg();
    pills::paint_pill_surface(dc, cr);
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

#[cfg(test)]
mod thumb_tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_stop_at_the_cap() {
        let mut wire = Vec::new();
        thumb_write_frame(&mut wire, b"hello").unwrap();
        thumb_write_frame(&mut wire, b"").unwrap();
        let mut read = &wire[..];
        assert_eq!(thumb_read_frame(&mut read, 16).unwrap(), b"hello");
        assert_eq!(thumb_read_frame(&mut read, 16).unwrap(), b"");
        assert!(thumb_read_frame(&mut &wire[..], 4).is_none());
        assert!(thumb_read_frame(&mut &wire[..3], 16).is_none());
    }

    #[test]
    fn cache_names_and_files_match_the_settings_helper() {
        // the stem Settings computes for the same file: shared cache, one name
        let a = thumb_stem(std::path::Path::new(r"C:\Wallpapers\Rain.jpg"), 10, 5, 128, 72);
        assert_eq!(a, thumb_stem(std::path::Path::new(r"c:\wallpapers\rain.jpg"), 10, 5, 128, 72));
        assert_ne!(a, thumb_stem(std::path::Path::new(r"C:\Wallpapers\Rain.jpg"), 11, 5, 128, 72));
        assert_ne!(a, thumb_stem(std::path::Path::new(r"C:\Wallpapers\Rain.jpg"), 10, 5, 64, 36));
        let mut data = b"WRTH".to_vec();
        data.extend_from_slice(&2i32.to_le_bytes());
        data.extend_from_slice(&1i32.to_le_bytes());
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(thumb_parse_cache(&data, 2, 1).unwrap(), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(thumb_parse_cache(&data, 1, 2).is_none());
        assert!(thumb_parse_cache(b"nope", 2, 1).is_none());
    }

    #[test]
    fn morph_never_covers_the_dock() {
        let dock = (384, 1024, 1536, 1072); // centred pill, no reserved strip
        assert_eq!(avoid_bar((12, 984, 1908, 1068), dock, 8), (12, 932, 1908, 1016));
        assert_eq!(avoid_bar((1712, 1022, 1908, 1068), dock, 8), (1712, 1022, 1908, 1068));
        assert_eq!(avoid_bar((1400, 1022, 1596, 1068), dock, 8), (1400, 970, 1596, 1016));
        assert_eq!(avoid_bar((12, 12, 1908, 96), (0, 0, 1920, 48), 8), (12, 56, 1908, 140));
        assert_eq!(avoid_bar((12, 984, 208, 1030), (0, 0, 60, 1080), 8), (68, 984, 264, 1030));
    }

    #[test]
    fn boxes_and_answers_are_bounded() {
        assert!(thumb_valid_box(128, 72));
        assert!(!thumb_valid_box(0, 72));
        assert!(!thumb_valid_box(2049, 72));
        assert!(!thumb_valid_box(2048, 2048));
        assert_eq!(thumb_parse_answer(&[0, 9, 8, 7, 6], 1, 1).unwrap(), [9, 8, 7, 6]);
        assert!(thumb_parse_answer(&[1], 1, 1).is_none());
        assert!(thumb_parse_answer(&[0, 9, 8], 1, 1).is_none());
        // a malformed request frame decodes to nothing, never a panic
        assert!(thumb_decode(&[1, 2, 3], true).is_none());
        assert!(thumb_decode(&[], false).is_none());
    }
}
