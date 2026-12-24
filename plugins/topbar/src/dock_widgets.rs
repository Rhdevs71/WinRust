//! Dock widgets beside the icons: a countdown pill with a progress ring,
//! a habit check-in with streak and week dots, and a glow that follows
//! the wallpaper's dominant colour. Opt-in through the `dock-*` keys in
//! personal.txt; off means nothing is painted, sampled or timed. The
//! brain is pure in `winrust_common::dock_widgets`; this is paint + clicks.

use super::*;
use winrust_common::dock_widgets::{self as dw, DockWidgets, GlowStyle, Habit};

thread_local! {
    static CFG: RefCell<Option<(Option<(std::time::SystemTime, u64)>, DockWidgets, u64)>> = const { RefCell::new(None) }; // stamp, cfg, checked-at ms
    // pill rects per bar window (primary + second bars), client coords
    static RECTS: RefCell<Vec<(isize, [(i32, i32, i32, i32); 2])>> = const { RefCell::new(Vec::new()) };
    static POPUP: Cell<(isize, u8)> = const { Cell::new((0, 0)) }; // hwnd, kind 1=countdown 2=habit
    static POPUP_ROWS: RefCell<Vec<(i32, i32, i32, i32)>> = const { RefCell::new(Vec::new()) };
    static GLOW: Cell<(u32, u64)> = const { Cell::new((0, 0)) }; // damped colour, last step ms
    static CELEBRATE_UNTIL: Cell<u64> = const { Cell::new(0) };
}

fn stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())))
}

pub(crate) fn cfg() -> DockWidgets {
    // layout asks for the pills' width every frame: serve the cache for
    // 250 ms instead of stat-ing personal.txt per layout (pet_roam does
    // the same), the stamp still catches edits after that
    let now = crate::quick::wall_ms();
    if let Some(c) = CFG.with_borrow(|slot| slot.as_ref().filter(|(_, _, at)| now.saturating_sub(*at) < 250).map(|(_, c, _)| c.clone())) {
        return c;
    }
    let path = winrust_common::style::data_file("personal.txt");
    let now_stamp = path.as_ref().and_then(|p| stamp(p));
    CFG.with_borrow_mut(|slot| {
        if let Some((was, cfg, at)) = slot.as_mut() {
            *at = now;
            if *was == now_stamp {
                return cfg.clone();
            }
        }
        let text = path.as_ref().map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
        let cfg = DockWidgets::from_personal_text(&text);
        *slot = Some((now_stamp, cfg.clone(), now));
        cfg
    })
}

/// Local today as (days since epoch, seconds into the day, hour).
pub(crate) fn today() -> (i64, u32, u32) {
    unsafe {
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        let days = dw::days_from_civil(t.wYear as i64, t.wMonth as u32, t.wDay as u32);
        (days, t.wHour as u32 * 3600 + t.wMinute as u32 * 60 + t.wSecond as u32, t.wHour as u32)
    }
}

pub(crate) fn habits(cfg: &DockWidgets) -> Vec<Habit> {
    let text = std::fs::read_to_string(appdata_file("topbar-dock-habits.txt")).unwrap_or_default();
    dw::habits_from_text(&text, &cfg.habit_names)
}

pub(crate) fn save_habits(habits: &[Habit]) {
    let path = appdata_file("topbar-dock-habits.txt");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, dw::habits_to_text(habits));
}

/// Width a bar reserves for the pills, 0 while off or not for this display.
pub(crate) fn dock_widgets_width(primary: bool) -> i32 {
    let c = cfg();
    if !c.display.shows_on(primary) {
        return 0;
    }
    // exactly what paint_dock_widgets draws: pills of pill_w with one
    // gap between them, no slack the layout then has to guess about
    let n = c.countdown().is_some() as i32 + c.habit_name().is_some() as i32;
    if n == 0 { 0 } else { n * pill_w(&c) + (n - 1) * sc(6) }
}

fn pill_w(c: &DockWidgets) -> i32 {
    sc(c.pill_size.width())
}

fn argb(c: u32, a: u8) -> u32 {
    ((a as u32) << 24) | (c & 0x00ff_ffff)
}

