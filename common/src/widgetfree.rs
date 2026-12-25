//! Free-form desktop widgets and the retro template, as pure data: any widget
//! type, placed anywhere on any monitor at any size, tilt, shape and accent,
//! saved as plain text so a whole arrangement ("racikan") can be exported to a
//! file and imported again. No window code lives here; the painter reads this
//! model, and `apply_retro` writes the shared look files. A switched-off
//! widget asks for no timer at all (`timer_ms` = 0).

/// What a free widget shows. The clock carries its own style list; the rest
/// reuse the same card painters as the fixed desktop cards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Clock,
    Calendar,
    Weather,
    Note,
    System,
    Disk,
    Network,
    Music,
    Lyrics,
    Photo,
    Agenda,
    Countdown,
}

pub const KINDS: [Kind; 12] = [
    Kind::Clock, Kind::Calendar, Kind::Weather, Kind::Note, Kind::System, Kind::Disk,
    Kind::Network, Kind::Music, Kind::Lyrics, Kind::Photo, Kind::Agenda, Kind::Countdown,
];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Clock => "clock",
            Kind::Calendar => "calendar",
            Kind::Weather => "weather",
            Kind::Note => "note",
            Kind::System => "system",
            Kind::Disk => "disk",
            Kind::Network => "network",
            Kind::Music => "music",
            Kind::Lyrics => "lyrics",
            Kind::Photo => "photo",
            Kind::Agenda => "agenda",
            Kind::Countdown => "countdown",
        }
    }
    pub fn of(s: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| k.name() == s)
    }
    /// Logical size at 100% scale, before the widget's own scale.
    pub fn size(self) -> (i32, i32) {
        match self {
            Kind::Clock => (260, 260),
            Kind::Calendar => (260, 252),
            Kind::Weather => (260, 132),
            Kind::Note => (260, 190),
            Kind::System | Kind::Disk | Kind::Network | Kind::Countdown => (260, 150),
            Kind::Music | Kind::Lyrics => (340, 150),
            Kind::Photo => (300, 220),
            Kind::Agenda => (280, 190),
        }
    }
}

/// The clock faces. Analog variants differ in ticks and numerals, the rest are
/// their own drawings; all are drawn by the painter from vector shapes and
/// text, never from a picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockStyle {
    AnalogClassic, // twelve ticks, hour numerals, second hand
    AnalogMinimal, // two hands, four ticks, no numerals
    AnalogDots,    // a dot per hour, the current hour lit
    AnalogRoman,   // roman numerals, drawn as text
    Digital,       // HH:MM, large
    DigitalSeconds,
    Word,    // "five past ten": the painter words it in the UI language
    Flip,    // split-flap digit cards
    Minimal, // HH:MM small, date under it, nothing else
    Retro,   // seven-segment style digits on a dark plate
}

pub const CLOCK_STYLES: [ClockStyle; 10] = [
    ClockStyle::AnalogClassic, ClockStyle::AnalogMinimal, ClockStyle::AnalogDots,
    ClockStyle::AnalogRoman, ClockStyle::Digital, ClockStyle::DigitalSeconds,
    ClockStyle::Word, ClockStyle::Flip, ClockStyle::Minimal, ClockStyle::Retro,
];

impl ClockStyle {
    pub fn name(self) -> &'static str {
        match self {
            ClockStyle::AnalogClassic => "analog",
            ClockStyle::AnalogMinimal => "analog-minimal",
            ClockStyle::AnalogDots => "analog-dots",
            ClockStyle::AnalogRoman => "analog-roman",
            ClockStyle::Digital => "digital",
            ClockStyle::DigitalSeconds => "digital-seconds",
            ClockStyle::Word => "word",
            ClockStyle::Flip => "flip",
            ClockStyle::Minimal => "minimal",
            ClockStyle::Retro => "retro",
        }
    }
    pub fn of(s: &str) -> Option<ClockStyle> {
        CLOCK_STYLES.into_iter().find(|c| c.name() == s)
    }
    /// Whether the face changes every second (it then needs a 1 s timer, and
    /// only while switched on and visible).
    pub fn ticks_seconds(self) -> bool {
        matches!(self, ClockStyle::AnalogClassic | ClockStyle::DigitalSeconds | ClockStyle::Flip | ClockStyle::Retro)
    }
}

/// Hand angles in radians, clockwise from twelve: (hour, minute, second).
/// The minute and hour hands creep with the seconds, as a real clock's do.
pub fn hand_angles(hour: u32, minute: u32, second: u32) -> (f32, f32, f32) {
    let tau = std::f32::consts::TAU;
    let s = (second % 60) as f32;
    let m = (minute % 60) as f32 + s / 60.0;
    let h = (hour % 12) as f32 + m / 60.0;
    (h / 12.0 * tau, m / 60.0 * tau, s / 60.0 * tau)
}

/// The word clock's reading, language-free: minutes in five-minute steps
/// (0, 5, .. 55), the hour it names (1..=12), and whether it is "past" that
/// hour or "to" the next one. 10:03 reads five past ten; 10:58 reads
/// o'clock eleven (rounded), never "two to eleven" in words this coarse.
pub fn word_clock(hour: u32, minute: u32) -> (u32, u32, bool) {
    let steps = ((minute % 60 + 2) / 5) % 12; // rounded to the nearest five
    let h12 = |h: u32| match h % 12 { 0 => 12, n => n };
    match steps {
        0 => (0, h12(hour + u32::from(minute % 60 >= 58)), true),
        1..=6 => (steps * 5, h12(hour), true),
        _ => ((12 - steps) * 5, h12(hour + 1), false),
    }
}

