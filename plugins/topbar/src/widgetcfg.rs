//! Widget choices, order and desktop placement: pure text-file logic, no Windows calls, host-tested.
//! The file is `%APPDATA%\topbar-widgets.txt`, one `key=value` per line; unknown lines are ignored so a
//! hand edit (or a newer build's keys) never breaks an older bar. Third-party widgets are declarative
//! text only (`.wrwidget` files, see `DeclWidget`): never a command, never network, off by default
//! behind a master switch and a per-widget allowance, because the bar runs elevated.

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
    Agenda,
    Network,
    AnalogClock,
    Disk,
    Music,
    Countdown,
    SunMoon,
    Vinyl,
    Orbit,
    Polaroid,
    Plant,
    Aquarium,
    Rocket,
    LivingWeather,
    Pet,
}

pub(crate) const DESK_ALL: [DeskWidget; 21] = [
    DeskWidget::Clock,
    DeskWidget::Calendar,
    DeskWidget::Weather,
    DeskWidget::Note,
    DeskWidget::System,
    DeskWidget::Photo,
    DeskWidget::Agenda,
    DeskWidget::Network,
    DeskWidget::AnalogClock,
    DeskWidget::Disk,
    DeskWidget::Music,
    DeskWidget::Countdown,
    DeskWidget::SunMoon,
    DeskWidget::Vinyl,
    DeskWidget::Orbit,
    DeskWidget::Polaroid,
    DeskWidget::Plant,
    DeskWidget::Aquarium,
    DeskWidget::Rocket,
    DeskWidget::LivingWeather,
    DeskWidget::Pet,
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
            DeskWidget::Agenda => "agenda",
            DeskWidget::Network => "network",
            DeskWidget::AnalogClock => "analog-clock",
            DeskWidget::Disk => "disk",
            DeskWidget::Music => "music",
            DeskWidget::Countdown => "countdown",
            DeskWidget::SunMoon => "sun-moon",
            DeskWidget::Vinyl => "vinyl",
            DeskWidget::Orbit => "orbit",
            DeskWidget::Polaroid => "polaroid",
            DeskWidget::Plant => "plant",
            DeskWidget::Aquarium => "aquarium",
            DeskWidget::Rocket => "rocket",
            DeskWidget::LivingWeather => "living-weather",
            DeskWidget::Pet => "pet",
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
            DeskWidget::Agenda => (280, 190),
            DeskWidget::Network => (260, 150),
            DeskWidget::AnalogClock => (220, 220),
            DeskWidget::Disk => (260, 150),
            DeskWidget::Music => (300, 150),
            DeskWidget::Countdown => (260, 150),
            DeskWidget::SunMoon => (260, 170),
            DeskWidget::Vinyl => (260, 260),
            DeskWidget::Orbit => (260, 260),
            DeskWidget::Polaroid => (240, 300),
            DeskWidget::Plant => (220, 280),
            DeskWidget::Aquarium => (300, 200),
            DeskWidget::Rocket => (220, 300),
            DeskWidget::LivingWeather => (300, 220),
            DeskWidget::Pet => (300, 310),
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
    pub scale: u16,  // 70..=150, percent of the card's logical size
    pub shape: u8,   // 0..=3, card shape choice
    pub accent: u8,  // 0..=6, accent colour choice
}

/// A card's untouched default place before arrange-v3. Kept only so parse
/// can recognise a card nobody ever moved (its saved place is still exactly
/// this, on monitor 0) and give it the de-overlapped v3 place below; a card
/// the owner dragged anywhere else keeps that place.
fn old_default_place(i: usize) -> (i32, i32) {
    match i {
        0 => (960, 30),
        1 => (960, 170),
        2 => (960, 500),
        3 => (960, 650),
        4 => (960, 850),
        5 => (30, 30),
        6 => (30, 300),
        7 => (960, 500), // network shared weather's slot: both on = one hidden
        8..=11 => (30, 40 + (i as i32 - 8) * 240),
        12..=15 => (340, 40 + (i as i32 - 12) * 240),
        20 => (960, 960),
        _ => (650, 40 + (i as i32 - 16) * 240),
    }
}

/// The same recognition for a file Settings wrote first: its own desk
/// defaults (a second table, in rust-settings) stacked the first eight
/// cards down the right edge and the rest in three columns, overlapping
/// just the same. Exact place on monitor 0 = untouched, as above.
fn settings_default_place(i: usize) -> Option<(i32, i32)> {
    match i {
        0..=7 => Some((1000, (40 + i as i32 * 150).min(900))),
        8..=11 => Some((0, 40 + (i as i32 - 8) * 220)),
        12..=15 => Some((333, 40 + (i as i32 - 12) * 220)),
        16..=19 => Some((666, 40 + (i as i32 - 16) * 220)),
        _ => None, // the pet is not in Settings' table
    }
}

/// The arrange-v3 default table, recognised the same way: its slots were
/// disjoint at 1920x1080 but the theme set (clock/calendar/weather/
/// system/music/pet) stacked over itself at 1024x768, so an untouched
/// v3 card takes its v4 slot below.
fn v3_default_place(i: usize) -> (i32, i32) {
    match i {
        0 => (966, 17),
        1 => (966, 198),
        2 => (966, 456),
        3 => (781, 18),
        4 => (781, 239),
        5 => (602, 19),
        6 => (790, 622),
        7 => (781, 417),
        8 => (386, 19),
        9 => (781, 817),
        10 => (602, 271),
        11 => (588, 935),
        12 => (395, 277),
        13 => (395, 534),
        14 => (395, 871),
        15 => (200, 21),
        16 => (198, 415),
        17 => (602, 475),
        18 => (198, 805),
        19 => (602, 737),
        _ => (990, 971),
    }
}

