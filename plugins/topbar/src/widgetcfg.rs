//! Widget choices, order and desktop placement: pure text-file logic, no Windows calls, host-tested.
//! The file is `%APPDATA%\topbar-widgets.txt`, one `key=value` per line; unknown lines are ignored so a
//! hand edit (or a newer build's keys) never breaks an older bar. Third-party/command widgets are
//! deliberately not read here: running someone else's text as a command from an elevated bar is a
//! security decision for its own phase.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BarWidget {
    Cpu,
    Ram,
    Gpu,
    Net,
    Battery,
    Weather,
    Date,
}

pub(crate) const BAR_ALL: [BarWidget; 7] = [
    BarWidget::Cpu,
    BarWidget::Ram,
    BarWidget::Gpu,
    BarWidget::Net,
    BarWidget::Battery,
    BarWidget::Weather,
    BarWidget::Date,
];

impl BarWidget {
    pub(crate) fn name(self) -> &'static str {
        match self {
            BarWidget::Cpu => "cpu",
            BarWidget::Ram => "ram",
            BarWidget::Gpu => "gpu",
            BarWidget::Net => "net",
            BarWidget::Battery => "battery",
            BarWidget::Weather => "weather",
            BarWidget::Date => "date",
        }
    }
    fn of(s: &str) -> Option<BarWidget> {
        BAR_ALL.into_iter().find(|w| w.name() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DeskWidget {
    Clock,
    Calendar,
    Weather,
    Note,
    System,
    Photo,
}

pub(crate) const DESK_ALL: [DeskWidget; 6] = [
    DeskWidget::Clock,
    DeskWidget::Calendar,
    DeskWidget::Weather,
    DeskWidget::Note,
    DeskWidget::System,
    DeskWidget::Photo,
];

impl DeskWidget {
    pub(crate) fn name(self) -> &'static str {
        match self {
            DeskWidget::Clock => "clock",
            DeskWidget::Calendar => "calendar",
            DeskWidget::Weather => "weather",
            DeskWidget::Note => "note",
            DeskWidget::System => "system",
            DeskWidget::Photo => "photo",
        }
    }
    /// Logical size of the card.
    pub(crate) fn size(self) -> (i32, i32) {
        match self {
            DeskWidget::Clock => (260, 132),
            DeskWidget::Calendar => (260, 252),
            DeskWidget::Weather => (260, 132),
            DeskWidget::Note => (260, 190),
            DeskWidget::System => (260, 150),
            DeskWidget::Photo => (300, 220),
        }
    }
}

/// One desktop widget's saved state. The place is a share (permille) of its monitor, so a resolution
/// change keeps it in the same corner instead of off-screen; `monitor` is the left-to-right index.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct DeskState {
    pub on: bool,
    pub locked: bool,        // locked = sits behind the desktop icons and cannot be dragged
    pub click_through: bool, // the pointer passes through it entirely
    pub monitor: usize,
    pub rx: i32, // 0..=1000 across the monitor
    pub ry: i32,
    pub opacity: u8, // 30..=100, of the card; the text follows the theme palette
}

impl DeskState {
    fn default_for(i: usize) -> DeskState {
        // a quiet column down the right side, locked behind the icons until the user unlocks to move it
        DeskState { on: false, locked: true, click_through: false, monitor: 0, rx: 1000, ry: (40 + i as i32 * 150).min(900), opacity: 92 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Cfg {
    /// The bar pills that are on, left to right. Empty in a fresh file means "not chosen yet":
    /// the caller seeds it from the older per-widget option files.
    pub bar: Vec<BarWidget>,
    pub bar_chosen: bool,
    pub desk: [DeskState; 6],
    /// Manual weather place: a city name, or "lat,lon". Empty = no weather is fetched at all.
    pub weather_loc: String,
    pub photo_dir: String,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg {
            bar: Vec::new(),
            bar_chosen: false,
            desk: std::array::from_fn(DeskState::default_for),
            weather_loc: String::new(),
            photo_dir: String::new(),
        }
    }
}

impl Cfg {
    pub(crate) fn parse(s: &str) -> Cfg {
        let mut c = Cfg::default();
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "bar" => {
                    c.bar_chosen = true;
                    c.bar.clear();
                    for name in v.split(',').map(str::trim) {
                        if let Some(w) = BarWidget::of(name) {
                            if !c.bar.contains(&w) {
                                c.bar.push(w);
                            }
                        }
                    }
                }
                "weather" => c.weather_loc = v.chars().take(80).collect(),
                "photos" => c.photo_dir = v.chars().take(260).collect(),
                _ => {
                    if let Some(name) = k.strip_prefix("desk.") {
                        if let Some(i) = DESK_ALL.iter().position(|w| w.name() == name) {
                            c.desk[i] = parse_desk(v, c.desk[i]);
                        }
                    }
                }
            }
        }
        c
    }

