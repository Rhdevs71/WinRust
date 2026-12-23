//! Pure logic for the island's tab frame (Slice C): tab order, offline prayer times
//! (Kemenag criteria), arithmetic Hijri conversion, Indonesian national holidays,
//! iCal agenda parsing, a plain tasks file, one-time-code spotting in a notification,
//! timer / Pomodoro / stopwatch state, .lrc lyrics, a small QR encoder (byte mode,
//! error level M, versions 1-6), the LAN file-send request rules, SHA-256 for update
//! verification, the update manifest, and the settings-backup bundle format.
//!
//! Nothing here touches Windows, the network, or the clock: callers pass dates and
//! millisecond ticks in. That keeps every rule testable on any host
//! (`rustc --test island_tabs.rs` works standalone) and keeps the island honest:
//! a tab that is off runs none of this, and a number shown comes from these
//! functions or is not shown at all. User-visible words live in the caller
//! (`t!`/`tf!`); this module returns keys and values only.

// ---------- tabs ----------

/// One tab of the open island. The order the user sees is configuration
/// (`parse_tab_order`), never hard-coded in the painter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Music,
    Prayer,
    Today,
    Timer,
    Tools,
    Control,
    System,
}

impl Tab {
    pub fn key(self) -> &'static str {
        match self {
            Tab::Music => "music",
            Tab::Prayer => "prayer",
            Tab::Today => "today",
            Tab::Timer => "timer",
            Tab::Tools => "tools",
            Tab::Control => "control",
            Tab::System => "system",
        }
    }
    pub fn from_key(s: &str) -> Option<Tab> {
        match s.trim().to_ascii_lowercase().as_str() {
            "music" => Some(Tab::Music),
            "prayer" | "ibadah" => Some(Tab::Prayer),
            "today" | "hari-ini" => Some(Tab::Today),
            "timer" => Some(Tab::Timer),
            "tools" | "alat" => Some(Tab::Tools),
            "control" | "kontrol" => Some(Tab::Control),
            "system" | "sistem" => Some(Tab::System),
            _ => None,
        }
    }
    pub const ALL: [Tab; 7] = [Tab::Music, Tab::Prayer, Tab::Today, Tab::Timer, Tab::Tools, Tab::Control, Tab::System];
}

/// The enabled tabs in the user's order, from `island-tab-order=music,prayer,...`.
/// A tab left out of the list is off; unknown words and repeats are ignored, so a
/// hand-edited file can never break the frame. An empty value means "not set":
/// every tab, in the default order. Pure.
pub fn parse_tab_order(v: &str) -> Vec<Tab> {
    let mut out: Vec<Tab> = Vec::new();
    for part in v.split([',', ';', ' ']) {
        if let Some(t) = Tab::from_key(part) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    if out.is_empty() {
        Tab::ALL.to_vec()
    } else {
        out
    }
}

/// The tab after `cur` in `order` (wrapping), or before it when `back`.
/// A `cur` that is no longer enabled lands on the first tab. Pure.
pub fn step_tab(order: &[Tab], cur: Tab, back: bool) -> Tab {
    if order.is_empty() {
        return cur;
    }
    match order.iter().position(|t| *t == cur) {
        Some(i) if back => order[(i + order.len() - 1) % order.len()],
        Some(i) => order[(i + 1) % order.len()],
        None => order[0],
    }
}

// ---------- tab configuration (the island-tab-* keys of personal.txt) ----------

/// Everything the tab frame reads from configuration. Defaults are safe and
/// quiet: the tabs themselves, the prayer reminder, meeting mode, the
/// one-time-code copy and the update check are all off until the user turns
/// them on in Settings (an explicit key in the file is always honoured),
/// Jakarta is labelled as the built-in prayer place (never silently
/// presented as the user's own city), no adzan file, no update endpoint
/// (the update tab then says so instead of inventing one). Off means the
/// island runs no timer or polling for that feature at all.
#[derive(Clone, PartialEq, Debug)]
pub struct TabConfig {
    pub tabs_on: bool,
    pub order: Vec<Tab>,
    /// Foreground programs (exe file names, lower-case) the island retreats for:
    /// it stays a nub / clock pill and does not hover-open over them.
    pub exceptions: Vec<String>,
    pub lat: f64,
    pub lon: f64,
    pub tz_hours: f64,
    pub city: String,
    pub city_is_default: bool,
    pub adzan_path: String,
    pub adzan_on: bool,
    pub prayer_notify: bool,
    pub ical_path: String,
    pub tasks_path: String,
    pub meeting_mode: bool,
    pub otp_copy: bool,
    pub update_check: bool,
    pub update_url: String,
    pub update_args: String,
    pub send_port: u16,
}

impl Default for TabConfig {
    fn default() -> TabConfig {
        TabConfig {
            tabs_on: false,
            order: Tab::ALL.to_vec(),
            exceptions: Vec::new(),
            // Jakarta, the labelled built-in place (Monas area coordinates as
            // published with the Kemenag schedule for DKI Jakarta).
            lat: -6.2088,
            lon: 106.8456,
            tz_hours: 7.0,
            city: "Jakarta".to_string(),
            city_is_default: true,
            adzan_path: String::new(),
            adzan_on: false,
            prayer_notify: false,
            ical_path: String::new(),
            tasks_path: String::new(),
            meeting_mode: false,
            otp_copy: false,
            update_check: false,
            update_url: String::new(),
            update_args: String::new(),
            send_port: 8765,
        }
    }
}

/// Reads the `island-tab-*` / `island-prayer-*` keys out of a personal.txt body.
/// Tolerant like the rest of personal.txt: unknown keys and bad values are
/// ignored, the last value of a key wins. Pure.
pub fn parse_tab_config(text: &str) -> TabConfig {
    let mut c = TabConfig::default();
    let flag = |v: &str| match v.trim() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "island-tabs" => {
                if let Some(b) = flag(v) {
                    c.tabs_on = b;
                }
            }
            "island-tab-order" => c.order = parse_tab_order(v),
            "island-tab-exceptions" => {
                c.exceptions = v.split([',', ';']).map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).take(64).collect();
            }
            "island-prayer-lat" => {
                if let Ok(x) = v.parse::<f64>() {
                    if (-90.0..=90.0).contains(&x) {
                        c.lat = x;
                        c.city_is_default = false;
                    }
                }
            }
            "island-prayer-lon" => {
                if let Ok(x) = v.parse::<f64>() {
                    if (-180.0..=180.0).contains(&x) {
                        c.lon = x;
                        c.city_is_default = false;
                    }
                }
            }
            "island-prayer-tz" => {
                if let Ok(x) = v.parse::<f64>() {
                    if (-12.0..=14.0).contains(&x) {
                        c.tz_hours = x;
                    }
                }
            }
            "place-lat-e5" => {
                if let Ok(x) = v.parse::<i32>() {
                    if (-9_000_000..=9_000_000).contains(&x) {
                        c.lat = x as f64 / 100_000.0;
                        c.city_is_default = false;
                    }
                }
            }
            "place-lon-e5" => {
                if let Ok(x) = v.parse::<i32>() {
                    if (-18_000_000..=18_000_000).contains(&x) {
                        c.lon = x as f64 / 100_000.0;
                        c.city_is_default = false;
                    }
                }
            }
            "place-name" => {
                if !v.is_empty() {
                    c.city = v.chars().take(48).collect();
                    c.city_is_default = false;
                }
            }
            "island-prayer-city" => {
                if !v.is_empty() {
                    c.city = v.chars().take(48).collect();
                    c.city_is_default = false;
                }
            }
            "island-prayer-adzan" => c.adzan_path = v.chars().take(512).collect(),
            "island-prayer-adzan-on" => {
                if let Some(b) = flag(v) {
                    c.adzan_on = b;
                }
            }
            "island-prayer-notify" => {
                if let Some(b) = flag(v) {
                    c.prayer_notify = b;
                }
            }
            "island-ical" => c.ical_path = v.chars().take(512).collect(),
            "island-tasks" => c.tasks_path = v.chars().take(512).collect(),
            "island-meeting" => {
                if let Some(b) = flag(v) {
                    c.meeting_mode = b;
                }
            }
            "island-otp" => {
                if let Some(b) = flag(v) {
                    c.otp_copy = b;
                }
            }
            "island-update-check" => {
                if let Some(b) = flag(v) {
                    c.update_check = b;
                }
            }
            "island-update-url" => c.update_url = v.chars().take(512).collect(),
            "island-update-args" => c.update_args = v.chars().take(128).collect(),
            "island-send-port" => {
                if let Ok(p) = v.parse::<u16>() {
                    if p >= 1024 {
                        c.send_port = p;
                    }
                }
            }
            _ => {}
        }
    }
    c
}

/// Whether the foreground program is one the island retreats for. Compares the
/// exe file name only, case-insensitively. Pure.
pub fn is_exception(exceptions: &[String], exe_path: &str) -> bool {
    let name = exe_path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    !name.is_empty() && exceptions.contains(&name)
}

// ---------- civil dates ----------

/// Days since 1970-01-01 for a Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 + doe - 719468
}

/// The inverse of `days_from_civil`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