impl DeskState {
    fn default_for(i: usize) -> DeskState {
        // UNLOCKED: a fresh card must be draggable the moment it is switched
        // on. Locked-by-default put every card behind the desktop icons,
        // where DefView swallows the pointer, so neither dragging nor the
        // right-click menu to unlock it could ever reach it (owner, run144:
        // Calendar/Weather/Network on, impossible to arrange). Locking stays
        // one right-click away and is respected once chosen.
        //
        // Every card owns a slot no other default touches (arrange-v4).
        // The theme set a template switches on together — clock, calendar
        // and weather down the right edge, music, system and the pet in
        // the next column in — fits BOTH 1920x1080 and 1024x768 (the
        // owner's second monitor): v3 stacked that set over itself at
        // 1024 wide because its permille rows were tuned on 1080 alone.
        // All twenty-one are pairwise disjoint at 1920x1080 and
        // 2560x1440 (test below); all twenty-one cannot fit a small
        // screen at once (their area alone beats 1366x768) — there the
        // owner arranges, and `deoverlap` only untangles heavy overlaps.
        let (rx, ry) = match i {
            0 => (966, 17),   // clock, right column
            1 => (966, 293),  // calendar under it, clear at 768 tall too
            2 => (966, 634),  // weather
            3 => (781, 18),   // note, next column in
            4 => (623, 288),  // system, under music
            5 => (800, 250),  // photo
            6 => (790, 622),  // agenda
            7 => (781, 980),  // network, foot of the note column
            8 => (386, 19),   // analog clock
            9 => (781, 817),  // disk
            10 => (602, 19),  // music, top of the pet column
            11 => (200, 980), // countdown, foot of the left column
            12 => (395, 277), // sun/moon
            13 => (395, 534), // vinyl
            14 => (395, 871), // orbit
            15 => (200, 21),  // polaroid
            16 => (198, 405), // plant
            17 => (602, 475), // aquarium
            18 => (198, 780), // rocket
            19 => (966, 970), // living weather, foot of the right column
            _ => (602, 974),  // pet, bottom of its column
        };
        DeskState { on: false, locked: false, click_through: false, monitor: 0, rx, ry, opacity: 92, scale: 100, shape: 0, accent: 0 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Cfg {
    /// The bar pills that are on, left to right. Empty in a fresh file means "not chosen yet":
    /// the caller seeds it from the older per-widget option files.
    pub bar: Vec<BarWidget>,
    pub bar_chosen: bool,
    pub desk: [DeskState; 21],
    /// Manual weather place: a city name, or "lat,lon". Empty = no weather is fetched at all,
    /// unless `weather_auto` is on.
    pub weather_loc: String,
    /// Automatic weather location (Windows' own location permission). Off by default; the
    /// user turning it on is the explicit consent, and a typed place still wins over it.
    pub weather_auto: bool,
    pub photo_dir: String,
    /// Third-party declarative widgets: master switch, off by default.
    pub thirdparty: bool,
    /// The declarative widget ids the user allowed, one by one. Empty = none run, master or not.
    pub thirdparty_allow: Vec<String>,
    /// Free-form widget lines (`free=`, `free-snap=`, `free-grid=`, `free-look=`),
    /// kept verbatim: the model itself is `winrust_common::widgetfree::Layout`,
    /// parsed by whoever paints them. Carrying the lines through here means a
    /// bar that predates free widgets never deletes the user's arrangement
    /// when it saves this file for another reason.
    pub free_lines: Vec<String>,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg {
            bar: Vec::new(),
            bar_chosen: false,
            desk: std::array::from_fn(DeskState::default_for),
            weather_loc: String::new(),
            weather_auto: false,
            photo_dir: String::new(),
            thirdparty: false,
            thirdparty_allow: Vec::new(),
            free_lines: Vec::new(),
        }
    }
}

impl Cfg {
    pub(crate) fn parse(s: &str) -> Cfg {
        let mut c = Cfg::default();
        // Files written before arrange-v2 carry locked=1 on every card line:
        // serialize() wrote all 21 lines, so that 1 was the old default, not
        // a choice, and behind the icons it could never be undone by pointer.
        // Without the marker the cards start unlocked once; serialize()
        // writes the marker, so a lock chosen from then on is respected.
        // Arrange-v4 is the default table that also fits 1024x768: a
        // pre-v4 card still sitting exactly on an older default place
        // (either writer's, or v3's) was never moved, so it takes its v4
        // slot; a dragged card keeps its place, and once serialize()
        // writes =4 even a card put back on an old slot by hand stays
        // there. Inherited places that are no default at all but bury
        // each other are untangled by `deoverlap` in desk::sync, which
        // knows the real monitors and which cards a template switched on.
        let mut arrange = 0;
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
                "weather-auto" => c.weather_auto = v == "1",
                "photos" => c.photo_dir = v.chars().take(260).collect(),
                "thirdparty" => c.thirdparty = v == "1",
                "desk-arrange" => arrange = v.parse().unwrap_or(0),
                "free" | "free-snap" | "free-grid" | "free-look" | "free-photo" | "free-arrange" => {
                    // one arrangement, bounded: a hand-edited flood is trimmed, not kept
                    if c.free_lines.len() < 256 {
                        c.free_lines.push(line.trim_end().to_string());
                    }
                }
                "thirdparty.allow" => {
                    c.thirdparty_allow = v.split(',').map(str::trim).filter(|id| decl_id_ok(id)).map(str::to_string).collect();
                    c.thirdparty_allow.dedup();
                }
                _ => {
                    if let Some(name) = k.strip_prefix("desk.") {
                        if let Some(i) = DESK_ALL.iter().position(|w| w.name() == name) {
                            c.desk[i] = parse_desk(v, c.desk[i]);
                        }
                    }
                }
            }
        }
        if arrange < 2 {
            for d in &mut c.desk {
                d.locked = false;
            }
        }
        if arrange < 4 {
            for (i, d) in c.desk.iter_mut().enumerate() {
                let untouched = d.monitor == 0
                    && ((d.rx, d.ry) == old_default_place(i) || settings_default_place(i) == Some((d.rx, d.ry)) || (d.rx, d.ry) == v3_default_place(i));
                if untouched {
                    let fresh = DeskState::default_for(i);
                    (d.rx, d.ry) = (fresh.rx, fresh.ry);
                }
            }
        }
        c
    }