/// The six flip/retro digit cells of a time, most significant first.
pub fn digit_cells(hour: u32, minute: u32, second: u32) -> [u8; 6] {
    let (h, m, s) = (hour % 24, minute % 60, second % 60);
    [(h / 10) as u8, (h % 10) as u8, (m / 10) as u8, (m % 10) as u8, (s / 10) as u8, (s % 10) as u8]
}

/// Roman hour numerals, twelve first, for the roman face.
pub const ROMAN: [&str; 12] = ["XII", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI"];

/// One free widget. The place is a permille share of its monitor (0..=1000),
/// so a resolution change keeps it in the same corner; `monitor` is the
/// left-to-right index. `text` is the widget's own words (a note, a countdown
/// label, a photo folder), capped and escaped in the file.
#[derive(Clone, PartialEq, Debug)]
pub struct Free {
    pub id: u32,
    pub kind: Kind,
    pub clock: ClockStyle, // only read when kind is Clock
    pub on: bool,
    pub locked: bool,        // behind the desktop icons, cannot be dragged
    pub click_through: bool, // the pointer passes through it entirely
    pub monitor: usize,
    pub rx: i32, // 0..=1000 across the monitor
    pub ry: i32,
    pub scale: u16,    // 40..=300, percent of the logical size
    pub rotation: i16, // -45..=45 degrees, drawn tilted
    pub opacity: u8,   // 20..=100
    pub shape: u8,     // 0 rounded, 1 pill, 2 square, 3 round
    pub accent: u32,   // 0xRRGGBB; 0 = follow the theme accent
    pub z: i32,        // stacking order among free widgets, higher in front
    pub photo_mins: u16, // photo auto-change minutes; 0 = only on click (the default)
    pub text: String,
}

impl Free {
    pub fn new(id: u32, kind: Kind) -> Free {
        Free {
            id, kind, clock: ClockStyle::AnalogClassic, on: true, locked: false, // draggable at once; lock is a choice, not a trap behind the icons
            click_through: false, monitor: 0, rx: 960, ry: 40, scale: 100,
            rotation: 0, opacity: 92, shape: 0, accent: 0, z: 0, photo_mins: 0, text: String::new(),
        }
    }
    /// The drawn size in px at this widget's scale.
    pub fn px_size(&self) -> (i32, i32) {
        let (w, h) = self.kind.size();
        let k = self.scale.clamp(40, 300) as i32;
        ((w * k / 100).max(40), (h * k / 100).max(40))
    }
    /// How often the painter must wake for this widget, 0 = never. Off, or a
    /// still card (note, photo), means no timer exists for it at all.
    /// `playing` is the music state, for the music/lyrics cards only.
    pub fn timer_ms(&self, playing: bool) -> u32 {
        if !self.on {
            return 0;
        }
        match self.kind {
            Kind::Clock if self.clock.ticks_seconds() => 1000,
            Kind::Clock if self.clock == ClockStyle::Word => 15_000,
            Kind::Clock => 5_000, // minute hands still creep smoothly enough
            Kind::Music | Kind::Lyrics if playing => 250, // karaoke line + progress
            Kind::Music | Kind::Lyrics => 0,              // paused: nothing moves
            Kind::System | Kind::Network => 2000,
            // a photo changes by itself only when its owner asked for a
            // timer; the default 0 keeps the still card timer-free
            Kind::Photo if self.photo_mins > 0 => (self.photo_mins as u32).clamp(1, 1440) * 60_000,
            Kind::Note | Kind::Photo => 0,
            Kind::Calendar | Kind::Weather | Kind::Agenda | Kind::Disk | Kind::Countdown => 60_000,
        }
    }
}

/// The axis-aligned box a tilted widget needs: (width, height) for a `w`x`h`
/// card turned `deg` degrees, so its window never clips its own corners.
pub fn rotated_bounds(w: i32, h: i32, deg: i16) -> (i32, i32) {
    let a = (deg.clamp(-45, 45) as f32).to_radians().abs();
    let (s, c) = (a.sin(), a.cos());
    (((w as f32 * c + h as f32 * s).ceil() as i32).max(1), ((w as f32 * s + h as f32 * c).ceil() as i32).max(1))
}

/// Snaps a permille place to a grid of `grid` permille (0 or 1 = no snap).
pub fn snap_place(rx: i32, ry: i32, grid: i32) -> (i32, i32) {
    let snap = |v: i32| {
        let v = v.clamp(0, 1000);
        if grid <= 1 { v } else { ((v + grid / 2) / grid * grid).clamp(0, 1000) }
    };
    (snap(rx), snap(ry))
}

/// Where a widget of `size` sits on monitor rect `m` (l, t, r, b) for a
/// permille place, pulled fully inside.
pub fn place_abs(m: [i32; 4], size: (i32, i32), rx: i32, ry: i32) -> (i32, i32) {
    let at = |lo: i32, hi: i32, len: i32, per: i32| lo + (hi - lo - len).max(0) * per.clamp(0, 1000) / 1000;
    (at(m[0], m[2], size.0, rx), at(m[1], m[3], size.1, ry))
}

/// The permille place of a widget dragged to (x, y): the inverse of
/// `place_abs`, snapped when the layout asks for it.
pub fn place_rel(m: [i32; 4], size: (i32, i32), x: i32, y: i32, grid: i32) -> (i32, i32) {
    let per = |lo: i32, hi: i32, len: i32, v: i32| {
        let span = (hi - lo - len).max(1);
        ((v - lo).clamp(0, span) * 1000 / span).clamp(0, 1000)
    };
    snap_place(per(m[0], m[2], size.0, x), per(m[1], m[3], size.1, y), grid)
}

/// A whole arrangement: the widgets plus whether dragging snaps to a grid.
/// Serializes to the same plain text wherever it lives (the widgets file, an
/// exported racikan file), so export and import are the same code path.
#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub widgets: Vec<Free>,
    pub snap: bool,
    pub grid: i32, // permille step while snap is on, 5..=100
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { widgets: Vec::new(), snap: false, grid: 25 }
    }
}

