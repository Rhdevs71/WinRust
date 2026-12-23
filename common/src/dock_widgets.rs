//! Dock widgets: a countdown pill, a habit check-in and a wallpaper
//! glow, as pure logic. Config lives in personal.txt (`dock-*` keys);
//! habit check-ins persist in their own small state text. Everything is
//! off by default; with every switch off nothing here is read or painted.

use std::collections::BTreeSet;

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date for days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parses `YYYY-MM-DD` into days since the epoch; anything else is None.
pub fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.trim().split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1970..=2200).contains(&y) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    // a date like 2026-02-31 rolls over in the arithmetic; reject it
    (civil_from_days(days) == (y, m, d)).then_some(days)
}

pub fn format_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Free text that survives the `;`/`|` list encoding and one-line files.
pub fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ';' | '|' | '=' | '\n' | '\r')).collect::<String>().trim().chars().take(48).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Countdown {
    pub label: String,
    pub target: i64, // days since epoch
    pub start: i64,  // when it was set, for the progress ring
}

impl Countdown {
    /// Whole days left at `today` (negative once past), and hours left
    /// inside the final day given seconds into today.
    pub fn left(&self, today: i64, secs_today: u32) -> (i64, u32) {
        let days = self.target - today;
        let hours = if days == 0 { (86400u32.saturating_sub(secs_today)) / 3600 } else { 0 };
        (days, hours)
    }
    pub fn reached(&self, today: i64) -> bool {
        today >= self.target
    }
    /// 0..1 of the way from start to target; a same-day countdown is full.
    pub fn progress(&self, today: i64) -> f32 {
        let span = self.target - self.start;
        if span <= 0 {
            return 1.0;
        }
        ((today - self.start) as f32 / span as f32).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Habit {
    pub name: String,
    pub done: BTreeSet<i64>, // days since epoch checked in
}

impl Habit {
    /// Consecutive days ending today (or yesterday, while today is still
    /// open — a streak is never shown broken before the day ends).
    pub fn streak(&self, today: i64) -> u32 {
        let mut day = if self.done.contains(&today) { today } else { today - 1 };
        let mut n = 0;
        while self.done.contains(&day) {
            n += 1;
            day -= 1;
        }
        n
    }
    /// The last seven days, oldest first, true where checked in.
    pub fn week(&self, today: i64) -> [bool; 7] {
        let mut out = [false; 7];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.done.contains(&(today - 6 + i as i64));
        }
        out
    }
    pub fn checked_today(&self, today: i64) -> bool {
        self.done.contains(&today)
    }
    /// Gentle reminder state: due today and not yet done, from midday on.
    pub fn due(&self, today: i64, hour: u32) -> bool {
        !self.checked_today(today) && hour >= 12
    }
    /// Check-ins in the last `days` days including today, and the best
    /// streak inside that window (for the popup's history line).
    pub fn history(&self, today: i64, days: i64) -> (u32, u32) {
        let mut count = 0; let mut best = 0; let mut run = 0;
        for d in (today - days + 1)..=today {
            if self.done.contains(&d) { count += 1; run += 1; best = best.max(run); } else { run = 0; }
        }
        (count, best)
    }
    /// Month calendar for `today`: (year, month, weekday of the 1st with
    /// Monday=0, days in month, checked days this month up to today).
    pub fn month(&self, today: i64) -> (i64, u32, u32, u32, u32) {
        let (y, m, _) = civil_from_days(today);
        let first = days_from_civil(y, m, 1);
        let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
        // 1970-01-01 was a Thursday; Monday=0 offset
        let weekday = (first + 3).rem_euclid(7) as u32;
        let checked = (first..=today).filter(|d| self.done.contains(d)).count() as u32;
        (y, m, weekday, (next - first) as u32, checked)
    }
    pub fn toggle(&mut self, today: i64) {
        if !self.done.remove(&today) {
            self.done.insert(today);
        }
        // keep the file small: a year of history is plenty for streaks
        self.done.retain(|d| *d > today - 370);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlowStyle {
    Halo,
    Edge,
    Pill,
}

impl GlowStyle {
    pub const ALL: [GlowStyle; 3] = [GlowStyle::Halo, GlowStyle::Edge, GlowStyle::Pill];
    pub fn as_str(self) -> &'static str {
        match self {
            GlowStyle::Halo => "halo",
            GlowStyle::Edge => "edge",
            GlowStyle::Pill => "pill",
        }
    }
    pub fn parse(s: &str) -> GlowStyle {
        match s.trim() {
            "edge" => GlowStyle::Edge,
            "pill" => GlowStyle::Pill,
            _ => GlowStyle::Halo,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillSize { Small, Medium, Large }
impl PillSize {
    pub const ALL: [PillSize; 3] = [PillSize::Small, PillSize::Medium, PillSize::Large];
    pub fn as_str(self) -> &'static str { match self { PillSize::Small => "s", PillSize::Medium => "m", PillSize::Large => "l" } }
    pub fn parse(s: &str) -> PillSize { match s.trim() { "s" => PillSize::Small, "l" => PillSize::Large, _ => PillSize::Medium } }
    /// Logical pill width; Medium is the original 118.
    pub fn width(self) -> i32 { match self { PillSize::Small => 96, PillSize::Medium => 118, PillSize::Large => 148 } }
    /// Logical height of one pill stacked on a vertical (left/right) bar:
    /// ring on top, name and value under it.
    pub fn vertical_height(self) -> i32 { match self { PillSize::Small => 52, PillSize::Medium => 62, PillSize::Large => 72 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode { All, Primary, Others }
impl DisplayMode {
    pub const ALL: [DisplayMode; 3] = [DisplayMode::All, DisplayMode::Primary, DisplayMode::Others];
    pub fn as_str(self) -> &'static str { match self { DisplayMode::All => "all", DisplayMode::Primary => "primary", DisplayMode::Others => "others" } }
    pub fn parse(s: &str) -> DisplayMode { match s.trim() { "primary" => DisplayMode::Primary, "others" => DisplayMode::Others, _ => DisplayMode::All } }
    pub fn shows_on(self, primary: bool) -> bool { match self { DisplayMode::All => true, DisplayMode::Primary => primary, DisplayMode::Others => !primary } }
}


// ---------------------------------------------------------------- morph bar

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner { BottomRight, BottomLeft, TopRight, TopLeft }
impl Corner {
    pub const ALL: [Corner; 4] = [Corner::BottomRight, Corner::BottomLeft, Corner::TopRight, Corner::TopLeft];
    pub fn as_str(self) -> &'static str { match self { Corner::BottomRight => "br", Corner::BottomLeft => "bl", Corner::TopRight => "tr", Corner::TopLeft => "tl" } }
    pub fn parse(s: &str) -> Corner { match s.trim() { "bl" => Corner::BottomLeft, "tr" => Corner::TopRight, "tl" => Corner::TopLeft, _ => Corner::BottomRight } }
    pub fn right(self) -> bool { matches!(self, Corner::BottomRight | Corner::TopRight) }
    pub fn bottom(self) -> bool { matches!(self, Corner::BottomRight | Corner::BottomLeft) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphToggle { Click, Hover }
impl MorphToggle {
    pub const ALL: [MorphToggle; 2] = [MorphToggle::Click, MorphToggle::Hover];
    pub fn as_str(self) -> &'static str { match self { MorphToggle::Click => "click", MorphToggle::Hover => "hover" } }
    pub fn parse(s: &str) -> MorphToggle { if s.trim() == "hover" { MorphToggle::Hover } else { MorphToggle::Click } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile { Music, Drink, Ring, Weather, Clock, Volume, Counter, Countdown, Habit, Wallpapers }
impl Tile {
    pub const ALL: [Tile; 10] = [Tile::Music, Tile::Drink, Tile::Ring, Tile::Weather, Tile::Clock, Tile::Volume, Tile::Counter, Tile::Countdown, Tile::Habit, Tile::Wallpapers];
    pub fn as_str(self) -> &'static str {
        match self { Tile::Music => "music", Tile::Drink => "drink", Tile::Ring => "ring", Tile::Weather => "weather", Tile::Clock => "clock", Tile::Volume => "volume", Tile::Counter => "counter", Tile::Countdown => "countdown", Tile::Habit => "habit", Tile::Wallpapers => "wallpapers" }
    }
    pub fn parse(s: &str) -> Option<Tile> { Tile::ALL.iter().copied().find(|t| t.as_str() == s.trim()) }
}

/// One morph-bar profile: its own tile set and which countdown/habit it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub tiles: Vec<Tile>,
    pub countdown_sel: usize,
    pub habit_sel: usize,
}

impl Profile {
    /// Toggles one tile of this profile (the Settings tile picker): a
    /// tile that is on goes off, a tile that is off comes back in
    /// `Tile::ALL` order, so the bar's order never depends on the order
    /// tiles were picked in. The last remaining tile stays: a profile
    /// with no tiles would paint an empty bar and could not be read
    /// back from `dock-profiles`. True when the set changed.
    pub fn toggle_tile(&mut self, tile: Tile) -> bool {
        if let Some(i) = self.tiles.iter().position(|t| *t == tile) {
            if self.tiles.len() <= 1 {
                return false;
            }
            self.tiles.remove(i);
        } else {
            let at = self.tiles.iter().position(|t| Tile::ALL.iter().position(|a| a == t) > Tile::ALL.iter().position(|a| a == &tile))
                .unwrap_or(self.tiles.len());
            self.tiles.insert(at, tile);
        }
        true
    }
}

/// Pill rects stacked on a vertical bar, anchored to the bottom of
/// `area` (just above the tray segment) in countdown-then-habit order.
/// Empty when nothing is on or the stack does not fit the free length:
/// the pills hide rather than paint over the app buttons.
/// Largest candidate pill height whose stack fits `free_len`, trying
/// `candidates` in order (callers pass them largest first, already
/// scaled). None when even the smallest candidate does not fit, so
/// the pills hide only then instead of at the preferred size.
pub fn fitted_vertical_pill_height(free_len: i32, count: usize, gap: i32, candidates: &[i32]) -> Option<i32> {
    if count == 0 || free_len <= 0 {
        return None;
    }
    candidates.iter().copied().find(|h| *h > 0 && count as i32 * *h + (count as i32 - 1) * gap.max(0) <= free_len)
}

pub fn vertical_pill_rects(area: (i32, i32, i32, i32), count: usize, pill_h: i32, gap: i32) -> Vec<(i32, i32, i32, i32)> {
    let (x1, y1, x2, y2) = area;
    if count == 0 || pill_h <= 0 || x2 <= x1 || y2 <= y1 {
        return Vec::new();
    }
    let total = count as i32 * pill_h + (count as i32 - 1) * gap.max(0);
    if total > y2 - y1 {
        return Vec::new();
    }
    let mut y = y2 - total;
    (0..count).map(|_| {
        let r = (x1, y, x2, y + pill_h);
        y += pill_h + gap.max(0);
        r
    }).collect()
}

pub fn default_profiles() -> Vec<Profile> {
    vec![
        Profile { name: "Default".into(), tiles: Tile::ALL.to_vec(), countdown_sel: 0, habit_sel: 0 },
        Profile { name: "Work".into(), tiles: vec![Tile::Clock, Tile::Drink, Tile::Ring, Tile::Countdown, Tile::Habit, Tile::Music], countdown_sel: 0, habit_sel: 0 },
    ]
}

/// Morph geometry: progress 0 = compact pill in `corner`, 1 = frosted bar
/// spanning the work width. Pure lerp of the rect, anchored to the corner.
pub fn morph_rect(progress: f32, work: (i32, i32, i32, i32), corner: Corner, pill: (i32, i32), bar_h: i32, margin: i32) -> (i32, i32, i32, i32) {
    let t = progress.clamp(0.0, 1.0);
    let ease = t * t * (3.0 - 2.0 * t);
    let (wx, wy, wr, wb) = work;
    let pill_x = if corner.right() { wr - margin - pill.0 } else { wx + margin };
    let pill_y = if corner.bottom() { wb - margin - pill.1 } else { wy + margin };
    let bar_x = wx + margin;
    let bar_y = if corner.bottom() { wb - margin - bar_h } else { wy + margin };
    let lerp = |a: i32, b: i32| (a as f32 + (b - a) as f32 * ease).round() as i32;
    let x = lerp(pill_x, bar_x);
    let y = lerp(pill_y, bar_y);
    let w = lerp(pill.0, (wr - wx - margin * 2).max(pill.0));
    let h = lerp(pill.1, bar_h);
    (x, y, x + w, y + h)
}

/// One damped step of morph progress toward its target; settles exactly.
pub fn damp_progress(cur: f32, target: f32, dt_secs: f32) -> f32 {
    if (cur - target).abs() < 0.002 || dt_secs <= 0.0 { return target; }
    let k = 1.0 - (-dt_secs / 0.16).exp();
    let next = cur + (target - cur) * k;
    if (next - target).abs() < 0.002 { target } else { next }
}

/// Drink-water countdown: seconds left and 0..1 elapsed for an interval
/// anchored at `anchor` (unix secs); wraps each interval.
pub fn drink_left(now: u64, anchor: u64, interval_mins: u32) -> (u32, f32) {
    let span = (interval_mins.max(1) as u64) * 60;
    let into = now.saturating_sub(anchor) % span;
    ((span - into) as u32, into as f32 / span as f32)
}

/// Wallpaper categories from local paths: parent folder name is the
/// category ("Wallpapers" for loose files), images only, sorted, capped.
pub fn wallpaper_categories(paths: &[String]) -> Vec<(String, Vec<String>)> {
    let mut cats: Vec<(String, Vec<String>)> = Vec::new();
    for path in paths {
        let lower = path.to_lowercase();
        if ![".jpg", ".jpeg", ".png", ".bmp", ".webp"].iter().any(|e| lower.ends_with(e)) { continue; }
        let parts: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        let cat = if parts.len() >= 2 { parts[parts.len() - 2].to_string() } else { "Wallpapers".to_string() };
        match cats.iter_mut().find(|(c, _)| *c == cat) {
            Some((_, v)) => { if v.len() < 60 { v.push(path.clone()); } }
            None => cats.push((cat, vec![path.clone()])),
        }
    }
    for (_, v) in &mut cats { v.sort(); }
    cats.sort_by(|a, b| a.0.cmp(&b.0));
    cats.truncate(12);
    cats
}

#[derive(Clone, Debug, PartialEq)]
pub struct DockWidgets {
    pub countdown_on: bool,
    pub countdowns: Vec<Countdown>,
    pub countdown_sel: usize,
    pub habit_on: bool,
    pub habit_names: Vec<String>,
    pub habit_sel: usize,
    pub glow_on: bool,
    pub glow_style: GlowStyle,
    pub glow_intensity: u8, // percent 0..=100
    pub pill_size: PillSize,
    pub display: DisplayMode,
    pub morph_on: bool,
    pub morph_corner: Corner,
    pub morph_toggle: MorphToggle,
    pub profiles: Vec<Profile>,
    pub profile_sel: usize,
    pub drink_mins: u32,
    pub counter_label: String,
    pub counter_value: i64,
    pub clock_dot: bool,
    pub wallpaper_dir: String,
}

impl Default for DockWidgets {
    fn default() -> Self {
        DockWidgets {
            countdown_on: false,
            countdowns: Vec::new(),
            countdown_sel: 0,
            habit_on: false,
            habit_names: Vec::new(),
            habit_sel: 0,
            glow_on: false,
            glow_style: GlowStyle::Halo,
            glow_intensity: 55,
            pill_size: PillSize::Medium,
            display: DisplayMode::All,
            morph_on: false,
            morph_corner: Corner::BottomRight,
            morph_toggle: MorphToggle::Click,
            profiles: default_profiles(),
            profile_sel: 0,
            drink_mins: 20,
            counter_label: String::new(),
            counter_value: 0,
            clock_dot: true,
            wallpaper_dir: String::new(),
        }
    }
}

impl DockWidgets {
    pub fn from_personal_text(text: &str) -> DockWidgets {
        let mut c = DockWidgets::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "dock-countdown" => c.countdown_on = v == "1",
                "dock-countdowns" => {
                    c.countdowns = v.split(';').filter_map(|item| {
                        let mut p = item.split('|');
                        let label = sanitize(p.next()?);
                        let target = parse_date(p.next()?)?;
                        let start = p.next().and_then(parse_date).unwrap_or(target);
                        (!label.is_empty()).then_some(Countdown { label, target, start })
                    }).take(12).collect();
                }
                "dock-countdown-sel" => c.countdown_sel = v.parse().unwrap_or(0),
                "dock-habit" => c.habit_on = v == "1",
                "dock-habits" => {
                    c.habit_names = v.split(';').map(sanitize).filter(|n| !n.is_empty()).take(12).collect();
                }
                "dock-habit-sel" => c.habit_sel = v.parse().unwrap_or(0),
                "dock-glow" => c.glow_on = v == "1",
                "dock-glow-style" => c.glow_style = GlowStyle::parse(v),
                "dock-glow-intensity" => c.glow_intensity = v.parse::<u8>().unwrap_or(55).min(100),
                "dock-pill-size" => c.pill_size = PillSize::parse(v),
                "dock-display" => c.display = DisplayMode::parse(v),
                "dock-morph" => c.morph_on = v == "1",
                "dock-morph-corner" => c.morph_corner = Corner::parse(v),
                "dock-morph-toggle" => c.morph_toggle = MorphToggle::parse(v),
                "dock-profiles" => {
                    let parsed: Vec<Profile> = v.split(';').filter_map(|item| {
                        let mut p = item.split('|');
                        let name = sanitize(p.next()?);
                        let tiles: Vec<Tile> = p.next().unwrap_or("").split(',').filter_map(Tile::parse).collect();
                        let countdown_sel = p.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                        let habit_sel = p.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                        (!name.is_empty() && !tiles.is_empty()).then_some(Profile { name, tiles, countdown_sel, habit_sel })
                    }).take(6).collect();
                    if !parsed.is_empty() { c.profiles = parsed; }
                }
                "dock-profile-sel" => c.profile_sel = v.parse().unwrap_or(0),
                "dock-drink-mins" => c.drink_mins = v.parse::<u32>().unwrap_or(20).clamp(5, 240),
                "dock-counter-label" => c.counter_label = sanitize(v),
                "dock-counter-value" => c.counter_value = v.parse::<i64>().unwrap_or(0).clamp(-999_999, 999_999),
                "dock-clock-dot" => c.clock_dot = v != "0",
                "dock-wallpaper-dir" => c.wallpaper_dir = v.chars().take(260).collect(),
                _ => {}
            }
        }
        if c.countdown_sel >= c.countdowns.len() {
            c.countdown_sel = 0;
        }
        if c.habit_sel >= c.habit_names.len() {
            c.habit_sel = 0;
        }
        if c.profile_sel >= c.profiles.len() {
            c.profile_sel = 0;
        }
        c
    }

    pub fn to_pairs(&self) -> Vec<(&'static str, String)> {
        let countdowns = self.countdowns.iter()
            .map(|c| format!("{}|{}|{}", sanitize(&c.label), format_date(c.target), format_date(c.start)))
            .collect::<Vec<_>>().join(";");
        vec![
            ("dock-countdown", if self.countdown_on { "1".into() } else { "0".into() }),
            ("dock-countdowns", countdowns),
            ("dock-countdown-sel", self.countdown_sel.to_string()),
            ("dock-habit", if self.habit_on { "1".into() } else { "0".into() }),
            ("dock-habits", self.habit_names.iter().map(|n| sanitize(n)).collect::<Vec<_>>().join(";")),
            ("dock-habit-sel", self.habit_sel.to_string()),
            ("dock-glow", if self.glow_on { "1".into() } else { "0".into() }),
            ("dock-glow-style", self.glow_style.as_str().into()),
            ("dock-glow-intensity", self.glow_intensity.min(100).to_string()),
            ("dock-pill-size", self.pill_size.as_str().into()),
            ("dock-display", self.display.as_str().into()),
            ("dock-morph", if self.morph_on { "1".into() } else { "0".into() }),
            ("dock-morph-corner", self.morph_corner.as_str().into()),
            ("dock-morph-toggle", self.morph_toggle.as_str().into()),
            ("dock-profiles", self.profiles.iter().map(|p| format!("{}|{}|{}|{}", sanitize(&p.name), p.tiles.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(","), p.countdown_sel, p.habit_sel)).collect::<Vec<_>>().join(";")),
            ("dock-profile-sel", self.profile_sel.to_string()),
            ("dock-drink-mins", self.drink_mins.clamp(5, 240).to_string()),
            ("dock-counter-label", sanitize(&self.counter_label)),
            ("dock-counter-value", self.counter_value.to_string()),
            ("dock-clock-dot", if self.clock_dot { "1".into() } else { "0".into() }),
            ("dock-wallpaper-dir", self.wallpaper_dir.clone()),
        ]
    }

    pub fn countdown(&self) -> Option<&Countdown> {
        self.countdown_on.then(|| self.countdowns.get(self.countdown_sel)).flatten()
    }
    pub fn habit_name(&self) -> Option<&str> {
        self.habit_on.then(|| self.habit_names.get(self.habit_sel).map(|s| s.as_str())).flatten()
    }
    pub fn any_on(&self) -> bool {
        self.countdown().is_some() || self.habit_name().is_some() || self.glow_on || self.morph_on
    }
    pub fn profile(&self) -> &Profile {
        self.profiles.get(self.profile_sel).unwrap_or(&self.profiles[0])
    }
}

/// Habit state text: one `name|day,day,...` line per habit.
pub fn habits_from_text(text: &str, names: &[String]) -> Vec<Habit> {
    names.iter().map(|name| {
        let done = text.lines().find_map(|line| {
            let (n, days) = line.split_once('|')?;
            (n.trim() == name).then(|| days.split(',').filter_map(|d| d.trim().parse::<i64>().ok()).collect())
        }).unwrap_or_default();
        Habit { name: name.clone(), done }
    }).collect()
}

pub fn habits_to_text(habits: &[Habit]) -> String {
    habits.iter().map(|h| {
        let days = h.done.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(",");
        format!("{}|{days}", sanitize(&h.name))
    }).collect::<Vec<_>>().join("\n")
}

/// One damped step of a colour toward its target (tau in seconds), so a
/// wallpaper change glides instead of snapping. Colours are 0x00BBGGRR.
pub fn damp_color(cur: u32, target: u32, dt_secs: f32, tau: f32) -> u32 {
    if cur == target || dt_secs <= 0.0 {
        return cur;
    }
    let k = 1.0 - (-dt_secs / tau.max(0.01)).exp();
    let mut out = 0u32;
    for shift in [0, 8, 16] {
        let a = ((cur >> shift) & 0xff) as f32;
        let b = ((target >> shift) & 0xff) as f32;
        let v = (a + (b - a) * k).round().clamp(0.0, 255.0) as u32;
        out |= v << shift;
    }
    // settle exactly once close, so the repaint loop can stop
    if (0..3).all(|i| (((out >> (i * 8)) & 0xff) as i32 - ((target >> (i * 8)) & 0xff) as i32).abs() <= 1) {
        target
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_and_reject_rollovers() {
        for (y, m, d) in [(1970, 1, 1), (2026, 12, 23), (2028, 2, 29), (2100, 3, 1)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        assert_eq!(parse_date("2026-12-23"), Some(days_from_civil(2026, 12, 23)));
        assert_eq!(parse_date("2026-02-31"), None);
        assert_eq!(parse_date("23.12.2026"), None);
        assert_eq!(format_date(days_from_civil(2027, 1, 5)), "2027-01-05");
    }

    #[test]
    fn countdown_left_progress_and_reached() {
        let c = Countdown { label: "Trip".into(), target: 100, start: 80 };
        assert_eq!(c.left(90, 0), (10, 0));
        assert_eq!(c.left(100, 3600), (0, 23));
        assert!(c.reached(100) && !c.reached(99));
        assert!((c.progress(90) - 0.5).abs() < 0.001);
        assert_eq!(c.progress(50), 0.0);
        assert_eq!(c.progress(200), 1.0);
    }

    #[test]
    fn habit_streak_week_due_and_toggle() {
        let mut h = Habit { name: "Read".into(), done: [10, 11, 12, 14].into_iter().collect() };
        assert_eq!(h.streak(14), 1);
        assert_eq!(h.streak(15), 1); // today still open: not broken yet
        assert_eq!(h.week(14), [false, false, true, true, true, false, true]);
        assert!(h.due(15, 13) && !h.due(15, 9) && !h.due(14, 20));
        h.toggle(15);
        assert_eq!(h.streak(15), 2);
        h.toggle(15);
        assert!(!h.checked_today(15));
        assert_eq!(h.history(14, 7), (4, 3));
        assert_eq!(h.history(14, 1), (1, 1));
    }

    #[test]
    fn config_round_trip_defaults_off() {
        let d = DockWidgets::default();
        assert!(!d.any_on());
        let text = "dock-countdown=1\ndock-countdowns=Trip|2027-01-10|2026-12-23;Exam|2027-02-01|2026-12-23\ndock-countdown-sel=1\ndock-habit=1\ndock-habits=Read;Run\ndock-habit-sel=1\ndock-glow=1\ndock-glow-style=edge\ndock-glow-intensity=80\ndock-pill-size=l\ndock-display=others\n";
        let c = DockWidgets::from_personal_text(text);
        assert_eq!(c.countdown().map(|x| x.label.as_str()), Some("Exam"));
        assert_eq!(c.habit_name(), Some("Run"));
        assert_eq!(c.glow_style, GlowStyle::Edge);
        assert_eq!(c.glow_intensity, 80);
        assert_eq!(c.pill_size, PillSize::Large);
        assert_eq!(c.pill_size.width(), 148);
        assert!(c.display.shows_on(false) && !c.display.shows_on(true));
        assert_eq!(DockWidgets::default().pill_size.width(), 118);
        let pairs = c.to_pairs();
        let again = DockWidgets::from_personal_text(&pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(again, c);
        // stray switches without content stay inert
        let stray = DockWidgets::from_personal_text("dock-countdown=1\ndock-habit=1\n");
        assert!(stray.countdown().is_none() && stray.habit_name().is_none());
    }

    #[test]
    fn habit_state_round_trip() {
        let names = vec!["Read".to_string(), "Run".to_string()];
        let habits = habits_from_text("Read|10,11,12\nOther|1\n", &names);
        assert_eq!(habits[0].done.len(), 3);
        assert!(habits[1].done.is_empty());
        let text = habits_to_text(&habits);
        assert_eq!(habits_from_text(&text, &names), habits);
    }

    #[test]
    fn glow_colour_damps_and_settles() {
        let (a, b) = (0x000000, 0xffffff);
        let mid = damp_color(a, b, 0.1, 0.35);
        assert!(mid > a && mid < b);
        assert_eq!(damp_color(b, b, 0.1, 0.35), b);
        assert_eq!(damp_color(0xfefefe, b, 1.0, 0.35), b);
    }

    #[test]
    fn morph_profiles_tiles_and_geometry() {
        let text = "dock-morph=1\ndock-morph-corner=bl\ndock-morph-toggle=hover\ndock-profiles=Default|music,drink,clock|0|0;Work|clock,habit|1|2;Focus|ring|0|0\ndock-profile-sel=2\ndock-drink-mins=999\ndock-counter-label=Pages\ndock-counter-value=168\ndock-clock-dot=0\n";
        let c = DockWidgets::from_personal_text(text);
        assert!(c.morph_on && c.any_on());
        assert_eq!(c.morph_corner, Corner::BottomLeft);
        assert_eq!(c.morph_toggle, MorphToggle::Hover);
        assert_eq!(c.profiles.len(), 3);
        assert_eq!(c.profile().name, "Focus");
        assert_eq!(c.profiles[1].tiles, vec![Tile::Clock, Tile::Habit]);
        assert_eq!(c.profiles[1].countdown_sel, 1);
        assert_eq!(c.drink_mins, 240);
        assert_eq!(c.counter_value, 168);
        assert!(!c.clock_dot);
        let pairs = c.to_pairs();
        let again = DockWidgets::from_personal_text(&pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(again, c);
        assert!(!DockWidgets::default().morph_on);
        assert_eq!(DockWidgets::default().profiles[0].name, "Default");
        // pill anchored bottom-right, bar spans the work width
        let work = (0, 0, 1920, 1040);
        assert_eq!(morph_rect(0.0, work, Corner::BottomRight, (180, 44), 76, 12), (1728, 984, 1908, 1028));
        assert_eq!(morph_rect(1.0, work, Corner::BottomRight, (180, 44), 76, 12), (12, 952, 1908, 1028));
        let mid = morph_rect(0.5, work, Corner::BottomRight, (180, 44), 76, 12);
        assert!(mid.0 > 12 && mid.0 < 1728 && mid.3 == 1028);
        assert_eq!(damp_progress(0.999, 1.0, 0.016), 1.0);
        assert!(damp_progress(0.0, 1.0, 0.016) > 0.0);
    }

    #[test]
    fn tile_picker_toggles_in_canonical_order_and_keeps_one() {
        let mut p = Profile { name: "Work".into(), tiles: vec![Tile::Clock, Tile::Habit], countdown_sel: 0, habit_sel: 0 };
        assert!(p.toggle_tile(Tile::Music));
        assert_eq!(p.tiles, vec![Tile::Music, Tile::Clock, Tile::Habit]); // Tile::ALL order, not pick order
        assert!(p.toggle_tile(Tile::Volume));
        assert_eq!(p.tiles, vec![Tile::Music, Tile::Clock, Tile::Volume, Tile::Habit]);
        assert!(p.toggle_tile(Tile::Clock));
        assert_eq!(p.tiles, vec![Tile::Music, Tile::Volume, Tile::Habit]);
        assert!(p.toggle_tile(Tile::Music) && p.toggle_tile(Tile::Volume));
        assert!(!p.toggle_tile(Tile::Habit)); // the last tile stays
        assert_eq!(p.tiles, vec![Tile::Habit]);
        // the picked set survives the dock-profiles encoding
        let mut c = DockWidgets::default();
        c.profiles = vec![p];
        let pairs = c.to_pairs();
        let again = DockWidgets::from_personal_text(&pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(again.profiles[0].tiles, vec![Tile::Habit]);
    }

    #[test]
    fn vertical_pills_stack_above_the_tray_or_hide() {
        // two medium pills in a tall free length: bottom-anchored, in order
        let rects = vertical_pill_rects((6, 100, 50, 900), 2, PillSize::Medium.vertical_height(), 6);
        assert_eq!(rects, vec![(6, 770, 50, 832), (6, 838, 50, 900)]);
        assert_eq!(vertical_pill_rects((6, 100, 50, 900), 1, 62, 6), vec![(6, 838, 50, 900)]);
        // not enough free length, nothing on, degenerate area: no pills
        assert!(vertical_pill_rects((6, 800, 50, 900), 2, 62, 6).is_empty());
        assert!(vertical_pill_rects((6, 100, 50, 900), 0, 62, 6).is_empty());
        assert!(vertical_pill_rects((50, 100, 50, 900), 1, 62, 6).is_empty());
        assert!(PillSize::Small.vertical_height() < PillSize::Medium.vertical_height());
        assert!(PillSize::Medium.vertical_height() < PillSize::Large.vertical_height());
        // a stack that misses at the preferred size steps down instead
        // of hiding: 2 medium pills need 130, 2 small need 110
        let sizes = [PillSize::Medium.vertical_height(), PillSize::Small.vertical_height()];
        assert_eq!(fitted_vertical_pill_height(130, 2, 6, &sizes), Some(62));
        assert_eq!(fitted_vertical_pill_height(120, 2, 6, &sizes), Some(52));
        assert_eq!(fitted_vertical_pill_height(109, 2, 6, &sizes), None);
        assert_eq!(fitted_vertical_pill_height(900, 0, 6, &sizes), None);
        // the fitted height feeds the same rects the painter hit-tests
        let h = fitted_vertical_pill_height(120, 2, 6, &sizes).unwrap();
        assert_eq!(vertical_pill_rects((6, 780, 50, 900), 2, h, 6), vec![(6, 790, 50, 842), (6, 848, 50, 900)]);
    }

    #[test]
    fn drink_calendar_and_wallpaper_categories() {
        assert_eq!(drink_left(1000, 1000, 20), (1200, 0.0));
        assert_eq!(drink_left(1600, 1000, 20).0, 600);
        assert_eq!(drink_left(2200, 1000, 20).0, 1200); // wraps
        let today = days_from_civil(2026, 12, 23);
        let h = Habit { name: "Read".into(), done: (1..=9).map(|d| days_from_civil(2026, 12, d)).collect() };
        assert_eq!(h.month(today), (2026, 12, 1, 31, 9)); // Dec 1 2026 is a Tuesday
        let cats = wallpaper_categories(&[
            "C:\\Pics\\Nature\\a.jpg".into(), "C:\\Pics\\Nature\\b.png".into(),
            "C:\\Pics\\City\\c.webp".into(), "C:\\Pics\\City\\notes.txt".into(),
        ]);
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].0, "City");
        assert_eq!(cats[1].1.len(), 2);
    }
}