/// Weekday of a day count: 0 = Sunday .. 6 = Saturday. (1970-01-01 was Thursday.)
pub fn weekday(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

pub fn is_leap(y: i32) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

// ---------- Hijri (arithmetic / tabular calendar) ----------

/// Hijri month names as used in Indonesia.
pub const HIJRI_MONTHS: [&str; 12] = [
    "Muharram", "Safar", "Rabiulawal", "Rabiulakhir", "Jumadilawal", "Jumadilakhir",
    "Rajab", "Syakban", "Ramadan", "Syawal", "Zulkaidah", "Zulhijah",
];

/// Days since 1970-01-01 of 1 Muharram 1 H in the arithmetic calendar
/// (16 July 622 Julian, the civil epoch).
const HIJRI_EPOCH: i64 = -492148; // days_from_civil(622, 7, 19) Gregorian proleptic

fn hijri_leap(y: i64) -> bool {
    // 11 leap years in each 30-year cycle of the arithmetic calendar
    (11 * y + 14).rem_euclid(30) < 11
}

fn hijri_year_days(y: i64) -> i64 {
    if hijri_leap(y) {
        355
    } else {
        354
    }
}

fn hijri_month_days(y: i64, m: u32) -> u32 {
    if m == 12 {
        if hijri_leap(y) {
            30
        } else {
            29
        }
    } else if m % 2 == 1 {
        30
    } else {
        29
    }
}

/// Gregorian date -> (Hijri year, month, day), arithmetic calendar. This is a
/// hisab (computed) date: the official Indonesian start of a month is set by
/// rukyat / sidang isbat and can differ by one day, so the UI labels it as
/// computed. Pure.
pub fn hijri_from_civil(y: i32, m: u32, d: u32) -> (i32, u32, u32) {
    let mut rest = days_from_civil(y, m, d) - HIJRI_EPOCH;
    // whole 30-year cycles first (10631 days each), then walk the rest
    let cycles = rest.div_euclid(10631);
    rest -= cycles * 10631;
    let mut hy = cycles * 30 + 1;
    while rest >= hijri_year_days(hy) {
        rest -= hijri_year_days(hy);
        hy += 1;
    }
    let mut hm = 1u32;
    while rest >= hijri_month_days(hy, hm) as i64 {
        rest -= hijri_month_days(hy, hm) as i64;
        hm += 1;
    }
    (hy as i32, hm, rest as u32 + 1)
}

/// Hijri date -> Gregorian date, arithmetic calendar. Pure.
pub fn civil_from_hijri(hy: i32, hm: u32, hd: u32) -> (i32, u32, u32) {
    let hy = hy as i64;
    let cycles = (hy - 1).div_euclid(30);
    let mut days = HIJRI_EPOCH + cycles * 10631;
    let mut y = cycles * 30 + 1;
    while y < hy {
        days += hijri_year_days(y);
        y += 1;
    }
    let mut m = 1u32;
    while m < hm.min(12) {
        days += hijri_month_days(hy, m) as i64;
        m += 1;
    }
    civil_from_days(days + hd.max(1) as i64 - 1)
}

// ---------- Indonesian national holidays ----------

/// One holiday: (month, day, name key, is joint leave / cuti bersama).
/// Name keys are localized by the caller.
pub type Holiday = (u32, u32, &'static str, bool);

/// Fixed-date national holidays, every year.
pub const HOLIDAYS_FIXED: [Holiday; 5] = [
    (1, 1, "new-year", false),
    (5, 1, "labour", false),
    (6, 1, "pancasila", false),
    (8, 17, "independence", false),
    (12, 25, "christmas", false),
];

/// Movable holidays and joint leave, by year. Coverage is exactly the years in
/// this table (2026-2027); outside it only the fixed dates and the computed
/// Easter-based days are known, and the UI says so instead of guessing.
/// Source: SKB 3 Menteri No. 1497/2025, 2/2025, 5/2025 (2026) and
/// No. 1205/2026, 3/2026, 2/2026 (2027), as published 2025-09-19 / 2026-09-15.
pub fn holidays_movable(year: i32) -> &'static [Holiday] {
    match year {
        2026 => &[
            (1, 16, "isra-miraj", false),
            (2, 16, "imlek", true),
            (2, 17, "imlek", false),
            (3, 18, "nyepi", true),
            (3, 19, "nyepi", false),
            (3, 20, "idulfitri", true),
            (3, 21, "idulfitri", false),
            (3, 22, "idulfitri", false),
            (3, 23, "idulfitri", true),
            (3, 24, "idulfitri", true),
            (4, 3, "good-friday", false),
            (4, 5, "easter", false),
            (5, 14, "ascension", false),
            (5, 15, "ascension", true),
            (5, 27, "iduladha", false),
            (5, 28, "iduladha", true),
            (5, 31, "waisak", false),
            (6, 16, "islamic-new-year", false),
            (8, 25, "maulid", false),
            (12, 24, "christmas", true),
        ],
        2027 => &[
            (1, 5, "isra-miraj", false),
            (2, 5, "imlek", true),
            (2, 6, "imlek", false),
            (3, 8, "nyepi", false),
            (3, 9, "idulfitri", true),
            (3, 10, "idulfitri", false),
            (3, 11, "idulfitri", false),
            (3, 12, "idulfitri", true),
            (3, 15, "idulfitri", true),
            (3, 25, "good-friday", true),
            (3, 26, "good-friday", false),
            (3, 28, "easter", false),
            (5, 6, "ascension", false),
            (5, 17, "iduladha", false),
            (5, 18, "iduladha", true),
            (5, 19, "waisak", true),
            (5, 20, "waisak", false),
            (6, 6, "islamic-new-year", false),
            (8, 15, "maulid", false),
            (12, 24, "christmas", true),
            (12, 26, "isra-miraj", false),
        ],
        _ => &[],
    }
}

/// Whether the movable table covers `year` (else only fixed + Easter days).
pub fn holiday_table_covers(year: i32) -> bool {
    !holidays_movable(year).is_empty()
}

/// Western Easter Sunday (Anonymous Gregorian computus): (month, day). The
/// Indonesian Wafat / Kebangkitan / Kenaikan days follow it, so outside the
/// SKB table those three are still exact; the rest are not guessed. Pure.
pub fn easter(year: i32) -> (u32, u32) {
    let a = year.rem_euclid(19);
    let b = year.div_euclid(100);
    let c = year.rem_euclid(100);
    let d = b.div_euclid(4);
    let e = b.rem_euclid(4);
    let f = (b + 8).div_euclid(25);
    let g = (b - f + 1).div_euclid(3);
    let h = (19 * a + b - d - g + 15).rem_euclid(30);
    let i = c.div_euclid(4);
    let k = c.rem_euclid(4);
    let l = (32 + 2 * e + 2 * i - h - k).rem_euclid(7);
    let m = (a + 11 * h + 22 * l).div_euclid(451);
    let month = (h + l - 7 * m + 114).div_euclid(31) as u32;
    let day = (h + l - 7 * m + 114).rem_euclid(31) as u32 + 1;
    (month, day)
}

/// Every holiday of a year as (day count, name key, joint leave), sorted.
/// The movable table wins over the computed Easter days when it covers the
/// year (it also carries the joint-leave days around them). Pure.
pub fn holidays_of_year(year: i32) -> Vec<(i64, &'static str, bool)> {
    let mut out: Vec<(i64, &'static str, bool)> = HOLIDAYS_FIXED.iter().map(|(m, d, k, j)| (days_from_civil(year, *m, *d), *k, *j)).collect();
    let movable = holidays_movable(year);
    if movable.is_empty() {
        let (em, ed) = easter(year);
        let e = days_from_civil(year, em, ed);
        out.push((e - 2, "good-friday", false));
        out.push((e, "easter", false));
        out.push((e + 39, "ascension", false));
    } else {
        out.extend(movable.iter().map(|(m, d, k, j)| (days_from_civil(year, *m, *d), *k, *j)));
    }
    out.sort_by_key(|(d, _, _)| *d);
    out
}

/// The holiday on a date, if any: (name key, joint leave). Pure.
pub fn holiday_on(y: i32, m: u32, d: u32) -> Option<(&'static str, bool)> {
    let day = days_from_civil(y, m, d);
    holidays_of_year(y).into_iter().find(|(hd, _, _)| *hd == day).map(|(_, k, j)| (k, j))
}

/// The next holiday strictly after a date: (days away, date, name key, joint
/// leave). Looks into next year when this year's are done. Pure.
pub fn next_holiday(y: i32, m: u32, d: u32) -> Option<(i64, (i32, u32, u32), &'static str, bool)> {
    let day = days_from_civil(y, m, d);
    for year in [y, y + 1] {
        for (hd, k, j) in holidays_of_year(year) {
            if hd > day {
                return Some((hd - day, civil_from_days(hd), k, j));
            }
        }
    }
    None
}

// ---------- prayer times (offline, Kemenag criteria) ----------

/// The eight times of a day, in minutes after local midnight.
/// `imsak` is the fasting reminder (10 minutes before Subuh), `buka` is Maghrib.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PrayerDay {
    pub imsak: i32,
    pub fajr: i32,    // Subuh
    pub sunrise: i32, // Terbit
    pub dhuha: i32,
    pub dhuhr: i32, // Dzuhur
    pub asr: i32,   // Ashar
    pub maghrib: i32,
    pub isha: i32, // Isya
}

impl PrayerDay {
    /// (key, minutes) in day order, for painting and the countdown.
    pub fn list(self) -> [(&'static str, i32); 8] {
        [
            ("imsak", self.imsak),
            ("fajr", self.fajr),
            ("sunrise", self.sunrise),
            ("dhuha", self.dhuha),
            ("dhuhr", self.dhuhr),
            ("asr", self.asr),
            ("maghrib", self.maghrib),
            ("isha", self.isha),
        ]
    }
    /// The next prayer after `now_min` (minutes after midnight, fractional):
    /// (key, minutes, minutes away). After Isya it is tomorrow's Imsak, so the
    /// caller passes tomorrow's day too. Pure.
    pub fn next_after(self, tomorrow: PrayerDay, now_min: f64) -> (&'static str, i32, f64) {
        for (k, t) in self.list() {
            if (t as f64) > now_min {
                return (k, t, t as f64 - now_min);
            }
        }
        ("imsak", tomorrow.imsak, tomorrow.imsak as f64 + 1440.0 - now_min)
    }
}

fn fix_angle(a: f64) -> f64 {
    a.rem_euclid(360.0)
}
fn fix_hour(h: f64) -> f64 {
    h.rem_euclid(24.0)
}

/// The sun's declination (degrees) and the equation of time (hours) for a
/// Julian day, from the standard low-precision solar coordinates (mean
/// longitude, mean anomaly, ecliptic longitude, obliquity) that prayer-time
/// computation has used for decades. Accurate to about a minute of time,
/// which is inside the ihtiyath margin below. Pure.
fn sun_position(jd: f64) -> (f64, f64) {
    let d = jd - 2451545.0;
    let g = fix_angle(357.529 + 0.98560028 * d).to_radians();
    let q = fix_angle(280.459 + 0.98564736 * d);
    let l = fix_angle(q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()).to_radians();
    let e = (23.439 - 0.00000036 * d).to_radians();
    let ra = (e.cos() * l.sin()).atan2(l.cos()).to_degrees() / 15.0;
    let decl = (e.sin() * l.sin()).asin().to_degrees();
    let eqt = q / 15.0 - fix_hour(ra);
    (decl, eqt)
}

/// Prayer times for a date and place, computed offline with the criteria of
/// Kementerian Agama RI: Subuh at a sun depression of 20 degrees, Isya at 18
/// degrees, Ashar by the Syafi'i shadow rule (shadow = object + noon shadow),
/// ihtiyath (safety margin) of 2 minutes added to the prayer starts and taken
/// off Terbit, Imsak 10 minutes before Subuh, Dhuha when the sun stands about
/// 4.5 degrees high. `tz_hours` is the zone offset east of UTC (WIB = 7).
/// Returns None only where the sun never reaches an angle that day (polar
/// day/night); Indonesia never hits that. Pure.
///
/// Reference check (tests): Jakarta (-6.2088, 106.8456, UTC+7) on 2026-12-23
/// is Imsak 04:04, Subuh 04:14, Terbit 05:34, Dzuhur 11:55, Ashar 15:21,
/// Maghrib 18:09, Isya 19:25 in the schedule published from Bimas Islam
/// Kemenag data (bimasislam.kemenag.go.id/jadwalsholat, via myQuran).
pub fn prayer_day(y: i32, m: u32, d: u32, lat: f64, lon: f64, tz_hours: f64) -> Option<PrayerDay> {
    // Julian day at local noon-ish; the solar position barely moves within a day
    let jd = days_from_civil(y, m, d) as f64 + 2440587.5 + (12.0 - tz_hours) / 24.0;
    let (decl, eqt) = sun_position(jd);
    let noon = 12.0 + tz_hours - lon / 15.0 - eqt; // Dzuhur before ihtiyath, hours
    let lat_r = lat.to_radians();
    let decl_r = decl.to_radians();
    // hour angle (hours) at which the sun stands `alt` degrees high
    let hour_angle = |alt: f64| -> Option<f64> {
        let cos_h = (alt.to_radians().sin() - lat_r.sin() * decl_r.sin()) / (lat_r.cos() * decl_r.cos());
        if !(-1.0..=1.0).contains(&cos_h) {
            return None;
        }
        Some(cos_h.acos().to_degrees() / 15.0)
    };
    let asr_alt = (1.0f64 / (1.0 + (lat - decl).abs().to_radians().tan())).atan().to_degrees();
    let ihtiyath = 2.0 / 60.0; // hours
    let mins = |hours: f64| (fix_hour(hours) * 60.0).round() as i32;
    let fajr = mins(noon - hour_angle(-20.0)? + ihtiyath);
    Some(PrayerDay {
        imsak: fajr - 10,
        fajr,
        sunrise: mins(noon - hour_angle(-0.833)? - ihtiyath),
        dhuha: mins(noon - hour_angle(4.5)? + ihtiyath),
        dhuhr: mins(noon + ihtiyath),
        asr: mins(noon + hour_angle(asr_alt)? + ihtiyath),
        maghrib: mins(noon + hour_angle(-0.833)? + ihtiyath),
        isha: mins(noon + hour_angle(-18.0)? + ihtiyath),
    })
}

/// "04:14" from minutes after midnight (wraps into the day). Pure.
pub fn hhmm(minutes: i32) -> String {
    let m = minutes.rem_euclid(1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}

// ---------- lyrics (.lrc beside the music file) ----------

/// One timed lyric line.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LyricLine {
    pub at_ms: i64,
    pub text: String,
}

/// Parses .lrc text: `[mm:ss]`, `[mm:ss.xx]` and `[mm:ss.xxx]` stamps, several
/// stamps on one line, metadata tags (`[ti:...]`) skipped. Sorted by time.
/// Pure.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut stamps: Vec<i64> = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else { break };
            let tag = &rest[1..close];
            match parse_lrc_stamp(tag) {
                Some(ms) => stamps.push(ms),
                None => break, // a metadata tag: the line is not a lyric
            }
            rest = rest[close + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        for at_ms in stamps {
            out.push(LyricLine { at_ms, text: rest.trim().to_string() });
        }
    }
    out.sort_by_key(|l| l.at_ms);
    out
}

fn parse_lrc_stamp(tag: &str) -> Option<i64> {
    let (mm, rest) = tag.split_once(':')?;
    let mm: i64 = mm.trim().parse().ok()?;
    let (ss, frac) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, f),
        None => (rest, "0"),
    };
    let ss: i64 = ss.trim().parse().ok()?;
    if !(0..=59).contains(&ss) || mm < 0 {
        return None;
    }
    let frac_ms: i64 = match frac.len() {
        1 => frac.parse::<i64>().ok()? * 100,
        2 => frac.parse::<i64>().ok()? * 10,
        _ => frac.get(..3)?.parse().ok()?,
    };
    Some((mm * 60 + ss) * 1000 + frac_ms)
}