pub const MAX_FREE: usize = 64; // a desktop, not a crowd: bounded paint cost

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => { out.push('\\'); out.push(other); }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl Layout {
    /// The next unused id, so two widgets of one kind stay two widgets.
    pub fn next_id(&self) -> u32 {
        self.widgets.iter().map(|w| w.id).max().map_or(1, |m| m + 1)
    }

    /// Adds a widget (false when the cap is reached); returns its id.
    pub fn add(&mut self, kind: Kind) -> Option<u32> {
        if self.widgets.len() >= MAX_FREE {
            return None;
        }
        let id = self.next_id();
        let mut w = Free::new(id, kind);
        // a new widget lands a step below the last one, not on top of it
        w.ry = (40 + (self.widgets.len() as i32 % 6) * 160).min(1000);
        w.z = self.widgets.iter().map(|x| x.z).max().map_or(0, |m| m + 1);
        self.widgets.push(w);
        Some(id)
    }

    pub fn remove(&mut self, id: u32) {
        self.widgets.retain(|w| w.id != id);
    }

    /// The widgets in paint order (z, then id for a stable tie-break).
    pub fn paint_order(&self) -> Vec<&Free> {
        let mut v: Vec<&Free> = self.widgets.iter().filter(|w| w.on).collect();
        v.sort_by_key(|w| (w.z, w.id));
        v
    }

    /// The fastest wake any switched-on widget needs, 0 = no timer at all.
    pub fn timer_ms(&self, playing: bool) -> u32 {
        self.widgets.iter().map(|w| w.timer_ms(playing)).filter(|&t| t > 0).min().unwrap_or(0)
    }

    pub fn text(&self) -> String {
        // free-arrange=2 marks that locked= in the lines below is a choice.
        // Older arrangements wrote locked=1 by default for every widget, and
        // behind the desktop icons neither drag nor menu could reach them.
        let mut s = format!("free-arrange=2\nfree-snap={}\nfree-grid={}\n", self.snap as u8, self.grid.clamp(5, 100));
        for w in &self.widgets {
            s += &format!(
                "free={}\t{}\t{}\t{},{},{},{},{},{},{},{},{},{}\t{}\n",
                w.id, w.kind.name(), w.clock.name(),
                w.on as u8, w.locked as u8, w.click_through as u8, w.monitor,
                w.rx.clamp(0, 1000), w.ry.clamp(0, 1000), w.scale.clamp(40, 300),
                w.rotation.clamp(-45, 45), w.opacity.clamp(20, 100), w.shape.min(3),
                escape(&w.text.chars().take(2000).collect::<String>()),
            );
            // accent and z ride on their own line: a reader that predates them
            // keeps the widget and only loses the tint, never the placement
            if w.accent != 0 || w.z != 0 {
                s += &format!("free-look={}\t{:06X}\t{}\n", w.id, w.accent & 0xFF_FFFF, w.z);
            }
            // the photo timer rides on its own line the same way: a reader
            // that predates it keeps the widget and only loses auto-change
            if w.photo_mins != 0 {
                s += &format!("free-photo={}\t{}\n", w.id, w.photo_mins.clamp(1, 1440));
            }
        }
        s
    }

    /// Tolerant like every other settings file here: unknown lines ignored,
    /// broken fields clamped or defaulted, duplicates by id dropped, the cap
    /// enforced. A line that is not a widget at all is skipped, never fatal.
    pub fn parse(s: &str) -> Layout {
        let mut l = Layout::default();
        let mut arrange_v2 = false;
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "free-arrange" => arrange_v2 = v.trim() == "2",
                "free-snap" => l.snap = v.trim() == "1",
                "free-grid" => l.grid = v.trim().parse().map_or(l.grid, |n: i32| n.clamp(5, 100)),
                "free" => {
                    if l.widgets.len() >= MAX_FREE {
                        continue;
                    }
                    let f: Vec<&str> = v.split('\t').collect();
                    if f.len() < 4 {
                        continue;
                    }
                    let Ok(id) = f[0].trim().parse::<u32>() else { continue };
                    let Some(kind) = Kind::of(f[1].trim()) else { continue };
                    if id == 0 || l.widgets.iter().any(|w| w.id == id) {
                        continue;
                    }
                    let n: Vec<i64> = f[3].split(',').map(|p| p.trim().parse().unwrap_or(0)).collect();
                    let at = |i: usize, d: i64| n.get(i).copied().unwrap_or(d);
                    let mut w = Free::new(id, kind);
                    w.clock = ClockStyle::of(f[2].trim()).unwrap_or(ClockStyle::AnalogClassic);
                    w.on = at(0, 1) != 0;
                    w.locked = at(1, 1) != 0;
                    w.click_through = at(2, 0) != 0;
                    w.monitor = at(3, 0).clamp(0, 15) as usize;
                    w.rx = at(4, 1000).clamp(0, 1000) as i32;
                    w.ry = at(5, 40).clamp(0, 1000) as i32;
                    w.scale = at(6, 100).clamp(40, 300) as u16;
                    w.rotation = at(7, 0).clamp(-45, 45) as i16;
                    w.opacity = at(8, 92).clamp(20, 100) as u8;
                    w.shape = at(9, 0).clamp(0, 3) as u8;
                    w.text = unescape(f[4..].join("\t").as_str()).chars().take(2000).collect();
                    l.widgets.push(w);
                }
                "free-look" => {
                    let f: Vec<&str> = v.split('\t').collect();
                    if f.len() >= 3 {
                        if let Ok(id) = f[0].trim().parse::<u32>() {
                            if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                                w.accent = u32::from_str_radix(f[1].trim(), 16).map_or(0, |n| n & 0xFF_FFFF);
                                w.z = f[2].trim().parse().map_or(0, |n: i32| n.clamp(-100, 100));
                            }
                        }
                    }
                }
                "free-photo" => {
                    let f: Vec<&str> = v.split('\t').collect();
                    if f.len() >= 2 {
                        if let Ok(id) = f[0].trim().parse::<u32>() {
                            if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                                w.photo_mins = f[1].trim().parse().map_or(0, |n: i64| n.clamp(0, 1440) as u16);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if !arrange_v2 {
            // one-time migration, see text(): old defaults unlock once,
            // a lock chosen after the marker is respected
            for w in &mut l.widgets {
                w.locked = false;
            }
        }
        l
    }
}

/// Sample content for a desk card's Settings preview (the twenty desk
/// cards plus the pet, by their personal.txt names): (headline, sub-line),
/// language-neutral numbers and place names only, so a preview never shows
/// a blank or invented-looking card; live data replaces it when it exists.
/// Canonical copy: Settings and topbar both read this, never a duplicate.
pub fn desk_preview_sample(name: &str) -> (&'static str, &'static str) {
    match name {
        "clock" => ("09:41", "23.12.2026"),
        "calendar" => ("23", "December 2026"),
        "weather" => ("28\u{b0}", "Clear \u{b7} Jakarta"),
        "note" => ("Buy coffee", "Call at 15:00"),
        "system" => ("CPU 18%", "RAM 46%"),
        "photo" => ("Photos", "Your folder, changing"),
        "agenda" => ("15:00  Call", "18:30  Gym"),
        "network" => ("\u{2193} 12.4 MB/s", "\u{2191} 1.2 MB/s \u{b7} Wi-Fi 86%"),
        "analog-clock" => ("09:41", "Analog"),
        "disk" => ("C: 62%", "180 GB free of 476 GB"),
        "music" => ("Song title", "Artist"),
        "countdown" => ("9 days", "New year \u{b7} 2027-01-01"),
        "sun-moon" => ("Sunrise 05:42", "Sunset 18:04"),
        "vinyl" => ("Song title", "Artist \u{b7} 1:23 / 3:45"),
        "orbit" => ("CPU 18%", "RAM 46%"),
        "polaroid" => ("Photos", "Your folder, changing"),
        "plant" => ("Day 12", "Growing"),
        "aquarium" => ("5 fish", "Bubbles rising"),
        "rocket" => ("9 days", "To launch"),
        "living-weather" => ("28\u{b0}", "Clear sky, moving"),
        _ => ("Happy", "Fed \u{b7} rested \u{b7} clean"), // the pet card
    }
}

/// Sample content for a Settings preview with no live data yet:
/// (headline, sub-line), language-neutral, never a blank card.
pub fn preview_sample(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Clock => ("09:41", "23.12.2026"),
        Kind::Calendar => ("23", "December 2026"),
        Kind::Weather => ("28\u{b0}", "Clear \u{b7} Jakarta"),
        Kind::Note => ("Buy coffee", "Call at 15:00"),
        Kind::System => ("CPU 18%", "RAM 46%"),
        Kind::Disk => ("C: 62%", "180 GB free of 476 GB"),
        Kind::Network => ("\u{2193} 12.4 MB/s", "\u{2191} 1.2 MB/s \u{b7} Wi-Fi 86%"),
        Kind::Music => ("Song title", "Artist"),
        Kind::Lyrics => ("Sing along", "Line by line"),
        Kind::Photo => ("Photos", "Your folder, changing"),
        Kind::Agenda => ("15:00  Call", "18:30  Gym"),
        Kind::Countdown => ("9 days", "New year \u{b7} 2027-01-01"),
    }
}

// ---------- the retro template (own drawing, own colours) ----------

/// A one-click retro look as data: colours, the bar's shape and the Start
/// button's shape, all drawn by our own painter from these numbers. Nothing
/// here is copied from any other system's assets or names; settings applies
/// the fields to the existing style/personalisation keys.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Retro {
    pub key: &'static str,
    pub sky_top: u32,    // wallpaper gradient, top
    pub sky_bottom: u32, // wallpaper gradient, bottom
    pub hill: u32,       // the drawn hill band over the gradient
    pub bar_top: u32,    // taskbar gradient, top edge
    pub bar_bottom: u32, // taskbar gradient, bottom edge
    pub bar_height: i32, // logical px
    pub bar_radius: i32, // corner radius, logical px (0 = square corners)
    pub bevel: bool,     // a light top edge and dark bottom edge on the bar
    pub start_top: u32,  // Start button gradient
    pub start_bottom: u32,
    pub start_radius: i32, // Start button corner radius, logical px
    pub start_label: bool, // the word beside the mark, as the old bars had
    pub accent: u32,
    pub text: u32, // text on the bar
    pub clock_plate: bool, // the clock sits on a sunken plate
}