pub(crate) unsafe fn disc(dc: HDC, cx: i32, cy: i32, r: i32, c: u32, a: u8) {
    if r <= 0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut br: *mut GpSolidFill = null_mut();
    if GdipCreateSolidFill(argb(c, a), &mut br) == 0 && !br.is_null() {
        GdipFillEllipse(g, br as *mut GpBrush, (cx - r) as f32, (cy - r) as f32, (r * 2) as f32, (r * 2) as f32);
        GdipDeleteBrush(br as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
}

pub(crate) unsafe fn arc(dc: HDC, cx: i32, cy: i32, r: i32, from: f32, sweep: f32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if r <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c, 255), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawArc(g, pen, (cx - r) as f32, (cy - r) as f32, (r * 2) as f32, (r * 2) as f32, from, sweep);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

pub(crate) unsafe fn seg(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c, 255), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawLine(g, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

/// The glow colour this frame: sampled only while the glow is on, cached
/// by wallpaper stamp in personal_ui, damped toward the new colour.
pub(crate) fn glow_color(cfg: &DockWidgets, now: u64) -> Option<u32> {
    if !cfg.glow_on {
        return None;
    }
    let target = personal_ui::wallpaper_dominant()?;
    let (cur, last) = GLOW.get();
    let dt = if last == 0 { 1.0 } else { (now.saturating_sub(last)) as f32 / 1000.0 };
    let next = if cur == 0 { target } else { dw::damp_color(cur, target, dt.min(1.0), 0.35) };
    GLOW.set((next, now));
    Some(next)
}

/// The one surface rule for the morph bar, its popover and the dock-pill
/// popup. Cartoon is solid cream with its outline and no DWM accent,
/// whatever glass a template left; a square style stays square with no
/// accent; every other style gets the frosted body over a minimum-tint
/// acrylic. The window region is cut to the painted radius in
/// `apply_pill_surface`: without it the acrylic filled the whole
/// rectangular window and the rounded corners showed a ghost rectangle.
pub(crate) struct PillSurface {
    pub fill: u32,
    pub outline: Option<u32>,
    pub rad: i32,
}

/// Dock pill body: solid cartoon cream under an animal theme, the
/// lifted theme surface otherwise. Glow tinting still applies on top
/// only when the user switched glow on.
pub(crate) fn pill_body() -> u32 {
    i18n::style::cartoon_tokens().map_or_else(|| mix(pal().bg, pal().text, 0.07), |t| t.surface)
}

pub(crate) fn pill_surface() -> PillSurface {
    if let Some(t) = i18n::style::cartoon_tokens() {
        return PillSurface { fill: t.surface, outline: Some(t.outline), rad: sc(t.radius) };
    }
    let tokens = i18n::style::glass_tokens();
    let rad = if style().square() { 0 } else { sc(tokens.radius_large as i32).max(sc(12)) };
    PillSurface { fill: mix(pal().bg, pal().text, 0.05), outline: None, rad }
}

/// Applies the accent + corner region for a pill surface window of
/// `w` x `h`. Called on creation and whenever the window is resized or
/// the look may have changed (morph sync), never per paint.
pub(crate) unsafe fn apply_pill_surface(hwnd: HWND, w: i32, h: i32) {
    let s = pill_surface();
    if s.outline.is_some() || style().square() {
        i18n::style::set_glass(hwnd, 0, None); // cartoon/square: no acrylic leaking across styles
    } else {
        let tokens = i18n::style::glass_tokens();
        i18n::style::set_glass(hwnd, pal().bg, Some(tokens.blur_alpha));
    }
    if s.rad > 0 && w > 0 && h > 0 {
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, s.rad * 2, s.rad * 2), 1);
    } else {
        SetWindowRgn(hwnd, null_mut(), 1);
    }
}

/// Paints the pill surface body: one outline rim under the fill for
/// cartoon, the flat frosted fill otherwise. No second edge.
pub(crate) unsafe fn paint_pill_surface(dc: HDC, cr: RECT) {
    let s = pill_surface();
    match s.outline {
        Some(outline) => {
            fill(dc, cr, outline, s.rad);
            let d = sc(2).max(1);
            fill(dc, RECT { left: cr.left + d, top: cr.top + d, right: cr.right - d, bottom: cr.bottom - d }, s.fill, (s.rad - d).max(0));
        }
        None => fill(dc, cr, s.fill, s.rad),
    }
}

/// Paints the glow behind/around `r` (the pills' area, or the whole bar
/// edge for Edge style) and the pills themselves inside `r`.
pub(crate) unsafe fn paint_dock_widgets(hwnd: HWND, primary: bool, dc: HDC, r: RECT, now: u64) {
    if !cfg().display.shows_on(primary) {
        return;
    }
    let c = cfg();
    let tokens = i18n::style::glass_tokens();
    let rad = sc(tokens.radius as i32).max(sc(8));
    let (today, secs, hour) = today();
    let glow = glow_color(&c, now);
    if let Some(col) = glow {
        let strength = c.glow_intensity as f32 / 100.0;
        match c.glow_style {
            GlowStyle::Halo => {
                // soft layered halo behind the pills
                for (grow, a) in [(sc(10), 26.0), (sc(6), 44.0), (sc(3), 70.0)] {
                    let hr = RECT { left: r.left - grow, top: r.top - grow / 2, right: r.right + grow, bottom: r.bottom + grow / 2 };
                    disc(dc, (hr.left + hr.right) / 2, (hr.top + hr.bottom) / 2, (hr.right - hr.left) / 2, col, (a * strength) as u8);
                }
            }
            GlowStyle::Edge => {
                let a = (200.0 * strength) as u8;
                let y = r.bottom - sc(2);
                for (dy, alpha) in [(0, a), (-sc(2), a / 2), (-sc(4), a / 4)] {
                    seg(dc, r.left + sc(4), y + dy, r.right - sc(4), y + dy, col, sc(2).max(1));
                    let _ = alpha;
                }
            }
            GlowStyle::Pill => {} // tinted pill fill below
        }
    }
    let pill_bg = |base: u32| match (glow, c.glow_style) {
        (Some(col), GlowStyle::Pill) => mix(base, col, 0.18 + 0.30 * (c.glow_intensity as f32 / 100.0)),
        _ => base,
    };
    let mut rects = [(0, 0, 0, 0); 2];
    let mut x = r.left;
    // countdown pill: ring + label + time left; reached = celebration
    if let Some(cd) = c.countdown() {
        let pr = RECT { left: x, top: r.top, right: x + pill_w(&c), bottom: r.bottom };
        rects[0] = (pr.left, pr.top, pr.right, pr.bottom);
        fill(dc, pr, pill_bg(pill_body()), rad);
        let (days, hours) = cd.left(today, secs);
        let reached = cd.reached(today);
        let cx = pr.left + sc(20);
        let cy = (pr.top + pr.bottom) / 2;
        let rr = sc(11);
        arc(dc, cx, cy, rr, 0.0, 360.0, mix(pal().bg, pal().dim, 0.45), sc(3).max(2));
        let acc = glow.unwrap_or(pal().accent);
        arc(dc, cx, cy, rr, -90.0, 360.0 * cd.progress(today), acc, sc(3).max(2));
        if reached {
            // a little starburst, vector only, while the day is celebrated
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4 + (now as f32 / 600.0);
                seg(dc, cx + (ang.cos() * sc(4) as f32) as i32, cy + (ang.sin() * sc(4) as f32) as i32,
                    cx + (ang.cos() * sc(9) as f32) as i32, cy + (ang.sin() * sc(9) as f32) as i32, acc, sc(2).max(1));
            }
        }
        let main = if reached {
            t!("Сегодня!", "Today!", ja: "今日！", pt: "Hoje!", zh: "就是今天！", cs: "Dnes!", es: "¡Hoy!", de: "Heute!", fr: "Aujourd'hui !", tr: "Bugün!", tw: "就是今天！", ko: "오늘!").to_string()
        } else if days == 0 {
            tf!("{} ч", "{} h left", ja: "あと{}時間", pt: "faltam {} h", zh: "还剩{}小时", cs: "zbývá {} h", es: "quedan {} h", de: "noch {} Std.", fr: "plus que {} h", tr: "{} sa kaldı", tw: "還剩{}小時", ko: "{}시간 남음", hours)
        } else {
            tf!("{} дн.", "{} days left", ja: "あと{}日", pt: "faltam {} dias", zh: "还剩{}天", cs: "zbývá {} dní", es: "quedan {} días", de: "noch {} Tage", fr: "plus que {} jours", tr: "{} gün kaldı", tw: "還剩{}天", ko: "{}일 남음", days)
        };
        let tx = pr.left + sc(38);
        text(dc, &cd.label, RECT { left: tx, top: pr.top + sc(3), right: pr.right - sc(6), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
        text(dc, &main, RECT { left: tx, top: cy - sc(1), right: pr.right - sc(6), bottom: pr.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
        x = pr.right + sc(6);
    }
    // habit pill: check ring, name, streak flame-less dots for the week
    if let Some(name) = c.habit_name() {
        let pr = RECT { left: x, top: r.top, right: x + pill_w(&c), bottom: r.bottom };
        rects[1] = (pr.left, pr.top, pr.right, pr.bottom);
        fill(dc, pr, pill_bg(pill_body()), rad);
        let all = habits(&c);
        let h = all.get(c.habit_sel).cloned().unwrap_or(Habit { name: name.to_string(), done: Default::default() });
        let done = h.checked_today(today);
        let cx = pr.left + sc(18);
        let cy = (pr.top + pr.bottom) / 2;
        let acc = glow.unwrap_or(pal().accent);
        if done {
            disc(dc, cx, cy, sc(10), acc, 255);
            seg(dc, cx - sc(5), cy, cx - sc(1), cy + sc(4), pal().bg, sc(2).max(2));
            seg(dc, cx - sc(1), cy + sc(4), cx + sc(6), cy - sc(4), pal().bg, sc(2).max(2));
        } else {
            arc(dc, cx, cy, sc(10), 0.0, 360.0, if h.due(today, hour) { acc } else { mix(pal().bg, pal().dim, 0.5) }, sc(2).max(2));
        }
        let tx = pr.left + sc(34);
        text(dc, name, RECT { left: tx, top: pr.top + sc(3), right: pr.right - sc(6), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
        // week dots + streak, one quiet line
        let week = h.week(today);
        for (i, on) in week.iter().enumerate() {
            let dx = tx + sc(4) + i as i32 * sc(9);
            let dy = cy + sc(7);
            if *on {
                disc(dc, dx, dy, sc(3), acc, 255);
            } else {
                arc(dc, dx, dy, sc(3), 0.0, 360.0, mix(pal().bg, pal().dim, 0.5), 1);
            }
        }
        let streak = h.streak(today);
        if streak > 0 {
            let s = tf!("{} дн.", "{} day streak", ja: "{}日連続", pt: "{} dias seguidos", zh: "连续{}天", cs: "{} dní v řadě", es: "{} días seguidos", de: "{} Tage am Stück", fr: "{} jours de suite", tr: "{} günlük seri", tw: "連續{}天", ko: "{}일 연속", streak);
            text(dc, &s, RECT { left: tx + sc(66), top: cy - sc(1), right: pr.right - sc(4), bottom: pr.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
        } else if h.due(today, hour) {
            let s = t!("Сегодня ещё нет", "Not yet today", ja: "今日はまだ", pt: "Ainda não hoje", zh: "今天还没", cs: "Dnes ještě ne", es: "Aún no hoy", de: "Heute noch nicht", fr: "Pas encore aujourd'hui", tr: "Bugün henüz yok", tw: "今天還沒", ko: "오늘은 아직");
            text(dc, s, RECT { left: tx + sc(66), top: cy - sc(1), right: pr.right - sc(4), bottom: pr.bottom - sc(2) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
        }
    }
    RECTS.with_borrow_mut(|v| {
        v.retain(|(h, _)| *h != hwnd as isize && *h != 0);
        v.push((hwnd as isize, rects));
    });
    let _ = CELEBRATE_UNTIL.get();
}

/// The same pills stacked on a vertical (left/right) bar: ring on top,
/// name and value under it, just above the tray segment. `r` is the
/// free length between the app buttons and the tray; when the stack
/// does not fit it, nothing paints and the click rects clear, so the
/// pills never cover a button. Glow follows the same three styles,
/// turned with the bar (halo behind, edge line along the inner edge,
/// pill tint). Clicks land in the same rects the horizontal pills use.
pub(crate) unsafe fn paint_dock_widgets_vert(hwnd: HWND, dc: HDC, r: RECT, now: u64) {
    let c = cfg();
    let count = c.countdown().is_some() as usize + c.habit_name().is_some() as usize;
    // step the pill height down (preferred size first, then smaller)
    // before hiding: a short free length shrinks the pills instead of
    // dropping them and their click rects without a trace
    let candidates: Vec<i32> = dw::PillSize::ALL.iter().rev()
        .filter(|s| s.vertical_height() <= c.pill_size.vertical_height())
        .map(|s| sc(s.vertical_height())).collect();
    let fitted = dw::fitted_vertical_pill_height(r.bottom - r.top, count, sc(6), &candidates);
    let rects = match (c.display.shows_on(true), fitted) {
        (true, Some(pill_h)) => dw::vertical_pill_rects((r.left, r.top, r.right, r.bottom), count, pill_h, sc(6)),
        _ => Vec::new(),
    };
    if rects.is_empty() {
        RECTS.with_borrow_mut(|v| v.retain(|(h, _)| *h != hwnd as isize));
        return;
    }
    let tokens = i18n::style::glass_tokens();
    let rad = sc(tokens.radius as i32).max(sc(8));
    let (today, secs, hour) = today();
    let glow = glow_color(&c, now);
    let acc = glow.unwrap_or(pal().accent);
    if let Some(col) = glow {
        let strength = c.glow_intensity as f32 / 100.0;
        match c.glow_style {
            GlowStyle::Halo => {
                for (grow, a) in [(sc(10), 26.0), (sc(6), 44.0), (sc(3), 70.0)] {
                    disc(dc, (r.left + r.right) / 2, (rects[0].1 + rects[rects.len() - 1].3) / 2,
                        (rects[rects.len() - 1].3 - rects[0].1) / 2 + grow, col, (a * strength) as u8);
                }
            }
            GlowStyle::Edge => {
                // along the edge facing the screen's middle
                let left_bar = i18n::style::side() == i18n::style::Side::Left;
                let x = if left_bar { r.right - sc(2) } else { r.left + sc(2) };
                for (dx, alpha) in [(0, 200.0), (sc(2), 100.0), (sc(4), 50.0)] {
                    let xx = if left_bar { x - dx } else { x + dx };
                    seg(dc, xx, rects[0].1 + sc(4), xx, rects[rects.len() - 1].3 - sc(4), col, sc(2).max(1));
                    let _ = alpha;
                }
            }
            GlowStyle::Pill => {} // tinted pill fill below
        }
    }
    let pill_bg = |base: u32| match (glow, c.glow_style) {
        (Some(col), GlowStyle::Pill) => mix(base, col, 0.18 + 0.30 * (c.glow_intensity as f32 / 100.0)),
        _ => base,
    };
    let [f_txt, f_small, _, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_small);
    let mut out = [(0, 0, 0, 0); 2];
    let mut slot = 0usize;
    if let Some(cd) = c.countdown() {
        let (x1, y1, x2, y2) = rects[slot];
        slot += 1;
        out[0] = (x1, y1, x2, y2);
        let pr = RECT { left: x1, top: y1, right: x2, bottom: y2 };
        fill(dc, pr, pill_bg(pill_body()), rad);
        let cx = (x1 + x2) / 2;
        let cy = y1 + sc(16);
        let rr = sc(10);
        arc(dc, cx, cy, rr, 0.0, 360.0, mix(pal().bg, pal().dim, 0.45), sc(3).max(2));
        arc(dc, cx, cy, rr, -90.0, 360.0 * cd.progress(today), acc, sc(3).max(2));
        let (days, hours) = cd.left(today, secs);
        let reached = cd.reached(today);
        if reached {
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4 + (now as f32 / 600.0);
                seg(dc, cx + (ang.cos() * sc(4) as f32) as i32, cy + (ang.sin() * sc(4) as f32) as i32,
                    cx + (ang.cos() * sc(8) as f32) as i32, cy + (ang.sin() * sc(8) as f32) as i32, acc, sc(2).max(1));
            }
        }
        let main = if reached {
            t!("Сегодня!", "Today!", ja: "今日！", pt: "Hoje!", zh: "就是今天！", cs: "Dnes!", es: "¡Hoy!", de: "Heute!", fr: "Aujourd'hui !", tr: "Bugün!", tw: "就是今天！", ko: "오늘!").to_string()
        } else if days == 0 {
            tf!("{} ч", "{} h left", ja: "あと{}時間", pt: "faltam {} h", zh: "还剩{}小时", cs: "zbývá {} h", es: "quedan {} h", de: "noch {} Std.", fr: "plus que {} h", tr: "{} sa kaldı", tw: "還剩{}小時", ko: "{}시간 남음", hours)
        } else {
            tf!("{} дн.", "{} days left", ja: "あと{}日", pt: "faltam {} dias", zh: "还剩{}天", cs: "zbývá {} dní", es: "quedan {} días", de: "noch {} Tage", fr: "plus que {} jours", tr: "{} gün kaldı", tw: "還剩{}天", ko: "{}일 남음", days)
        };
        SelectObject(dc, f_txt);
        text(dc, &cd.label, RECT { left: x1 + sc(2), top: y1 + sc(28), right: x2 - sc(2), bottom: y1 + sc(44) }, pal().text, DT_CENTER | DT_END_ELLIPSIS);
        SelectObject(dc, f_small);
        text(dc, &main, RECT { left: x1 + sc(2), top: y2 - sc(18), right: x2 - sc(2), bottom: y2 - sc(2) }, pal().dim, DT_CENTER | DT_END_ELLIPSIS);
    }
    if let Some(name) = c.habit_name() {
        let (x1, y1, x2, y2) = rects[slot];
        out[1] = (x1, y1, x2, y2);
        let pr = RECT { left: x1, top: y1, right: x2, bottom: y2 };
        fill(dc, pr, pill_bg(pill_body()), rad);
        let all = habits(&c);
        let h = all.get(c.habit_sel).cloned().unwrap_or(Habit { name: name.to_string(), done: Default::default() });
        let done = h.checked_today(today);
        let cx = (x1 + x2) / 2;
        let cy = y1 + sc(16);
        if done {
            disc(dc, cx, cy, sc(10), acc, 255);
            seg(dc, cx - sc(5), cy, cx - sc(1), cy + sc(4), pal().bg, sc(2).max(2));
            seg(dc, cx - sc(1), cy + sc(4), cx + sc(6), cy - sc(4), pal().bg, sc(2).max(2));
        } else {
            arc(dc, cx, cy, sc(10), 0.0, 360.0, if h.due(today, hour) { acc } else { mix(pal().bg, pal().dim, 0.5) }, sc(2).max(2));
        }
        SelectObject(dc, f_txt);
        text(dc, name, RECT { left: x1 + sc(2), top: y1 + sc(28), right: x2 - sc(2), bottom: y1 + sc(44) }, pal().text, DT_CENTER | DT_END_ELLIPSIS);
        // week dots centred under the name; the streak is the last line
        let week = h.week(today);
        for (i, on) in week.iter().enumerate() {
            let dx = cx - sc(27) + i as i32 * sc(9);
            let dy = y2 - sc(24);
            if *on {
                disc(dc, dx, dy, sc(3), acc, 255);
            } else {
                arc(dc, dx, dy, sc(3), 0.0, 360.0, mix(pal().bg, pal().dim, 0.5), 1);
            }
        }
        SelectObject(dc, f_bold);
        let streak = h.streak(today);
        if streak > 0 {
            let s = tf!("{} дн.", "{} day streak", ja: "{}日連続", pt: "{} dias seguidos", zh: "连续{}天", cs: "{} dní v řadě", es: "{} días seguidos", de: "{} Tage am Stück", fr: "{} jours de suite", tr: "{} günlük seri", tw: "連續{}天", ko: "{}일 연속", streak);
            text(dc, &s, RECT { left: x1 + sc(2), top: y2 - sc(17), right: x2 - sc(2), bottom: y2 - sc(1) }, acc, DT_CENTER | DT_END_ELLIPSIS);
        } else if h.due(today, hour) {
            let s = t!("Сегодня ещё нет", "Not yet today", ja: "今日はまだ", pt: "Ainda não hoje", zh: "今天还没", cs: "Dnes ještě ne", es: "Aún no hoy", de: "Heute noch nicht", fr: "Pas encore aujourd'hui", tr: "Bugün henüz yok", tw: "今天還沒", ko: "오늘은 아직");
            text(dc, s, RECT { left: x1 + sc(2), top: y2 - sc(17), right: x2 - sc(2), bottom: y2 - sc(1) }, pal().dim, DT_CENTER | DT_END_ELLIPSIS);
        }
    }
    SelectObject(dc, of);
    RECTS.with_borrow_mut(|v| {
        v.retain(|(h, _)| *h != hwnd as isize && *h != 0);
        v.push((hwnd as isize, out));
    });
}

/// The pills are not painted on this bar (switched off, or no room):
/// their click rects go with them, never invisible click targets.
pub(crate) fn clear_rects(hwnd: HWND) {
    RECTS.with_borrow_mut(|v| v.retain(|(h, _)| *h != hwnd as isize));
}

fn rects_for(hwnd: HWND) -> [(i32, i32, i32, i32); 2] {
    RECTS.with_borrow(|v| v.iter().find(|(h, _)| *h == hwnd as isize).map(|(_, r)| *r).unwrap_or([(0, 0, 0, 0); 2]))
}

pub(crate) fn open_settings() {
    if let Some(exe) = winrust_settings() {
        // "widget" opens the Widgets page, where the dock-widget group lives
        let _ = Command::new(exe).arg("widget").spawn();
    }
}

/// A click on the pills: left opens the detail popup (the habit ring
/// itself still checks in at once), right opens Settings at the group.
/// Returns true when the click was a pill's.
pub(crate) fn dock_widgets_click_at(hwnd: HWND, x: i32, y: i32, right: bool) -> bool {
    let rects = rects_for(hwnd);
    let inside = |r: (i32, i32, i32, i32)| r.2 > r.0 && x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
    let kind = if inside(rects[0]) { 1 } else if inside(rects[1]) { 2 } else { return false };
    if right {
        close_popup();
        open_settings();
        return true;
    }
    // the ring: left end of a horizontal pill, top of a vertical one
    let ring = if rects[1].3 - rects[1].1 > rects[1].2 - rects[1].0 {
        y < rects[1].1 + sc(30)
    } else {
        x < rects[1].0 + sc(34)
    };
    if kind == 2 && ring {
        // the ring: quick check-in without opening anything
        let c = cfg();
        let mut all = habits(&c);
        if let Some(h) = all.get_mut(c.habit_sel) {
            h.toggle(today().0);
            save_habits(&all);
        }
        return true;
    }
    unsafe { toggle_popup(hwnd, rects[(kind - 1) as usize], kind) };
    true
}

// ---------------------------------------------------------------- popup

const POPUP_CLASS: &str = "WinRustDockWidgetPopup";

fn close_popup() {
    let (h, _) = POPUP.get();
    if h != 0 {
        POPUP.set((0, 0));
        unsafe { DestroyWindow(h as HWND) };
    }
}

unsafe fn toggle_popup(bar: HWND, pill: (i32, i32, i32, i32), kind: u8) {
    let (h, was) = POPUP.get();
    close_popup();
    if h != 0 && was == kind {
        return; // second click on the same pill closes it
    }
    let c = cfg();
    let rows = if kind == 1 { c.countdowns.len() } else { c.habit_names.len() }.max(1);
    let w = sc(320);
    let hh = sc(46) + rows as i32 * sc(44) + sc(34);
    let mut origin = POINT { x: pill.0, y: pill.1 };
    ClientToScreen(bar, &mut origin);
    let mon = crate::appmenu::monitors().into_iter()
        .find(|m| origin.x >= m[0] && origin.x < m[2] && origin.y >= m[1] && origin.y < m[3])
        .unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    // beside a vertical bar (inward from its edge), above a bottom bar,
    // below a top bar; always clamped onto the pill's own monitor
    let (x, y) = if vert() {
        let x = if i18n::style::side() == i18n::style::Side::Left {
            origin.x + (pill.2 - pill.0) + sc(8)
        } else {
            origin.x - w - sc(8)
        };
        (x.clamp(mon[0] + sc(6), (mon[2] - w - sc(6)).max(mon[0])),
         (origin.y + (pill.3 - pill.1) / 2 - hh / 2).clamp(mon[1] + sc(6), (mon[3] - hh - sc(6)).max(mon[1])))
    } else {
        ((origin.x + (pill.2 - pill.0) / 2 - w / 2).clamp(mon[0] + sc(6), (mon[2] - w - sc(6)).max(mon[0])),
         (if at_top() { origin.y + (pill.3 - pill.1) + sc(8) } else { origin.y - hh - sc(8) })
            .clamp(mon[1] + sc(6), (mon[3] - hh - sc(6)).max(mon[1])))
    };
    static REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(POPUP_CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(popup_proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    }
    let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, wide(POPUP_CLASS).as_ptr(), wide("WinRust").as_ptr(), WS_POPUP, x, y, w, hh, null_mut(), null_mut(), GetModuleHandleW(null()), null());
    if hwnd.is_null() {
        return;
    }
    POPUP.set((hwnd as isize, kind));
    apply_pill_surface(hwnd, w, hh);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    InvalidateRect(hwnd, null(), 0);
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint_popup(hwnd),
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
            popup_click(x, y);
            InvalidateRect(hwnd, null(), 0);
        }
        WM_RBUTTONDOWN => { close_popup(); open_settings(); }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => close_popup(),
        WM_ACTIVATE if (wp & 0xffff) == WA_INACTIVE as usize => close_popup(),
        WM_DESTROY => { if POPUP.get().0 == hwnd as isize { POPUP.set((0, 0)); } }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

unsafe fn popup_click(x: i32, y: i32) {
    let (_, kind) = POPUP.get();
    let row = POPUP_ROWS.with_borrow(|v| v.iter().position(|r| x >= r.0 && x < r.2 && y >= r.1 && y < r.3));
    let Some(i) = row else { return };
    let c = cfg();
    if kind == 2 {
        // a habit row toggles today's check-in
        let mut all = habits(&c);
        if let Some(h) = all.get_mut(i) {
            h.toggle(today().0);
            save_habits(&all);
        }
    }
    // countdown rows are read-only detail; editing stays in Settings
}

unsafe fn paint_popup(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    paint_pill_surface(dc, cr);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, _, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_bold);
    let c = cfg();
    let (_, kind) = POPUP.get();
    let (today, secs, hour) = today();
    let glow = glow_color(&c, crate::quick::wall_ms());
    let acc = glow.unwrap_or(pal().accent);
    let title = if kind == 1 {
        t!("Обратный отсчёт", "Countdowns", ja: "カウントダウン", pt: "Contagens", zh: "倒计时", cs: "Odpočty", es: "Cuentas atrás", de: "Countdowns", fr: "Comptes à rebours", tr: "Geri sayımlar", tw: "倒數", ko: "카운트다운")
    } else {
        t!("Привычки", "Habits", ja: "習慣", pt: "Hábitos", zh: "习惯", cs: "Návyky", es: "Hábitos", de: "Gewohnheiten", fr: "Habitudes", tr: "Alışkanlıklar", tw: "習慣", ko: "습관")
    };
    text(dc, title, RECT { left: sc(16), top: sc(10), right: cr.right - sc(16), bottom: sc(38) }, pal().text, DT_LEFT);
    SelectObject(dc, f_txt);
    let mut rows = Vec::new();
    let mut y = sc(46);
    if kind == 1 {
        for cd in &c.countdowns {
            let r = RECT { left: sc(10), top: y, right: cr.right - sc(10), bottom: y + sc(40) };
            rows.push((r.left, r.top, r.right, r.bottom));
            if c.countdown().is_some_and(|sel| sel.label == cd.label && sel.target == cd.target) {
                fill(dc, r, mix(pal().bg, acc, 0.14), sc(10));
            }
            let cx = r.left + sc(22);
            let cy = (r.top + r.bottom) / 2;
            arc(dc, cx, cy, sc(12), 0.0, 360.0, mix(pal().bg, pal().dim, 0.45), sc(3).max(2));
            arc(dc, cx, cy, sc(12), -90.0, 360.0 * cd.progress(today), acc, sc(3).max(2));
            let (days, hours) = cd.left(today, secs);
            let left = if cd.reached(today) {
                t!("Сегодня!", "Today!", ja: "今日！", pt: "Hoje!", zh: "就是今天！", cs: "Dnes!", es: "¡Hoy!", de: "Heute!", fr: "Aujourd'hui !", tr: "Bugün!", tw: "就是今天！", ko: "오늘!").to_string()
            } else if days == 0 {
                tf!("{} ч", "{} h left", ja: "あと{}時間", pt: "faltam {} h", zh: "还剩{}小时", cs: "zbývá {} h", es: "quedan {} h", de: "noch {} Std.", fr: "plus que {} h", tr: "{} sa kaldı", tw: "還剩{}小時", ko: "{}시간 남음", hours)
            } else {
                tf!("{} дн.", "{} days left", ja: "あと{}日", pt: "faltam {} dias", zh: "还剩{}天", cs: "zbývá {} dní", es: "quedan {} días", de: "noch {} Tage", fr: "plus que {} jours", tr: "{} gün kaldı", tw: "還剩{}天", ko: "{}일 남음", days)
            };
            text(dc, &cd.label, RECT { left: r.left + sc(44), top: r.top + sc(2), right: r.right - sc(110), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
            SelectObject(dc, f_small);
            text(dc, &dw::format_date(cd.target), RECT { left: r.left + sc(44), top: cy, right: r.right - sc(110), bottom: r.bottom - sc(2) }, pal().dim, DT_LEFT);
            SelectObject(dc, f_txt);
            text(dc, &left, RECT { left: r.right - sc(110), top: r.top + sc(8), right: r.right - sc(10), bottom: r.bottom }, acc, DT_RIGHT | DT_END_ELLIPSIS);
            y += sc(44);
        }
    } else {
        let all = habits(&c);
        for h in &all {
            let r = RECT { left: sc(10), top: y, right: cr.right - sc(10), bottom: y + sc(40) };
            rows.push((r.left, r.top, r.right, r.bottom));
            let done = h.checked_today(today);
            let cx = r.left + sc(22);
            let cy = (r.top + r.bottom) / 2;
            if done {
                disc(dc, cx, cy, sc(11), acc, 255);
                seg(dc, cx - sc(5), cy, cx - sc(1), cy + sc(4), pal().bg, sc(2).max(2));
                seg(dc, cx - sc(1), cy + sc(4), cx + sc(6), cy - sc(4), pal().bg, sc(2).max(2));
            } else {
                arc(dc, cx, cy, sc(11), 0.0, 360.0, if h.due(today, hour) { acc } else { mix(pal().bg, pal().dim, 0.5) }, sc(2).max(2));
            }
            text(dc, &h.name, RECT { left: r.left + sc(44), top: r.top + sc(2), right: r.right - sc(130), bottom: cy }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
            let week = h.week(today);
            for (i, on) in week.iter().enumerate() {
                let dx = r.left + sc(48) + i as i32 * sc(11);
                if *on { disc(dc, dx, cy + sc(8), sc(3), acc, 255); } else { arc(dc, dx, cy + sc(8), sc(3), 0.0, 360.0, mix(pal().bg, pal().dim, 0.5), 1); }
            }
            let (count, best) = h.history(today, 30);
            SelectObject(dc, f_small);
            let hist = tf!("за 30 дн.: {} · лучшая серия {}", "30 days: {} · best {}", ja: "30日で{}回・最長{}", pt: "30 dias: {} · melhor {}", zh: "30天{}次 · 最长{}", cs: "30 dní: {} · nejlepší {}", es: "30 días: {} · mejor {}", de: "30 Tage: {} · beste {}", fr: "30 jours : {} · record {}", tr: "30 gün: {} · en iyi {}", tw: "30天{}次 · 最長{}", ko: "30일 {}회 · 최고 {}", count, best);
            text(dc, &hist, RECT { left: r.right - sc(170), top: cy, right: r.right - sc(10), bottom: r.bottom - sc(2) }, pal().dim, DT_RIGHT | DT_END_ELLIPSIS);
            SelectObject(dc, f_txt);
            let streak = h.streak(today);
            if streak > 0 {
                let s = tf!("{} дн.", "{} day streak", ja: "{}日連続", pt: "{} dias seguidos", zh: "连续{}天", cs: "{} dní v řadě", es: "{} días seguidos", de: "{} Tage am Stück", fr: "{} jours de suite", tr: "{} günlük seri", tw: "連續{}天", ko: "{}일 연속", streak);
                text(dc, &s, RECT { left: r.right - sc(170), top: r.top + sc(2), right: r.right - sc(10), bottom: cy }, acc, DT_RIGHT | DT_END_ELLIPSIS);
            }
            y += sc(44);
        }
    }
    POPUP_ROWS.with_borrow_mut(|v| *v = rows);
    SelectObject(dc, f_small);
    let hint = if kind == 1 {
        t!("Правый клик — настройки", "Right-click for settings", ja: "右クリックで設定", pt: "Clique direito para ajustes", zh: "右键打开设置", cs: "Pravý klik: nastavení", es: "Clic derecho: ajustes", de: "Rechtsklick: Einstellungen", fr: "Clic droit : réglages", tr: "Sağ tık: ayarlar", tw: "右鍵開啟設定", ko: "오른쪽 클릭: 설정")
    } else {
        t!("Клик по привычке — отметка за сегодня", "Click a habit to check in today", ja: "習慣をクリックで今日を記録", pt: "Clique num hábito para marcar hoje", zh: "点击习惯打卡今天", cs: "Kliknutím označíte dnešek", es: "Clic en un hábito para marcar hoy", de: "Klick markiert heute", fr: "Cliquez pour cocher aujourd'hui", tr: "Bugünü işaretlemek için tıklayın", tw: "點擊習慣打卡今天", ko: "습관을 클릭해 오늘 체크")
    };
    text(dc, hint, RECT { left: sc(16), top: cr.bottom - sc(28), right: cr.right - sc(16), bottom: cr.bottom - sc(6) }, pal().dim, DT_LEFT | DT_END_ELLIPSIS);
    SelectObject(dc, of);
    EndPaint(hwnd, &ps);
}