/// The lyric line singing at `pos_ms` and the one after it, by index. Pure.
pub fn lyric_at(lines: &[LyricLine], pos_ms: i64) -> Option<usize> {
    let mut cur = None;
    for (i, l) in lines.iter().enumerate() {
        if l.at_ms <= pos_ms {
            cur = Some(i);
        } else {
            break;
        }
    }
    cur
}

// ---------- agenda (.ics) and tasks ----------

/// One agenda entry for a day. Times are minutes after local midnight as
/// written in the file (a TZID is kept in `tz` and shown, not converted: the
/// island does not guess another zone's offset).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AgendaItem {
    pub start_min: Option<i32>, // None: all day
    pub end_min: Option<i32>,
    pub title: String,
    pub join: Option<String>, // a meeting link found in URL / LOCATION / DESCRIPTION
    pub tz: Option<String>,
}

/// The meeting link in a text, if it holds one (Meet, Zoom, Teams, Webex,
/// Jitsi). Pure.
pub fn find_join_link(text: &str) -> Option<String> {
    for word in text.split(|c: char| c.is_whitespace() || c == '"' || c == '<' || c == '>' || c == '(' || c == ')') {
        let w = word.trim_end_matches(['.', ',', ';']);
        if (w.starts_with("https://") || w.starts_with("http://"))
            && ["meet.google.", "zoom.us/", "teams.microsoft.", "teams.live.", "webex.com/", "meet.jit.si/"].iter().any(|h| w.contains(h))
        {
            return Some(w.to_string());
        }
    }
    None
}