pub const RETRO_TEMPLATES: [Retro; 3] = [
    Retro {
        key: "meadow", sky_top: 0x3E7CB1, sky_bottom: 0xBFE3F2, hill: 0x58A447,
        bar_top: 0x4A7FD4, bar_bottom: 0x2456A6, bar_height: 40, bar_radius: 0,
        bevel: true, start_top: 0x6DBE5A, start_bottom: 0x3E8A34, start_radius: 6,
        start_label: true, accent: 0x3E8A34, text: 0xFFFFFF, clock_plate: true,
    },
    // the bar itself is teal, not classic grey: with a manual wallpaper
    // pinned (which a retro template must respect) the grey bar carried
    // no teal at all and the template read as plain Win98 (run169)
    Retro {
        key: "teal", sky_top: 0x0E6E6E, sky_bottom: 0x0A4F4F, hill: 0x0A4F4F,
        bar_top: 0x1E8A84, bar_bottom: 0x0B5F5F, bar_height: 36, bar_radius: 0,
        bevel: true, start_top: 0x2FA8A0, start_bottom: 0x127A74, start_radius: 2,
        start_label: true, accent: 0x0A4F4F, text: 0xFFFFFF, clock_plate: true,
    },
    Retro {
        key: "sunset", sky_top: 0x2E2A6E, sky_bottom: 0xE8793E, hill: 0x3A2E5E,
        bar_top: 0x4A3E7E, bar_bottom: 0x2E2660, bar_height: 40, bar_radius: 8,
        bevel: false, start_top: 0xE8793E, start_bottom: 0xC2522A, start_radius: 12,
        start_label: false, accent: 0xE8793E, text: 0xFFFFFF, clock_plate: false,
    },
];