    pub(crate) fn serialize(&self) -> String {
        let mut s = String::from("desk-arrange=4\n");
        if self.bar_chosen {
            s += &format!("bar={}\n", self.bar.iter().map(|w| w.name()).collect::<Vec<_>>().join(","));
        }
        for (i, w) in DESK_ALL.iter().enumerate() {
            let d = &self.desk[i];
            s += &format!(
                "desk.{}={},{},{},{},{},{},{},{},{},{}\n",
                w.name(),
                d.on as u8,
                d.locked as u8,
                d.click_through as u8,
                d.monitor,
                d.rx,
                d.ry,
                d.opacity,
                d.scale.clamp(70, 150),
                d.shape.min(3),
                d.accent.min(6)
            );
        }
        if !self.weather_loc.is_empty() {
            s += &format!("weather={}\n", self.weather_loc);
        }
        if self.weather_auto {
            s += "weather-auto=1\n";
        }
        if !self.photo_dir.is_empty() {
            s += &format!("photos={}\n", self.photo_dir);
        }
        if self.thirdparty {
            s += "thirdparty=1\n";
        }
        if !self.thirdparty_allow.is_empty() {
            s += &format!("thirdparty.allow={}\n", self.thirdparty_allow.join(","));
        }
        for line in &self.free_lines {
            s += line;
            s += "\n";
        }
        s
    }

    /// How many free widgets the arrangement holds (the `free=` lines).
    #[cfg_attr(not(test), allow(dead_code))] // read by the free-widget painter once it is hooked in
    pub(crate) fn free_count(&self) -> usize {
        self.free_lines.iter().filter(|l| l.starts_with("free=")).count()
    }

    pub(crate) fn desk(&self, w: DeskWidget) -> &DeskState {
        &self.desk[DESK_ALL.iter().position(|&x| x == w).unwrap_or(0)]
    }
    pub(crate) fn desk_mut(&mut self, w: DeskWidget) -> &mut DeskState {
        let i = DESK_ALL.iter().position(|&x| x == w).unwrap_or(0);
        &mut self.desk[i]
    }

    /// Weather is fetched only when a weather widget is actually on and a place was typed in
    /// (or automatic location was explicitly switched on): a switched-off widget polls
    /// nothing and the network stays quiet.
    pub(crate) fn weather_wanted(&self) -> bool {
        (!self.weather_loc.trim().is_empty() || self.weather_auto)
            && (self.bar.contains(&BarWidget::Weather) || self.desk(DeskWidget::Weather).on || self.desk(DeskWidget::LivingWeather).on)
    }

    /// The place key a fetch is keyed by: the typed place wins, else "auto" when the user
    /// switched automatic location on, else nothing is fetched.
    pub(crate) fn weather_key(&self) -> Option<String> {
        let loc = self.weather_loc.trim();
        if !loc.is_empty() {
            Some(loc.to_string())
        } else if self.weather_auto {
            Some("auto".into())
        } else {
            None
        }
    }

    /// A declarative widget runs only behind both switches: the master and its own allowance.
    pub(crate) fn decl_allowed(&self, id: &str) -> bool {
        self.thirdparty && self.thirdparty_allow.iter().any(|a| a == id)
    }
}

/// A declarative widget id (its file stem): plain letters, digits, dash and underscore, so an
/// allowance line can never name a path.
pub(crate) fn decl_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 48 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// A third-party widget, declarative only: a name and a text with placeholders. There is no
/// command, no script and no network in the format on purpose — the bar is elevated, so a
/// widget file someone else wrote must not be able to run anything. Placeholders: `{time}`,
/// `{date}`, `{env:NAME}` (an environment variable of the bar) and `{file:name.txt}` (a file
/// beside the widgets, read by the caller under the widgets folder only).
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct DeclWidget {
    pub id: String,
    pub name: String,
    pub text: String,
    pub refresh_secs: u32, // 5..=3600: how often placeholders are re-read
}