fn ics_unescape(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Parses an iCalendar text and returns the events that fall on the given
/// local date, sorted by start. Understands DTSTART/DTEND as date or local
/// date-time, a trailing Z read as UTC and shifted by `tz_hours`, SUMMARY,
/// URL/LOCATION/DESCRIPTION for the join link, and RRULE with FREQ=DAILY or
/// WEEKLY plus COUNT/UNTIL/INTERVAL (expanded at most 370 occurrences).
/// Anything else (BYDAY sets, EXDATE, VTIMEZONE) is not guessed: such an
/// event shows on its DTSTART day only. Pure.
pub fn agenda_on(ics: &str, y: i32, m: u32, d: u32, tz_hours: f64) -> Vec<AgendaItem> {
    // unfold continuation lines (a line starting with a space or tab)
    let mut lines: Vec<String> = Vec::new();
    for raw in ics.lines() {
        let raw = raw.trim_end_matches('\r');
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(&raw[1..]);
        } else {
            lines.push(raw.to_string());
        }
    }
    let want = days_from_civil(y, m, d);
    let mut out: Vec<AgendaItem> = Vec::new();
    let mut ev: Vec<(String, String, String)> = Vec::new(); // (name, params, value)
    let mut inside = false;
    for line in &lines {
        let line = line.trim();
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            inside = true;
            ev.clear();
            continue;
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            inside = false;
            if let Some(items) = agenda_event(&ev, want, tz_hours) {
                out.extend(items);
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((head, value)) = line.split_once(':') {
            let (name, params) = match head.split_once(';') {
                Some((n, p)) => (n, p),
                None => (head, ""),
            };
            ev.push((name.trim().to_ascii_uppercase(), params.to_string(), value.to_string()));
        }
    }
    out.sort_by_key(|i| i.start_min.unwrap_or(-1));
    out
}

/// (day count, minutes) of an iCalendar date/date-time value. A Z suffix is
/// UTC, shifted into the local zone; a bare date is all-day (minutes None).
fn ics_when(value: &str, tz_hours: f64) -> Option<(i64, Option<i32>)> {
    let v = value.trim();
    if v.len() < 8 || !v[..8].chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (y, m, d) = (v[..4].parse::<i32>().ok()?, v[4..6].parse::<u32>().ok()?, v[6..8].parse::<u32>().ok()?);
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let day = days_from_civil(y, m, d);
    if v.len() == 8 {
        return Some((day, None));
    }
    let t = v.get(9..15)?;
    if !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mins = t[..2].parse::<i32>().ok()? * 60 + t[2..4].parse::<i32>().ok()?;
    if v.ends_with('Z') || v.ends_with('z') {
        let local = mins + (tz_hours * 60.0).round() as i32;
        Some((day + local.div_euclid(1440) as i64, Some(local.rem_euclid(1440))))
    } else {
        Some((day, Some(mins)))
    }
}

fn agenda_event(ev: &[(String, String, String)], want: i64, tz_hours: f64) -> Option<Vec<AgendaItem>> {
    let get = |name: &str| ev.iter().find(|(n, _, _)| n == name);
    let (_, start_params, start_value) = get("DTSTART")?;
    let (start_day, start_min) = ics_when(start_value, tz_hours)?;
    let end_min = get("DTEND").and_then(|(_, _, v)| ics_when(v, tz_hours)).and_then(|(ed, em)| {
        if ed == start_day {
            em
        } else if ed > start_day {
            Some(1440) // runs past midnight: the island shows it to the day's end
        } else {
            None
        }
    });
    let title = get("SUMMARY").map(|(_, _, v)| ics_unescape(v).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_default();
    let mut join = None;
    for name in ["URL", "LOCATION", "DESCRIPTION"] {
        if join.is_none() {
            if let Some((_, _, v)) = get(name) {
                join = find_join_link(&ics_unescape(v));
            }
        }
    }
    let tz = start_params.split(';').find_map(|p| p.strip_prefix("TZID=")).map(|s| s.trim_matches('"').to_string());
    // which days does it fall on?
    let mut days = vec![start_day];
    if let Some((_, _, rule)) = get("RRULE") {
        let mut freq = "";
        let mut interval = 1i64;
        let mut count = 370i64;
        let mut until = i64::MAX;
        for part in rule.split(';') {
            if let Some((k, v)) = part.split_once('=') {
                match k.trim().to_ascii_uppercase().as_str() {
                    "FREQ" => freq = v.trim(),
                    "INTERVAL" => interval = v.trim().parse::<i64>().unwrap_or(1).max(1),
                    "COUNT" => count = v.trim().parse::<i64>().unwrap_or(370).clamp(1, 370),
                    "UNTIL" => {
                        if let Some((ud, _)) = ics_when(v, tz_hours) {
                            until = ud;
                        }
                    }
                    _ => {}
                }
            }
        }
        let step = match freq.to_ascii_uppercase().as_str() {
            "DAILY" => interval,
            "WEEKLY" => interval * 7,
            _ => 0,
        };
        if step > 0 {
            days.clear();
            let mut day = start_day;
            let mut n = 0;
            while n < count && day <= until && day <= want {
                days.push(day);
                day += step;
                n += 1;
            }
        }
    }
    if !days.contains(&want) {
        return None;
    }
    Some(vec![AgendaItem { start_min, end_min, title, join, tz }])
}

/// One line of the tasks file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TaskItem {
    pub done: bool,
    pub text: String,
}

/// Parses the tasks file: `- [ ] text`, `- [x] text`, or a plain line (open).
/// Blank lines and `#` comments are skipped. Pure.
pub fn parse_tasks(text: &str) -> Vec<TaskItem> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let body = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
        let (done, text) = if let Some(rest) = body.strip_prefix("[ ]") {
            (false, rest.trim())
        } else if let Some(rest) = body.strip_prefix("[x]").or_else(|| body.strip_prefix("[X]")) {
            (true, rest.trim())
        } else {
            (false, body)
        };
        if !text.is_empty() {
            out.push(TaskItem { done, text: text.chars().take(160).collect() });
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

/// The tasks file back as text (what a toggle writes). Pure.
pub fn tasks_to_text(tasks: &[TaskItem]) -> String {
    tasks.iter().map(|t| format!("- [{}] {}\n", if t.done { "x" } else { " " }, t.text)).collect()
}

// ---------- one-time codes in a notification ----------

/// Spots a one-time code (4-8 digits) in a notification text: a digit run near
/// a word that says it is a code (otp, kode, code, verifikasi, verification,
/// pin). A bare number with no such word is not a code, and a longer digit
/// run (a phone or account number) never matches. The code is returned for
/// display and one-click copy only; nothing here stores it. Pure.
pub fn find_otp(text: &str) -> Option<String> {
    const WORDS: [&str; 10] = ["otp", "kode", "code", "verifikasi", "verification", "verify", "pin", "sandi", "password", "token"];
    let low = text.to_ascii_lowercase();
    if !WORDS.iter().any(|w| low.contains(w)) {
        return None;
    }
    let bytes: Vec<char> = text.chars().collect();
    let mut best: Option<(usize, String)> = None; // (distance to a keyword, code)
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let len = i - start;
            if (4..=8).contains(&len) {
                // not part of a longer grouped number like 0812-3456-7890
                let grouped = (start >= 2 && bytes[start - 1] == '-' && bytes[start - 2].is_ascii_digit())
                    || (i + 1 < bytes.len() && bytes[i] == '-' && bytes[i + 1].is_ascii_digit());
                if !grouped {
                    let code: String = bytes[start..i].iter().collect();
                    // distance from this run to the nearest keyword occurrence
                    let mut dist = usize::MAX;
                    for w in WORDS {
                        let mut at = 0;
                        while let Some(p) = low[at..].find(w) {
                            let p = at + p;
                            dist = dist.min(p.abs_diff(start));
                            at = p + w.len();
                        }
                    }
                    if best.as_ref().is_none_or(|(bd, _)| dist < *bd) {
                        best = Some((dist, code));
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    best.map(|(_, c)| c)
}

// ---------- timer, Pomodoro, stopwatch (state that outlives the open island) ----------

/// A countdown. `ends_at` is a millisecond tick of the caller's clock
/// (GetTickCount64 in the island); 0 = not running. Pure arithmetic.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Countdown {
    pub ends_at: u64,
    pub total_ms: u64,
}

impl Countdown {
    pub fn start(now: u64, ms: u64) -> Countdown {
        Countdown { ends_at: now + ms, total_ms: ms }
    }
    pub fn left_ms(self, now: u64) -> u64 {
        self.ends_at.saturating_sub(now)
    }
    pub fn running(self, now: u64) -> bool {
        self.ends_at != 0 && now < self.ends_at
    }
    pub fn rang(self, now: u64) -> bool {
        self.ends_at != 0 && now >= self.ends_at
    }
    /// Adds time, capped at two hours from now (the strip row's +5 rule).
    pub fn add(self, now: u64, ms: u64) -> Countdown {
        let ends_at = if self.ends_at == 0 { now + ms } else { (self.ends_at + ms).min(now + 7_200_000) };
        Countdown { ends_at, total_ms: self.total_ms + ms }
    }
}

/// Which stretch of a Pomodoro cycle is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PomoPhase {
    Focus,
    Break,
    LongBreak,
}

/// A Pomodoro: focus / break rounds, a long break after every `rounds`
/// focuses. The state is plain data with a text form, so it survives the
/// island closing and the bar restarting; `tick` is called with the caller's
/// clock and reports a phase change exactly once. Pure.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pomodoro {
    pub phase: PomoPhase,
    pub ends_at: u64, // tick the phase ends; 0 = paused or stopped
    pub left_ms: u64, // time left while paused
    pub done_focus: u32,
    pub focus_ms: u64,
    pub break_ms: u64,
    pub long_ms: u64,
    pub rounds: u32,
}

impl Default for Pomodoro {
    fn default() -> Pomodoro {
        Pomodoro { phase: PomoPhase::Focus, ends_at: 0, left_ms: 25 * 60_000, done_focus: 0, focus_ms: 25 * 60_000, break_ms: 5 * 60_000, long_ms: 15 * 60_000, rounds: 4 }
    }
}

impl Pomodoro {
    fn phase_ms(self) -> u64 {
        match self.phase {
            PomoPhase::Focus => self.focus_ms,
            PomoPhase::Break => self.break_ms,
            PomoPhase::LongBreak => self.long_ms,
        }
    }
    pub fn running(self) -> bool {
        self.ends_at != 0
    }
    pub fn left(self, now: u64) -> u64 {
        if self.ends_at != 0 {
            self.ends_at.saturating_sub(now)
        } else {
            self.left_ms
        }
    }
    pub fn start_pause(mut self, now: u64) -> Pomodoro {
        if self.ends_at != 0 {
            self.left_ms = self.ends_at.saturating_sub(now);
            self.ends_at = 0;
        } else {
            let left = if self.left_ms == 0 { self.phase_ms() } else { self.left_ms };
            self.ends_at = now + left;
        }
        self
    }
    pub fn reset(mut self) -> Pomodoro {
        self.phase = PomoPhase::Focus;
        self.ends_at = 0;
        self.done_focus = 0;
        self.left_ms = self.focus_ms;
        self
    }
    /// Advances past a finished phase. Returns the phase that just ended, once;
    /// the next phase starts at once (a Pomodoro keeps its rhythm) unless the
    /// caller pauses it. A long sleep does not cascade through phases: at most
    /// one change per tick, and the new phase starts from `now`. Pure.
    #[allow(clippy::manual_is_multiple_of)] // is_multiple_of is newer than the 1.85 MSRV
    pub fn tick(mut self, now: u64) -> (Pomodoro, Option<PomoPhase>) {
        if self.ends_at == 0 || now < self.ends_at {
            return (self, None);
        }
        let ended = self.phase;
        self.phase = match ended {
            PomoPhase::Focus => {
                self.done_focus += 1;
                if self.rounds > 0 && self.done_focus % self.rounds == 0 {
                    PomoPhase::LongBreak
                } else {
                    PomoPhase::Break
                }
            }
            PomoPhase::Break | PomoPhase::LongBreak => PomoPhase::Focus,
        };
        self.ends_at = now + self.phase_ms();
        self.left_ms = self.phase_ms();
        (self, Some(ended))
    }
    /// `phase|ends_at|left_ms|done_focus|focus_ms|break_ms|long_ms|rounds`.
    /// `ends_at` is a boot-relative tick: after a restart it means nothing, so
    /// the caller rebases with `rebase` (a running phase resumes from the
    /// saved left time, it does not pretend the bar was up all along). Pure.
    pub fn to_text(self) -> String {
        let p = match self.phase {
            PomoPhase::Focus => 0,
            PomoPhase::Break => 1,
            PomoPhase::LongBreak => 2,
        };
        format!("{p}|{}|{}|{}|{}|{}|{}|{}", self.ends_at, self.left_ms, self.done_focus, self.focus_ms, self.break_ms, self.long_ms, self.rounds)
    }
    pub fn from_text(s: &str) -> Option<Pomodoro> {
        let f: Vec<&str> = s.trim().split('|').collect();
        if f.len() != 8 {
            return None;
        }
        let n = |i: usize| f[i].trim().parse::<u64>().ok();
        Some(Pomodoro {
            phase: match n(0)? {
                0 => PomoPhase::Focus,
                1 => PomoPhase::Break,
                2 => PomoPhase::LongBreak,
                _ => return None,
            },
            ends_at: n(1)?,
            left_ms: n(2)?,
            done_focus: n(3)? as u32,
            focus_ms: n(4)?.clamp(60_000, 4 * 3_600_000),
            break_ms: n(5)?.clamp(60_000, 3_600_000),
            long_ms: n(6)?.clamp(60_000, 3_600_000),
            rounds: (n(7)? as u32).clamp(1, 12),
        })
    }
    /// After a restart: a phase that was running resumes paused at its saved
    /// left time. Pure.
    pub fn rebase(mut self) -> Pomodoro {
        if self.ends_at != 0 {
            self.ends_at = 0;
            if self.left_ms == 0 {
                self.left_ms = self.phase_ms();
            }
        }
        self
    }
}

/// A stopwatch with laps. Pure.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Stopwatch {
    pub started_at: u64, // 0 = paused/stopped
    pub banked_ms: u64,  // elapsed before the current run stretch
    pub laps: Vec<u64>,  // elapsed at each lap
}

impl Stopwatch {
    pub fn elapsed(&self, now: u64) -> u64 {
        self.banked_ms + if self.started_at != 0 { now.saturating_sub(self.started_at) } else { 0 }
    }
    pub fn running(&self) -> bool {
        self.started_at != 0
    }
    pub fn start_pause(&mut self, now: u64) {
        if self.started_at != 0 {
            self.banked_ms = self.elapsed(now);
            self.started_at = 0;
        } else {
            self.started_at = now;
        }
    }
    pub fn lap(&mut self, now: u64) {
        if self.running() && self.laps.len() < 99 {
            self.laps.push(self.elapsed(now));
        }
    }
    pub fn reset(&mut self) {
        *self = Stopwatch::default();
    }
}

/// "1:02:03" / "2:03" from milliseconds. Pure.
pub fn fmt_hms(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// ---------- QR code (byte mode, error level M, versions 1-6) ----------
//
// Written from the QR specification's public structure: GF(256) Reed-Solomon,
// the version tables below, format information by BCH. No third-party code or
// assets. Byte mode at level M holds 14..106 bytes across versions 1-6, which
// covers a LAN send link (`http://192.168.1.5:8765/<token>`) with room to
// spare; longer text is refused, never truncated into a broken code.

/// (total codewords, EC codewords per block, blocks, remainder bits,
/// alignment centres) for versions 1..=6 at level M.
const QR_M: [(usize, usize, usize, usize, &[usize]); 6] = [
    (26, 10, 1, 0, &[]),
    (44, 16, 1, 7, &[6, 18]),
    (70, 26, 1, 7, &[6, 22]),
    (100, 18, 2, 7, &[6, 26]),
    (134, 24, 2, 7, &[6, 30]),
    (172, 16, 4, 7, &[6, 34]),
];

/// Byte capacity of each version 1..=6 at level M.
pub fn qr_capacity(version: usize) -> usize {
    let (total, ec, blocks, _, _) = QR_M[version - 1];
    total - ec * blocks - 2 // mode + length + terminator slack, as the spec tables give
}

/// A QR matrix: `size` modules a side, row-major, true = dark. No quiet zone;
/// the painter adds it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Qr {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl Qr {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

fn gf_mul(mut x: u8, mut y: u8) -> u8 {
    // GF(256) with the QR primitive polynomial x^8+x^4+x^3+x^2+1 (0x11D)
    let mut z = 0u16;
    while y != 0 {
        if y & 1 != 0 {
            z ^= x as u16;
        }
        let hi = x & 0x80;
        x <<= 1;
        if hi != 0 {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    z as u8
}

fn rs_generator(degree: usize) -> Vec<u8> {
    // coefficients of prod (x - a^i), i in 0..degree, highest first, leading 1 dropped
    let mut poly = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; poly.len() + 1];
        for (i, &c) in poly.iter().enumerate() {
            next[i] ^= gf_mul(c, root);
            next[i + 1] ^= c;
        }
        poly = next;
        root = gf_mul(root, 2);
    }
    poly[1..].to_vec()
}

fn rs_remainder(data: &[u8], genpoly: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; genpoly.len()];
    for &b in data {
        let factor = b ^ rem.remove(0);
        rem.push(0);
        for (i, &g) in genpoly.iter().enumerate() {
            rem[i] ^= gf_mul(g, factor);
        }
    }
    rem
}

/// Encodes text as a QR code (UTF-8 bytes). None when it does not fit
/// version 6 at level M (106 bytes). Pure.
#[allow(clippy::manual_is_multiple_of)] // is_multiple_of is newer than the 1.85 MSRV
pub fn qr_encode(text: &str) -> Option<Qr> {
    let data = text.as_bytes();
    let version = (1..=6).find(|&v| data.len() <= qr_capacity(v))?;
    let (total, ec_len, blocks, remainder_bits, align) = QR_M[version - 1];
    let data_cw = total - ec_len * blocks;
    // bit stream: mode 0100, length (8 bits up to version 9), bytes, terminator, pad
    let mut bits: Vec<bool> = Vec::new();
    let push = |bits: &mut Vec<bool>, value: usize, len: usize| {
        for i in (0..len).rev() {
            bits.push(value >> i & 1 != 0);
        }
    };
    push(&mut bits, 0b0100, 4);
    push(&mut bits, data.len(), 8);
    for &b in data {
        push(&mut bits, b as usize, 8);
    }
    let cap_bits = data_cw * 8;
    let term = (cap_bits - bits.len()).min(4);
    bits.resize(bits.len() + term, false);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut cw: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8)).collect();
    let mut pad = 0xECu8;
    while cw.len() < data_cw {
        cw.push(pad);
        pad ^= 0xEC ^ 0x11;
    }
    // split into blocks (level M versions 1-6 split evenly), EC per block, interleave
    let per = data_cw / blocks;
    let genpoly = rs_generator(ec_len);
    let mut block_data: Vec<&[u8]> = Vec::new();
    let mut block_ec: Vec<Vec<u8>> = Vec::new();
    for i in 0..blocks {
        let block = &cw[i * per..(i + 1) * per];
        block_data.push(block);
        block_ec.push(rs_remainder(block, &genpoly));
    }
    let mut stream: Vec<u8> = Vec::with_capacity(total);
    for i in 0..per {
        for b in &block_data {
            stream.push(b[i]);
        }
    }
    for i in 0..ec_len {
        for e in &block_ec {
            stream.push(e[i]);
        }
    }
    let mut stream_bits: Vec<bool> = Vec::with_capacity(total * 8 + remainder_bits);
    for &b in &stream {
        push(&mut stream_bits, b as usize, 8);
    }
    stream_bits.resize(stream_bits.len() + remainder_bits, false);

    let size = version * 4 + 17;
    // function modules and the data area, drawn once; masks tried over it
    let mut base = vec![false; size * size];
    let mut func = vec![false; size * size];
    let set = |base: &mut Vec<bool>, func: &mut Vec<bool>, x: i32, y: i32, dark: bool| {
        if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
            base[y as usize * size + x as usize] = dark;
            func[y as usize * size + x as usize] = true;
        }
    };
    // timing
    for i in 0..size as i32 {
        let dark = i % 2 == 0;
        set(&mut base, &mut func, i, 6, dark);
        set(&mut base, &mut func, 6, i, dark);
    }
    // finder patterns with separators
    for (cx, cy) in [(3, 3), (size as i32 - 4, 3), (3, size as i32 - 4)] {
        for dy in -4..=4i32 {
            for dx in -4..=4i32 {
                let dist = dx.abs().max(dy.abs());
                set(&mut base, &mut func, cx + dx, cy + dy, dist != 2 && dist != 4);
            }
        }
    }
    // alignment patterns
    for &cy in align {
        for &cx in align {
            let near_finder = (cx <= 8 && cy <= 8) || (cx >= size - 9 && cy <= 8) || (cx <= 8 && cy >= size - 9);
            if near_finder {
                continue;
            }
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    set(&mut base, &mut func, cx as i32 + dx, cy as i32 + dy, dx.abs().max(dy.abs()) != 1);
                }
            }
        }
    }
    // reserve the format information areas (filled per mask below)
    for i in 0..9i32 {
        if i != 6 {
            // (6, 8) and (8, 6) are timing modules, not format information
            set(&mut base, &mut func, i, 8, false);
            set(&mut base, &mut func, 8, i, false);
        }
    }
    for i in 0..8i32 {
        set(&mut base, &mut func, size as i32 - 1 - i, 8, false);
        set(&mut base, &mut func, 8, size as i32 - 1 - i, false);
    }
    set(&mut base, &mut func, 8, size as i32 - 8, true); // the always-dark module
    // data, zig-zag from the bottom right, skipping column 6
    let mut placed = base.clone();
    let mut bit = 0usize;
    let mut upward = true;
    let mut x = size as i32 - 1;
    while x >= 1 {
        if x == 6 {
            x -= 1;
        }
        for step in 0..size as i32 {
            let y = if upward { size as i32 - 1 - step } else { step };
            for dx in [0, -1] {
                let (px, py) = (x + dx, y);
                if !func[py as usize * size + px as usize] {
                    placed[py as usize * size + px as usize] = stream_bits.get(bit).copied().unwrap_or(false);
                    bit += 1;
                }
            }
        }
        upward = !upward;
        x -= 2;
    }
    // try every mask, keep the lowest penalty (the spec's four rules, the
    // finder-like rule in its common simplified form)
    let mut best: Option<(i32, Vec<bool>)> = None;
    for mask in 0..8u8 {
        let mut m = placed.clone();
        for y in 0..size {
            for x in 0..size {
                if !func[y * size + x] && qr_mask(mask, x, y) {
                    m[y * size + x] = !m[y * size + x];
                }
            }
        }
        qr_format(&mut m, size, mask);
        let score = qr_penalty(&m, size);
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, m));
        }
    }
    Some(Qr { size, modules: best.unwrap().1 })
}