pub fn retro_of(key: &str) -> Option<&'static Retro> {
    RETRO_TEMPLATES.iter().find(|r| r.key == key)
}

impl Retro {
    /// The template as plain key=value lines, for a settings page to apply or
    /// a theme file to carry. Colours are RRGGBB hex.
    pub fn pairs(&self) -> Vec<(&'static str, String)> {
        let hex = |c: u32| format!("{:06X}", c & 0xFF_FFFF);
        vec![
            ("retro", self.key.into()),
            ("retro-sky-top", hex(self.sky_top)),
            ("retro-sky-bottom", hex(self.sky_bottom)),
            ("retro-hill", hex(self.hill)),
            ("retro-bar-top", hex(self.bar_top)),
            ("retro-bar-bottom", hex(self.bar_bottom)),
            ("retro-bar-height", self.bar_height.to_string()),
            ("retro-bar-radius", self.bar_radius.to_string()),
            ("retro-bevel", (self.bevel as u8).to_string()),
            ("retro-start-top", hex(self.start_top)),
            ("retro-start-bottom", hex(self.start_bottom)),
            ("retro-start-radius", self.start_radius.to_string()),
            ("retro-start-label", (self.start_label as u8).to_string()),
            ("retro-accent", hex(self.accent)),
            ("retro-text", hex(self.text)),
            ("retro-clock-plate", (self.clock_plate as u8).to_string()),
        ]
    }

    /// The bar style this template rides on: the plain style recoloured
    /// by the template's own numbers, teal included — the Win98 style
    /// paints its own grey pattern over the colours, so a teal template
    /// on it showed no teal at all (run169).
    pub fn style(&self) -> crate::style::Style {
        crate::style::Style::Normal
    }

    /// The seven user colours (`style::COLOR_NAMES` order: bg, line, hover,
    /// active, accent, text, dim) as COLORREFs, from the template's own
    /// numbers: the bar gradient's foot is the ground, its head the line,
    /// the Start gradient is the active fill. Pure, so the gallery preview
    /// and the apply path can never disagree.
    pub fn colors(&self) -> [u32; 7] {
        let cr = |c: u32| crate::style::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        let mix = |a: u32, b: u32, t: f32| crate::style::mix(cr(a), cr(b), t);
        [
            cr(self.bar_bottom),
            cr(self.bar_top),
            mix(self.bar_bottom, self.bar_top, 0.45),
            cr(self.start_bottom),
            cr(self.accent),
            cr(self.text),
            mix(self.text, self.bar_bottom, 0.45),
        ]
    }

    /// What applying writes, as the existing shared keys and their values:
    /// the seven `colors.txt` colours, the corner radius and a fully opaque
    /// bar (a retro bar is a solid plate, never glass). The `retro-*` pairs
    /// ride along in `retro.txt` for painters that draw the gradient, the
    /// bevel and the Start label; nothing here invents a new file format.
    pub fn apply_pairs(&self) -> Vec<(&'static str, String)> {
        let hex = |c: u32| format!("{:02X}{:02X}{:02X}", c & 255, (c >> 8) & 255, (c >> 16) & 255);
        let mut pairs: Vec<(&'static str, String)> =
            crate::style::COLOR_NAMES.iter().zip(self.colors()).map(|(k, c)| (*k, hex(c))).collect();
        pairs.push(("radius", self.bar_radius.clamp(0, 24).to_string()));
        pairs.push(("bar-opacity", "100".into()));
        pairs.extend(self.pairs());
        pairs
    }
}

/// Applies a retro template by key through the shared look files every
/// program already reads (style, colours, radius, bar opacity), and keeps
/// the template's own pairs in `retro.txt` beside them. `Ok(false)` is an
/// unknown key: nothing was written. This is the one call a Settings
/// gallery card makes; it needs no personal.txt keys of its own.
pub fn apply_retro(key: &str) -> std::io::Result<bool> {
    let Some(r) = retro_of(key) else { return Ok(false) };
    crate::style::Theme { name: format!("retro-{}", r.key), style: r.style(), colors: r.colors(), opacity: 100 }.apply();
    crate::style::try_set_corner_radius(r.bar_radius.clamp(0, 24) as u8)?;
    let path = crate::style::data_file("retro.txt").ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text: String = r.pairs().iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::write(&path, text)?;
    // the look is not applied until the desktop wears it too: sky and
    // hill — unless the user pinned a wallpaper by hand, which no retro
    // template overwrites (run169: Meadow stomped the manual pin)
    if crate::cartoon_wallpaper::manual_pin().is_none() {
        apply_retro_wallpaper(r.key)?;
    }
    crate::style::broadcast();
    Ok(true)
}

/// The retro template a key=value text names: the last `retro=` line wins
/// (the line-editing writers append), an empty value is no template. Pure.
pub fn retro_from_text(text: &str) -> Option<&'static Retro> {
    let key = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("retro"))
        .map(|(_, v)| v.trim())
        .next_back()?;
    retro_of(key)
}