impl DeclWidget {
    /// Tolerant like the theme parser: unknown keys ignored, broken values defaulted, caps on
    /// every field. None only when the id itself is not a plain file stem.
    pub(crate) fn parse(id: &str, s: &str) -> Option<DeclWidget> {
        if !decl_id_ok(id) {
            return None;
        }
        let mut w = DeclWidget { id: id.into(), name: id.into(), text: String::new(), refresh_secs: 60 };
        for line in s.trim_start_matches('\u{FEFF}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim().to_ascii_lowercase().as_str() {
                "name" => w.name = v.trim().chars().take(48).collect(),
                // \n in the file is a line break on the card; the bar pill shows the first line
                "text" => w.text = v.trim().replace("\\n", "\n").chars().take(500).collect(),
                "refresh" => w.refresh_secs = v.trim().parse().map_or(w.refresh_secs, |n: u32| n.clamp(5, 3600)),
                _ => {} // a command= line from another widget system is ignored, never run
            }
        }
        if w.name.is_empty() {
            w.name = w.id.clone();
        }
        Some(w)
    }

    /// The text with placeholders filled. `env` and `file` are the caller's lookups (file gets
    /// a bare file name only; anything path-like resolves to nothing). Unknown placeholders
    /// are dropped, the result is capped, and nothing here can execute or fetch.
    pub(crate) fn render(&self, time: &str, date: &str, env: &dyn Fn(&str) -> Option<String>, file: &dyn Fn(&str) -> Option<String>) -> String {
        let mut out = String::new();
        let mut rest = self.text.as_str();
        while let Some(open) = rest.find('{') {
            out += &rest[..open];
            let Some(close) = rest[open..].find('}') else {
                out += &rest[open..];
                rest = "";
                break;
            };
            let key = &rest[open + 1..open + close];
            let value = match key {
                "time" => Some(time.to_string()),
                "date" => Some(date.to_string()),
                _ => {
                    if let Some(name) = key.strip_prefix("env:") {
                        (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then(|| env(name)).flatten()
                    } else if let Some(name) = key.strip_prefix("file:") {
                        // a bare file name beside the widget, never a path out of the folder
                        (!name.is_empty() && !name.contains(['/', '\\', ':']) && name != "..").then(|| file(name)).flatten()
                    } else {
                        None
                    }
                }
            };
            if let Some(v) = value {
                out += v.trim();
            }
            rest = &rest[open + close + 1..];
        }
        out += rest;
        out.chars().take(500).collect()
    }
}