fn qr_mask(mask: u8, x: usize, y: usize) -> bool {
    let (x, y) = (x as i32, y as i32);
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (x / 3 + y / 2) % 2 == 0,
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
        _ => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
    }
}

/// The 15 format bits for level M (indicator 00) and a mask: 5 data bits,
/// 10 BCH bits (generator 0x537), XOR mask 0x5412. Pure.
pub fn qr_format_bits(mask: u8) -> u16 {
    let data = (mask as u16) & 0b111; // level M indicator is 00
    let mut rem = data << 10;
    for i in (10..15).rev() {
        if rem >> i & 1 != 0 {
            rem ^= 0x537 << (i - 10);
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn qr_format(m: &mut [bool], size: usize, mask: u8) {
    let bits = qr_format_bits(mask);
    let bit = |i: u16| bits >> i & 1 != 0;
    // first copy, around the top-left finder
    for i in 0..6usize {
        m[8 * size + i] = bit(i as u16);
    }
    m[8 * size + 7] = bit(6);
    m[8 * size + 8] = bit(7);
    m[7 * size + 8] = bit(8);
    for i in 9..15usize {
        m[(14 - i) * size + 8] = bit(i as u16);
    }
    // second copy, split along the other two finders
    for i in 0..8usize {
        m[8 * size + (size - 1 - i)] = bit(i as u16);
    }
    for i in 8..15usize {
        m[(size - 15 + i) * size + 8] = bit(i as u16);
    }
    m[(size - 8) * size + 8] = true; // always dark
}

fn qr_penalty(m: &[bool], size: usize) -> i32 {
    let mut score = 0i32;
    let at = |x: usize, y: usize| m[y * size + x];
    // runs of five or more in rows and columns
    for i in 0..size {
        for row in [true, false] {
            let (mut run, mut color) = (0usize, false);
            for j in 0..size {
                let c = if row { at(j, i) } else { at(i, j) };
                if j == 0 || c != color {
                    if run >= 5 {
                        score += 3 + (run - 5) as i32;
                    }
                    run = 1;
                    color = c;
                } else {
                    run += 1;
                }
            }
            if run >= 5 {
                score += 3 + (run - 5) as i32;
            }
        }
    }
    // 2x2 blocks of one colour
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = at(x, y);
            if c == at(x + 1, y) && c == at(x, y + 1) && c == at(x + 1, y + 1) {
                score += 3;
            }
        }
    }
    // finder-like pattern 1011101 with four light modules beside it
    let pat = [true, false, true, true, true, false, true];
    for i in 0..size {
        for row in [true, false] {
            let line: Vec<bool> = (0..size).map(|j| if row { at(j, i) } else { at(i, j) }).collect();
            for s in 0..size.saturating_sub(6) {
                if line[s..s + 7] == pat {
                    let before = s >= 4 && line[s - 4..s].iter().all(|c| !c);
                    let after = s + 11 <= size && line[s + 7..s + 11].iter().all(|c| !c);
                    if before || after {
                        score += 40;
                    }
                }
            }
        }
    }
    // dark-module proportion
    let dark = m.iter().filter(|c| **c).count() as i32;
    let pct = dark * 100 / (size * size) as i32;
    score += ((pct - 50).abs() / 5) * 10;
    score
}

// ---------- send a file to the phone (LAN only, token in the link) ----------

/// What a request to the little LAN server asks for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SendRequest {
    /// The list page: `/<token>` or `/<token>/`
    List,
    /// One shelf file by index: `/<token>/<index>`
    File(usize),
    /// Phone uploads a file/image: POST `/<token>/upload`
    Upload,
    /// A received image thumbnail/original by safe name.
    Received(String),
    /// Anything else, a wrong token: refused.
    Refuse,
}