    pub(crate) fn serialize(&self) -> String {
        let mut s = String::new();
        if self.bar_chosen {
            s += &format!("bar={}\n", self.bar.iter().map(|w| w.name()).collect::<Vec<_>>().join(","));
        }
        for (i, w) in DESK_ALL.iter().enumerate() {
            let d = &self.desk[i];
            s += &format!(
                "desk.{}={},{},{},{},{},{},{}\n",
                w.name(),
                d.on as u8,
                d.locked as u8,
                d.click_through as u8,
                d.monitor,
                d.rx,
                d.ry,
                d.opacity
            );
        }
        if !self.weather_loc.is_empty() {
            s += &format!("weather={}\n", self.weather_loc);
        }
        if !self.photo_dir.is_empty() {
            s += &format!("photos={}\n", self.photo_dir);
        }
        s
    }

    pub(crate) fn desk(&self, w: DeskWidget) -> &DeskState {
        &self.desk[DESK_ALL.iter().position(|&x| x == w).unwrap_or(0)]
    }
    pub(crate) fn desk_mut(&mut self, w: DeskWidget) -> &mut DeskState {
        let i = DESK_ALL.iter().position(|&x| x == w).unwrap_or(0);
        &mut self.desk[i]
    }

    /// Weather is fetched only when a weather widget is actually on and a place was typed in:
    /// a switched-off widget polls nothing and the network stays quiet.
    pub(crate) fn weather_wanted(&self) -> bool {
        !self.weather_loc.trim().is_empty()
            && (self.bar.contains(&BarWidget::Weather) || self.desk(DeskWidget::Weather).on)
    }
}

fn parse_desk(v: &str, was: DeskState) -> DeskState {
    let n: Vec<i64> = v.split(',').map(|p| p.trim().parse().unwrap_or(-1)).collect();
    if n.len() < 7 {
        return was;
    }
    DeskState {
        on: n[0] != 0,
        locked: n[1] != 0,
        click_through: n[2] != 0,
        monitor: n[3].clamp(0, 15) as usize,
        rx: n[4].clamp(0, 1000) as i32,
        ry: n[5].clamp(0, 1000) as i32,
        opacity: n[6].clamp(30, 100) as u8,
    }
}

/// Turns a bar pill on (at the end) or off, keeping the rest of the order.
pub(crate) fn set_bar(bar: &mut Vec<BarWidget>, w: BarWidget, on: bool) {
    bar.retain(|&x| x != w);
    if on {
        bar.push(w);
    }
}

/// Moves a bar pill one place left/right; false at the ends (nothing to save, nothing to repaint).
pub(crate) fn move_bar(bar: &mut Vec<BarWidget>, w: BarWidget, dir: i32) -> bool {
    let Some(i) = bar.iter().position(|&x| x == w) else { return false };
    let j = i as i32 + dir.signum();
    if j < 0 || j as usize >= bar.len() {
        return false;
    }
    bar.swap(i, j as usize);
    true
}

/// Where a card of `size` sits on monitor rect `m` (l,t,r,b) for a permille place, pulled fully inside.
pub(crate) fn rel_to_abs(m: [i32; 4], size: (i32, i32), rx: i32, ry: i32) -> (i32, i32) {
    let at = |lo: i32, hi: i32, len: i32, per: i32| {
        let span = (hi - lo - len).max(0);
        lo + span * per.clamp(0, 1000) / 1000
    };
    (at(m[0], m[2], size.0, rx), at(m[1], m[3], size.1, ry))
}