/// The retro template in force. The Settings gallery writes the `retro-*`
/// keys into personal.txt (one controlled set with every other template
/// key), `apply_retro` keeps them in retro.txt; personal.txt wins, being
/// the file a later non-retro template clears.
pub fn active_retro() -> Option<&'static Retro> {
    for name in ["personal.txt", "retro.txt"] {
        if let Some(text) = crate::style::data_file(name).and_then(|p| std::fs::read_to_string(p).ok()) {
            if text.lines().any(|l| l.trim_start().to_ascii_lowercase().starts_with("retro=")) {
                return retro_from_text(&text);
            }
        }
    }
    None
}

fn mix_rrggbb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// One pixel of the template's wallpaper at (x, y) of a w×h canvas, as
/// 0xRRGGBB: the sky gradient, a low sun disc with its halo, a far hill
/// hazed toward the sky and the near hill in the template's own green (or
/// dusk). Own drawing from the template's numbers, nothing traced. Pure, so
/// the mock frame and the applied file are the same picture.
pub fn retro_pixel(r: &Retro, x: i32, y: i32, w: i32, h: i32) -> u32 {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let (fx, fy) = (x as f32 / w, y as f32 / h);
    // sky: top to bottom, easing so the horizon stays light
    let mut c = mix_rrggbb(r.sky_top, r.sky_bottom, fy.powf(0.8));
    // the sun: a disc right of centre, low, with a soft halo into the sky
    let (sx, sy, sr) = (0.72, 0.57, 0.085);
    let d = (((fx - sx) * (w / h)).powi(2) + (fy - sy).powi(2)).sqrt();
    let sun = mix_rrggbb(r.sky_bottom, 0xFFF3D6, 0.75);
    if d < sr {
        c = sun;
    } else if d < sr * 2.6 {
        c = mix_rrggbb(c, sun, 0.35 * (1.0 - (d - sr) / (sr * 1.6)));
    }
    // two hills: the far one hazed halfway to the sky's foot, the near one
    // full colour with a gentle top light; each crest is one smooth swell
    let far = 0.68 + 0.07 * ((fx * 2.1 + 0.4) * std::f32::consts::TAU).sin();
    let near = 0.80 + 0.06 * ((fx * 1.4 + 0.9) * std::f32::consts::TAU).sin() - 0.05 * fx;
    if fy > far {
        c = mix_rrggbb(mix_rrggbb(r.hill, r.sky_bottom, 0.35), 0xFFFFFF, 0.08);
    }
    if fy > near {
        let depth = ((fy - near) / (1.0 - near).max(0.01)).clamp(0.0, 1.0);
        c = mix_rrggbb(mix_rrggbb(r.hill, 0xFFFFFF, 0.14), mix_rrggbb(r.hill, 0x000000, 0.22), depth);
    }
    c
}

/// The template's wallpaper as a 24-bit BMP (bottom-up, the shape every
/// wallpaper path here already reads). Pure.
pub fn retro_wallpaper_bmp(r: &Retro, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w.clamp(16, 7680), h.clamp(16, 4320));
    let row = ((w * 3 + 3) / 4 * 4) as usize;
    let mut out = Vec::with_capacity(54 + row * h as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + row * h as usize) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
    out.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]); // compression..colours used: all zero
    for y in (0..h).rev() {
        let start = out.len();
        for x in 0..w {
            let c = retro_pixel(r, x, y, w, h);
            out.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8]); // BGR
        }
        out.resize(start + row, 0);
    }
    out
}

/// Where a template's generated wallpaper lives: the user's own WinRust
/// folder (the shared ProgramData folder is for look files, not pictures).
pub fn retro_wallpaper_file(key: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("WinRust").join(format!("retro-{key}.bmp")))
}