/// Parses the first line of an HTTP request against the session token.
/// The token is the whole credential: it is minted per send session, travels
/// only in the QR link on the user's own screen, and the server stops when
/// the tab closes the session (off = no listener at all). Pure.
pub fn parse_send_request(first_line: &str, token: &str) -> SendRequest {
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    if method != "GET" && method != "POST" {
        return SendRequest::Refuse;
    }
    let Some(path) = parts.next() else { return SendRequest::Refuse };
    let path = path.split('?').next().unwrap_or("");
    let mut seg = path.trim_start_matches('/').split('/');
    let Some(got) = seg.next() else { return SendRequest::Refuse };
    if !token_eq(got, token) {
        return SendRequest::Refuse;
    }
    match seg.next() {
        None | Some("") if method == "GET" => SendRequest::List,
        Some("upload") if method == "POST" && seg.next().is_none() => SendRequest::Upload,
        Some("recv") if method == "GET" => match seg.next() {
            Some(name) if seg.next().is_none() && !name.is_empty() => SendRequest::Received(safe_filename(name)),
            _ => SendRequest::Refuse,
        },
        Some(n) if method == "GET" => match n.parse::<usize>() {
            Ok(i) if seg.next().is_none() => SendRequest::File(i),
            _ => SendRequest::Refuse,
        },
        _ => SendRequest::Refuse,
    }
}

/// Token comparison without an early exit on the first wrong character.
fn token_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A download file name made safe for a Content-Disposition header: no quotes,
/// no path separators, no control characters. Pure.
pub fn safe_filename(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or("file");
    let clean: String = base.chars().map(|c| if c == '"' || (c as u32) < 32 { '_' } else { c }).collect();
    if clean.trim().is_empty() {
        "file".to_string()
    } else {
        clean
    }
}

/// One file part of a multipart/form-data upload: (safe filename, bytes).
/// Bounded and strict: no filename or no boundary means no file, never a
/// guess. The caller caps total size and owns saving/cancel/resend state.
pub fn parse_multipart_file(headers: &str, body: &[u8]) -> Option<(String, Vec<u8>)> {
    let boundary = headers.lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-type:"))
        .and_then(|l| l.split("boundary=").nth(1))
        .map(|b| b.trim().trim_matches('"').to_string())?;
    if boundary.is_empty() || boundary.len() > 128 {
        return None;
    }
    let marker = format!("--{boundary}").into_bytes();
    let find = |hay: &[u8], needle: &[u8], from: usize| {
        hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
    };
    let start = find(body, &marker, 0)?;
    let head_end = find(body, b"\r\n\r\n", start)? + 4;
    let head = String::from_utf8_lossy(&body[start..head_end]).into_owned();
    let name = head.split("filename=").nth(1)?.trim_start_matches('"').split('"').next()?;
    if name.is_empty() {
        return None;
    }
    let end_marker = format!("\r\n--{boundary}").into_bytes();
    let end = find(body, &end_marker, head_end)?;
    Some((safe_filename(name), body[head_end..end].to_vec()))
}

/// HTML-escapes a file name for the list page. Pure.
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A content type by extension, for the phone's browser. Pure.
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

// ---------- SHA-256 (update download verification) ----------

/// SHA-256 of a byte slice, hex lower-case. Written from FIPS 180-4; the
/// test vectors in this file pin it down. Pure.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---------- in-app update model ----------

/// What the update endpoint publishes: a tiny key=value manifest the island
/// fetches from the configured URL. No endpoint configured = no check, and
/// the tab says exactly that.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct UpdateManifest {
    pub version: String,
    pub url: String,    // the installer to download
    pub sha256: String, // may be empty: then nothing is verified, and the UI says so
    pub notes: String,
}

pub fn parse_update_manifest(text: &str) -> Option<UpdateManifest> {
    let mut m = UpdateManifest::default();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "version" => m.version = v.trim().to_string(),
                "url" => m.url = v.trim().to_string(),
                "sha256" => m.sha256 = v.trim().to_ascii_lowercase(),
                "notes" => m.notes = v.trim().to_string(),
                _ => {}
            }
        }
    }
    if m.version.is_empty() || !(m.url.starts_with("https://") || m.url.starts_with("http://")) {
        return None;
    }
    if !m.sha256.is_empty() && !(m.sha256.len() == 64 && m.sha256.chars().all(|c| c.is_ascii_hexdigit())) {
        return None; // a malformed hash is not "no hash": refuse the manifest
    }
    Some(m)
}