/// The permille place of a card dragged to (x, y) on monitor `m`: the inverse of `rel_to_abs`.
pub(crate) fn abs_to_rel(m: [i32; 4], size: (i32, i32), x: i32, y: i32) -> (i32, i32) {
    let per = |lo: i32, hi: i32, len: i32, v: i32| {
        let span = (hi - lo - len).max(1);
        ((v - lo).clamp(0, span) * 1000 / span).clamp(0, 1000)
    };
    (per(m[0], m[2], size.0, x), per(m[1], m[3], size.1, y))
}

// ---------- calendar ----------

pub(crate) fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 30,
    }
}

/// Weekday of a date, Monday = 0 (Sakamoto's method; no clock or locale involved).
pub(crate) fn weekday_mon0(year: i32, month: u32, day: u32) -> usize {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let sun0 = (y + y / 4 - y / 100 + y / 400 + t[(month - 1) as usize] + day as i32).rem_euclid(7) as usize;
    (sun0 + 6) % 7
}

/// The month as Monday-first weeks of day numbers (None = the padding before the 1st / after the end).
pub(crate) fn calendar_grid(year: i32, month: u32) -> Vec<Vec<Option<u32>>> {
    let lead = weekday_mon0(year, month, 1);
    let days = days_in_month(year, month);
    let cells = lead + days as usize;
    let weeks = cells.div_ceil(7);
    (0..weeks)
        .map(|w| {
            (0..7)
                .map(|d| {
                    let n = w * 7 + d;
                    if n < lead || n >= cells { None } else { Some((n - lead + 1) as u32) }
                })
                .collect()
        })
        .collect()
}

// ---------- weather (Open-Meteo: free, no key, the place is typed by the user) ----------

pub(crate) const WEATHER_REFRESH_SECS: u64 = 30 * 60;

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Weather {
    pub temp: f32,
    pub code: i32, // WMO weather code
    pub at: u64,   // unix seconds of the fetch
    pub place: String,
}

impl Weather {
    /// Old enough to mark with a "stale" dot: one missed refresh and a bit.
    pub(crate) fn stale(&self, now: u64) -> bool {
        now.saturating_sub(self.at) > WEATHER_REFRESH_SECS + 10 * 60
    }
    pub(crate) fn due(&self, now: u64) -> bool {
        now.saturating_sub(self.at) >= WEATHER_REFRESH_SECS
    }
}

/// WMO code to a short word. English on purpose: the pill has room for one word and the numbers carry it.
pub(crate) fn weather_label(code: i32) -> &'static str {
    match code {
        0 => "Clear",
        1 | 2 => "Fair",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 | 56 | 57 => "Drizzle",
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => "Rain",
        71 | 73 | 75 | 77 | 85 | 86 => "Snow",
        95 | 96 | 99 => "Storm",
        _ => "",
    }
}

/// "lat,lon" typed by the user, range-checked; None for a city name.
pub(crate) fn parse_coords(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.trim().split_once(',')?;
    let (lat, lon): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// The number after `"key":` in a flat JSON object; enough for Open-Meteo's replies, no JSON crate.
fn json_num(s: &str, key: &str) -> Option<f64> {
    let at = s.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = s[at..].trim_start().strip_prefix(':')?.trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn json_str(s: &str, key: &str) -> Option<String> {
    let at = s.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = s[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                }
                Some(other) => out.push(other),
                None => return None,
            },
            c => out.push(c),
        }
    }
    None
}

/// Open-Meteo forecast reply -> the current reading. The `current` object is searched, not the hourly
/// arrays before it, so a same-named field elsewhere cannot be picked up.
pub(crate) fn parse_forecast(json: &str, at: u64, place: &str) -> Option<Weather> {
    let cur = &json[json.find("\"current\"")?..];
    Some(Weather {
        temp: json_num(cur, "temperature_2m")? as f32,
        code: json_num(cur, "weather_code")? as i32,
        at,
        place: place.to_string(),
    })
}

/// Open-Meteo geocoding reply -> (lat, lon, the place's own name) of the first hit.
pub(crate) fn parse_geocode(json: &str) -> Option<(f64, f64, String)> {
    let first = &json[json.find("\"results\"")?..];
    Some((json_num(first, "latitude")?, json_num(first, "longitude")?, json_str(first, "name").unwrap_or_default()))
}