/// Paints the template's sky/hill wallpaper and puts it on every display.
/// `Ok(false)` is an unknown key: nothing was written or set. The picture is
/// generated at 1920×1080 and set to Fill, so any display crops the same
/// scene instead of stretching it.
pub fn apply_retro_wallpaper(key: &str) -> std::io::Result<bool> {
    let Some(r) = retro_of(key) else { return Ok(false) };
    let path = retro_wallpaper_file(key).ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, retro_wallpaper_bmp(r, 1920, 1080))?;
    crate::wallpaper::set_fit(crate::wallpaper::Fit::Fill);
    if crate::wallpaper::set_for_monitor(None, &path) || crate::wallpaper::set_system(&path) {
        Ok(true)
    } else {
        Err(std::io::ErrorKind::Other.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_round_trips_through_text() {
        let mut l = Layout { snap: true, grid: 50, ..Layout::default() };
        let a = l.add(Kind::Clock).unwrap();
        let b = l.add(Kind::Clock).unwrap(); // a second clock is its own widget
        let c = l.add(Kind::Lyrics).unwrap();
        assert_ne!(a, b);
        let w = l.widgets.iter_mut().find(|w| w.id == a).unwrap();
        w.clock = ClockStyle::Word;
        w.monitor = 1;
        w.rx = 250;
        w.scale = 175;
        w.rotation = -12;
        w.opacity = 60;
        w.shape = 3;
        w.accent = 0xE8793E;
        w.photo_mins = 30;
        w.text = "tab\tand\nnewline \\ here".into();
        l.widgets.iter_mut().find(|w| w.id == c).unwrap().on = false;
        assert_eq!(Layout::parse(&l.text()), l);
        // export is the same text: importing it elsewhere rebuilds the arrangement
        assert_eq!(Layout::parse(&l.text()).widgets.len(), 3);
        l.remove(b);
        assert_eq!(l.widgets.len(), 2);
        assert_eq!(l.next_id(), c + 1);
    }

    #[test]
    fn parse_clamps_dedups_and_ignores_junk() {
        let s = "free-snap=1\nfree-grid=9999\nfree=1\tclock\tflip\t1,1,0,99,5000,-3,999,90,5,9\thello\n\
                 free=1\tclock\tdigital\t1,1,0,0,0,0,100,0,92,0\tdupe\n\
                 free=0\tnote\tanalog\t1,1,0,0,0,0,100,0,92,0\tzero id\n\
                 free=2\tnope\tanalog\t1,1,0,0,0,0,100,0,92,0\tbad kind\n\
                 free-look=1\tZZZZ\t7\nwhat=ever\nbroken\n";
        let l = Layout::parse(s);
        assert!(l.snap && l.grid == 100);
        assert_eq!(l.widgets.len(), 1);
        let w = &l.widgets[0];
        assert_eq!((w.clock, w.monitor, w.rx, w.ry), (ClockStyle::Flip, 15, 1000, 0));
        assert_eq!((w.scale, w.rotation, w.opacity, w.shape), (300, 45, 20, 3));
        assert_eq!((w.accent, w.z, w.text.as_str()), (0, 7, "hello")); // bad hex: theme accent, never a panic
        assert_eq!(Layout::parse("").widgets.len(), 0);
        // pre-arrange-v2 locked=1 was the default: unlocks once...
        assert!(!l.widgets[0].locked);
        // ...and a lock written with the marker is respected
        let locked = Layout::parse("free-arrange=2\nfree=1\tcalendar\tanalog\t1,1,0,0,960,170,100,0,92,0\t\n");
        assert!(locked.widgets[0].locked);
        assert!(!Free::new(9, Kind::Calendar).locked);
        for k in KINDS {
            let (a, b) = preview_sample(k);
            assert!(!a.is_empty() && !b.is_empty(), "{} preview", k.name());
        }
    }

    #[test]
    fn off_means_no_timer_and_playing_drives_lyrics() {
        let mut clock = Free::new(1, Kind::Clock);
        assert_eq!(clock.timer_ms(false), 1000); // analog classic has a second hand
        clock.clock = ClockStyle::Word;
        assert_eq!(clock.timer_ms(false), 15_000);
        clock.on = false;
        assert_eq!(clock.timer_ms(false), 0);
        let lyrics = Free::new(2, Kind::Lyrics);
        assert_eq!(lyrics.timer_ms(true), 250);
        assert_eq!(lyrics.timer_ms(false), 0); // paused music: the card is still
        let mut l = Layout::default();
        l.add(Kind::Note);
        assert_eq!(l.timer_ms(false), 0); // a note alone never wakes the painter
        l.add(Kind::Lyrics);
        assert_eq!(l.timer_ms(true), 250);
        assert_eq!(l.timer_ms(false), 0);
        // photo auto-change is off (0, no timer) until minutes are set
        let mut photo = Free::new(3, Kind::Photo);
        assert_eq!(photo.timer_ms(false), 0);
        photo.photo_mins = 15;
        assert_eq!(photo.timer_ms(false), 15 * 60_000);
        photo.on = false;
        assert_eq!(photo.timer_ms(false), 0);
    }

    #[test]
    fn clock_math_is_right() {
        let (h, m, s) = hand_angles(0, 0, 0);
        assert_eq!((h, m, s), (0.0, 0.0, 0.0));
        let (h, m, _) = hand_angles(6, 30, 0);
        assert!((m - std::f32::consts::PI).abs() < 0.001); // minute hand points down
        assert!(h > std::f32::consts::PI && h < std::f32::consts::TAU * 0.6); // hour hand past six
        assert_eq!(word_clock(10, 3), (5, 10, true));
        assert_eq!(word_clock(10, 30), (30, 10, true));
        assert_eq!(word_clock(10, 40), (20, 11, false));
        assert_eq!(word_clock(12, 58), (0, 1, true));
        assert_eq!(word_clock(0, 0), (0, 12, true));
        assert_eq!(digit_cells(9, 5, 7), [0, 9, 0, 5, 0, 7]);
        assert_eq!(digit_cells(23, 59, 59), [2, 3, 5, 9, 5, 9]);
        assert_eq!(ROMAN.len(), 12);
        assert!(CLOCK_STYLES.iter().all(|c| ClockStyle::of(c.name()) == Some(*c)));
        assert!(KINDS.iter().all(|k| Kind::of(k.name()) == Some(*k)));
    }

    #[test]
    fn place_snap_and_rotation_geometry() {
        let mon = [0, 0, 1920, 1080];
        assert_eq!(place_abs(mon, (260, 260), 1000, 1000), (1660, 820));
        assert_eq!(place_abs([-1920, 0, 0, 1080], (260, 260), 0, 0), (-1920, 0));
        let (rx, ry) = place_rel(mon, (260, 260), 830, 410, 0);
        assert_eq!(place_abs(mon, (260, 260), rx, ry), (830, 410));
        assert_eq!(snap_place(512, 488, 25), (500, 500));
        assert_eq!(snap_place(512, 488, 0), (512, 488));
        assert_eq!(snap_place(9999, -5, 50), (1000, 0));
        assert_eq!(rotated_bounds(200, 100, 0), (200, 100));
        let (w, h) = rotated_bounds(200, 100, 45);
        assert!(w > 200 && h > 100 && (w - h).abs() <= 1, "{w}x{h}"); // a 45-degree box is square-ish
        assert_eq!(rotated_bounds(200, 100, -45), rotated_bounds(200, 100, 45));
    }

    #[test]
    fn paint_order_and_cap() {
        let mut l = Layout::default();
        for _ in 0..MAX_FREE {
            assert!(l.add(Kind::Note).is_some());
        }
        assert_eq!(l.add(Kind::Note), None); // the cap holds
        l.widgets[0].z = 500; // above every z add() handed out
        l.widgets[1].on = false;
        let order = l.paint_order();
        assert_eq!(order.len(), MAX_FREE - 1);
        assert_eq!(order.last().unwrap().id, l.widgets[0].id); // highest z paints last
    }

    #[test]
    fn retro_templates_are_own_data() {
        assert_eq!(RETRO_TEMPLATES.len(), 3);
        for r in &RETRO_TEMPLATES {
            assert_eq!(retro_of(r.key).map(|x| x.key), Some(r.key));
            let pairs = r.pairs();
            assert_eq!(pairs[0], ("retro", r.key.to_string()));
            assert!(pairs.iter().all(|(k, v)| !k.is_empty() && !v.is_empty()));
            assert!((30..=48).contains(&r.bar_height));
        }
        assert_eq!(retro_of("nope"), None);
        // the meadow look: blue bar, green start, labelled, bevelled
        let m = retro_of("meadow").unwrap();
        assert!(m.bevel && m.start_label && m.clock_plate && m.bar_radius == 0);
    }

    #[test]
    fn retro_apply_maps_onto_the_existing_look_keys() {
        for r in &RETRO_TEMPLATES {
            let pairs = r.apply_pairs();
            let get = |k: &str| pairs.iter().find(|(pk, _)| *pk == k).map(|(_, v)| v.as_str());
            // every colour the palette reads, in RRGGBB, from the template
            for name in crate::style::COLOR_NAMES {
                let v = get(name).unwrap_or_else(|| panic!("{name} missing for {}", r.key));
                assert_eq!(v.len(), 6, "{name}={v}");
                assert!(u32::from_str_radix(v, 16).is_ok(), "{name}={v}");
            }
            assert_eq!(get("bg"), Some(format!("{:06X}", r.bar_bottom).as_str()));
            assert_eq!(get("accent"), Some(format!("{:06X}", r.accent).as_str()));
            assert_eq!(get("text"), Some(format!("{:06X}", r.text).as_str()));
            assert_eq!(get("radius"), Some(r.bar_radius.clamp(0, 24).to_string().as_str()));
            assert_eq!(get("bar-opacity"), Some("100")); // a solid plate, never glass
            assert_eq!(get("retro"), Some(r.key)); // its own pairs ride along
            // the COLORREF array and the pairs are the same colours, channel-swapped
            let colors = r.colors();
            assert_eq!(colors[0], crate::style::rgb((r.bar_bottom >> 16) as u8, (r.bar_bottom >> 8) as u8, r.bar_bottom as u8));
            assert_eq!(colors[4], crate::style::rgb((r.accent >> 16) as u8, (r.accent >> 8) as u8, r.accent as u8));
        }
        // every retro template recolours the plain style with its own
        // numbers — teal included, or its bar paints Win98 grey (run169)
        for key in ["meadow", "teal", "sunset"] {
            assert_eq!(retro_of(key).unwrap().style(), crate::style::Style::Normal, "{key}");
        }
        // and the teal bar is actually teal: green/blue channels over red
        // at both ends of the gradient, white text on it
        let teal = retro_of("teal").unwrap();
        for c in [teal.bar_top, teal.bar_bottom, teal.start_top, teal.start_bottom] {
            let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
            assert!(g > r + 40 && b > r + 40, "{c:06X} is not teal");
        }
        assert_eq!(teal.text, 0xFFFFFF);
    }

    #[test]
    fn retro_key_reads_back_from_personal_text() {
        assert_eq!(retro_from_text("retro=meadow\n").map(|r| r.key), Some("meadow"));
        // the last line wins; clearing the key ends the look
        assert_eq!(retro_from_text("retro=meadow\nretro=sunset\n").map(|r| r.key), Some("sunset"));
        assert_eq!(retro_from_text("retro=meadow\nretro=\n"), None);
        assert_eq!(retro_from_text("retro-sky-top=3E7CB1\n"), None); // a colour key is not the template
        assert_eq!(retro_from_text(""), None);
    }

    #[test]
    fn retro_wallpaper_is_sky_sun_and_hill() {
        for r in &RETRO_TEMPLATES {
            // the top row is the sky's head, the bottom row the near hill
            assert_eq!(retro_pixel(r, 0, 0, 1920, 1080), r.sky_top, "{}", r.key);
            let foot = retro_pixel(r, 960, 1079, 1920, 1080);
            assert_ne!(foot, r.sky_bottom, "{}", r.key);
            // the sun disc is lighter than the sky around it
            let sun = retro_pixel(r, (0.72 * 1920.0) as i32, (0.57 * 1080.0) as i32, 1920, 1080);
            let lum = |c: u32| (c >> 16 & 255) + (c >> 8 & 255) + (c & 255);
            assert!(lum(sun) > lum(r.sky_bottom), "{}", r.key);
            // a well-formed BMP of exactly the asked size
            let bmp = retro_wallpaper_bmp(r, 320, 180);
            assert_eq!(&bmp[..2], b"BM");
            assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize, bmp.len());
            assert_eq!(i32::from_le_bytes(bmp[18..22].try_into().unwrap()), 320);
            assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()), 180);
        }
    }
}