/// Dotted version comparison: is `new` newer than `cur`? Numeric parts only;
/// a part that is not a number makes the whole version unusable (false).
/// Pure.
pub fn version_newer(new: &str, cur: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u64>> {
        let s = s.trim().trim_start_matches('v');
        if s.is_empty() {
            return None;
        }
        s.split('.').map(|p| p.parse::<u64>().ok()).collect()
    };
    let (Some(a), Some(b)) = (parse(new), parse(cur)) else { return false };
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

// ---------- settings backup bundle ----------

/// The backup file: named text sections under one header, so personalisation
/// (and anything else text-shaped) travels in a single file the user can keep
/// or move. Import refuses a file without the header or with a section name
/// that is not a plain file name: a backup must never write outside its
/// folder. Pure.
pub const BACKUP_HEADER: &str = "island-backup 1";

pub fn backup_build(sections: &[(String, String)]) -> String {
    let mut out = String::from(BACKUP_HEADER);
    out.push('\n');
    for (name, body) in sections {
        out.push_str(&format!("[{name}]\n"));
        out.push_str(body);
        if !body.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

pub fn backup_parse(text: &str) -> Option<Vec<(String, String)>> {
    let mut lines = text.lines();
    if lines.next()?.trim() != BACKUP_HEADER {
        return None;
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
            let name = &line[1..line.len() - 1];
            if name.contains(['\\', '/', ':']) || name.contains("..") {
                return None;
            }
            out.push((name.to_string(), String::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        } else if !line.trim().is_empty() {
            return None; // content before the first section
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_order_is_the_enabled_set_in_order() {
        assert_eq!(parse_tab_order(""), Tab::ALL.to_vec());
        assert_eq!(parse_tab_order("prayer,music"), [Tab::Prayer, Tab::Music]);
        assert_eq!(parse_tab_order("music, music, bogus, sistem"), [Tab::Music, Tab::System]);
        assert_eq!(parse_tab_order("ibadah hari-ini alat kontrol"), [Tab::Prayer, Tab::Today, Tab::Tools, Tab::Control]);
        let order = [Tab::Music, Tab::Prayer, Tab::Today];
        assert_eq!(step_tab(&order, Tab::Today, false), Tab::Music);
        assert_eq!(step_tab(&order, Tab::Music, true), Tab::Today);
        assert_eq!(step_tab(&order, Tab::System, false), Tab::Music); // disabled cur lands on the first
    }

    #[test]
    fn config_defaults_are_jakarta_labelled_and_no_endpoint() {
        let c = parse_tab_config("");
        // safe defaults: nothing runs until the user switches it on
        assert!(!c.tabs_on && !c.prayer_notify && !c.meeting_mode && !c.otp_copy && !c.update_check);
        assert!(c.city_is_default && c.city == "Jakarta");
        // an explicit choice in the file is honoured exactly
        let on = parse_tab_config("island-tabs=1\nisland-prayer-notify=1\nisland-meeting=1\nisland-otp=1\nisland-update-check=1\n");
        assert!(on.tabs_on && on.prayer_notify && on.meeting_mode && on.otp_copy && on.update_check);
        assert_eq!((c.lat, c.lon, c.tz_hours), (-6.2088, 106.8456, 7.0));
        assert!(c.update_url.is_empty() && c.adzan_path.is_empty() && !c.adzan_on);
        let c = parse_tab_config("island-tabs=0\nisland-tab-order=timer,music\nisland-tab-exceptions=Chrome.EXE, code.exe\nisland-prayer-lat=-7.25\nisland-prayer-lon=112.75\nisland-prayer-city=Surabaya\nisland-send-port=80\nbogus=1\nisland-prayer-lat=999\n");
        assert!(!c.tabs_on);
        assert_eq!(c.order, [Tab::Timer, Tab::Music]);
        assert!(is_exception(&c.exceptions, r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!is_exception(&c.exceptions, r"C:\Windows\explorer.exe"));
        assert_eq!((c.lat, c.lon, c.city.as_str(), c.city_is_default), (-7.25, 112.75, "Surabaya", false));
        assert_eq!(c.send_port, 8765); // a privileged port is refused, the default stands
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(weekday(0), 4); // Thursday
        for date in [(2026, 12, 23), (2024, 2, 29), (2000, 1, 1), (1900, 3, 1), (622, 7, 19)] {
            assert_eq!(civil_from_days(days_from_civil(date.0, date.1, date.2)), date);
        }
        assert_eq!(weekday(days_from_civil(2026, 12, 23)), 3); // Wednesday
    }

    #[test]
    fn hijri_matches_known_indonesian_dates_within_a_day() {
        // Official Indonesian dates (SKB libur nasional): 1 Syawal 1447 =
        // 2026-03-21, 10 Zulhijah 1447 = 2026-05-27, 1 Muharram 1448 =
        // 2026-06-16, and 2026-12-23 is published as 14 Rajab 1448.
        // The arithmetic calendar may sit one day off the rukyat decision;
        // more than that is a bug.
        let near = |g: (i32, u32, u32), h: (i32, u32, u32)| {
            let got = civil_from_hijri(h.0, h.1, h.2);
            let diff = (days_from_civil(got.0, got.1, got.2) - days_from_civil(g.0, g.1, g.2)).abs();
            assert!(diff <= 1, "{h:?} -> {got:?}, official {g:?}");
            let back = hijri_from_civil(g.0, g.1, g.2);
            let back_g = civil_from_hijri(back.0, back.1, back.2);
            let want_g = civil_from_hijri(h.0, h.1, h.2);
            let diff = (days_from_civil(back_g.0, back_g.1, back_g.2) - days_from_civil(want_g.0, want_g.1, want_g.2)).abs();
            assert!(diff <= 1, "{g:?} -> {back:?} (official {h:?})");
        };
        near((2026, 3, 21), (1447, 10, 1));
        near((2026, 5, 27), (1447, 12, 10));
        near((2026, 6, 16), (1448, 1, 1));
        near((2026, 12, 23), (1448, 7, 14));
        // exact round trip inside the arithmetic calendar itself
        for h in [(1448, 7, 14), (1447, 9, 1), (1, 1, 1), (1500, 12, 29)] {
            let g = civil_from_hijri(h.0, h.1, h.2);
            assert_eq!(hijri_from_civil(g.0, g.1, g.2), h);
        }
    }

    #[test]
    fn holidays_fixed_movable_and_easter() {
        // SKB 2026 (see holidays_movable): Idulfitri 21-22 Mar, Nyepi 19 Mar,
        // Waisak 31 May, 1 Muharram 16 Jun, Maulid 25 Aug, cuti bersama 24 Dec.
        assert_eq!(holiday_on(2026, 3, 21), Some(("idulfitri", false)));
        assert_eq!(holiday_on(2026, 3, 19), Some(("nyepi", false)));
        assert_eq!(holiday_on(2026, 5, 31), Some(("waisak", false)));
        assert_eq!(holiday_on(2026, 6, 16), Some(("islamic-new-year", false)));
        assert_eq!(holiday_on(2026, 12, 24), Some(("christmas", true)));
        assert_eq!(holiday_on(2026, 8, 17), Some(("independence", false)));
        assert_eq!(holiday_on(2026, 12, 23), None);
        assert_eq!(holiday_on(2027, 12, 26), Some(("isra-miraj", false))); // Isra Mikraj twice in 2027
        assert!(holiday_table_covers(2026) && holiday_table_covers(2027) && !holiday_table_covers(2028));
        // Easter computus against known Sundays, and the fallback outside the table
        assert_eq!(easter(2026), (4, 5));
        assert_eq!(easter(2027), (3, 28));
        assert_eq!(easter(2030), (4, 21));
        assert_eq!(holiday_on(2030, 4, 19), Some(("good-friday", false)));
        assert_eq!(holiday_on(2030, 5, 30), Some(("ascension", false)));
        let (away, date, key, _) = next_holiday(2026, 12, 23).unwrap();
        assert_eq!((away, date, key), (1, (2026, 12, 24), "christmas"));
    }

    #[test]
    fn prayer_jakarta_matches_kemenag_schedule() {
        // Bimas Islam Kemenag schedule for Jakarta, 2026-12-23 (published via
        // myQuran from Kemenag data): Imsak 04:04, Subuh 04:14, Terbit 05:34,
        // Dzuhur 11:55, Ashar 15:21, Maghrib 18:09, Isya 19:25.
        let p = prayer_day(2026, 12, 23, -6.2088, 106.8456, 7.0).unwrap();
        let want = [("imsak", 4 * 60 + 4), ("fajr", 4 * 60 + 14), ("sunrise", 5 * 60 + 34), ("dhuhr", 11 * 60 + 55), ("asr", 15 * 60 + 21), ("maghrib", 18 * 60 + 9), ("isha", 19 * 60 + 25)];
        for (k, t) in p.list() {
            if let Some((_, w)) = want.iter().find(|(wk, _)| *wk == k) {
                assert!((t - w).abs() <= 1, "{k}: got {} want {}", hhmm(t), hhmm(*w));
            }
        }
        assert_eq!(p.imsak, p.fajr - 10);
        assert!(p.sunrise < p.dhuha && p.dhuha < p.dhuhr);
        // a second city and season stays sane and ordered (Surabaya, Ramadan start area)
        let s = prayer_day(2026, 2, 19, -7.2575, 112.7521, 7.0).unwrap();
        let times: Vec<i32> = s.list().iter().map(|(_, t)| *t).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
        // countdown wraps to tomorrow's imsak
        let tomorrow = prayer_day(2026, 12, 24, -6.2088, 106.8456, 7.0).unwrap();
        let (k, _, away) = p.next_after(tomorrow, 20.0 * 60.0);
        assert_eq!(k, "imsak");
        assert!(away > 400.0 && away < 520.0, "{away}");
        let (k, _, _) = p.next_after(tomorrow, 12.0 * 60.0);
        assert_eq!(k, "asr");
    }

    #[test]
    fn lrc_parses_and_tracks() {
        let lines = parse_lrc("[ti:Song]\n[00:01.00]first\n[00:05.50][00:20]chorus\nplain text\n[01:02.345]last\n");
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], LyricLine { at_ms: 1000, text: "first".into() });
        assert_eq!(lines[1].at_ms, 5500);
        assert_eq!(lines[2].at_ms, 20000);
        assert_eq!(lines[3].at_ms, 62345);
        assert_eq!(lyric_at(&lines, 0), None);
        assert_eq!(lyric_at(&lines, 6000), Some(1));
        assert_eq!(lyric_at(&lines, 999_999), Some(3));
    }

    #[test]
    fn ical_agenda_for_a_day_with_join_link() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Asia/Jakarta:20261223T090000\r\nDTEND;TZID=Asia/Jakarta:20261223T100000\r\nSUMMARY:Rapat\\, mingguan\r\nDESCRIPTION:Gabung di https://meet.google.com/abc-defg-hij ya\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20261216T130000Z\r\nSUMMARY:Standup\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20261223\r\nSUMMARY:Libur kantor\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20261224T090000\r\nSUMMARY:Besok\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let day = agenda_on(ics, 2026, 12, 23, 7.0);
        assert_eq!(day.len(), 3, "{day:?}");
        assert_eq!(day[0].title, "Libur kantor"); // all-day first
        assert_eq!(day[0].start_min, None);
        let rapat = day.iter().find(|i| i.title.starts_with("Rapat")).unwrap();
        assert_eq!((rapat.start_min, rapat.end_min), (Some(540), Some(600)));
        assert_eq!(rapat.join.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(rapat.tz.as_deref(), Some("Asia/Jakarta"));
        // 13:00Z is 20:00 in WIB, weekly from 16 Dec lands on the 23rd
        let standup = day.iter().find(|i| i.title == "Standup").unwrap();
        assert_eq!(standup.start_min, Some(20 * 60));
        assert!(agenda_on(ics, 2026, 12, 25, 7.0).is_empty());
        assert_eq!(find_join_link("link: https://us02web.zoom.us/j/123?pwd=x."), Some("https://us02web.zoom.us/j/123?pwd=x".into()));
        assert_eq!(find_join_link("https://example.com/meet"), None);
    }

    #[test]
    fn tasks_round_trip() {
        let tasks = parse_tasks("# hari ini\n- [ ] beli kopi\n- [x] kirim laporan\nplain line\n\n");
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0], TaskItem { done: false, text: "beli kopi".into() });
        assert!(tasks[1].done);
        assert_eq!(parse_tasks(&tasks_to_text(&tasks)), tasks);
    }

    #[test]
    fn otp_needs_a_keyword_and_a_sane_run() {
        assert_eq!(find_otp("Kode OTP Anda 483920. Jangan bagikan."), Some("483920".into()));
        assert_eq!(find_otp("Your verification code is 1234"), Some("1234".into()));
        assert_eq!(find_otp("Saldo Anda Rp 483920"), None); // no keyword: not a code
        assert_eq!(find_otp("Hubungi 081234567890 untuk kode promo"), None); // phone-length run
        assert_eq!(find_otp("kode: 0812-3456"), None); // grouped number
        assert_eq!(find_otp("PIN 99887766 aktif"), Some("99887766".into()));
    }

    #[test]
    fn pomodoro_cycles_and_persists() {
        let mut p = Pomodoro::default();
        p = p.start_pause(1000);
        assert!(p.running());
        assert_eq!(p.left(1000 + 60_000), 24 * 60_000);
        let (p2, ended) = p.tick(1000 + 25 * 60_000);
        assert_eq!(ended, Some(PomoPhase::Focus));
        assert_eq!((p2.phase, p2.done_focus), (PomoPhase::Break, 1));
        // pause, serialize, restore, rebase: resumes paused at the saved left time
        let paused = p2.start_pause(1000 + 25 * 60_000 + 60_000);
        let restored = Pomodoro::from_text(&paused.to_text()).unwrap().rebase();
        assert!(!restored.running());
        assert_eq!(restored.left(0), 4 * 60_000);
        assert_eq!(restored.done_focus, 1);
        // the fourth focus earns the long break
        let mut q = Pomodoro { done_focus: 3, ..Pomodoro::default() }.start_pause(0);
        let (q2, _) = q.tick(25 * 60_000);
        q = q2;
        assert_eq!(q.phase, PomoPhase::LongBreak);
        assert_eq!(fmt_hms(3_723_000), "1:02:03");
        assert_eq!(fmt_hms(125_000), "2:05");
    }

    #[test]
    fn stopwatch_and_countdown() {
        let mut sw = Stopwatch::default();
        sw.start_pause(1000);
        sw.lap(61_000);
        sw.start_pause(121_000);
        assert_eq!(sw.elapsed(999_000), 120_000);
        assert_eq!(sw.laps, [60_000]);
        let c = Countdown::start(0, 300_000).add(0, 300_000);
        assert_eq!(c.left_ms(0), 600_000);
        assert!(c.running(599_999) && c.rang(600_000));
    }

    #[test]
    fn qr_structure_and_format_bits() {
        // format information for level M, mask 0 is a known constant of the spec
        assert_eq!(qr_format_bits(0), 0b101010000010010);
        let qr = qr_encode("http://192.168.1.5:8765/a1b2c3d4").unwrap();
        assert_eq!(qr.size, 29); // 32 bytes: version 3 (42-byte capacity), 29 modules
        // finder patterns: dark corners and centres, light ring
        assert!(qr.dark(0, 0) && qr.dark(6, 0) && qr.dark(3, 3) && qr.dark(qr.size - 1, 0) && qr.dark(0, qr.size - 1));
        assert!(!qr.dark(1, 1) && !qr.dark(7, 0) && !qr.dark(0, 7));
        // timing pattern alternates
        assert!(qr.dark(8, 6) && !qr.dark(9, 6) && qr.dark(10, 6));
        // the always-dark module
        assert!(qr.dark(8, qr.size - 8));
        // deterministic, and capacity is honest
        assert_eq!(qr_encode("http://192.168.1.5:8765/a1b2c3d4").unwrap(), qr);
        assert!(qr_encode(&"x".repeat(106)).is_some());
        assert!(qr_encode(&"x".repeat(107)).is_none());
        assert_eq!(qr_encode("hi").unwrap().size, 21); // version 1
        // dark proportion is sane for a real code
        let dark = qr.modules.iter().filter(|c| **c).count() * 100 / (qr.size * qr.size);
        assert!((35..=65).contains(&dark), "{dark}%");
    }

    #[test]
    fn qr_round_trips_through_its_own_layout() {
        // Read the matrix back the way a scanner would: format bits name the
        // mask, unmask the data area, walk the zig-zag, deinterleave the
        // blocks, and check every block's Reed-Solomon remainder is zero and
        // the payload is the text that went in.
        for text in ["hi", "http://192.168.1.5:8765/a1b2c3d4", "http://10.0.0.42:8765/0123456789abcdef"] {
            let qr = qr_encode(text).unwrap();
            let version = (qr.size - 17) / 4;
            let (total, ec_len, blocks, _, _) = QR_M[version - 1];
            // the mask from the first format copy
            let mut fmt = 0u16;
            for i in 0..6usize {
                fmt |= (qr.dark(i, 8) as u16) << i;
            }
            fmt |= (qr.dark(7, 8) as u16) << 6;
            fmt |= (qr.dark(8, 8) as u16) << 7;
            fmt |= (qr.dark(8, 7) as u16) << 8;
            for i in 9..15usize {
                fmt |= (qr.dark(8, 14 - i) as u16) << i;
            }
            let mask = (0..8u8).find(|&m| qr_format_bits(m) == fmt).expect("format bits name a mask");
            // function modules, rebuilt the same way the encoder reserves them
            let size = qr.size;
            let mut func = vec![false; size * size];
            let mark = |func: &mut Vec<bool>, x: i32, y: i32| {
                if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
                    func[y as usize * size + x as usize] = true;
                }
            };
            for i in 0..size as i32 {
                mark(&mut func, i, 6);
                mark(&mut func, 6, i);
            }
            for (cx, cy) in [(3, 3), (size as i32 - 4, 3), (3, size as i32 - 4)] {
                for dy in -4..=4i32 {
                    for dx in -4..=4i32 {
                        mark(&mut func, cx + dx, cy + dy);
                    }
                }
            }
            for &cy in QR_M[version - 1].4 {
                for &cx in QR_M[version - 1].4 {
                    let near = (cx <= 8 && cy <= 8) || (cx >= size - 9 && cy <= 8) || (cx <= 8 && cy >= size - 9);
                    if !near {
                        for dy in -2..=2i32 {
                            for dx in -2..=2i32 {
                                mark(&mut func, cx as i32 + dx, cy as i32 + dy);
                            }
                        }
                    }
                }
            }
            for i in 0..9i32 {
                if i != 6 {
                    mark(&mut func, i, 8);
                    mark(&mut func, 8, i);
                }
            }
            for i in 0..8i32 {
                mark(&mut func, size as i32 - 1 - i, 8);
                mark(&mut func, 8, size as i32 - 1 - i);
            }
            mark(&mut func, 8, size as i32 - 8);
            // walk the zig-zag, unmasking
            let mut bits: Vec<bool> = Vec::new();
            let mut upward = true;
            let mut x = size as i32 - 1;
            while x >= 1 {
                if x == 6 {
                    x -= 1;
                }
                for step in 0..size as i32 {
                    let y = if upward { size as i32 - 1 - step } else { step };
                    for dx in [0, -1] {
                        let (px, py) = ((x + dx) as usize, y as usize);
                        if !func[py * size + px] {
                            bits.push(qr.dark(px, py) ^ qr_mask(mask, px, py));
                        }
                    }
                }
                upward = !upward;
                x -= 2;
            }
            let stream: Vec<u8> = bits[..total * 8].chunks(8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8)).collect();
            // deinterleave and check each block
            let data_cw = total - ec_len * blocks;
            let per = data_cw / blocks;
            let genpoly = rs_generator(ec_len);
            let mut payload: Vec<u8> = Vec::new();
            for b in 0..blocks {
                let data: Vec<u8> = (0..per).map(|i| stream[i * blocks + b]).collect();
                let ec: Vec<u8> = (0..ec_len).map(|i| stream[data_cw + i * blocks + b]).collect();
                assert_eq!(rs_remainder(&data, &genpoly), ec, "block {b} of {text}");
                payload.extend(data);
            }
            // byte mode: 0100, length, bytes
            let pbits: Vec<bool> = payload.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 != 0)).collect();
            let take = |from: usize, len: usize| pbits[from..from + len].iter().fold(0usize, |a, &b| a << 1 | b as usize);
            assert_eq!(take(0, 4), 0b0100);
            let len = take(4, 8);
            let bytes: Vec<u8> = (0..len).map(|i| take(12 + i * 8, 8) as u8).collect();
            assert_eq!(String::from_utf8(bytes).unwrap(), text);
        }
    }

    #[test]
    fn send_request_needs_the_token() {
        assert_eq!(parse_send_request("GET /a1b2c3d4 HTTP/1.1", "a1b2c3d4"), SendRequest::List);
        assert_eq!(parse_send_request("GET /a1b2c3d4/ HTTP/1.1", "a1b2c3d4"), SendRequest::List);
        assert_eq!(parse_send_request("GET /a1b2c3d4/2 HTTP/1.1", "a1b2c3d4"), SendRequest::File(2));
        assert_eq!(parse_send_request("GET /wrong/2 HTTP/1.1", "a1b2c3d4"), SendRequest::Refuse);
        assert_eq!(parse_send_request("POST /a1b2c3d4 HTTP/1.1", "a1b2c3d4"), SendRequest::Refuse);
        assert_eq!(parse_send_request("GET /a1b2c3d4/../etc HTTP/1.1", "a1b2c3d4"), SendRequest::Refuse);
        assert_eq!(safe_filename(r#"C:\x\a"b.txt"#), "a_b.txt");
        assert_eq!(html_escape("<b>&"), "&lt;b&gt;&amp;");
        assert_eq!(mime_of("photo.JPG"), "image/jpeg");
    }

    #[test]
    fn sha256_known_vectors() {
        // FIPS 180-4 examples
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn update_manifest_and_versions() {
        let m = parse_update_manifest("version=2.1.9\nurl=https://example.com/setup.exe\nsha256=BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD\n").unwrap();
        assert_eq!(m.version, "2.1.9");
        assert!(m.sha256.starts_with("ba7816"));
        assert!(parse_update_manifest("version=2.1.9\n").is_none()); // no url
        assert!(parse_update_manifest("version=2.1.9\nurl=https://x/y\nsha256=zz\n").is_none()); // bad hash refused
        assert!(version_newer("2.1.9", "2.1.8.10"));
        assert!(!version_newer("2.1.8", "2.1.8"));
        assert!(!version_newer("2.1", "2.1.0"));
        assert!(version_newer("v3", "2.9.9"));
        assert!(!version_newer("beta", "1.0"));
    }

    #[test]
    fn backup_bundle_round_trip_and_refuses_paths() {
        let sections = vec![("personal.txt".to_string(), "island-tabs=1\n".to_string()), ("tasks.txt".to_string(), "- [ ] kopi\n".to_string())];
        let text = backup_build(&sections);
        assert_eq!(backup_parse(&text).unwrap(), sections);
        assert!(backup_parse("hello\n[personal.txt]\nx\n").is_none());
        assert!(backup_parse(&format!("{BACKUP_HEADER}\n[../evil.txt]\nx\n")).is_none());
        assert!(backup_parse(&format!("{BACKUP_HEADER}\n")).is_none());
    }
}