fn parse_desk(v: &str, was: DeskState) -> DeskState {
    let n: Vec<i64> = v.split(',').map(|p| p.trim().parse().unwrap_or(-1)).collect();
    if n.len() < 7 {
        return was;
    }
    // fields 8-10 (scale, shape, accent) came later: an old seven-field line
    // keeps the defaults for them, a partial line fills what it has
    DeskState {
        on: n[0] != 0,
        locked: n[1] != 0,
        click_through: n[2] != 0,
        monitor: n[3].clamp(0, 15) as usize,
        rx: n[4].clamp(0, 1000) as i32,
        ry: n[5].clamp(0, 1000) as i32,
        opacity: n[6].clamp(30, 100) as u8,
        scale: n.get(7).map_or(was.scale, |&v| v.clamp(70, 150) as u16),
        shape: n.get(8).map_or(was.shape, |&v| v.clamp(0, 3) as u8),
        accent: n.get(9).map_or(was.accent, |&v| v.clamp(0, 6) as u8),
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

/// Which behind-the-icons layer this desktop actually has.
/// - Classic (Win10 / early Win11): DefView lives inside a top-level
///   WorkerW; the NEXT top-level WorkerW is between wallpaper and icons.
/// - ProgmanChild (Win11 24H2): DefView and a WorkerW are both children of
///   Progman, DefView above the WorkerW; parenting into that child WorkerW
///   is the layer behind the icons (the same host rs-wallpaper uses).
///   Rejecting this layout (the old rule) left locked cards as top-level
///   HWND_BOTTOM windows, shuffled under/over Progman on every sync, which
///   is what made the desktop icons glitch and vanish until a click forced
///   DefView to repaint.
/// - None: no Explorer desktop (rust-explorer, no shell): stay top-level at
///   the bottom of the z-order, above the wallpaper, below the apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DesktopLayer {
    Classic,
    ProgmanChild,
    None,
}

pub(crate) fn desktop_layer(defview_host_class: &str, progman_has_workerw_child: bool) -> DesktopLayer {
    if defview_host_class.eq_ignore_ascii_case("WorkerW") {
        DesktopLayer::Classic
    } else if defview_host_class.eq_ignore_ascii_case("Progman") && progman_has_workerw_child {
        DesktopLayer::ProgmanChild
    } else {
        DesktopLayer::None
    }
}

/// Snaps a permille place to a grid step (0/1 = no snap), clamped inside.
pub(crate) fn snap_permille(rx: i32, ry: i32, grid: i32) -> (i32, i32) {
    let snap = |v: i32| {
        let v = v.clamp(0, 1000);
        if grid <= 1 { v } else { ((v + grid / 2) / grid * grid).clamp(0, 1000) }
    };
    (snap(rx), snap(ry))
}

/// `abs_to_rel`, snapped when the arrangement asks for it (the same
/// free-snap/free-grid choice the free widgets use, so one toggle in either
/// card menu governs every desktop card).
pub(crate) fn abs_to_rel_snapped(m: [i32; 4], size: (i32, i32), x: i32, y: i32, grid: i32) -> (i32, i32) {
    let (rx, ry) = abs_to_rel(m, size, x, y);
    snap_permille(rx, ry, grid)
}

/// The permille place of a card dragged to (x, y) on monitor `m`: the inverse of `rel_to_abs`.
pub(crate) fn abs_to_rel(m: [i32; 4], size: (i32, i32), x: i32, y: i32) -> (i32, i32) {
    let per = |lo: i32, hi: i32, len: i32, v: i32| {
        let span = (hi - lo - len).max(1);
        ((v - lo).clamp(0, span) * 1000 / span).clamp(0, 1000)
    };
    (per(m[0], m[2], size.0, x), per(m[1], m[3], size.1, y))
}

/// Untangles inherited places that bury each other (run169: a template
/// switched clock/calendar/weather/system/music on over places saved by
/// older builds and Weather vanished under Calendar). Only a HEAVY
/// overlap moves a card — more than an eighth of the smaller card — so
/// an arrangement the owner placed by hand, neat or slightly touching,
/// is never shuffled. `keep` cards (already on before this apply) claim
/// their place first; a card that must move takes the nearest free slot
/// on its own monitor (its default slot is one candidate), and if the
/// monitor has no free slot at all it stays where it was rather than
/// being exiled. `sizes` are the cards' pixel sizes as painted (scale
/// and DPI already in). Returns whether any place changed.
pub(crate) fn deoverlap(desk: &mut [DeskState; 21], on: &[bool; 21], keep: &[bool; 21], sizes: &[(i32, i32); 21], mons: &[[i32; 4]]) -> bool {
    if mons.is_empty() {
        return false;
    }
    type R = (usize, i32, i32, i32, i32); // monitor, left, top, right, bottom
    let eff = |d: &DeskState| if d.monitor < mons.len() { d.monitor } else { 0 };
    let rect_of = |i: usize, desk: &[DeskState; 21]| -> R {
        let m = eff(&desk[i]);
        let (x, y) = rel_to_abs(mons[m], sizes[i], desk[i].rx, desk[i].ry);
        (m, x, y, x + sizes[i].0, y + sizes[i].1)
    };
    let overlap = |a: R, b: R| -> i64 {
        if a.0 != b.0 {
            return 0;
        }
        let w = (a.3.min(b.3) - a.1.max(b.1)).max(0) as i64;
        let h = (a.4.min(b.4) - a.2.max(b.2)).max(0) as i64;
        w * h
    };
    let heavy = |a: R, b: R| -> bool {
        let min_area = ((a.3 - a.1) as i64 * (a.4 - a.2) as i64).min((b.3 - b.1) as i64 * (b.4 - b.2) as i64);
        overlap(a, b) * 8 > min_area
    };
    // keepers first, then the rest, each in desk order: the first card of
    // a buried pair is the one that stays visible where the owner left it
    let mut order: Vec<usize> = (0..21).filter(|&i| on[i] && keep[i]).collect();
    order.extend((0..21).filter(|&i| on[i] && !keep[i]));
    let mut placed: Vec<R> = Vec::new();
    let mut changed = false;
    for i in order {
        let r = rect_of(i, desk);
        if !placed.iter().any(|&q| heavy(r, q)) {
            placed.push(r);
            continue;
        }
        let m = mons[r.0];
        let (w, h) = sizes[i];
        let free = |x: i32, y: i32| {
            let cand = (r.0, x - 6, y - 6, x + w + 6, y + h + 6);
            placed.iter().all(|&q| overlap(cand, q) == 0)
        };
        // candidates: the default slot, then a grid over the monitor;
        // nearest to where the card was wins, so it steps aside, it does
        // not teleport across the desktop
        let mut best: Option<(i64, i32, i32)> = None;
        let consider = |x: i32, y: i32, best: &mut Option<(i64, i32, i32)>| {
            if x < m[0] + 8 || y < m[1] + 8 || x + w > m[2] - 8 || y + h > m[3] - 8 || !free(x, y) {
                return;
            }
            let d = (x - r.1) as i64 * (x - r.1) as i64 + (y - r.2) as i64 * (y - r.2) as i64;
            if best.is_none_or(|(bd, _, _)| d < bd) {
                *best = Some((d, x, y));
            }
        };
        let fresh = DeskState::default_for(i);
        let (dx, dy) = rel_to_abs(m, sizes[i], fresh.rx, fresh.ry);
        consider(dx, dy, &mut best);
        let mut y = m[1] + 10;
        while y + h <= m[3] - 8 {
            let mut x = m[0] + 10;
            while x + w <= m[2] - 8 {
                consider(x, y, &mut best);
                x += 16;
            }
            y += 16;
        }
        match best {
            Some((_, x, y)) => {
                let (rx, ry) = abs_to_rel(m, sizes[i], x, y);
                if (rx, ry) != (desk[i].rx, desk[i].ry) {
                    (desk[i].rx, desk[i].ry) = (rx, ry);
                    changed = true;
                }
                placed.push(rect_of(i, desk));
            }
            None => placed.push(r), // no free slot: leave it, honestly
        }
    }
    changed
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
        c.desk_mut(DeskWidget::SunMoon).on = true;
        c.desk_mut(DeskWidget::Vinyl).scale = 150;
        c.desk_mut(DeskWidget::Orbit).shape = 3;
        c.desk_mut(DeskWidget::Polaroid).accent = 6;
        c.desk_mut(DeskWidget::LivingWeather).scale = 70;
        c.weather_loc = "Jakarta".into();
        c.weather_auto = true;
        c.photo_dir = r"C:\Pictures".into();
        c.thirdparty = true;
        c.thirdparty_allow = vec!["clock-id".into(), "note_1".into()];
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
    fn desk_widgets_twenty_one_and_old_lines_still_parse() {
        assert_eq!(DESK_ALL.len(), 21);
        let names: Vec<&str> = DESK_ALL.iter().map(|w| w.name()).collect();
        for name in ["sun-moon", "vinyl", "orbit", "polaroid", "plant", "aquarium", "rocket", "living-weather", "pet"] {
            assert!(names.contains(&name), "{name}");
        }
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 21, "no name twice");
        for w in DESK_ALL {
            let (w_px, h_px) = w.size();
            assert!(w_px >= 200 && h_px >= 100, "{} size {w_px}x{h_px}", w.name());
            let d = *Cfg::default().desk(w);
            assert_eq!((d.scale, d.shape, d.accent), (100, 0, 0), "{}", w.name());
            assert!((0..=1000).contains(&d.rx) && (0..=1000).contains(&d.ry), "{} place", w.name());
        }
        // an old seven-field line: the new fields take their defaults
        let old = Cfg::parse("desk.clock=1,0,1,2,500,250,80\ndesk.sun-moon=1,1,0,0,1000,40,92\n");
        let clock = old.desk(DeskWidget::Clock);
        assert!(clock.on && !clock.locked && clock.click_through && clock.monitor == 2 && clock.opacity == 80);
        assert_eq!((clock.scale, clock.shape, clock.accent), (100, 0, 0));
        assert!(old.desk(DeskWidget::SunMoon).on);
        // a new ten-field line round-trips, out-of-range values clamp
        let new = Cfg::parse("desk.vinyl=1,1,0,0,333,40,92,999,9,42\ndesk.plant=0,1,0,0,666,260,92,10,-1,-2\n");
        let vinyl = new.desk(DeskWidget::Vinyl);
        assert_eq!((vinyl.scale, vinyl.shape, vinyl.accent), (150, 3, 6));
        let plant = new.desk(DeskWidget::Plant);
        assert_eq!((plant.scale, plant.shape, plant.accent), (70, 0, 0));
        assert_eq!(Cfg::parse(&new.serialize()), new);
        // a partial line (only scale added) fills the rest with defaults
        let partial = Cfg::parse("desk.orbit=1,1,0,0,333,260,92,120\n");
        let orbit = partial.desk(DeskWidget::Orbit);
        assert_eq!((orbit.scale, orbit.shape, orbit.accent), (120, 0, 0));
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
    fn desktop_layer_classic_progman_and_none() {
        // the full decision both painters use
        assert_eq!(desktop_layer("WorkerW", false), DesktopLayer::Classic);
        assert_eq!(desktop_layer("WorkerW", true), DesktopLayer::Classic);
        // Win11 24H2: DefView + WorkerW both children of Progman
        assert_eq!(desktop_layer("Progman", true), DesktopLayer::ProgmanChild);
        assert_eq!(desktop_layer("progman", true), DesktopLayer::ProgmanChild);
        // Progman without the child WorkerW: no layer, never parent blind
        assert_eq!(desktop_layer("Progman", false), DesktopLayer::None);
        assert_eq!(desktop_layer("", true), DesktopLayer::None);
        assert_eq!(desktop_layer("RustExplorer", true), DesktopLayer::None);
    }

    #[test]
    fn old_files_unlock_once_and_chosen_locks_stick() {
        // a pre-arrange-v2 file: locked=1 everywhere was the old default
        let old = Cfg::parse("desk.calendar=1,1,0,0,960,170,92\ndesk.weather=1,1,0,0,960,500,92\ndesk.network=1,1,0,0,960,650,92\n");
        for w in [DeskWidget::Calendar, DeskWidget::Weather, DeskWidget::Network] {
            assert!(old.desk(w).on && !old.desk(w).locked, "{} arrangeable", w.name());
        }
        // fresh defaults are unlocked and inside the monitor with a margin
        for w in DESK_ALL {
            let d = *Cfg::default().desk(w);
            assert!(!d.locked, "{} default unlocked", w.name());
            let (x, y) = rel_to_abs([0, 0, 1920, 1080], w.size(), d.rx, d.ry);
            assert!(x >= 8 && y >= 8 && x + w.size().0 <= 1920 - 8 && y + w.size().1 <= 1080 - 8, "{} margin", w.name());
        }
        // a lock chosen after the marker round-trips untouched
        let mut c = old.clone();
        c.desk_mut(DeskWidget::Calendar).locked = true;
        let text = c.serialize();
        assert!(text.starts_with("desk-arrange=4\n"));
        assert_eq!(Cfg::parse(&text), c);
        assert!(Cfg::parse(&text).desk(DeskWidget::Calendar).locked);
        // snap is optional and exact
        assert_eq!(snap_permille(512, 488, 25), (500, 500));
        assert_eq!(snap_permille(512, 488, 0), (512, 488));
        assert_eq!(abs_to_rel_snapped([0, 0, 1920, 1080], (260, 252), 99999, -50, 25), (1000, 0));
        // every card has non-empty preview data for Settings (canonical
        // samples live in common, shared with Settings)
        for w in DESK_ALL {
            let (a, b) = winrust_common::widgetfree::desk_preview_sample(w.name());
            assert!(!a.is_empty() && !b.is_empty(), "{} preview", w.name());
        }
    }

    #[test]
    fn default_slots_never_overlap_and_untouched_cards_migrate() {
        // every default slot is its own: switching any two cards on shows
        // both, at the reference size and on a bigger monitor alike
        for m in [[0, 0, 1920, 1080], [0, 0, 2560, 1440]] {
            let fresh = Cfg::default();
            let rects: Vec<_> = DESK_ALL
                .iter()
                .map(|w| {
                    let d = *fresh.desk(*w);
                    let (x, y) = rel_to_abs(m, w.size(), d.rx, d.ry);
                    (w.name(), x, y, x + w.size().0, y + w.size().1)
                })
                .collect();
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    assert!(a.3 <= b.1 || b.3 <= a.1 || a.4 <= b.2 || b.4 <= a.2, "{} overlaps {} on {m:?}", a.0, b.0);
                }
            }
        }
        // a pre-v3 file: cards still on an old default slot (the topbar's
        // or Settings') take their v3 slot, a dragged card keeps its place,
        // and on/locked survive the move
        let old = Cfg::parse(
            "desk-arrange=2\ndesk.weather=1,0,0,0,960,500,92\ndesk.network=1,1,0,0,960,500,92\ndesk.clock=1,0,0,0,1000,40,92\ndesk.note=1,0,0,0,123,456,92\ndesk.system=1,0,0,1,960,850,92\n",
        );
        let fresh = Cfg::default();
        for w in [DeskWidget::Weather, DeskWidget::Network, DeskWidget::Clock] {
            assert_eq!((old.desk(w).rx, old.desk(w).ry), (fresh.desk(w).rx, fresh.desk(w).ry), "{} migrated", w.name());
            assert!(old.desk(w).on, "{} stays on", w.name());
        }
        assert!(old.desk(DeskWidget::Network).locked, "a chosen lock survives migration");
        assert_eq!((old.desk(DeskWidget::Note).rx, old.desk(DeskWidget::Note).ry), (123, 456), "dragged card unmoved");
        assert_eq!((old.desk(DeskWidget::System).monitor, old.desk(DeskWidget::System).rx), (1, 960), "another monitor is a choice");
        // a v3 file: an untouched v3 slot (weather at 966,456) takes its
        // v4 slot; once =4 is written, even an old slot chosen by hand
        // is respected
        let v3 = Cfg::parse("desk-arrange=3\ndesk.weather=1,0,0,0,966,456,92\ndesk.note=1,0,0,0,123,456,92\n");
        assert_eq!((v3.desk(DeskWidget::Weather).rx, v3.desk(DeskWidget::Weather).ry), (fresh.desk(DeskWidget::Weather).rx, fresh.desk(DeskWidget::Weather).ry));
        assert_eq!((v3.desk(DeskWidget::Note).rx, v3.desk(DeskWidget::Note).ry), (123, 456), "dragged card unmoved");
        let v4 = Cfg::parse("desk-arrange=4\ndesk.weather=1,0,0,0,960,500,92\n");
        assert_eq!((v4.desk(DeskWidget::Weather).rx, v4.desk(DeskWidget::Weather).ry), (960, 500));
    }

    #[test]
    fn theme_set_defaults_fit_1024x768() {
        // the set a template switches on together (plus the pet) must not
        // stack over itself on the owner's 1024x768 second monitor, nor
        // on 1920x1080 — v3 buried weather under calendar at 1024 wide
        let fresh = Cfg::default();
        for m in [[0, 0, 1024, 768], [0, 0, 1920, 1080], [1920, 0, 2944, 768]] {
            let rects: Vec<_> = [DeskWidget::Clock, DeskWidget::Calendar, DeskWidget::Weather, DeskWidget::System, DeskWidget::Music, DeskWidget::Pet]
                .iter()
                .map(|w| {
                    let d = *fresh.desk(*w);
                    let (x, y) = rel_to_abs(m, w.size(), d.rx, d.ry);
                    (w.name(), x, y, x + w.size().0, y + w.size().1)
                })
                .collect();
            for (i, a) in rects.iter().enumerate() {
                assert!(a.1 >= m[0] && a.2 >= m[1] && a.3 <= m[2] && a.4 <= m[3], "{} inside {m:?}", a.0);
                for b in &rects[i + 1..] {
                    assert!(a.3 <= b.1 || b.3 <= a.1 || a.4 <= b.2 || b.4 <= a.2, "{} overlaps {} on {m:?}", a.0, b.0);
                }
            }
        }
    }

    #[test]
    fn deoverlap_untangles_inherited_but_never_shuffles_neat() {
        // run169's inherited stack, as permille places: calendar over
        // weather, clock over music, system over music, pet over all
        let sizes: [(i32, i32); 21] = std::array::from_fn(|i| DESK_ALL[i].size());
        for m in [[0, 0, 1920, 1080], [0, 0, 1024, 768]] {
            let mut c = Cfg::default();
            let mut on = [false; 21];
            for (w, rx, ry) in [
                (DeskWidget::Clock, 700, 120),
                (DeskWidget::Calendar, 820, 140),
                (DeskWidget::Weather, 830, 300),
                (DeskWidget::System, 760, 330),
                (DeskWidget::Music, 660, 260),
                (DeskWidget::Pet, 740, 200),
            ] {
                let i = DESK_ALL.iter().position(|&x| x == w).unwrap();
                on[i] = true;
                let d = c.desk_mut(w);
                (d.on, d.rx, d.ry) = (true, rx, ry);
            }
            assert!(deoverlap(&mut c.desk, &on, &on, &sizes, &[m]), "changed on {m:?}");
            let rects: Vec<_> = DESK_ALL
                .iter()
                .enumerate()
                .filter(|(i, _)| on[*i])
                .map(|(_, w)| {
                    let d = *c.desk(*w);
                    let (x, y) = rel_to_abs(m, w.size(), d.rx, d.ry);
                    (w.name(), x, y, x + w.size().0, y + w.size().1)
                })
                .collect();
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let ox = (a.3.min(b.3) - a.1.max(b.1)).max(0) as i64;
                    let oy = (a.4.min(b.4) - a.2.max(b.2)).max(0) as i64;
                    let min_area = ((a.3 - a.1) as i64 * (a.4 - a.2) as i64).min((b.3 - b.1) as i64 * (b.4 - b.2) as i64);
                    assert!(ox * oy * 8 <= min_area, "{} still buries {} on {m:?}", a.0, b.0);
                }
            }
            // a second pass is a no-op: the result is stable, not a shuffle
            assert!(!deoverlap(&mut c.desk, &on, &on, &sizes, &[m]), "stable on {m:?}");
        }
        // a neat hand arrangement (and a slight touch) never moves
        let mut c = Cfg::default();
        let mut on = [false; 21];
        for (w, rx, ry) in [(DeskWidget::Clock, 900, 40), (DeskWidget::Calendar, 900, 300), (DeskWidget::Music, 600, 40)] {
            let i = DESK_ALL.iter().position(|&x| x == w).unwrap();
            on[i] = true;
            let d = c.desk_mut(w);
            (d.on, d.rx, d.ry) = (true, rx, ry);
        }
        let was = c.desk;
        assert!(!deoverlap(&mut c.desk, &on, &on, &sizes, &[[0, 0, 1920, 1080]]));
        assert_eq!(c.desk, was, "neat arrangement untouched");
        // a newly switched-on card steps aside; the card already there stays
        let mut on2 = on;
        let wi = DESK_ALL.iter().position(|&x| x == DeskWidget::Weather).unwrap();
        on2[wi] = true;
        let d = c.desk_mut(DeskWidget::Weather);
        (d.on, d.rx, d.ry) = (true, 900, 300); // exactly on calendar
        assert!(deoverlap(&mut c.desk, &on2, &on, &sizes, &[[0, 0, 1920, 1080]]));
        assert_eq!((c.desk(DeskWidget::Calendar).rx, c.desk(DeskWidget::Calendar).ry), (900, 300), "keeper stays");
        assert_ne!((c.desk(DeskWidget::Weather).rx, c.desk(DeskWidget::Weather).ry), (900, 300), "new card moved");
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
    fn weather_auto_and_thirdparty_are_off_until_switched_on() {
        let mut c = Cfg::default();
        assert!(!c.weather_auto && !c.thirdparty && c.thirdparty_allow.is_empty());
        c.bar = vec![BarWidget::Weather];
        assert!(!c.weather_wanted() && c.weather_key().is_none()); // widget on, no place, no consent: quiet
        c.weather_auto = true;
        assert!(c.weather_wanted());
        assert_eq!(c.weather_key().as_deref(), Some("auto"));
        c.weather_loc = "Jakarta".into();
        assert_eq!(c.weather_key().as_deref(), Some("Jakarta")); // a typed place wins over auto
        // both switches, or the widget does not run
        assert!(!c.decl_allowed("mine"));
        c.thirdparty_allow = vec!["mine".into()];
        assert!(!c.decl_allowed("mine")); // allowed per widget, master still off
        c.thirdparty = true;
        assert!(c.decl_allowed("mine") && !c.decl_allowed("other"));
        // junk in the allowance line is dropped, never a path
        let messy = Cfg::parse("thirdparty=1\nthirdparty.allow=ok,../evil,a/b,ok\nweather-auto=yes\n");
        assert_eq!(messy.thirdparty_allow, ["ok"]);
        assert!(!messy.weather_auto); // only an explicit 1 is consent
    }

    #[test]
    fn declarative_widgets_render_text_and_nothing_else() {
        let w = DeclWidget::parse("mine", "name=My Widget\ntext=Hi {env:USER} {time} {file:note.txt} {command:calc} {file:../secret}\nrefresh=1\ncommand=calc.exe\n").unwrap();
        assert_eq!((w.name.as_str(), w.refresh_secs), ("My Widget", 5)); // clamped, command= ignored
        let out = w.render("12:30", "2026-12-21", &|n| (n == "USER").then(|| "Rhdevs".into()), &|n| (n == "note.txt").then(|| "hello".into()));
        assert_eq!(out, "Hi Rhdevs 12:30 hello  "); // unknown + path placeholders drop to nothing
        assert!(DeclWidget::parse("../evil", "text=x").is_none());
        assert!(DeclWidget::parse("a/b", "text=x").is_none());
        let plain = DeclWidget::parse("p", "text=line1\\nline2 {date}").unwrap();
        assert_eq!(plain.render("", "2026-12-21", &|_| None, &|_| None), "line1\nline2 2026-12-21");
    }

    #[test]
    fn free_widget_lines_survive_a_save() {
        // an arrangement written by the free-widget model rides through this
        // file untouched, even though this parser does not interpret it
        let text = "bar=cpu\nfree-snap=1\nfree-grid=25\nfree=1\tclock\tword\t1,1,0,0,250,40,175,-12,60,3\t\nfree-look=1\tE8793E\t2\nfree-photo=1\t30\nfree-arrange=2\nfree=2\tlyrics\tanalog\t0,1,0,1,500,500,100,0,92,0\t\n";
        let c = Cfg::parse(text);
        assert_eq!(c.free_count(), 2);
        assert_eq!(Cfg::parse(&c.serialize()), c);
        assert!(c.serialize().contains("free=1\tclock\tword"));
        // no free lines: the file is byte-for-byte what it was before them
        let plain = Cfg::parse("bar=cpu\n");
        assert_eq!(plain.free_count(), 0);
        assert!(!plain.serialize().contains("free"));
    }

    #[test]
    fn photos_are_filtered_sorted_and_wrap() {
        let names = ["b.PNG", "a.jpg", "notes.txt", "c.webp", "D.jpeg"].into_iter().map(String::from);
        assert_eq!(photo_files(names), vec!["a.jpg", "b.PNG", "D.jpeg"]);
        assert_eq!(next_photo(2, 3), Some(0));
        assert_eq!(next_photo(0, 0), None);
    }
}