/// The cache file: the last good reading, so a network failure shows it (marked stale) instead of nothing.
pub(crate) fn weather_cache(w: &Weather) -> String {
    format!("{:.1}\n{}\n{}\n{}\n", w.temp, w.code, w.at, w.place.replace('\n', " "))
}

pub(crate) fn parse_weather_cache(s: &str) -> Option<Weather> {
    let mut lines = s.lines();
    Some(Weather {
        temp: lines.next()?.trim().parse().ok()?,
        code: lines.next()?.trim().parse().ok()?,
        at: lines.next()?.trim().parse().ok()?,
        place: lines.next().unwrap_or("").trim().to_string(),
    })
}

// ---------- photo slideshow ----------

/// The pictures of a folder, sorted by name so the order is stable between restarts. Only formats
/// GDI+ loads without extra decoders; anything else in the folder is ignored, never an error.
pub(crate) fn photo_files(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = names
        .filter(|n| {
            let lower = n.to_lowercase();
            [".jpg", ".jpeg", ".png", ".bmp", ".gif"].iter().any(|e| lower.ends_with(e))
        })
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v.truncate(500);
    v
}

/// The next picture index, wrapping; None when the folder has none.
pub(crate) fn next_photo(at: usize, count: usize) -> Option<usize> {
    if count == 0 { None } else { Some((at + 1) % count) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_ignores_junk() {
        let mut c = Cfg::default();
        c.bar_chosen = true;
        c.bar = vec![BarWidget::Net, BarWidget::Cpu, BarWidget::Weather];
        c.desk_mut(DeskWidget::Clock).on = true;
        c.desk_mut(DeskWidget::Clock).click_through = true;
        c.desk_mut(DeskWidget::Note).monitor = 1;
        c.desk_mut(DeskWidget::Note).opacity = 55;
        c.weather_loc = "Jakarta".into();
        c.photo_dir = r"C:\Pictures".into();
        let text = c.serialize();
        assert_eq!(Cfg::parse(&text), c);
        // junk, duplicates and out-of-range values are dropped or clamped, never a panic
        let messy = Cfg::parse("bar=cpu,cpu,nope,ram\nwhat=ever\ndesk.clock=1,0,0,99,5000,-3,5\nbroken line\n");
        assert_eq!(messy.bar, vec![BarWidget::Cpu, BarWidget::Ram]);
        let d = messy.desk(DeskWidget::Clock);
        assert!(d.on && !d.locked && d.monitor == 15 && d.rx == 1000 && d.ry == 0 && d.opacity == 30);
        // no bar line at all = not chosen yet (the old option files still rule)
        assert!(!Cfg::parse("weather=Oslo\n").bar_chosen);
        // an explicitly empty bar stays empty: every pill off is a choice, not a missing file
        let empty = Cfg::parse("bar=\n");
        assert!(empty.bar_chosen && empty.bar.is_empty());
    }

    #[test]
    fn bar_order_moves_and_toggles() {
        let mut bar = vec![BarWidget::Cpu, BarWidget::Ram, BarWidget::Net];
        assert!(move_bar(&mut bar, BarWidget::Net, -1));
        assert_eq!(bar, vec![BarWidget::Cpu, BarWidget::Net, BarWidget::Ram]);
        assert!(!move_bar(&mut bar, BarWidget::Cpu, -1)); // already first
        assert!(!move_bar(&mut bar, BarWidget::Battery, 1)); // not on the bar
        set_bar(&mut bar, BarWidget::Battery, true);
        assert_eq!(bar.last(), Some(&BarWidget::Battery));
        set_bar(&mut bar, BarWidget::Net, false);
        assert_eq!(bar, vec![BarWidget::Cpu, BarWidget::Ram, BarWidget::Battery]);
    }

    #[test]
    fn relative_place_survives_a_resolution_change() {
        let big = [0, 0, 2560, 1440];
        let small = [0, 0, 1280, 720];
        let size = (260, 132);
        // bottom-right corner on both, fully inside both
        assert_eq!(rel_to_abs(big, size, 1000, 1000), (2300, 1308));
        assert_eq!(rel_to_abs(small, size, 1000, 1000), (1020, 588));
        // a second monitor to the left (negative origin) keeps its own corner
        assert_eq!(rel_to_abs([-1920, 0, 0, 1080], size, 0, 0), (-1920, 0));
        // drag -> save -> place is the same spot, within the permille rounding
        let (rx, ry) = abs_to_rel(big, size, 1000, 500);
        let (x, y) = rel_to_abs(big, size, rx, ry);
        assert!((x - 1000).abs() <= 3 && (y - 500).abs() <= 2, "{x},{y}");
        // dragged past the edge clamps instead of saving an unreachable place
        assert_eq!(abs_to_rel(big, size, 99999, -50), (1000, 0));
    }

    #[test]
    fn calendar_grids_are_monday_first() {
        // 2026-12-01 is a Tuesday, December has 31 days: one pad cell, five weeks
        let g = calendar_grid(2026, 12);
        assert_eq!(g.len(), 5);
        assert_eq!(g[0], vec![None, Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)]);
        assert_eq!(g[4][3], Some(31));
        assert_eq!(g[4][4], None);
        // leap years: 2024 and 2000 have a 29th, 2026 and 1900 do not
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(weekday_mon0(2026, 12, 20), 6); // a Sunday
    }

    #[test]
    fn weather_parses_open_meteo_and_goes_stale() {
        let json = r#"{"latitude":-6.2,"current":{"time":"2026-12-20T22:00","temperature_2m":29.4,"weather_code":61},"hourly":{"temperature_2m":[1]}}"#;
        let w = parse_forecast(json, 1000, "Jakarta").unwrap();
        assert_eq!((w.temp, w.code, w.place.as_str()), (29.4, 61, "Jakarta"));
        assert_eq!(weather_label(w.code), "Rain");
        assert!(parse_forecast("{}", 0, "").is_none());
        assert!(parse_forecast("not json", 0, "").is_none());
        let geo = r#"{"results":[{"name":"Jakarta","latitude":-6.21462,"longitude":106.84513,"country":"Indonesia"}]}"#;
        assert_eq!(parse_geocode(geo), Some((-6.21462, 106.84513, "Jakarta".into())));
        assert!(parse_geocode(r#"{"generationtime_ms":0.5}"#).is_none()); // no hit: no fetch, no crash
        // fresh for one refresh interval, stale after a missed one
        assert!(!w.due(1000 + WEATHER_REFRESH_SECS - 1) && w.due(1000 + WEATHER_REFRESH_SECS));
        assert!(!w.stale(1000 + WEATHER_REFRESH_SECS) && w.stale(1000 + WEATHER_REFRESH_SECS + 601));
        // the cache is the last good reading, byte for byte
        assert_eq!(parse_weather_cache(&weather_cache(&w)), Some(w));
        assert!(parse_weather_cache("junk").is_none());
    }

    #[test]
    fn weather_place_is_manual_and_only_fetched_when_wanted() {
        assert_eq!(parse_coords("-6.2, 106.8"), Some((-6.2, 106.8)));
        assert_eq!(parse_coords("Jakarta"), None);
        assert_eq!(parse_coords("999,0"), None); // typed wrong: treated as a name, geocoding will miss
        assert_eq!(url_encode("Kota Baru"), "Kota%20Baru");
        let mut c = Cfg::default();
        assert!(!c.weather_wanted()); // no place typed: never fetched
        c.weather_loc = "Jakarta".into();
        assert!(!c.weather_wanted()); // place typed but every weather widget off: still quiet
        c.bar = vec![BarWidget::Weather];
        assert!(c.weather_wanted());
        c.bar.clear();
        c.desk_mut(DeskWidget::Weather).on = true;
        assert!(c.weather_wanted());
    }

    #[test]
    fn photos_are_filtered_sorted_and_wrap() {
        let names = ["b.PNG", "a.jpg", "notes.txt", "c.webp", "D.jpeg"].into_iter().map(String::from);
        assert_eq!(photo_files(names), vec!["a.jpg", "b.PNG", "D.jpeg"]);
        assert_eq!(next_photo(2, 3), Some(0));
        assert_eq!(next_photo(0, 0), None);
    }
}
