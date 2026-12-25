//! Personalisation engine (Fase 11, layers 1-3 + macOS flavour) as pure, tested logic.
//!
//! Everything here is a plain function over plain data: no window, registry, file or clock
//! access, so every program (bar, desktop, settings, welcome) can ask the same questions and
//! get the same answers, and the whole module tests without Windows. The caller owns the
//! inputs (current minute, foreground app, battery, wallpaper pixels, weather code) and owns
//! applying the outputs (actually switching the theme, moving a window, playing a sound).
//!
//! Configuration is one tolerant `key=value` text file in the same spirit as
//! `theme_file.rs` / `shortcuts.rs`: unknown keys are ignored, a broken value falls back to
//! the default, and every feature defaults to off / unset, so an absent or half-written file
//! changes nothing on the desktop. The same text form is the backup format and, with a
//! manifest header, the one-file theme package format.

/// Minutes in a day; every "minute of day" in this module is `0..1440` (values wrap).
pub const MINUTES_PER_DAY: u32 = 1440;

/// Wrap any minute-of-day value into `0..1440`.
pub fn wrap_minute(minute: u32) -> u32 {
    minute % MINUTES_PER_DAY
}

/// Is `minute` inside the half-open window `[from, to)`? A window whose end is not after its
/// start wraps past midnight (22:00-06:00); `from == to` means the whole day.
pub fn minute_in_window(minute: u32, from: u32, to: u32) -> bool {
    let (m, f, t) = (wrap_minute(minute), wrap_minute(from), wrap_minute(to));
    if f == t {
        return true;
    }
    if f < t {
        m >= f && m < t
    } else {
        m >= f || m < t
    }
}

/// Parse `HH:MM` (also `H:MM`, `HH.MM`) into a minute of day; anything else is `None`.
pub fn parse_hhmm(v: &str) -> Option<u32> {
    let v = v.trim();
    let (h, m) = v.split_once([':', '.'])?;
    let h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

/// Format a minute of day as `HH:MM`.
pub fn format_hhmm(minute: u32) -> String {
    let m = wrap_minute(minute);
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "ya" => Some(true),
        "0" | "false" | "no" | "off" | "tidak" => Some(false),
        _ => None,
    }
}

/// Escape a free-text value for one config line (backslash, newline, comma for lists).
fn esc(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ',' => out.push_str("\\,"),
            '|' => out.push_str("\\|"),
            '>' => out.push_str("\\>"),
            _ => out.push(c),
        }
    }
    out
}

fn unesc(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Split a comma list honouring `\,` escapes; empty entries are dropped.
fn split_list(v: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            cur.push(c);
            if let Some(n) = chars.next() {
                cur.push(n);
            }
        } else if c == ',' {
            let item = unesc(cur.trim());
            if !item.is_empty() {
                items.push(item);
            }
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    let item = unesc(cur.trim());
    if !item.is_empty() {
        items.push(item);
    }
    items
}

/// Split on unescaped `sep`, keeping escape sequences for `unesc` on each field.
/// `max_parts == 0` means unlimited.
fn split_escaped(v: &str, sep: char, max_parts: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            cur.push(c);
            if let Some(n) = chars.next() {
                cur.push(n);
            }
        } else if c == sep && (max_parts == 0 || parts.len() + 1 < max_parts) {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
}

fn join_list(items: &[String]) -> String {
    items.iter().map(|s| esc(s)).collect::<Vec<_>>().join(",")
}

// ---------------------------------------------------------------- colours

/// An RGB colour. Kept separate from COLORREF so this module needs no Windows types;
/// `to_colorref` / `from_colorref` convert at the caller's edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    pub fn to_colorref(self) -> u32 {
        self.r as u32 | (self.g as u32) << 8 | (self.b as u32) << 16
    }

    pub fn from_colorref(c: u32) -> Rgb {
        Rgb::new((c & 255) as u8, ((c >> 8) & 255) as u8, ((c >> 16) & 255) as u8)
    }

    /// `#RRGGBB`, `RRGGBB` or `#RGB`; anything else is `None`.
    pub fn parse(v: &str) -> Option<Rgb> {
        let hex = v.trim().strip_prefix('#').unwrap_or(v.trim());
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let d = |i: usize| u8::from_str_radix(&hex[i..i + 1].repeat(2), 16).ok();
            return Some(Rgb::new(d(0)?, d(1)?, d(2)?));
        }
        if hex.len() != 6 {
            return None;
        }
        let n = u32::from_str_radix(hex, 16).ok()?;
        Some(Rgb::new((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Perceived luminance, `0.0..=1.0` (Rec. 601 weights).
    pub fn luminance(self) -> f32 {
        (0.299 * self.r as f32 + 0.587 * self.g as f32 + 0.114 * self.b as f32) / 255.0
    }

    pub fn is_dark(self) -> bool {
        self.luminance() < 0.5
    }

    /// HSV-style saturation, `0.0..=1.0`; greys are near 0.
    pub fn saturation(self) -> f32 {
        let max = self.r.max(self.g).max(self.b) as f32;
        let min = self.r.min(self.g).min(self.b) as f32;
        if max <= 0.0 {
            0.0
        } else {
            (max - min) / max
        }
    }

    /// Scale brightness by `factor` (clamped per channel).
    pub fn scaled(self, factor: f32) -> Rgb {
        let f = |v: u8| (v as f32 * factor).round().clamp(0.0, 255.0) as u8;
        Rgb::new(f(self.r), f(self.g), f(self.b))
    }
}

/// An RGBA colour for glass / frosted surfaces.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgba {
    pub rgb: Rgb,
    pub alpha: u8,
}

/// Linear interpolation between two colours; `t` is clamped to `0.0..=1.0`.
pub fn lerp_rgb(from: Rgb, to: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
    Rgb::new(f(from.r, to.r), f(from.g, to.g), f(from.b, to.b))
}

/// Easing curves for theme / wallpaper transitions. Input and output are `0.0..=1.0`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ease {
    Linear,
    #[default]
    EaseInOut,
    EaseOut,
}

pub fn ease(kind: Ease, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        Ease::Linear => t,
        Ease::EaseInOut => t * t * (3.0 - 2.0 * t),
        Ease::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
    }
}

/// The colour sequence of a transition: `steps + 1` colours from `from` to `to` inclusive.
/// `steps == 0` yields just the destination (an instant switch).
pub fn transition_frames(from: Rgb, to: Rgb, steps: usize, kind: Ease) -> Vec<Rgb> {
    if steps == 0 {
        return vec![to];
    }
    (0..=steps)
        .map(|i| lerp_rgb(from, to, ease(kind, i as f32 / steps as f32)))
        .collect()
}

/// Plain average of sampled wallpaper pixels; `None` for an empty sample.
pub fn average_rgb(pixels: &[Rgb]) -> Option<Rgb> {
    if pixels.is_empty() {
        return None;
    }
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for p in pixels {
        r += p.r as u64;
        g += p.g as u64;
        b += p.b as u64;
    }
    let n = pixels.len() as u64;
    Some(Rgb::new((r / n) as u8, (g / n) as u8, (b / n) as u8))
}

/// Accent colour from wallpaper pixels by quantisation: pixels are bucketed by their top
/// `bits` per channel, near-grey and near-black/white pixels are skipped (they make muddy
/// accents), and the average of the fullest bucket wins. Ties break toward the more
/// saturated bucket, then the lower bucket index, so the result is deterministic.
/// Falls back to the plain average when every pixel was skipped.
pub fn accent_from_pixels(pixels: &[Rgb], bits: u32) -> Option<Rgb> {
    if pixels.is_empty() {
        return None;
    }
    let bits = bits.clamp(1, 5);
    let shift = 8 - bits;
    let side = 1usize << bits;
    let mut counts = vec![0u32; side * side * side];
    let mut sums = vec![(0u64, 0u64, 0u64); side * side * side];
    for p in pixels {
        if p.saturation() < 0.15 || p.luminance() < 0.05 || p.luminance() > 0.95 {
            continue;
        }
        let idx = ((p.r >> shift) as usize * side + (p.g >> shift) as usize) * side
            + (p.b >> shift) as usize;
        counts[idx] += 1;
        sums[idx].0 += p.r as u64;
        sums[idx].1 += p.g as u64;
        sums[idx].2 += p.b as u64;
    }
    let mut best: Option<(usize, Rgb)> = None;
    for (idx, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let avg = Rgb::new(
            (sums[idx].0 / count as u64) as u8,
            (sums[idx].1 / count as u64) as u8,
            (sums[idx].2 / count as u64) as u8,
        );
        let better = match best {
            None => true,
            Some((bi, bc)) => {
                count > counts[bi]
                    || (count == counts[bi] && avg.saturation() > bc.saturation())
            }
        };
        if better {
            best = Some((idx, avg));
        }
    }
    match best {
        Some((_, c)) => Some(c),
        None => average_rgb(pixels),
    }
}

/// Make an accent readable on a background: darken it on light surfaces, lighten it on dark
/// ones, until the luminance gap is at least `min_gap` (or the scale runs out).
pub fn readable_accent(accent: Rgb, background: Rgb, min_gap: f32) -> Rgb {
    let mut c = accent;
    for _ in 0..24 {
        if (c.luminance() - background.luminance()).abs() >= min_gap {
            break;
        }
        let next = if background.is_dark() { c.scaled(1.12) } else { c.scaled(0.88) };
        c = if next == c {
            // Scaling cannot move pure black/white; step toward the readable extreme.
            let extreme = if background.is_dark() { Rgb::new(255, 255, 255) } else { Rgb::new(0, 0, 0) };
            lerp_rgb(c, extreme, 0.25)
        } else {
            next
        };
    }
    c
}

/// Glass tint derived from an accent: the accent pulled toward the surface colour, with an
/// alpha from `opacity_pct` (clamped 5..=100 so a glass panel never vanishes entirely).
pub fn glass_color(accent: Rgb, surface: Rgb, opacity_pct: u8) -> Rgba {
    let pct = opacity_pct.clamp(5, 100);
    Rgba {
        rgb: lerp_rgb(surface, accent, 0.35),
        alpha: (pct as u32 * 255 / 100) as u8,
    }
}

// ---------------------------------------------------------------- geometry

/// An axis-aligned rectangle in pixels (screen or window coordinates).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    /// Shrink/grow by `margin` on every side (positive margin insets).
    pub fn inset(self, margin: i32) -> Rect {
        Rect::new(
            self.x + margin,
            self.y + margin,
            (self.w - 2 * margin).max(0),
            (self.h - 2 * margin).max(0),
        )
    }

    /// Clamp this rectangle fully inside `bounds`, keeping at least `min_w` x `min_h`
    /// (or the bounds size when that is smaller).
    pub fn clamped_inside(self, bounds: Rect, min_w: i32, min_h: i32) -> Rect {
        let w = self.w.clamp(min_w.min(bounds.w.max(0)), bounds.w.max(0));
        let h = self.h.clamp(min_h.min(bounds.h.max(0)), bounds.h.max(0));
        let x = self.x.clamp(bounds.x, (bounds.x + bounds.w - w).max(bounds.x));
        let y = self.y.clamp(bounds.y, (bounds.y + bounds.h - h).max(bounds.y));
        Rect::new(x, y, w, h)
    }
}

// ---------------------------------------------------------------- mood profiles

/// The four mood profiles. Names are the user's words (Kerja/Game/Santai/Malam); parsing
/// also accepts the English spellings so a shared theme package still loads.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum MoodProfile {
    #[default]
    Kerja,
    Game,
    Santai,
    Malam,
}

impl MoodProfile {
    pub const ALL: [MoodProfile; 4] = [
        MoodProfile::Kerja,
        MoodProfile::Game,
        MoodProfile::Santai,
        MoodProfile::Malam,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MoodProfile::Kerja => "kerja",
            MoodProfile::Game => "game",
            MoodProfile::Santai => "santai",
            MoodProfile::Malam => "malam",
        }
    }

    pub fn parse(v: &str) -> Option<MoodProfile> {
        match v.trim().to_ascii_lowercase().as_str() {
            "kerja" | "work" => Some(MoodProfile::Kerja),
            "game" | "gaming" => Some(MoodProfile::Game),
            "santai" | "relax" | "chill" => Some(MoodProfile::Santai),
            "malam" | "night" => Some(MoodProfile::Malam),
            _ => None,
        }
    }
}

/// What a mood profile asks the desktop to look like. A preset is only a starting point;
/// the user's own config values always win over it (see `PersonalConfig::effective_preset`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ProfilePreset {
    pub dark: bool,
    pub accent: Rgb,
    /// Tag matched against playlist / wallpaper names.
    pub wallpaper_tag: &'static str,
    pub taskbar_opacity_pct: u8,
    /// Warm-night colour temperature; `None` leaves the display alone.
    pub night_warm_k: Option<u32>,
    pub notifications: bool,
    pub widgets: bool,
    pub icon_set: &'static str,
    pub sound_pack: &'static str,
    pub cursor_pack: &'static str,
}

pub fn profile_preset(profile: MoodProfile) -> ProfilePreset {
    match profile {
        MoodProfile::Kerja => ProfilePreset {
            dark: false,
            accent: Rgb::new(0x2B, 0x6C, 0xB0),
            wallpaper_tag: "kerja",
            taskbar_opacity_pct: 92,
            night_warm_k: None,
            notifications: true,
            widgets: true,
            icon_set: "kerja",
            sound_pack: "kerja",
            cursor_pack: "kerja",
        },
        MoodProfile::Game => ProfilePreset {
            dark: true,
            accent: Rgb::new(0x7C, 0x3A, 0xED),
            wallpaper_tag: "game",
            taskbar_opacity_pct: 70,
            night_warm_k: None,
            notifications: false,
            widgets: false,
            icon_set: "game",
            sound_pack: "game",
            cursor_pack: "game",
        },
        MoodProfile::Santai => ProfilePreset {
            dark: false,
            accent: Rgb::new(0x2F, 0x9E, 0x6E),
            wallpaper_tag: "santai",
            taskbar_opacity_pct: 80,
            night_warm_k: Some(4500),
            notifications: true,
            widgets: true,
            icon_set: "santai",
            sound_pack: "santai",
            cursor_pack: "santai",
        },
        MoodProfile::Malam => ProfilePreset {
            dark: true,
            accent: Rgb::new(0xE0, 0x8A, 0x3C),
            wallpaper_tag: "malam",
            taskbar_opacity_pct: 85,
            night_warm_k: Some(2700),
            notifications: false,
            widgets: false,
            icon_set: "malam",
            sound_pack: "malam",
            cursor_pack: "malam",
        },
    }
}

// ---------------------------------------------------------------- scheduled theme

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DayPhase {
    Pagi,
    Siang,
    Sore,
    Malam,
}

pub fn day_phase(minute: u32) -> DayPhase {
    match wrap_minute(minute) {
        240..=659 => DayPhase::Pagi,   // 04:00-10:59
        660..=899 => DayPhase::Siang,  // 11:00-14:59
        900..=1079 => DayPhase::Sore,  // 15:00-17:59
        _ => DayPhase::Malam,
    }
}

/// Light/dark by the clock. When `sunset_minute` is set it replaces `dark_from` (the caller
/// supplies today's sunset; this module does no astronomy).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThemeSchedule {
    pub light_from: u32,
    pub dark_from: u32,
    pub sunset_minute: Option<u32>,
}

impl Default for ThemeSchedule {
    fn default() -> ThemeSchedule {
        ThemeSchedule { light_from: 6 * 60, dark_from: 18 * 60, sunset_minute: None }
    }
}

impl ThemeSchedule {
    pub fn dark_at(self, minute: u32) -> bool {
        let dark_from = self.sunset_minute.unwrap_or(self.dark_from);
        minute_in_window(minute, dark_from, self.light_from)
    }

    /// Minutes until the next light/dark flip, for arming one timer instead of polling.
    pub fn minutes_until_flip(self, minute: u32) -> u32 {
        let dark_from = wrap_minute(self.sunset_minute.unwrap_or(self.dark_from));
        let light_from = wrap_minute(self.light_from);
        let m = wrap_minute(minute);
        let next = if self.dark_at(m) { light_from } else { dark_from };
        let d = (next + MINUTES_PER_DAY - m) % MINUTES_PER_DAY;
        if d == 0 { MINUTES_PER_DAY } else { d }
    }
}

// ---------------------------------------------------------------- focus / game mode

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ShellMode {
    #[default]
    Normal,
    Focus,
    Game,
}

/// What the shell should quiet down in each mode. Game wins over focus: a fullscreen game
/// during a focus session still gets the full game treatment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ModeDecision {
    pub mode: ShellMode,
    pub hide_notifications: bool,
    pub dim_desktop: bool,
    pub pause_wallpaper: bool,
    pub hide_widgets: bool,
}

pub fn mode_decision(
    focus_enabled: bool,
    focus_active: bool,
    game_enabled: bool,
    foreground_is_game: bool,
    foreground_fullscreen: bool,
) -> ModeDecision {
    if game_enabled && foreground_is_game && foreground_fullscreen {
        return ModeDecision {
            mode: ShellMode::Game,
            hide_notifications: true,
            dim_desktop: false,
            pause_wallpaper: true,
            hide_widgets: true,
        };
    }
    if focus_enabled && focus_active {
        return ModeDecision {
            mode: ShellMode::Focus,
            hide_notifications: true,
            dim_desktop: true,
            pause_wallpaper: true,
            hide_widgets: true,
        };
    }
    ModeDecision {
        mode: ShellMode::Normal,
        hide_notifications: false,
        dim_desktop: false,
        pause_wallpaper: false,
        hide_widgets: false,
    }
}

/// Remaining focus time in minutes; 0 when the session is over (handles midnight wrap).
pub fn focus_remaining(start_minute: u32, length_minutes: u32, now_minute: u32) -> u32 {
    let elapsed = (wrap_minute(now_minute) + MINUTES_PER_DAY - wrap_minute(start_minute))
        % MINUTES_PER_DAY;
    length_minutes.saturating_sub(elapsed)
}

// ---------------------------------------------------------------- wallpaper playlist

/// One playlist entry. Empty `moods` / `app` and a full-day window mean "always eligible";
/// the more specific an entry is, the earlier it wins (app > mood > schedule > plain).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PlaylistItem {
    pub path: String,
    pub moods: Vec<MoodProfile>,
    pub from_minute: u32,
    pub to_minute: u32,
    pub app: String,
}

impl PlaylistItem {
    fn score(&self, minute: u32, mood: Option<MoodProfile>, foreground_app: &str) -> Option<u32> {
        if !minute_in_window(minute, self.from_minute, self.to_minute) {
            return None;
        }
        let mut score = 0;
        if self.from_minute != self.to_minute {
            score += 1;
        }
        if !self.moods.is_empty() {
            match mood {
                Some(m) if self.moods.contains(&m) => score += 2,
                _ => return None,
            }
        }
        if !self.app.is_empty() {
            if self.app.eq_ignore_ascii_case(foreground_app.trim()) {
                score += 4;
            } else {
                return None;
            }
        }
        Some(score)
    }
}

/// Pick the wallpaper for this moment. Among equally specific eligible entries the choice
/// rotates deterministically with `rotation` (e.g. day number or a change counter), so the
/// same inputs always give the same wallpaper and consecutive rotations move on.
pub fn pick_playlist_item<'a>(
    items: &'a [PlaylistItem],
    minute: u32,
    mood: Option<MoodProfile>,
    foreground_app: &str,
    rotation: u64,
) -> Option<&'a PlaylistItem> {
    let mut best_score: Option<u32> = None;
    let mut best: Vec<&PlaylistItem> = Vec::new();
    for item in items {
        if let Some(score) = item.score(minute, mood, foreground_app) {
            match best_score {
                Some(b) if score < b => {}
                Some(b) if score == b => best.push(item),
                _ => {
                    best_score = Some(score);
                    best.clear();
                    best.push(item);
                }
            }
        }
    }
    if best.is_empty() {
        None
    } else {
        Some(best[(rotation % best.len() as u64) as usize])
    }
}

// ---------------------------------------------------------------- desktops & windows

/// A virtual desktop bound to an activity ("kerja" -> desktop 1, "game" -> desktop 2 ...).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ActivityDesktop {
    pub activity: String,
    pub desktop_index: usize,
    pub profile: Option<MoodProfile>,
}

/// The desktop for an activity, or `fallback` when the activity has no binding.
pub fn desktop_for_activity(bindings: &[ActivityDesktop], activity: &str, fallback: usize) -> usize {
    for b in bindings {
        if b.activity.eq_ignore_ascii_case(activity.trim()) {
            return b.desktop_index;
        }
    }
    fallback
}

/// A remembered window rectangle, per profile and per monitor, so switching profile or
/// docking to another screen restores the layout that belongs there.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowPlacement {
    pub profile: MoodProfile,
    pub monitor_id: String,
    pub app: String,
    pub rect: Rect,
    pub maximized: bool,
}

/// Insert or replace the placement for the same (profile, monitor, app).
pub fn upsert_placement(list: &mut Vec<WindowPlacement>, placement: WindowPlacement) {
    for existing in list.iter_mut() {
        if existing.profile == placement.profile
            && existing.monitor_id == placement.monitor_id
            && existing.app.eq_ignore_ascii_case(&placement.app)
        {
            *existing = placement;
            return;
        }
    }
    list.push(placement);
}

/// The placement to restore, clamped inside the monitor's work area. A placement saved on
/// another monitor is still used (clamped) when nothing matches this monitor exactly.
pub fn placement_for(
    list: &[WindowPlacement],
    profile: MoodProfile,
    monitor_id: &str,
    app: &str,
    work_area: Rect,
) -> Option<WindowPlacement> {
    let mut fallback: Option<&WindowPlacement> = None;
    for p in list {
        if p.profile == profile && p.app.eq_ignore_ascii_case(app) {
            if p.monitor_id == monitor_id {
                let mut out = p.clone();
                out.rect = out.rect.clamped_inside(work_area, 200, 120);
                return Some(out);
            }
            if fallback.is_none() {
                fallback = Some(p);
            }
        }
    }
    fallback.map(|p| {
        let mut out = p.clone();
        out.rect = out.rect.clamped_inside(work_area, 200, 120);
        out
    })
}

// ---------------------------------------------------------------- automatic rules

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RuleTrigger {
    Time { from_minute: u32, to_minute: u32 },
    AppForeground(String),
    BatteryBelow(u8),
    BatteryAbove(u8),
    Charging(bool),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RuleAction {
    SetProfile(MoodProfile),
    SetDark(bool),
    SetFocus(bool),
    SetNightWarm(Option<u32>),
    SetWallpaperTag(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AutoRule {
    pub trigger: RuleTrigger,
    pub action: RuleAction,
}

/// The live facts rules are evaluated against.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RuleContext<'a> {
    pub minute: u32,
    pub foreground_app: &'a str,
    pub battery_pct: Option<u8>,
    pub charging: bool,
}

fn trigger_matches(trigger: &RuleTrigger, ctx: &RuleContext) -> bool {
    match trigger {
        RuleTrigger::Time { from_minute, to_minute } => {
            minute_in_window(ctx.minute, *from_minute, *to_minute)
        }
        RuleTrigger::AppForeground(app) => app.eq_ignore_ascii_case(ctx.foreground_app.trim()),
        RuleTrigger::BatteryBelow(pct) => match ctx.battery_pct {
            Some(b) => b < *pct,
            None => false,
        },
        RuleTrigger::BatteryAbove(pct) => match ctx.battery_pct {
            Some(b) => b > *pct,
            None => false,
        },
        RuleTrigger::Charging(want) => ctx.charging == *want,
    }
}

/// Actions of every matching rule, in rule order, duplicates removed. Later rules do not
/// override earlier ones here; the caller applies them in order, so put specific rules last.
pub fn evaluate_rules(rules: &[AutoRule], ctx: &RuleContext) -> Vec<RuleAction> {
    let mut out: Vec<RuleAction> = Vec::new();
    for rule in rules {
        if trigger_matches(&rule.trigger, ctx) && !out.contains(&rule.action) {
            out.push(rule.action.clone());
        }
    }
    out
}

// ---------------------------------------------------------------- greeting & welcome

/// "Selamat pagi, Rhdevs" style greeting for the minute of day. An empty name is dropped
/// cleanly instead of leaving a dangling comma.
pub fn greeting(minute: u32, name: &str) -> String {
    let word = match day_phase(minute) {
        DayPhase::Pagi => "Selamat pagi",
        DayPhase::Siang => "Selamat siang",
        DayPhase::Sore => "Selamat sore",
        DayPhase::Malam => "Selamat malam",
    };
    let name = name.trim();
    if name.is_empty() {
        word.to_string()
    } else {
        format!("{word}, {name}")
    }
}

/// Lines for the personal welcome screen: greeting first, then only the facts that exist
/// (agenda count, weather label, active profile), never invented numbers.
pub fn welcome_lines(
    minute: u32,
    name: &str,
    agenda_today: usize,
    weather_label: &str,
    profile: Option<MoodProfile>,
) -> Vec<String> {
    let mut lines = vec![greeting(minute, name)];
    if agenda_today > 0 {
        lines.push(format!("{agenda_today} agenda hari ini"));
    }
    let weather_label = weather_label.trim();
    if !weather_label.is_empty() {
        lines.push(format!("Cuaca: {weather_label}"));
    }
    if let Some(p) = profile {
        lines.push(format!("Profil: {}", p.as_str()));
    }
    lines
}

// ---------------------------------------------------------------- clock, calendar, countdown

/// Hand angles in degrees clockwise from 12, for an artistic clock face.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ClockAngles {
    pub hour: f32,
    pub minute: f32,
    pub second: f32,
}

pub fn clock_angles(hour: u32, minute: u32, second: u32) -> ClockAngles {
    let s = (second % 60) as f32;
    let m = (minute % 60) as f32 + s / 60.0;
    let h = (hour % 12) as f32 + m / 60.0;
    ClockAngles { hour: h * 30.0, minute: m * 6.0, second: s * 6.0 }
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm); exact for any year
/// the caller will realistically show, negative before the epoch.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year as i64 - 1 } else { year as i64 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month as i64 - 3 } else { month as i64 + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Weekday, 0 = Monday .. 6 = Sunday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 was a Thursday (= 3 with Monday = 0).
    (days_from_civil(year, month, day) + 3).rem_euclid(7) as u32
}

pub fn day_of_year(year: i32, month: u32, day: u32) -> u32 {
    (days_from_civil(year, month, day) - days_from_civil(year, 1, 1) + 1) as u32
}

/// A Monday-first month grid: 35 or 42 cells, `None` padding outside the month.
pub fn month_grid(year: i32, month: u32) -> Vec<Option<u32>> {
    let days = days_in_month(year, month);
    if days == 0 {
        return Vec::new();
    }
    let lead = weekday(year, month, 1) as usize;
    let cells = if lead + days as usize > 35 { 42 } else { 35 };
    let mut grid = vec![None; cells];
    for d in 1..=days {
        grid[lead + (d - 1) as usize] = Some(d);
    }
    grid
}

/// A date-time the caller supplies (local time parts; no timezone maths here).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DateTimeParts {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub minute_of_day: u32,
    pub second: u32,
}

impl DateTimeParts {
    fn epoch_seconds(self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86400
            + wrap_minute(self.minute_of_day) as i64 * 60
            + (self.second % 60) as i64
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Countdown {
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    /// True once the target has been reached or passed (all fields are then 0).
    pub passed: bool,
}

pub fn countdown_between(now: DateTimeParts, target: DateTimeParts) -> Countdown {
    let diff = target.epoch_seconds() - now.epoch_seconds();
    if diff <= 0 {
        return Countdown { passed: true, ..Countdown::default() };
    }
    Countdown {
        days: diff / 86400,
        hours: diff % 86400 / 3600,
        minutes: diff % 3600 / 60,
        seconds: diff % 60,
        passed: false,
    }
}

// ---------------------------------------------------------------- weather wallpaper

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WeatherKind {
    #[default]
    Unknown,
    Cerah,
    Berawan,
    Kabut,
    Gerimis,
    Hujan,
    HujanLebat,
    Salju,
    BadaiPetir,
}

/// WMO weather interpretation codes (what Open-Meteo and friends return).
pub fn weather_from_code(code: i32) -> WeatherKind {
    match code {
        0 => WeatherKind::Cerah,
        1..=3 => WeatherKind::Berawan,
        45 | 48 => WeatherKind::Kabut,
        51 | 53 | 55 | 56 | 57 => WeatherKind::Gerimis,
        61 | 63 | 66 | 80 | 81 => WeatherKind::Hujan,
        65 | 67 | 82 => WeatherKind::HujanLebat,
        71 | 73 | 75 | 77 | 85 | 86 => WeatherKind::Salju,
        95 | 96 | 99 => WeatherKind::BadaiPetir,
        _ => WeatherKind::Unknown,
    }
}

/// The tag a wallpaper file name should contain for this weather, e.g. `hujan-malam`.
pub fn weather_wallpaper_tag(kind: WeatherKind, minute: u32) -> &'static str {
    let night = day_phase(minute) == DayPhase::Malam;
    match (kind, night) {
        (WeatherKind::Cerah, false) => "cerah",
        (WeatherKind::Cerah, true) => "cerah-malam",
        (WeatherKind::Berawan, false) => "berawan",
        (WeatherKind::Berawan, true) => "berawan-malam",
        (WeatherKind::Kabut, _) => "kabut",
        (WeatherKind::Gerimis, _) => "gerimis",
        (WeatherKind::Hujan, false) => "hujan",
        (WeatherKind::Hujan, true) => "hujan-malam",
        (WeatherKind::HujanLebat, _) => "hujan-lebat",
        (WeatherKind::Salju, _) => "salju",
        (WeatherKind::BadaiPetir, _) => "badai",
        (WeatherKind::Unknown, _) => "",
    }
}

/// First candidate whose name contains the weather tag (case-insensitive); `None` when the
/// weather is unknown or nothing matches, so the caller keeps the current wallpaper.
pub fn pick_weather_wallpaper(
    candidates: &[String],
    code: i32,
    minute: u32,
) -> Option<&String> {
    let tag = weather_wallpaper_tag(weather_from_code(code), minute);
    if tag.is_empty() {
        return None;
    }
    candidates.iter().find(|c| c.to_ascii_lowercase().contains(tag))
}

// ---------------------------------------------------------------- warm night mode

/// RGB gains for a colour temperature (1000K candle .. 6500K daylight), normalised so the
/// strongest channel is 1.0. A smooth approximation, good enough for a night tint.
pub fn kelvin_gains(kelvin: u32) -> (f32, f32, f32) {
    let k = kelvin.clamp(1000, 6500) as f32;
    let t = (k - 1000.0) / 5500.0; // 0 = candle, 1 = daylight
    let r = 1.0;
    let g = 0.45 + 0.55 * t.powf(0.7);
    let b = 0.08 + 0.92 * t * t;
    (r, g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

pub fn apply_warm(color: Rgb, kelvin: u32) -> Rgb {
    let (gr, gg, gb) = kelvin_gains(kelvin);
    Rgb::new(
        (color.r as f32 * gr).round().clamp(0.0, 255.0) as u8,
        (color.g as f32 * gg).round().clamp(0.0, 255.0) as u8,
        (color.b as f32 * gb).round().clamp(0.0, 255.0) as u8,
    )
}

/// How warm the night mode should be right now: full strength deep in the night window,
/// fading in/out over `fade_minutes` at both edges, 0 outside. Returns the temperature to
/// use, or `None` when no tint applies.
pub fn night_warm_at(
    minute: u32,
    from_minute: u32,
    to_minute: u32,
    fade_minutes: u32,
    target_kelvin: u32,
) -> Option<u32> {
    if !minute_in_window(minute, from_minute, to_minute) {
        return None;
    }
    let fade = fade_minutes.max(1);
    let since_start = (wrap_minute(minute) + MINUTES_PER_DAY - wrap_minute(from_minute))
        % MINUTES_PER_DAY;
    let until_end = (wrap_minute(to_minute) + MINUTES_PER_DAY - wrap_minute(minute))
        % MINUTES_PER_DAY;
    let edge = since_start.min(until_end).min(fade) as f32 / fade as f32;
    let target = target_kelvin.clamp(1000, 6500) as f32;
    Some((6500.0 + (target - 6500.0) * edge).round() as u32)
}

// ---------------------------------------------------------------- warning cards

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WarningKind {
    BatteryLow,
    StorageLow,
    UpdateAvailable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WarningCard {
    pub kind: WarningKind,
    pub severity: Severity,
    pub title: String,
    pub message: String,
}

/// Thresholds for warning cards; a card only appears past its threshold, so a healthy
/// machine shows none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WarningThresholds {
    pub battery_warn_pct: u8,
    pub battery_critical_pct: u8,
    pub storage_free_warn_pct: u8,
}

impl Default for WarningThresholds {
    fn default() -> WarningThresholds {
        WarningThresholds { battery_warn_pct: 20, battery_critical_pct: 10, storage_free_warn_pct: 10 }
    }
}

pub fn warning_cards(
    thresholds: WarningThresholds,
    battery_pct: Option<u8>,
    charging: bool,
    storage_free_pct: Option<u8>,
    update_available: bool,
) -> Vec<WarningCard> {
    let mut cards = Vec::new();
    if let Some(b) = battery_pct {
        if !charging && b <= thresholds.battery_warn_pct {
            let severity = if b <= thresholds.battery_critical_pct {
                Severity::Critical
            } else {
                Severity::Warning
            };
            cards.push(WarningCard {
                kind: WarningKind::BatteryLow,
                severity,
                title: "Baterai rendah".to_string(),
                message: format!("Sisa baterai {b}%. Sambungkan pengisi daya."),
            });
        }
    }
    if let Some(free) = storage_free_pct {
        if free <= thresholds.storage_free_warn_pct {
            cards.push(WarningCard {
                kind: WarningKind::StorageLow,
                severity: if free <= 3 { Severity::Critical } else { Severity::Warning },
                title: "Penyimpanan hampir penuh".to_string(),
                message: format!("Ruang bebas tinggal {free}%."),
            });
        }
    }
    if update_available {
        cards.push(WarningCard {
            kind: WarningKind::UpdateAvailable,
            severity: Severity::Info,
            title: "Pembaruan tersedia".to_string(),
            message: "Versi baru siap dipasang.".to_string(),
        });
    }
    cards
}

// ---------------------------------------------------------------- interactive corner

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CornerKind {
    #[default]
    Off,
    Tanaman,
    Akuarium,
    Bintang,
}

impl CornerKind {
    pub fn parse(v: &str) -> Option<CornerKind> {
        match v.trim().to_ascii_lowercase().as_str() {
            "off" | "mati" => Some(CornerKind::Off),
            "tanaman" | "plant" => Some(CornerKind::Tanaman),
            "akuarium" | "aquarium" => Some(CornerKind::Akuarium),
            "bintang" | "stars" => Some(CornerKind::Bintang),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CornerKind::Off => "off",
            CornerKind::Tanaman => "tanaman",
            CornerKind::Akuarium => "akuarium",
            CornerKind::Bintang => "bintang",
        }
    }
}

/// Small deterministic PRNG (xorshift64*) so stars/fish are stable for a given seed
/// without any dependency or stored state.
fn rng_next(state: &mut u64) -> u64 {
    let mut x = if *state == 0 { 0x9E37_79B9_7F4A_7C15 } else { *state };
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn date_seed(year: i32, month: u32, day: u32) -> u64 {
    (days_from_civil(year, month, day) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
}

/// Plant growth stage 0 (seed) .. 5 (full) from days cared for; a missed-watering streak
/// (`dry_days`) knocks it back one stage per 3 dry days, never below 0.
pub fn plant_stage(age_days: u32, dry_days: u32) -> u32 {
    let grown: u32 = match age_days {
        0..=1 => 0,
        2..=4 => 1,
        5..=9 => 2,
        10..=19 => 3,
        20..=39 => 4,
        _ => 5,
    };
    grown.saturating_sub(dry_days / 3)
}

/// Plant height as a fraction of its corner box, for drawing.
pub fn plant_height_frac(stage: u32) -> f32 {
    (stage.min(5) as f32 + 1.0) / 6.0
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fish {
    /// Position inside the aquarium box, 0.0..=1.0.
    pub x_frac: f32,
    pub y_frac: f32,
    pub facing_right: bool,
    pub hue_seed: u64,
}

/// Fish positions at `tick` (any monotonic counter, e.g. seconds). Each fish swims back
/// and forth at its own speed/depth; the same tick always gives the same scene.
pub fn aquarium_fish(count: usize, tick: u64) -> Vec<Fish> {
    let mut state = 0xA24B_AED4_963E_E407u64;
    let mut fish = Vec::with_capacity(count);
    for _ in 0..count {
        let speed = 1 + rng_next(&mut state) % 3; // crossings per 600 ticks, roughly
        let phase = (rng_next(&mut state) % 600) as f32 / 600.0;
        let depth = 0.15 + (rng_next(&mut state) % 70) as f32 / 100.0;
        let hue_seed = rng_next(&mut state);
        let cycle = (phase + tick as f32 * speed as f32 / 600.0) % 2.0;
        let (x, right) = if cycle < 1.0 { (cycle, true) } else { (2.0 - cycle, false) };
        fish.push(Fish { x_frac: x, y_frac: depth, facing_right: right, hue_seed });
    }
    fish
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Star {
    pub x_frac: f32,
    pub y_frac: f32,
    /// 0.0..=1.0, for size/alpha.
    pub brightness: f32,
}

/// Tonight's stars: the same date always yields the same sky, a new date a new one.
pub fn stars_for_date(year: i32, month: u32, day: u32, count: usize) -> Vec<Star> {
    let mut state = date_seed(year, month, day);
    (0..count)
        .map(|_| Star {
            x_frac: (rng_next(&mut state) % 10_000) as f32 / 10_000.0,
            y_frac: (rng_next(&mut state) % 10_000) as f32 / 10_000.0,
            brightness: 0.25 + (rng_next(&mut state) % 750) as f32 / 1000.0,
        })
        .collect()
}

// ---------------------------------------------------------------- memory photos

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PhotoMemory {
    pub path: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// "On this day" photo: an exact month/day match from an earlier year wins (oldest first);
/// otherwise a deterministic pick by day-of-year so the photo still rotates daily.
pub fn pick_memory_photo(
    photos: &[PhotoMemory],
    year: i32,
    month: u32,
    day: u32,
) -> Option<&PhotoMemory> {
    if photos.is_empty() {
        return None;
    }
    let mut exact: Vec<&PhotoMemory> = photos
        .iter()
        .filter(|p| p.month == month && p.day == day && p.year < year)
        .collect();
    exact.sort_by_key(|p| p.year);
    if let Some(p) = exact.first() {
        return Some(p);
    }
    let idx = (day_of_year(year, month, day) as usize) % photos.len();
    Some(&photos[idx])
}

// ---------------------------------------------------------------- scratch board

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stroke {
    pub points: Vec<(i32, i32)>,
    pub color: Rgb,
    pub width: u8,
}

impl Stroke {
    /// Drop points closer than `min_distance` to the last kept one (mouse-move thinning);
    /// the final point is always kept so the stroke ends where the pen lifted.
    pub fn simplified(&self, min_distance: i32) -> Stroke {
        if self.points.len() <= 2 || min_distance <= 0 {
            return self.clone();
        }
        let min_sq = min_distance as i64 * min_distance as i64;
        let mut kept: Vec<(i32, i32)> = Vec::new();
        for &p in &self.points {
            match kept.last() {
                None => kept.push(p),
                Some(&(lx, ly)) => {
                    let dx = (p.0 - lx) as i64;
                    let dy = (p.1 - ly) as i64;
                    if dx * dx + dy * dy >= min_sq {
                        kept.push(p);
                    }
                }
            }
        }
        if let Some(&last) = self.points.last() {
            if kept.last() != Some(&last) {
                kept.push(last);
            }
        }
        Stroke { points: kept, color: self.color, width: self.width }
    }

    pub fn bounds(&self) -> Option<Rect> {
        let &(x0, y0) = self.points.first()?;
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (x0, y0, x0, y0);
        for &(x, y) in &self.points {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        Some(Rect::new(min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
    }
}

/// The scratch-board model: strokes with undo. Serialises to one line per stroke so it can
/// live in the same text-config world as everything else.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ScratchBoard {
    pub strokes: Vec<Stroke>,
}

impl ScratchBoard {
    pub fn add(&mut self, stroke: Stroke) {
        if stroke.points.len() >= 2 {
            self.strokes.push(stroke);
        }
    }

    pub fn undo(&mut self) -> Option<Stroke> {
        self.strokes.pop()
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for s in &self.strokes {
            out.push_str(&format!("{} {} ", s.color.to_hex(), s.width));
            let pts: Vec<String> = s.points.iter().map(|(x, y)| format!("{x},{y}")).collect();
            out.push_str(&pts.join(";"));
            out.push('\n');
        }
        out
    }

    /// Tolerant: a malformed line is skipped, never fatal.
    pub fn from_text(text: &str) -> ScratchBoard {
        let mut board = ScratchBoard::default();
        for line in text.lines() {
            let mut parts = line.splitn(3, ' ');
            let color = match parts.next().and_then(Rgb::parse) {
                Some(c) => c,
                None => continue,
            };
            let width: u8 = match parts.next().and_then(|w| w.parse().ok()) {
                Some(w) => w,
                None => continue,
            };
            let points: Vec<(i32, i32)> = match parts.next() {
                Some(rest) => rest
                    .split(';')
                    .filter_map(|p| {
                        let (x, y) = p.split_once(',')?;
                        Some((x.parse().ok()?, y.parse().ok()?))
                    })
                    .collect(),
                None => Vec::new(),
            };
            board.add(Stroke { points, color, width: width.clamp(1, 64) });
        }
        board
    }
}

// ---------------------------------------------------------------- command launcher

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Command {
    pub name: String,
    pub aliases: Vec<String>,
    /// Opaque action id the caller executes (e.g. `open:settings`).
    pub action: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ParsedCommand {
    pub verb: String,
    pub args: Vec<String>,
}

/// Split typed input into verb + args, honouring double quotes (`buka "file saya.txt"`).
pub fn parse_command(input: &str) -> ParsedCommand {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for c in input.chars() {
        if c == '"' {
            in_quotes = !in_quotes;
            has_token = true;
        } else if c.is_whitespace() && !in_quotes {
            if has_token {
                tokens.push(std::mem::take(&mut cur));
                has_token = false;
            }
        } else {
            cur.push(c);
            has_token = true;
        }
    }
    if has_token {
        tokens.push(cur);
    }
    if tokens.is_empty() {
        return ParsedCommand::default();
    }
    let verb = tokens.remove(0).to_ascii_lowercase();
    ParsedCommand { verb, args: tokens }
}

/// Subsequence (fuzzy) match score: `Some(score)` when every query char appears in order.
/// Earlier and tighter matches score higher; exact/prefix matches score highest.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q: Vec<char> = query.trim().to_ascii_lowercase().chars().collect();
    let c: Vec<char> = candidate.to_ascii_lowercase().chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    if q == c {
        return Some(1000);
    }
    if c.starts_with(&q) {
        return Some(800 - c.len() as i32);
    }
    let mut qi = 0usize;
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    for (i, ch) in c.iter().enumerate() {
        if qi < q.len() && *ch == q[qi] {
            if first.is_none() {
                first = Some(i);
            }
            last = i;
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    let span = last - first.unwrap_or(0) + 1;
    Some(400 - (span - q.len()) as i32 * 4 - first.unwrap_or(0) as i32 * 2)
}

/// Commands matching the query (by name or alias), best first. An empty query lists all
/// commands in their declared order (the launcher's resting state).
pub fn match_commands<'a>(commands: &'a [Command], query: &str) -> Vec<&'a Command> {
    if query.trim().is_empty() {
        return commands.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &Command)> = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        let mut best = fuzzy_score(query, &cmd.name);
        for alias in &cmd.aliases {
            if let Some(s) = fuzzy_score(query, alias) {
                best = Some(best.map_or(s, |b| b.max(s)));
            }
        }
        if let Some(s) = best {
            scored.push((s, i, cmd));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, c)| c).collect()
}

// ---------------------------------------------------------------- edge gestures & hot corners

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// What a hot corner does when the pointer rests in it. `Off` leaves that corner alone;
/// the macOS actions only fire while their own switch is also on, so a corner can be
/// assigned before the feature itself is enabled and stays harmless until then.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HotCornerAction {
    #[default]
    Off,
    Desktop,
    Settings,
    Start,
    MissionControl,
    Launchpad,
    Spotlight,
    StageManager,
}

impl HotCornerAction {
    pub const ALL: [HotCornerAction; 8] = [
        HotCornerAction::Off,
        HotCornerAction::Desktop,
        HotCornerAction::Settings,
        HotCornerAction::Start,
        HotCornerAction::MissionControl,
        HotCornerAction::Launchpad,
        HotCornerAction::Spotlight,
        HotCornerAction::StageManager,
    ];
    pub fn parse(v: &str) -> Option<HotCornerAction> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" => HotCornerAction::Off,
            "desktop" => HotCornerAction::Desktop,
            "settings" => HotCornerAction::Settings,
            "start" => HotCornerAction::Start,
            "mission-control" | "mission" => HotCornerAction::MissionControl,
            "launchpad" => HotCornerAction::Launchpad,
            "spotlight" => HotCornerAction::Spotlight,
            "stage-manager" | "stage" => HotCornerAction::StageManager,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            HotCornerAction::Off => "off",
            HotCornerAction::Desktop => "desktop",
            HotCornerAction::Settings => "settings",
            HotCornerAction::Start => "start",
            HotCornerAction::MissionControl => "mission-control",
            HotCornerAction::Launchpad => "launchpad",
            HotCornerAction::Spotlight => "spotlight",
            HotCornerAction::StageManager => "stage-manager",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Which hot corner (if any) a point is in, given a square `margin` at each corner.
pub fn hot_corner_at(x: i32, y: i32, screen: Rect, margin: i32) -> Option<Corner> {
    if !screen.contains(x, y) || margin <= 0 {
        return None;
    }
    let left = x < screen.x + margin;
    let right = x >= screen.x + screen.w - margin;
    let top = y < screen.y + margin;
    let bottom = y >= screen.y + screen.h - margin;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(Corner::TopLeft),
        (_, true, true, _) => Some(Corner::TopRight),
        (true, _, _, true) => Some(Corner::BottomLeft),
        (_, true, _, true) => Some(Corner::BottomRight),
        _ => None,
    }
}

/// Which edge a point is pressed against (within `margin`), corners excluded by checking
/// the dominant axis distance; used for edge-hover gestures.
pub fn edge_at(x: i32, y: i32, screen: Rect, margin: i32) -> Option<Edge> {
    if !screen.contains(x, y) || margin <= 0 {
        return None;
    }
    let dl = x - screen.x;
    let dr = screen.x + screen.w - 1 - x;
    let dt = y - screen.y;
    let db = screen.y + screen.h - 1 - y;
    let (dist, edge) = [(dl, Edge::Left), (dr, Edge::Right), (dt, Edge::Top), (db, Edge::Bottom)]
        .into_iter()
        .min_by_key(|(d, _)| *d)
        .unwrap();
    if dist < margin {
        Some(edge)
    } else {
        None
    }
}

/// An edge swipe: the pointer started within `margin` of an edge and moved at least
/// `min_travel` inward, mostly perpendicular to that edge. Returns the edge swiped from.
pub fn edge_swipe(
    start: (i32, i32),
    end: (i32, i32),
    screen: Rect,
    margin: i32,
    min_travel: i32,
) -> Option<Edge> {
    let edge = edge_at(start.0, start.1, screen, margin)?;
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let ok = match edge {
        Edge::Left => dx >= min_travel && dx.abs() >= dy.abs(),
        Edge::Right => -dx >= min_travel && dx.abs() >= dy.abs(),
        Edge::Top => dy >= min_travel && dy.abs() >= dx.abs(),
        Edge::Bottom => -dy >= min_travel && dy.abs() >= dx.abs(),
    };
    if ok {
        Some(edge)
    } else {
        None
    }
}

// ---------------------------------------------------------------- panic button

/// Everything needed to put the desktop back exactly as it was.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DesktopSnapshot {
    pub profile: Option<MoodProfile>,
    pub dark: bool,
    pub wallpaper: String,
    pub open_apps: Vec<String>,
    pub placements: Vec<WindowPlacement>,
    pub desktop_index: usize,
}

/// What the panic button does right now: hide these apps, show a neutral desktop.
/// The snapshot is kept untouched so `panic_restore` can hand it straight back.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PanicState {
    pub snapshot: DesktopSnapshot,
    pub hidden_apps: Vec<String>,
    pub neutral_wallpaper_tag: &'static str,
}

pub fn panic_hide(snapshot: DesktopSnapshot) -> PanicState {
    let hidden_apps = snapshot.open_apps.clone();
    PanicState { snapshot, hidden_apps, neutral_wallpaper_tag: "netral" }
}

/// The snapshot to restore; identical to what was captured (restore is exact, not a guess).
pub fn panic_restore(state: PanicState) -> DesktopSnapshot {
    state.snapshot
}

impl DesktopSnapshot {
    pub fn to_text(&self) -> String {
        let mut out = String::from("winrust-snapshot=1\n");
        if let Some(p) = self.profile {
            out.push_str(&format!("profile={}\n", p.as_str()));
        }
        out.push_str(&format!("dark={}\n", if self.dark { 1 } else { 0 }));
        out.push_str(&format!("wallpaper={}\n", esc(&self.wallpaper)));
        out.push_str(&format!("desktop={}\n", self.desktop_index));
        out.push_str(&format!("apps={}\n", join_list(&self.open_apps)));
        for p in &self.placements {
            out.push_str(&format!(
                "place={}|{}|{}|{}|{}|{}|{}|{}\n",
                p.profile.as_str(),
                esc(&p.monitor_id),
                esc(&p.app),
                p.rect.x,
                p.rect.y,
                p.rect.w,
                p.rect.h,
                if p.maximized { 1 } else { 0 }
            ));
        }
        out
    }

    pub fn from_text(text: &str) -> DesktopSnapshot {
        let mut snap = DesktopSnapshot::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = match line.split_once('=') {
                Some(kv) => kv,
                None => continue,
            };
            match key.trim() {
                "profile" => snap.profile = MoodProfile::parse(value),
                "dark" => snap.dark = parse_bool(value).unwrap_or(false),
                "wallpaper" => snap.wallpaper = unesc(value.trim()),
                "desktop" => snap.desktop_index = value.trim().parse().unwrap_or(0),
                "apps" => snap.open_apps = split_list(value),
                "place" => {
                    let f = split_escaped(value, '|', 0);
                    if f.len() == 8 {
                        if let Some(profile) = MoodProfile::parse(&f[0]) {
                            let n = |i: usize| f[i].trim().parse::<i32>().unwrap_or(0);
                            snap.placements.push(WindowPlacement {
                                profile,
                                monitor_id: unesc(&f[1]),
                                app: unesc(&f[2]),
                                rect: Rect::new(n(3), n(4), n(5), n(6)),
                                maximized: parse_bool(&f[7]).unwrap_or(false),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        snap
    }
}

// ---------------------------------------------------------------- icons per profile

/// Icon choices for one profile: a named set plus per-app overrides.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProfileIcons {
    pub profile: MoodProfile,
    pub set_name: String,
    pub overrides: Vec<(String, String)>,
}

/// The icon id for an app under a profile: per-app override first, then `<set>/<app>`,
/// then the plain app id when the profile has no set.
pub fn icon_for(sets: &[ProfileIcons], profile: MoodProfile, app: &str) -> String {
    for set in sets {
        if set.profile == profile {
            for (a, icon) in &set.overrides {
                if a.eq_ignore_ascii_case(app) {
                    return icon.clone();
                }
            }
            if !set.set_name.trim().is_empty() {
                return format!("{}/{}", set.set_name.trim(), app);
            }
        }
    }
    app.to_string()
}

// ---------------------------------------------------------------- app heat-map

/// One raw usage sample: `minutes` spent in `app` during `hour` (0..24).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UsageSample {
    pub app: String,
    pub hour: u32,
    pub minutes: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct HeatCell {
    pub app: String,
    pub hour: u32,
    pub minutes: u32,
    /// 0.0..=1.0 relative to the busiest cell, for colour intensity.
    pub intensity: f32,
}

/// Aggregate samples into per-app-per-hour cells, busiest first.
pub fn heatmap(samples: &[UsageSample]) -> Vec<HeatCell> {
    let mut cells: Vec<(String, u32, u32)> = Vec::new();
    for s in samples {
        let hour = s.hour % 24;
        let mut found = false;
        for cell in cells.iter_mut() {
            if cell.0.eq_ignore_ascii_case(&s.app) && cell.1 == hour {
                cell.2 += s.minutes;
                found = true;
                break;
            }
        }
        if !found {
            cells.push((s.app.clone(), hour, s.minutes));
        }
    }
    let max = cells.iter().map(|c| c.2).max().unwrap_or(0);
    let mut out: Vec<HeatCell> = cells
        .into_iter()
        .map(|(app, hour, minutes)| HeatCell {
            app,
            hour,
            minutes,
            intensity: if max == 0 { 0.0 } else { minutes as f32 / max as f32 },
        })
        .collect();
    out.sort_by(|a, b| b.minutes.cmp(&a.minutes).then(a.app.cmp(&b.app)).then(a.hour.cmp(&b.hour)));
    out
}

/// Total minutes per app, most used first, truncated to `limit`.
pub fn top_apps(samples: &[UsageSample], limit: usize) -> Vec<(String, u32)> {
    let mut totals: Vec<(String, u32)> = Vec::new();
    for s in samples {
        let mut found = false;
        for t in totals.iter_mut() {
            if t.0.eq_ignore_ascii_case(&s.app) {
                t.1 += s.minutes;
                found = true;
                break;
            }
        }
        if !found {
            totals.push((s.app.clone(), s.minutes));
        }
    }
    totals.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    totals.truncate(limit);
    totals
}

// ---------------------------------------------------------------- fences

/// A desktop fence: a titled box that groups icons/shortcuts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Fence {
    pub title: String,
    pub rect: Rect,
    pub items: Vec<String>,
    pub collapsed: bool,
}

impl Fence {
    pub fn add_item(&mut self, item: &str) -> bool {
        if self.items.iter().any(|i| i.eq_ignore_ascii_case(item)) {
            return false;
        }
        self.items.push(item.to_string());
        true
    }

    pub fn remove_item(&mut self, item: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| !i.eq_ignore_ascii_case(item));
        self.items.len() != before
    }

    /// Icon grid inside the fence: `columns` across, each cell `cell` px, below a title
    /// bar of `title_h`. Returns one rect per item (collapsed fences show none).
    pub fn item_rects(&self, columns: usize, cell: i32, title_h: i32) -> Vec<Rect> {
        if self.collapsed || columns == 0 || cell <= 0 {
            return Vec::new();
        }
        self.items
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let col = (i % columns) as i32;
                let row = (i / columns) as i32;
                Rect::new(self.rect.x + col * cell, self.rect.y + title_h + row * cell, cell, cell)
            })
            .collect()
    }
}

/// The fence containing a point (last declared wins, like z-order), if any.
pub fn fence_at(fences: &[Fence], x: i32, y: i32) -> Option<usize> {
    fences.iter().rposition(|f| f.rect.contains(x, y))
}

/// The fence an item lives in, if any.
pub fn fence_of_item(fences: &[Fence], item: &str) -> Option<usize> {
    fences
        .iter()
        .position(|f| f.items.iter().any(|i| i.eq_ignore_ascii_case(item)))
}

// ---------------------------------------------------------------- free taskbar

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TaskbarPosition {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl TaskbarPosition {
    pub fn parse(v: &str) -> Option<TaskbarPosition> {
        match v.trim().to_ascii_lowercase().as_str() {
            "bottom" | "bawah" => Some(TaskbarPosition::Bottom),
            "top" | "atas" => Some(TaskbarPosition::Top),
            "left" | "kiri" => Some(TaskbarPosition::Left),
            "right" | "kanan" => Some(TaskbarPosition::Right),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TaskbarPosition::Bottom => "bottom",
            TaskbarPosition::Top => "top",
            TaskbarPosition::Left => "left",
            TaskbarPosition::Right => "right",
        }
    }
}

/// A taskbar that can sit on any edge, float with a margin, and take only part of the edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TaskbarLayout {
    pub position: TaskbarPosition,
    pub thickness: i32,
    /// Percent of the edge length occupied (10..=100), centred.
    pub length_pct: u8,
    pub opacity_pct: u8,
    /// Gap from the screen edge when floating; 0 = docked flush.
    pub margin: i32,
}

impl Default for TaskbarLayout {
    fn default() -> TaskbarLayout {
        TaskbarLayout {
            position: TaskbarPosition::Bottom,
            thickness: 48,
            length_pct: 100,
            opacity_pct: 92,
            margin: 0,
        }
    }
}

impl TaskbarLayout {
    pub fn sanitized(self) -> TaskbarLayout {
        TaskbarLayout {
            position: self.position,
            thickness: self.thickness.clamp(24, 160),
            length_pct: self.length_pct.clamp(10, 100),
            opacity_pct: self.opacity_pct.clamp(10, 100),
            margin: self.margin.clamp(0, 64),
        }
    }

    /// The bar's rectangle on `screen`.
    pub fn rect_on(self, screen: Rect) -> Rect {
        let l = self.sanitized();
        match l.position {
            TaskbarPosition::Bottom | TaskbarPosition::Top => {
                let w = screen.w * l.length_pct as i32 / 100;
                let x = screen.x + (screen.w - w) / 2;
                let y = if l.position == TaskbarPosition::Bottom {
                    screen.y + screen.h - l.thickness - l.margin
                } else {
                    screen.y + l.margin
                };
                Rect::new(x, y, w, l.thickness)
            }
            TaskbarPosition::Left | TaskbarPosition::Right => {
                let h = screen.h * l.length_pct as i32 / 100;
                let y = screen.y + (screen.h - h) / 2;
                let x = if l.position == TaskbarPosition::Left {
                    screen.x + l.margin
                } else {
                    screen.x + screen.w - l.thickness - l.margin
                };
                Rect::new(x, y, l.thickness, h)
            }
        }
    }

    /// The work area left for windows: the screen minus the bar (only a flush, full-length
    /// bar reserves space; a floating/short bar overlays like a dock).
    pub fn work_area(self, screen: Rect) -> Rect {
        let l = self.sanitized();
        if l.margin > 0 || l.length_pct < 100 {
            return screen;
        }
        match l.position {
            TaskbarPosition::Bottom => Rect::new(screen.x, screen.y, screen.w, screen.h - l.thickness),
            TaskbarPosition::Top => {
                Rect::new(screen.x, screen.y + l.thickness, screen.w, screen.h - l.thickness)
            }
            TaskbarPosition::Left => {
                Rect::new(screen.x + l.thickness, screen.y, screen.w - l.thickness, screen.h)
            }
            TaskbarPosition::Right => Rect::new(screen.x, screen.y, screen.w - l.thickness, screen.h),
        }
    }
}

// ---------------------------------------------------------------- lock / welcome theme, sound & cursor

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LockTheme {
    pub wallpaper: String,
    pub accent: Option<Rgb>,
    pub dark: bool,
    pub show_clock: bool,
    pub show_agenda: bool,
    pub blur_pct: u8,
}

impl Default for LockTheme {
    fn default() -> LockTheme {
        LockTheme {
            wallpaper: String::new(),
            accent: None,
            dark: true,
            show_clock: true,
            show_agenda: false,
            blur_pct: 40,
        }
    }
}

/// Lock/welcome look derived from a mood profile, with the user's wallpaper kept.
pub fn lock_theme_for(profile: MoodProfile, wallpaper: &str) -> LockTheme {
    let preset = profile_preset(profile);
    LockTheme {
        wallpaper: wallpaper.to_string(),
        accent: Some(preset.accent),
        dark: preset.dark,
        show_clock: true,
        show_agenda: preset.widgets,
        blur_pct: if preset.dark { 55 } else { 35 },
    }
}

/// Sound + cursor packs that travel with a theme/profile.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ThemeAssets {
    pub sound_pack: String,
    pub cursor_pack: String,
    pub volume_pct: u8,
    pub cursor_size: u8,
}

impl Default for ThemeAssets {
    fn default() -> ThemeAssets {
        ThemeAssets {
            sound_pack: String::new(),
            cursor_pack: String::new(),
            volume_pct: 70,
            cursor_size: 32,
        }
    }
}

impl ThemeAssets {
    /// Fill empty packs from the profile preset; explicit user choices are kept.
    pub fn resolved_for(&self, profile: MoodProfile) -> ThemeAssets {
        let preset = profile_preset(profile);
        ThemeAssets {
            sound_pack: if self.sound_pack.trim().is_empty() {
                preset.sound_pack.to_string()
            } else {
                self.sound_pack.clone()
            },
            cursor_pack: if self.cursor_pack.trim().is_empty() {
                preset.cursor_pack.to_string()
            } else {
                self.cursor_pack.clone()
            },
            volume_pct: self.volume_pct.min(100),
            cursor_size: self.cursor_size.clamp(16, 128),
        }
    }
}

// ---------------------------------------------------------------- widget data models

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AgendaItem {
    pub title: String,
    pub start_minute: u32,
    pub end_minute: u32,
}

/// Agenda items still ahead today (running or upcoming), soonest first.
pub fn upcoming_agenda(items: &[AgendaItem], minute: u32, limit: usize) -> Vec<&AgendaItem> {
    let mut out: Vec<&AgendaItem> = items
        .iter()
        .filter(|i| wrap_minute(i.end_minute) > wrap_minute(minute))
        .collect();
    out.sort_by_key(|i| wrap_minute(i.start_minute));
    out.truncate(limit);
    out
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Reminder {
    pub title: String,
    pub at_minute: u32,
    pub lead_minutes: u32,
    pub done: bool,
}

/// Reminders whose moment (minus lead time) has arrived and are not done.
pub fn due_reminders(reminders: &[Reminder], minute: u32) -> Vec<&Reminder> {
    reminders
        .iter()
        .filter(|r| {
            if r.done {
                return false;
            }
            let until = (wrap_minute(r.at_minute) + MINUTES_PER_DAY - wrap_minute(minute))
                % MINUTES_PER_DAY;
            until <= r.lead_minutes.min(MINUTES_PER_DAY - 1)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HourlyWeather {
    pub hour: u32,
    pub temp_c: f32,
    pub code: i32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WeatherSummary {
    pub min_temp_c: f32,
    pub max_temp_c: f32,
    pub rainy_hours: usize,
    pub worst: WeatherKind,
}

pub fn summarize_hourly(hours: &[HourlyWeather]) -> Option<WeatherSummary> {
    let first = hours.first()?;
    let mut summary = WeatherSummary {
        min_temp_c: first.temp_c,
        max_temp_c: first.temp_c,
        rainy_hours: 0,
        worst: WeatherKind::Unknown,
    };
    let rank = |k: WeatherKind| match k {
        WeatherKind::Unknown => 0,
        WeatherKind::Cerah => 1,
        WeatherKind::Berawan => 2,
        WeatherKind::Kabut => 3,
        WeatherKind::Gerimis => 4,
        WeatherKind::Hujan => 5,
        WeatherKind::Salju => 6,
        WeatherKind::HujanLebat => 7,
        WeatherKind::BadaiPetir => 8,
    };
    for h in hours {
        summary.min_temp_c = summary.min_temp_c.min(h.temp_c);
        summary.max_temp_c = summary.max_temp_c.max(h.temp_c);
        let kind = weather_from_code(h.code);
        if matches!(
            kind,
            WeatherKind::Gerimis
                | WeatherKind::Hujan
                | WeatherKind::HujanLebat
                | WeatherKind::BadaiPetir
        ) {
            summary.rainy_hours += 1;
        }
        if rank(kind) > rank(summary.worst) {
            summary.worst = kind;
        }
    }
    Some(summary)
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct NetworkWidget {
    pub ssid: String,
    pub signal_pct: u8,
    pub down_mbps: f32,
    pub up_mbps: f32,
}

impl NetworkWidget {
    /// One-line label, e.g. `RumahWiFi · 82% · ↓ 45,2 Mbps ↑ 9,8 Mbps` (comma decimal,
    /// Indonesian style). An empty SSID reads as a wired/unknown link, never blank.
    pub fn label(&self) -> String {
        let name = if self.ssid.trim().is_empty() { "Jaringan" } else { self.ssid.trim() };
        let fmt = |v: f32| format!("{:.1}", v.max(0.0)).replace('.', ",");
        format!(
            "{} · {}% · ↓ {} Mbps ↑ {} Mbps",
            name,
            self.signal_pct.min(100),
            fmt(self.down_mbps),
            fmt(self.up_mbps)
        )
    }
}

/// Which desktop widgets a profile shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WidgetVisibility {
    pub agenda: bool,
    pub reminders: bool,
    pub weather: bool,
    pub network: bool,
    pub clock: bool,
}

pub fn widgets_for_profile(profile: MoodProfile) -> WidgetVisibility {
    match profile {
        MoodProfile::Kerja => WidgetVisibility {
            agenda: true,
            reminders: true,
            weather: true,
            network: true,
            clock: true,
        },
        MoodProfile::Game => WidgetVisibility::default(),
        MoodProfile::Santai => WidgetVisibility {
            agenda: false,
            reminders: true,
            weather: true,
            network: false,
            clock: true,
        },
        MoodProfile::Malam => WidgetVisibility { clock: true, ..WidgetVisibility::default() },
    }
}

// ---------------------------------------------------------------- macOS flavour

/// Dock magnification: scale for an icon whose centre is `distance_px` from the pointer.
/// Cosine falloff from `max_scale` under the pointer to 1.0 at `radius_px` and beyond.
pub fn dock_scale(distance_px: f32, max_scale: f32, radius_px: f32) -> f32 {
    let max_scale = max_scale.max(1.0);
    if radius_px <= 0.0 || distance_px.abs() >= radius_px {
        return 1.0;
    }
    let t = distance_px.abs() / radius_px;
    let falloff = 0.5 * (1.0 + (t * std::f32::consts::PI).cos());
    1.0 + (max_scale - 1.0) * falloff
}

/// Magnified size of every dock icon for a pointer at `pointer_x` (`None` = pointer away,
/// all icons at base size). Icon centres are the resting centres; the caller reflows.
pub fn dock_icon_sizes(
    centers_x: &[f32],
    pointer_x: Option<f32>,
    base_size: f32,
    max_scale: f32,
    radius_px: f32,
) -> Vec<f32> {
    centers_x
        .iter()
        .map(|&cx| match pointer_x {
            Some(px) => base_size * dock_scale(px - cx, max_scale, radius_px),
            None => base_size,
        })
        .collect()
}

/// One menu-bar entry (app menu on the left, status item on the right).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuBarItem {
    pub title: String,
    pub width: i32,
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuBarLayout {
    pub height: i32,
    pub left: Vec<Rect>,
    pub right: Vec<Rect>,
    /// Items that did not fit and belong in an overflow ("»") menu.
    pub overflow: usize,
}

/// Lay out a macOS-style menu bar: left items from the left edge, right items anchored to
/// the right edge; when they would collide, left items overflow first (status stays).
pub fn menu_bar_layout(
    bar: Rect,
    left_items: &[MenuBarItem],
    right_items: &[MenuBarItem],
    padding: i32,
) -> MenuBarLayout {
    let mut right: Vec<Rect> = Vec::with_capacity(right_items.len());
    let mut rx = bar.x + bar.w;
    for item in right_items.iter().rev() {
        rx -= item.width + padding;
        right.push(Rect::new(rx, bar.y, item.width, bar.h));
    }
    right.reverse();
    let limit = rx - padding;
    let mut left: Vec<Rect> = Vec::new();
    let mut lx = bar.x + padding;
    let mut overflow = 0usize;
    for item in left_items {
        if lx + item.width > limit {
            overflow += 1;
        } else {
            left.push(Rect::new(lx, bar.y, item.width, bar.h));
            lx += item.width + padding;
        }
    }
    MenuBarLayout { height: bar.h, left, right, overflow }
}

/// Mission Control: tile `count` windows into a near-square grid inside `area`, honouring
/// the area's aspect so thumbnails stay window-shaped. Returns one rect per window.
pub fn mission_control_grid(count: usize, area: Rect, gap: i32) -> Vec<Rect> {
    if count == 0 || area.w <= 0 || area.h <= 0 {
        return Vec::new();
    }
    let aspect = area.w as f32 / area.h as f32;
    let cols = ((count as f32 * aspect).sqrt().ceil() as usize).max(1).min(count);
    let rows = count.div_ceil(cols);
    let cell_w = (area.w - gap * (cols as i32 + 1)) / cols as i32;
    let cell_h = (area.h - gap * (rows as i32 + 1)) / rows as i32;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let col = (i % cols) as i32;
        let row = (i / cols) as i32;
        // Centre a short last row.
        let in_row = if row as usize == rows - 1 { count - row as usize * cols } else { cols };
        let row_offset = (cols - in_row) as i32 * (cell_w + gap) / 2;
        out.push(Rect::new(
            area.x + gap + row_offset + col * (cell_w + gap),
            area.y + gap + row * (cell_h + gap),
            cell_w.max(1),
            cell_h.max(1),
        ));
    }
    out
}

/// Launchpad paging: how many pages `count` icons need at `per_page` per page.
pub fn launchpad_pages(count: usize, per_page: usize) -> usize {
    if per_page == 0 {
        return 0;
    }
    count.div_ceil(per_page)
}

/// The slice of icon indices on one Launchpad page (empty past the end).
pub fn launchpad_page_items(count: usize, per_page: usize, page: usize) -> Vec<usize> {
    if per_page == 0 {
        return Vec::new();
    }
    let start = page * per_page;
    if start >= count {
        return Vec::new();
    }
    (start..(start + per_page).min(count)).collect()
}

/// Grid cell (column, row) of an icon inside its Launchpad page.
pub fn launchpad_cell(index_in_page: usize, columns: usize) -> (usize, usize) {
    if columns == 0 {
        return (0, 0);
    }
    (index_in_page % columns, index_in_page / columns)
}

/// One Spotlight result candidate.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SpotlightItem {
    pub title: String,
    pub keywords: Vec<String>,
    /// Caller-side recency/frequency bonus, added to the match score.
    pub bonus: i32,
}

/// Rank Spotlight candidates for a query: title match first, keyword match counts for
/// less, bonus breaks near-ties. Non-matches are dropped.
pub fn spotlight_rank<'a>(items: &'a [SpotlightItem], query: &str) -> Vec<&'a SpotlightItem> {
    let mut scored: Vec<(i32, usize, &SpotlightItem)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let title = fuzzy_score(query, &item.title);
        let keyword = item
            .keywords
            .iter()
            .filter_map(|k| fuzzy_score(query, k))
            .max()
            .map(|s| s - 150);
        let best = match (title, keyword) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(s) = best {
            scored.push((s + item.bonus, i, item));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Stage Manager grouping: windows of the active app form the centre stage, every other
/// app becomes one strip group (in first-seen order).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StageGroups {
    pub stage: Vec<String>,
    pub strip: Vec<(String, Vec<String>)>,
}

pub fn stage_manager_groups(windows: &[(String, String)], active_app: &str) -> StageGroups {
    let mut groups = StageGroups { stage: Vec::new(), strip: Vec::new() };
    for (app, title) in windows {
        if app.eq_ignore_ascii_case(active_app) {
            groups.stage.push(title.clone());
        } else {
            let mut placed = false;
            for (name, titles) in groups.strip.iter_mut() {
                if name.eq_ignore_ascii_case(app) {
                    titles.push(title.clone());
                    placed = true;
                    break;
                }
            }
            if !placed {
                groups.strip.push((app.clone(), vec![title.clone()]));
            }
        }
    }
    groups
}

/// One frame of the genie minimise animation: the window rect squeezed toward the dock
/// point, narrowing faster at the bottom (the caller draws it as a trapezoid between
/// `top_width` and `bottom_width`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GenieFrame {
    pub x: f32,
    pub y: f32,
    pub top_width: f32,
    pub bottom_width: f32,
    pub height: f32,
    pub alpha: f32,
}

pub fn genie_frame(window: Rect, dock_point: (f32, f32), t: f32) -> GenieFrame {
    let t = ease(Ease::EaseInOut, t);
    let (cx, _) = window.center();
    let x = cx as f32 + (dock_point.0 - cx as f32) * t;
    let y = window.y as f32 + (dock_point.1 - window.y as f32) * t * t;
    let height = window.h as f32 * (1.0 - t).max(0.02);
    let top_width = window.w as f32 * (1.0 - 0.85 * t);
    let bottom_width = window.w as f32 * (1.0 - t).powi(2).max(0.02);
    GenieFrame { x, y, top_width, bottom_width, height, alpha: 1.0 - 0.4 * t }
}

/// Corner radius for a rounded (squircle-ish) macOS icon of `size` px. `roundness_pct`
/// 0 = square, 100 = the full macOS proportion (~22.5% of size).
pub fn rounded_icon_radius(size: f32, roundness_pct: u8) -> f32 {
    let pct = roundness_pct.min(100) as f32 / 100.0;
    size.max(0.0) * 0.225 * pct
}

/// Frosted-glass parameters for an intensity level (0 = clear, 100 = heavy frost).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FrostedGlass {
    pub alpha: u8,
    pub blur_radius: f32,
    /// Saturation boost applied behind the glass, 1.0 = none.
    pub saturation: f32,
    pub tint: Rgb,
}

pub fn frosted_glass(intensity_pct: u8, dark: bool, accent: Option<Rgb>) -> FrostedGlass {
    let t = intensity_pct.min(100) as f32 / 100.0;
    let base = if dark { Rgb::new(28, 28, 32) } else { Rgb::new(242, 242, 246) };
    let tint = match accent {
        Some(a) => lerp_rgb(base, a, 0.18),
        None => base,
    };
    FrostedGlass {
        alpha: (90.0 + 140.0 * t).round() as u8,
        blur_radius: 4.0 + 28.0 * t,
        saturation: 1.0 + 0.6 * t,
        tint,
    }
}

// ---------------------------------------------------------------- configuration

/// The taskbar material for one shell state, in the TranslucentTB sense.
/// `Off` keeps the bar's own opacity setting; the others are applied by the
/// topbar paint path (per-pixel alpha, plus DWM blur/acrylic where asked).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BarEffect {
    #[default]
    Off,
    Transparent,
    Blur,
    Acrylic,
    Tinted,
}

impl BarEffect {
    pub const ALL: [BarEffect; 5] = [BarEffect::Off, BarEffect::Transparent, BarEffect::Blur, BarEffect::Acrylic, BarEffect::Tinted];
    pub fn as_str(self) -> &'static str {
        match self {
            BarEffect::Off => "off",
            BarEffect::Transparent => "transparent",
            BarEffect::Blur => "blur",
            BarEffect::Acrylic => "acrylic",
            BarEffect::Tinted => "tinted",
        }
    }
    pub fn parse(v: &str) -> Option<BarEffect> {
        match v.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" => Some(BarEffect::Off),
            "transparent" | "clear" => Some(BarEffect::Transparent),
            "blur" => Some(BarEffect::Blur),
            "acrylic" => Some(BarEffect::Acrylic),
            "tinted" | "tint" => Some(BarEffect::Tinted),
            _ => None,
        }
    }
}


/// A countdown target day, `YYYY-MM-DD` and a real calendar date.
pub fn parse_countdown_date(v: &str) -> Option<(i32, u32, u32)> {
    let mut f = v.trim().split('-');
    let (y, m, d) = (f.next()?.parse::<i32>().ok()?, f.next()?.parse::<u32>().ok()?, f.next()?.parse::<u32>().ok()?);
    if f.next().is_some() || !(1970..=2200).contains(&y) || !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// The taskbar's structure, apart from its material/style: `a` is the
/// centred icon dock with the menu bar above it (the macOS shape), `b`
/// the wide floating dock that carries its indicators itself, `c` the
/// full-width strip. The menu bar belongs to `a` alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TaskbarType {
    #[default]
    DockMenu,
    WideDock,
    Strip,
}

impl TaskbarType {
    pub const ALL: [TaskbarType; 3] = [TaskbarType::DockMenu, TaskbarType::WideDock, TaskbarType::Strip];
    pub fn as_str(self) -> &'static str {
        match self {
            TaskbarType::DockMenu => "a",
            TaskbarType::WideDock => "b",
            TaskbarType::Strip => "c",
        }
    }
    pub fn parse(v: &str) -> Option<TaskbarType> {
        match v.trim().to_ascii_lowercase().as_str() {
            "a" => Some(TaskbarType::DockMenu),
            "b" => Some(TaskbarType::WideDock),
            "c" => Some(TaskbarType::Strip),
            _ => None,
        }
    }
}

/// Every personalisation switch in one place. All features default to off / unset; the
/// numeric defaults are only the values a feature uses once it is switched on.
#[derive(Clone, PartialEq, Debug)]
pub struct PersonalConfig {
    // identity
    pub user_name: String,
    // layer 1: look
    pub scheduled_theme: bool,
    pub schedule: ThemeSchedule,
    pub accent_from_wallpaper: bool,
    pub accent: Option<Rgb>,
    pub glass_accent: bool,
    /// The wide search field on the bar (a template key: Glass carries
    /// it, the plain desktop does not; the bar's own wide-search toggle
    /// is the other door to the same field).
    pub search_pill: bool,
    pub glass_opacity_pct: u8,
    pub transitions: bool,
    pub transition_steps: usize,
    pub artistic_clock: bool,
    pub weather_wallpaper: bool,
    pub night_warm: bool,
    pub night_warm_kelvin: u32,
    pub night_warm_from: u32,
    pub night_warm_to: u32,
    pub lock_theme: bool,
    pub sound_cursor_per_theme: bool,
    pub assets: ThemeAssets,
    pub icons_per_profile: bool,
    pub free_taskbar: bool,
    pub taskbar: TaskbarLayout,
    // layer 2: behaviour
    pub focus_mode: bool,
    pub focus_minutes: u32,
    pub game_mode: bool,
    pub playlist: bool,
    pub playlist_items: Vec<PlaylistItem>,
    pub playlist_rotation_minutes: u32,
    pub mood_profile: Option<MoodProfile>,
    pub desktop_per_activity: bool,
    pub activity_desktops: Vec<ActivityDesktop>,
    pub remember_window_positions: bool,
    pub auto_rules: bool,
    pub rules: Vec<AutoRule>,
    pub morning_greeting: bool,
    pub personal_welcome: bool,
    pub warning_cards: bool,
    pub warnings: WarningThresholds,
    pub corner: CornerKind,
    pub memory_photos: bool,
    pub scratch_board: bool,
    pub command_launcher: bool,
    pub edge_gestures: bool,
    pub hot_corners: bool,
    pub hot_corner_margin: i32,
    pub panic_button: bool,
    /// Measurement logging (frame/CPU) to %LOCALAPPDATA%\WinRust\perf.log; off = nothing recorded.
    pub perf_log: bool,
    pub heatmap: bool,
    pub fences: bool,
    pub fence_list: Vec<Fence>,
    pub widgets: bool,
    // macOS flavour
    pub macos_dock_magnification: bool,
    /// Enlarge in place (neighbours stay) instead of the wave that moves
    /// neighbours aside. Default false: the existing wave is unchanged
    /// unless a template (cartoon) or the user picks `inplace`.
    pub dock_magnification_inplace: bool,
    pub dock_max_scale_pct: u32,
    pub dock_radius_px: i32,
    /// Defaults to `DockMenu`: a file from before this key existed keeps
    /// the dock-plus-menu shape it was already wearing.
    pub taskbar_type: TaskbarType,
    pub macos_menu_bar: bool,
    pub macos_mission_control: bool,
    pub macos_launchpad: bool,
    pub macos_spotlight: bool,
    pub macos_stage_manager: bool,
    pub macos_genie: bool,
    pub macos_rounded_icons: bool,
    pub icon_roundness_pct: u8,
    pub macos_frosted_glass: bool,
    pub frost_intensity_pct: u8,
    // per-corner hot corner actions (defaults keep the original four corners)
    pub hot_corner_top_left: HotCornerAction,
    pub hot_corner_top_right: HotCornerAction,
    pub hot_corner_bottom_left: HotCornerAction,
    pub hot_corner_bottom_right: HotCornerAction,
    // desktop glass widgets, one switch each; placement/lock/monitor live with the
    // card itself (topbar-widgets.txt), these switches only decide that it shows
    pub widget_clock: bool,
    pub widget_analog_clock: bool,
    pub widget_calendar: bool,
    pub widget_weather: bool,
    pub widget_agenda: bool,
    pub widget_network: bool,
    pub widget_system: bool,
    pub widget_disk: bool,
    pub widget_music: bool,
    pub widget_countdown: bool,
    pub widget_photo: bool,
    pub widget_note: bool,
    pub widget_sun_moon: bool,
    pub widget_vinyl: bool,
    pub widget_orbit: bool,
    pub widget_polaroid: bool,
    pub widget_plant: bool,
    pub widget_aquarium: bool,
    pub widget_rocket: bool,
    pub widget_living_weather: bool,
    /// Which desktop widget the customise controls currently target (a widget name
    /// such as `clock` or `sun-moon`); never empty, `clock` when unset.
    pub widget_customize_target: String,
    // Dynamic Island look and behaviour; the numeric fields are small choice
    // indices (ranges on each line), clamped on parse
    pub island_position: u8, // 0..=2
    pub island_size_pct: u8, // 80..=130
    pub island_material: u8, // 0..=3
    pub island_color: u8, // 0..=6
    pub island_animation: u8, // 0..=2
    pub island_expression: bool,
    pub island_show_transfer: bool,
    pub island_show_music: bool,
    pub island_show_timer: bool,
    pub island_show_notes: bool,
    pub island_show_system: bool,
    pub island_priority: u8, // 0..=3
    pub island_fullscreen: u8, // 0..=1
    pub island_maximized: u8, // 0..=2
    pub island_click: u8, // 0..=2
    /// Countdown card: its label and target day (`YYYY-MM-DD`, empty = not set).
    pub countdown_label: String,
    pub countdown_date: String,
    /// Place for the weather widget when the bar's own weather place is empty:
    /// a city name or "lat,lon". Empty fetches nothing.
    pub weather_place: String,
    // dock folder stacks: one dock cell per folder (first four), empty = Downloads
    pub macos_dock_stacks: bool,
    pub stack_folders: Vec<String>,
    // taskbar material per shell state (all Off = the bar opacity setting rules)
    pub bar_effect_desktop: BarEffect,
    pub bar_effect_window: BarEffect,
    pub bar_effect_start: BarEffect,
    /// Background opacity while an effect is on, percent.
    pub bar_effect_opacity_pct: u8,
    /// How far the tinted effect pulls the bar colour toward the accent, percent.
    pub bar_tint_pct: u8,
}

impl Default for PersonalConfig {
    fn default() -> PersonalConfig {
        PersonalConfig {
            user_name: String::new(),
            scheduled_theme: false,
            schedule: ThemeSchedule::default(),
            accent_from_wallpaper: false,
            accent: None,
            glass_accent: false,
            search_pill: false,
            glass_opacity_pct: 72,
            transitions: false,
            transition_steps: 12,
            artistic_clock: false,
            weather_wallpaper: false,
            night_warm: false,
            night_warm_kelvin: 2700,
            night_warm_from: 21 * 60,
            night_warm_to: 6 * 60,
            lock_theme: false,
            sound_cursor_per_theme: false,
            assets: ThemeAssets::default(),
            icons_per_profile: false,
            free_taskbar: false,
            taskbar: TaskbarLayout::default(),
            focus_mode: false,
            focus_minutes: 50,
            game_mode: false,
            playlist: false,
            playlist_items: Vec::new(),
            playlist_rotation_minutes: 30,
            mood_profile: None,
            desktop_per_activity: false,
            activity_desktops: Vec::new(),
            remember_window_positions: false,
            auto_rules: false,
            rules: Vec::new(),
            morning_greeting: false,
            personal_welcome: false,
            warning_cards: false,
            warnings: WarningThresholds::default(),
            corner: CornerKind::Off,
            memory_photos: false,
            scratch_board: false,
            command_launcher: false,
            edge_gestures: false,
            hot_corners: false,
            hot_corner_margin: 4,
            panic_button: false,
            perf_log: false,
            heatmap: false,
            fences: false,
            fence_list: Vec::new(),
            widgets: false,
            macos_dock_magnification: false,
            dock_magnification_inplace: false,
            dock_max_scale_pct: 160,
            dock_radius_px: 90,
            taskbar_type: TaskbarType::DockMenu,
            macos_menu_bar: false,
            macos_mission_control: false,
            macos_launchpad: false,
            macos_spotlight: false,
            macos_stage_manager: false,
            macos_genie: false,
            macos_rounded_icons: false,
            icon_roundness_pct: 100,
            macos_frosted_glass: false,
            frost_intensity_pct: 60,
            hot_corner_top_left: HotCornerAction::Desktop,
            hot_corner_top_right: HotCornerAction::Settings,
            hot_corner_bottom_left: HotCornerAction::Start,
            hot_corner_bottom_right: HotCornerAction::Desktop,
            widget_clock: false,
            widget_analog_clock: false,
            widget_calendar: false,
            widget_weather: false,
            widget_agenda: false,
            widget_network: false,
            widget_system: false,
            widget_disk: false,
            widget_music: false,
            widget_countdown: false,
            widget_photo: false,
            widget_note: false,
            widget_sun_moon: false,
            widget_vinyl: false,
            widget_orbit: false,
            widget_polaroid: false,
            widget_plant: false,
            widget_aquarium: false,
            widget_rocket: false,
            widget_living_weather: false,
            widget_customize_target: "clock".to_string(),
            island_position: 0,
            island_size_pct: 100,
            island_material: 0,
            island_color: 0,
            island_animation: 0,
            island_expression: false,
            island_show_transfer: true,
            island_show_music: true,
            island_show_timer: true,
            island_show_notes: true,
            island_show_system: true,
            island_priority: 0,
            island_fullscreen: 0,
            island_maximized: 0,
            island_click: 0,
            countdown_label: String::new(),
            countdown_date: String::new(),
            weather_place: String::new(),
            macos_dock_stacks: false,
            stack_folders: Vec::new(),
            bar_effect_desktop: BarEffect::Off,
            bar_effect_window: BarEffect::Off,
            bar_effect_start: BarEffect::Off,
            bar_effect_opacity_pct: 55,
            bar_tint_pct: 35,
        }
    }
}

impl PersonalConfig {
    /// The preset actually in force: profile preset with the user's explicit accent /
    /// taskbar opacity / assets laid over it. `None` when no profile is chosen.
    pub fn effective_preset(&self) -> Option<ProfilePreset> {
        let profile = self.mood_profile?;
        let mut preset = profile_preset(profile);
        if let Some(accent) = self.accent {
            preset.accent = accent;
        }
        if self.free_taskbar {
            preset.taskbar_opacity_pct = self.taskbar.opacity_pct;
        }
        if self.night_warm {
            preset.night_warm_k = Some(self.night_warm_kelvin);
        }
        Some(preset)
    }

    /// The action assigned to one corner.
    pub fn hot_corner_action(&self, corner: Corner) -> HotCornerAction {
        match corner {
            Corner::TopLeft => self.hot_corner_top_left,
            Corner::TopRight => self.hot_corner_top_right,
            Corner::BottomLeft => self.hot_corner_bottom_left,
            Corner::BottomRight => self.hot_corner_bottom_right,
        }
    }

    /// Any macOS surface switched on (dock, menu bar, overlays, widgets, stacks):
    /// the bar only builds windows/timers for these while this is true.
    pub fn any_macos_surface(&self) -> bool {
        self.macos_dock_magnification
            || self.macos_menu_bar
            || self.macos_mission_control
            || self.macos_launchpad
            || self.macos_spotlight
            || self.macos_stage_manager
            || self.macos_genie
            || self.macos_dock_stacks
            || self.widget_clock
            || self.widget_analog_clock
            || self.widget_calendar
            || self.widget_weather
            || self.widget_agenda
            || self.widget_network
            || self.widget_system
            || self.widget_disk
            || self.widget_music
            || self.widget_countdown
            || self.widget_photo
            || self.widget_note
            || self.widget_sun_moon
            || self.widget_vinyl
            || self.widget_orbit
            || self.widget_polaroid
            || self.widget_plant
            || self.widget_aquarium
            || self.widget_rocket
            || self.widget_living_weather
    }

    /// Any desktop widget switched on here (the desk cards follow these).
    pub fn any_widget(&self) -> bool {
        self.widget_clock || self.widget_analog_clock || self.widget_calendar || self.widget_weather || self.widget_agenda || self.widget_network || self.widget_system || self.widget_disk || self.widget_music || self.widget_countdown || self.widget_photo || self.widget_note || self.widget_sun_moon || self.widget_vinyl || self.widget_orbit || self.widget_polaroid || self.widget_plant || self.widget_aquarium || self.widget_rocket || self.widget_living_weather
    }

    /// Serialise to the tolerant `key=value` text form. This is also the backup format:
    /// `from_text(to_text(cfg)) == cfg` for every field.
    pub fn to_text(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        let mut out = String::from("# WinRust personalisasi\npersonal-version=1\n");
        let mut kv = |key: &str, value: String| {
            out.push_str(key);
            out.push('=');
            out.push_str(&value);
            out.push('\n');
        };
        kv("user-name", esc(&self.user_name));
        kv("scheduled-theme", b(self.scheduled_theme).into());
        kv("light-from", format_hhmm(self.schedule.light_from));
        kv("dark-from", format_hhmm(self.schedule.dark_from));
        if let Some(sunset) = self.schedule.sunset_minute {
            kv("sunset", format_hhmm(sunset));
        }
        kv("accent-from-wallpaper", b(self.accent_from_wallpaper).into());
        if let Some(accent) = self.accent {
            kv("accent", accent.to_hex());
        }
        kv("glass-accent", b(self.glass_accent).into());
        kv("search-pill", b(self.search_pill).into());
        kv("glass-opacity", self.glass_opacity_pct.to_string());
        kv("transitions", b(self.transitions).into());
        kv("transition-steps", self.transition_steps.to_string());
        kv("artistic-clock", b(self.artistic_clock).into());
        kv("weather-wallpaper", b(self.weather_wallpaper).into());
        kv("night-warm", b(self.night_warm).into());
        kv("night-warm-kelvin", self.night_warm_kelvin.to_string());
        kv("night-warm-from", format_hhmm(self.night_warm_from));
        kv("night-warm-to", format_hhmm(self.night_warm_to));
        kv("lock-theme", b(self.lock_theme).into());
        kv("sound-cursor-per-theme", b(self.sound_cursor_per_theme).into());
        kv("sound-pack", esc(&self.assets.sound_pack));
        kv("cursor-pack", esc(&self.assets.cursor_pack));
        kv("sound-volume", self.assets.volume_pct.to_string());
        kv("cursor-size", self.assets.cursor_size.to_string());
        kv("icons-per-profile", b(self.icons_per_profile).into());
        kv("free-taskbar", b(self.free_taskbar).into());
        kv("taskbar-position", self.taskbar.position.as_str().into());
        kv("taskbar-thickness", self.taskbar.thickness.to_string());
        kv("taskbar-length", self.taskbar.length_pct.to_string());
        kv("taskbar-opacity", self.taskbar.opacity_pct.to_string());
        kv("taskbar-margin", self.taskbar.margin.to_string());
        kv("focus-mode", b(self.focus_mode).into());
        kv("focus-minutes", self.focus_minutes.to_string());
        kv("game-mode", b(self.game_mode).into());
        kv("playlist", b(self.playlist).into());
        kv("playlist-rotation", self.playlist_rotation_minutes.to_string());
        for item in &self.playlist_items {
            let moods: Vec<String> = item.moods.iter().map(|m| m.as_str().to_string()).collect();
            kv(
                "playlist-item",
                format!(
                    "{}|{}|{}|{}|{}",
                    esc(&item.path),
                    moods.join("+"),
                    format_hhmm(item.from_minute),
                    format_hhmm(item.to_minute),
                    esc(&item.app)
                ),
            );
        }
        if let Some(profile) = self.mood_profile {
            kv("mood-profile", profile.as_str().into());
        }
        kv("desktop-per-activity", b(self.desktop_per_activity).into());
        for binding in &self.activity_desktops {
            kv(
                "activity-desktop",
                format!(
                    "{}|{}|{}",
                    esc(&binding.activity),
                    binding.desktop_index,
                    binding.profile.map(|p| p.as_str()).unwrap_or("")
                ),
            );
        }
        kv("remember-window-positions", b(self.remember_window_positions).into());
        kv("auto-rules", b(self.auto_rules).into());
        for rule in &self.rules {
            kv("rule", rule_to_text(rule));
        }
        kv("morning-greeting", b(self.morning_greeting).into());
        kv("personal-welcome", b(self.personal_welcome).into());
        kv("warning-cards", b(self.warning_cards).into());
        kv("battery-warn", self.warnings.battery_warn_pct.to_string());
        kv("battery-critical", self.warnings.battery_critical_pct.to_string());
        kv("storage-warn", self.warnings.storage_free_warn_pct.to_string());
        kv("corner", self.corner.as_str().into());
        kv("memory-photos", b(self.memory_photos).into());
        kv("scratch-board", b(self.scratch_board).into());
        kv("command-launcher", b(self.command_launcher).into());
        kv("edge-gestures", b(self.edge_gestures).into());
        kv("hot-corners", b(self.hot_corners).into());
        kv("hot-corner-margin", self.hot_corner_margin.to_string());
        kv("panic-button", b(self.panic_button).into());
        kv("perf-log", b(self.perf_log).into());
        kv("heatmap", b(self.heatmap).into());
        kv("fences", b(self.fences).into());
        for fence in &self.fence_list {
            kv(
                "fence",
                format!(
                    "{}|{}|{}|{}|{}|{}|{}",
                    esc(&fence.title),
                    fence.rect.x,
                    fence.rect.y,
                    fence.rect.w,
                    fence.rect.h,
                    b(fence.collapsed),
                    join_list(&fence.items)
                ),
            );
        }
        kv("widgets", b(self.widgets).into());
        kv("macos-dock-magnification", b(self.macos_dock_magnification).into());
        kv("dock-magnification-mode", if self.dock_magnification_inplace { "inplace".into() } else { "wave".into() });
        kv("dock-max-scale", self.dock_max_scale_pct.to_string());
        kv("dock-radius", self.dock_radius_px.to_string());
        kv("taskbar-type", self.taskbar_type.as_str().into());
        kv("macos-menu-bar", b(self.macos_menu_bar).into());
        kv("macos-mission-control", b(self.macos_mission_control).into());
        kv("macos-launchpad", b(self.macos_launchpad).into());
        kv("macos-spotlight", b(self.macos_spotlight).into());
        kv("macos-stage-manager", b(self.macos_stage_manager).into());
        kv("macos-genie", b(self.macos_genie).into());
        kv("macos-rounded-icons", b(self.macos_rounded_icons).into());
        kv("icon-roundness", self.icon_roundness_pct.to_string());
        kv("macos-frosted-glass", b(self.macos_frosted_glass).into());
        kv("frost-intensity", self.frost_intensity_pct.to_string());
        kv("hot-corner-top-left", self.hot_corner_top_left.as_str().into());
        kv("hot-corner-top-right", self.hot_corner_top_right.as_str().into());
        kv("hot-corner-bottom-left", self.hot_corner_bottom_left.as_str().into());
        kv("hot-corner-bottom-right", self.hot_corner_bottom_right.as_str().into());
        kv("widget-clock", b(self.widget_clock).into());
        kv("widget-analog-clock", b(self.widget_analog_clock).into());
        kv("widget-calendar", b(self.widget_calendar).into());
        kv("widget-weather", b(self.widget_weather).into());
        kv("widget-agenda", b(self.widget_agenda).into());
        kv("widget-network", b(self.widget_network).into());
        kv("widget-system", b(self.widget_system).into());
        kv("widget-disk", b(self.widget_disk).into());
        kv("widget-music", b(self.widget_music).into());
        kv("widget-countdown", b(self.widget_countdown).into());
        kv("widget-photo", b(self.widget_photo).into());
        kv("widget-note", b(self.widget_note).into());
        kv("widget-sun-moon", b(self.widget_sun_moon).into());
        kv("widget-vinyl", b(self.widget_vinyl).into());
        kv("widget-orbit", b(self.widget_orbit).into());
        kv("widget-polaroid", b(self.widget_polaroid).into());
        kv("widget-plant", b(self.widget_plant).into());
        kv("widget-aquarium", b(self.widget_aquarium).into());
        kv("widget-rocket", b(self.widget_rocket).into());
        kv("widget-living-weather", b(self.widget_living_weather).into());
        // an empty target is not a state: write the default so the file round-trips
        let target = self.widget_customize_target.trim();
        kv("widget-customize-target", esc(if target.is_empty() { "clock" } else { target }));
        kv("island-position", self.island_position.min(2).to_string());
        kv("island-size-pct", self.island_size_pct.clamp(80, 130).to_string());
        kv("island-material", self.island_material.min(3).to_string());
        kv("island-color", self.island_color.min(6).to_string());
        kv("island-animation", self.island_animation.min(2).to_string());
        kv("island-expression", b(self.island_expression).into());
        kv("island-show-transfer", b(self.island_show_transfer).into());
        kv("island-show-music", b(self.island_show_music).into());
        kv("island-show-timer", b(self.island_show_timer).into());
        kv("island-show-notes", b(self.island_show_notes).into());
        kv("island-show-system", b(self.island_show_system).into());
        kv("island-priority", self.island_priority.min(3).to_string());
        kv("island-fullscreen", self.island_fullscreen.min(1).to_string());
        kv("island-maximized", self.island_maximized.min(2).to_string());
        kv("island-click", self.island_click.min(2).to_string());
        if !self.countdown_label.is_empty() {
            kv("countdown-label", esc(&self.countdown_label));
        }
        if !self.countdown_date.is_empty() {
            kv("countdown-date", self.countdown_date.clone());
        }
        if !self.weather_place.is_empty() {
            kv("weather-place", esc(&self.weather_place));
        }
        kv("macos-dock-stacks", b(self.macos_dock_stacks).into());
        for folder in &self.stack_folders {
            kv("stack-folder", esc(folder));
        }
        kv("bar-effect-desktop", self.bar_effect_desktop.as_str().into());
        kv("bar-effect-window", self.bar_effect_window.as_str().into());
        kv("bar-effect-start", self.bar_effect_start.as_str().into());
        kv("bar-effect-opacity", self.bar_effect_opacity_pct.to_string());
        kv("bar-tint", self.bar_tint_pct.to_string());
        out
    }

    /// Parse the text form tolerantly: unknown keys and broken values are ignored, so a
    /// hand-edited or newer-version file still loads what it can.
    pub fn from_text(text: &str) -> PersonalConfig {
        let mut cfg = PersonalConfig::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let (key, value) = match line.split_once('=') {
                Some(kv) => (kv.0.trim().to_ascii_lowercase(), kv.1.trim()),
                None => continue,
            };
            let flag = |slot: &mut bool| {
                if let Some(v) = parse_bool(value) {
                    *slot = v;
                }
            };
            // a choice index / percent: parse wide so an out-of-range hand edit
            // clamps to the nearest end instead of failing, a broken value keeps
            // whatever was there (the default, on a fresh file)
            let choice = |slot: &mut u8, lo: i32, hi: i32| {
                if let Ok(v) = value.parse::<i32>() {
                    *slot = v.clamp(lo, hi) as u8;
                }
            };
            match key.as_str() {
                "user-name" => cfg.user_name = unesc(value),
                "scheduled-theme" => flag(&mut cfg.scheduled_theme),
                "light-from" => {
                    if let Some(m) = parse_hhmm(value) {
                        cfg.schedule.light_from = m;
                    }
                }
                "dark-from" => {
                    if let Some(m) = parse_hhmm(value) {
                        cfg.schedule.dark_from = m;
                    }
                }
                "sunset" => cfg.schedule.sunset_minute = parse_hhmm(value),
                "accent-from-wallpaper" => flag(&mut cfg.accent_from_wallpaper),
                "accent" => cfg.accent = Rgb::parse(value),
                "glass-accent" => flag(&mut cfg.glass_accent),
                "search-pill" => flag(&mut cfg.search_pill),
                "glass-opacity" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.glass_opacity_pct = v.min(100);
                    }
                }
                "transitions" => flag(&mut cfg.transitions),
                "transition-steps" => {
                    if let Ok(v) = value.parse::<usize>() {
                        cfg.transition_steps = v.min(240);
                    }
                }
                "artistic-clock" => flag(&mut cfg.artistic_clock),
                "weather-wallpaper" => flag(&mut cfg.weather_wallpaper),
                "night-warm" => flag(&mut cfg.night_warm),
                "night-warm-kelvin" => {
                    if let Ok(v) = value.parse::<u32>() {
                        cfg.night_warm_kelvin = v.clamp(1000, 6500);
                    }
                }
                "night-warm-from" => {
                    if let Some(m) = parse_hhmm(value) {
                        cfg.night_warm_from = m;
                    }
                }
                "night-warm-to" => {
                    if let Some(m) = parse_hhmm(value) {
                        cfg.night_warm_to = m;
                    }
                }
                "lock-theme" => flag(&mut cfg.lock_theme),
                "sound-cursor-per-theme" => flag(&mut cfg.sound_cursor_per_theme),
                "sound-pack" => cfg.assets.sound_pack = unesc(value),
                "cursor-pack" => cfg.assets.cursor_pack = unesc(value),
                "sound-volume" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.assets.volume_pct = v.min(100);
                    }
                }
                "cursor-size" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.assets.cursor_size = v.clamp(16, 128);
                    }
                }
                "icons-per-profile" => flag(&mut cfg.icons_per_profile),
                "free-taskbar" => flag(&mut cfg.free_taskbar),
                "taskbar-position" => {
                    if let Some(p) = TaskbarPosition::parse(value) {
                        cfg.taskbar.position = p;
                    }
                }
                "taskbar-thickness" => {
                    if let Ok(v) = value.parse::<i32>() {
                        cfg.taskbar.thickness = v.clamp(24, 160);
                    }
                }
                "taskbar-length" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.taskbar.length_pct = v.clamp(10, 100);
                    }
                }
                "taskbar-opacity" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.taskbar.opacity_pct = v.clamp(10, 100);
                    }
                }
                "taskbar-margin" => {
                    if let Ok(v) = value.parse::<i32>() {
                        cfg.taskbar.margin = v.clamp(0, 64);
                    }
                }
                "focus-mode" => flag(&mut cfg.focus_mode),
                "focus-minutes" => {
                    if let Ok(v) = value.parse::<u32>() {
                        cfg.focus_minutes = v.clamp(1, 720);
                    }
                }
                "game-mode" => flag(&mut cfg.game_mode),
                "playlist" => flag(&mut cfg.playlist),
                "playlist-rotation" => {
                    if let Ok(v) = value.parse::<u32>() {
                        cfg.playlist_rotation_minutes = v.clamp(1, 1440);
                    }
                }
                "playlist-item" => {
                    if let Some(item) = playlist_item_from_text(value) {
                        cfg.playlist_items.push(item);
                    }
                }
                "mood-profile" => cfg.mood_profile = MoodProfile::parse(value),
                "desktop-per-activity" => flag(&mut cfg.desktop_per_activity),
                "activity-desktop" => {
                    let f = split_escaped(value, '|', 0);
                    if f.len() == 3 {
                        if let Ok(index) = f[1].trim().parse::<usize>() {
                            cfg.activity_desktops.push(ActivityDesktop {
                                activity: unesc(&f[0]),
                                desktop_index: index,
                                profile: MoodProfile::parse(&f[2]),
                            });
                        }
                    }
                }
                "remember-window-positions" => flag(&mut cfg.remember_window_positions),
                "auto-rules" => flag(&mut cfg.auto_rules),
                "rule" => {
                    if let Some(rule) = rule_from_text(value) {
                        cfg.rules.push(rule);
                    }
                }
                "morning-greeting" => flag(&mut cfg.morning_greeting),
                "personal-welcome" => flag(&mut cfg.personal_welcome),
                "warning-cards" => flag(&mut cfg.warning_cards),
                "battery-warn" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.warnings.battery_warn_pct = v.min(100);
                    }
                }
                "battery-critical" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.warnings.battery_critical_pct = v.min(100);
                    }
                }
                "storage-warn" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.warnings.storage_free_warn_pct = v.min(100);
                    }
                }
                "corner" => {
                    if let Some(c) = CornerKind::parse(value) {
                        cfg.corner = c;
                    }
                }
                "memory-photos" => flag(&mut cfg.memory_photos),
                "scratch-board" => flag(&mut cfg.scratch_board),
                "command-launcher" => flag(&mut cfg.command_launcher),
                "edge-gestures" => flag(&mut cfg.edge_gestures),
                "hot-corners" => flag(&mut cfg.hot_corners),
                "hot-corner-margin" => {
                    if let Ok(v) = value.parse::<i32>() {
                        cfg.hot_corner_margin = v.clamp(1, 64);
                    }
                }
                "panic-button" => flag(&mut cfg.panic_button),
                "perf-log" => flag(&mut cfg.perf_log),
                "heatmap" => flag(&mut cfg.heatmap),
                "fences" => flag(&mut cfg.fences),
                "fence" => {
                    if let Some(fence) = fence_from_text(value) {
                        cfg.fence_list.push(fence);
                    }
                }
                "widgets" => flag(&mut cfg.widgets),
                "macos-dock-magnification" => flag(&mut cfg.macos_dock_magnification),
                "dock-magnification-mode" => cfg.dock_magnification_inplace = value.trim().eq_ignore_ascii_case("inplace"),
                "dock-max-scale" => {
                    if let Ok(v) = value.parse::<u32>() {
                        cfg.dock_max_scale_pct = v.clamp(100, 300);
                    }
                }
                "dock-radius" => {
                    if let Ok(v) = value.parse::<i32>() {
                        cfg.dock_radius_px = v.clamp(10, 400);
                    }
                }
                "taskbar-type" => {
                    if let Some(t) = TaskbarType::parse(value) {
                        cfg.taskbar_type = t;
                    }
                }
                "macos-menu-bar" => flag(&mut cfg.macos_menu_bar),
                "macos-mission-control" => flag(&mut cfg.macos_mission_control),
                "macos-launchpad" => flag(&mut cfg.macos_launchpad),
                "macos-spotlight" => flag(&mut cfg.macos_spotlight),
                "macos-stage-manager" => flag(&mut cfg.macos_stage_manager),
                "macos-genie" => flag(&mut cfg.macos_genie),
                "macos-rounded-icons" => flag(&mut cfg.macos_rounded_icons),
                "icon-roundness" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.icon_roundness_pct = v.min(100);
                    }
                }
                "macos-frosted-glass" => flag(&mut cfg.macos_frosted_glass),
                "frost-intensity" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.frost_intensity_pct = v.min(100);
                    }
                }
                "hot-corner-top-left" => {
                    if let Some(a) = HotCornerAction::parse(value) {
                        cfg.hot_corner_top_left = a;
                    }
                }
                "hot-corner-top-right" => {
                    if let Some(a) = HotCornerAction::parse(value) {
                        cfg.hot_corner_top_right = a;
                    }
                }
                "hot-corner-bottom-left" => {
                    if let Some(a) = HotCornerAction::parse(value) {
                        cfg.hot_corner_bottom_left = a;
                    }
                }
                "hot-corner-bottom-right" => {
                    if let Some(a) = HotCornerAction::parse(value) {
                        cfg.hot_corner_bottom_right = a;
                    }
                }
                "widget-clock" => flag(&mut cfg.widget_clock),
                "widget-analog-clock" => flag(&mut cfg.widget_analog_clock),
                "widget-calendar" => flag(&mut cfg.widget_calendar),
                "widget-weather" => flag(&mut cfg.widget_weather),
                "widget-agenda" => flag(&mut cfg.widget_agenda),
                "widget-network" => flag(&mut cfg.widget_network),
                "widget-system" => flag(&mut cfg.widget_system),
                "widget-disk" => flag(&mut cfg.widget_disk),
                "widget-music" => flag(&mut cfg.widget_music),
                "widget-countdown" => flag(&mut cfg.widget_countdown),
                "widget-photo" => flag(&mut cfg.widget_photo),
                "widget-note" => flag(&mut cfg.widget_note),
                "widget-sun-moon" => flag(&mut cfg.widget_sun_moon),
                "widget-vinyl" => flag(&mut cfg.widget_vinyl),
                "widget-orbit" => flag(&mut cfg.widget_orbit),
                "widget-polaroid" => flag(&mut cfg.widget_polaroid),
                "widget-plant" => flag(&mut cfg.widget_plant),
                "widget-aquarium" => flag(&mut cfg.widget_aquarium),
                "widget-rocket" => flag(&mut cfg.widget_rocket),
                "widget-living-weather" => flag(&mut cfg.widget_living_weather),
                "widget-customize-target" => {
                    let target = unesc(value).trim().chars().take(48).collect::<String>();
                    cfg.widget_customize_target = if target.is_empty() { "clock".to_string() } else { target };
                }
                "island-position" => choice(&mut cfg.island_position, 0, 2),
                "island-size-pct" => choice(&mut cfg.island_size_pct, 80, 130),
                "island-material" => choice(&mut cfg.island_material, 0, 3),
                "island-color" => choice(&mut cfg.island_color, 0, 6),
                "island-animation" => choice(&mut cfg.island_animation, 0, 2),
                "island-expression" => flag(&mut cfg.island_expression),
                "island-show-transfer" => flag(&mut cfg.island_show_transfer),
                "island-show-music" => flag(&mut cfg.island_show_music),
                "island-show-timer" => flag(&mut cfg.island_show_timer),
                "island-show-notes" => flag(&mut cfg.island_show_notes),
                "island-show-system" => flag(&mut cfg.island_show_system),
                "island-priority" => choice(&mut cfg.island_priority, 0, 3),
                "island-fullscreen" => choice(&mut cfg.island_fullscreen, 0, 1),
                "island-maximized" => choice(&mut cfg.island_maximized, 0, 2),
                "island-click" => choice(&mut cfg.island_click, 0, 2),
                "countdown-label" => cfg.countdown_label = unesc(value).chars().take(80).collect(),
                "countdown-date" => {
                    if parse_countdown_date(value).is_some() {
                        cfg.countdown_date = value.to_string();
                    }
                }
                "weather-place" => cfg.weather_place = unesc(value).chars().take(80).collect(),
                "macos-dock-stacks" => flag(&mut cfg.macos_dock_stacks),
                "stack-folder" => {
                    let folder = unesc(value);
                    if !folder.trim().is_empty() && cfg.stack_folders.len() < 8 {
                        cfg.stack_folders.push(folder);
                    }
                }
                "bar-effect-desktop" => {
                    if let Some(v) = BarEffect::parse(value) {
                        cfg.bar_effect_desktop = v;
                    }
                }
                "bar-effect-window" => {
                    if let Some(v) = BarEffect::parse(value) {
                        cfg.bar_effect_window = v;
                    }
                }
                "bar-effect-start" => {
                    if let Some(v) = BarEffect::parse(value) {
                        cfg.bar_effect_start = v;
                    }
                }
                "bar-effect-opacity" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.bar_effect_opacity_pct = v.min(100);
                    }
                }
                "bar-tint" => {
                    if let Ok(v) = value.parse::<u8>() {
                        cfg.bar_tint_pct = v.min(100);
                    }
                }
                _ => {}
            }
        }
        cfg
    }
}

fn playlist_item_from_text(value: &str) -> Option<PlaylistItem> {
    let f = split_escaped(value, '|', 0);
    if f.len() != 5 {
        return None;
    }
    let moods = f[1]
        .split('+')
        .filter_map(MoodProfile::parse)
        .collect();
    Some(PlaylistItem {
        path: unesc(&f[0]),
        moods,
        from_minute: parse_hhmm(&f[2]).unwrap_or(0),
        to_minute: parse_hhmm(&f[3]).unwrap_or(0),
        app: unesc(&f[4]),
    })
}

fn fence_from_text(value: &str) -> Option<Fence> {
    let f = split_escaped(value, '|', 7);
    if f.len() != 7 {
        return None;
    }
    let n = |i: usize| f[i].trim().parse::<i32>().ok();
    Some(Fence {
        title: unesc(&f[0]),
        rect: Rect::new(n(1)?, n(2)?, n(3)?.max(0), n(4)?.max(0)),
        collapsed: parse_bool(&f[5]).unwrap_or(false),
        items: split_list(&f[6]),
    })
}

/// `trigger>action`, e.g. `time:21:00-06:00>profile:malam`, `app:game.exe>focus:1`,
/// `battery-below:20>dark:1`, `charging:1>warm:2700`, `time:07:00-09:00>wallpaper:kerja`.
fn rule_to_text(rule: &AutoRule) -> String {
    let trigger = match &rule.trigger {
        RuleTrigger::Time { from_minute, to_minute } => {
            format!("time:{}-{}", format_hhmm(*from_minute), format_hhmm(*to_minute))
        }
        RuleTrigger::AppForeground(app) => format!("app:{}", esc(app)),
        RuleTrigger::BatteryBelow(pct) => format!("battery-below:{pct}"),
        RuleTrigger::BatteryAbove(pct) => format!("battery-above:{pct}"),
        RuleTrigger::Charging(on) => format!("charging:{}", if *on { 1 } else { 0 }),
    };
    let action = match &rule.action {
        RuleAction::SetProfile(p) => format!("profile:{}", p.as_str()),
        RuleAction::SetDark(on) => format!("dark:{}", if *on { 1 } else { 0 }),
        RuleAction::SetFocus(on) => format!("focus:{}", if *on { 1 } else { 0 }),
        RuleAction::SetNightWarm(Some(k)) => format!("warm:{k}"),
        RuleAction::SetNightWarm(None) => "warm:off".to_string(),
        RuleAction::SetWallpaperTag(tag) => format!("wallpaper:{}", esc(tag)),
    };
    format!("{trigger}>{action}")
}

fn rule_from_text(value: &str) -> Option<AutoRule> {
    let halves = split_escaped(value, '>', 2);
    if halves.len() != 2 {
        return None;
    }
    let (trigger, action) = (halves[0].as_str(), halves[1].as_str());
    let (tkey, tval) = trigger.split_once(':')?;
    let trigger = match tkey.trim() {
        "time" => {
            let (from, to) = tval.split_once('-')?;
            RuleTrigger::Time { from_minute: parse_hhmm(from)?, to_minute: parse_hhmm(to)? }
        }
        "app" => RuleTrigger::AppForeground(unesc(tval)),
        "battery-below" => RuleTrigger::BatteryBelow(tval.trim().parse().ok()?),
        "battery-above" => RuleTrigger::BatteryAbove(tval.trim().parse().ok()?),
        "charging" => RuleTrigger::Charging(parse_bool(tval)?),
        _ => return None,
    };
    let (akey, aval) = action.split_once(':')?;
    let action = match akey.trim() {
        "profile" => RuleAction::SetProfile(MoodProfile::parse(aval)?),
        "dark" => RuleAction::SetDark(parse_bool(aval)?),
        "focus" => RuleAction::SetFocus(parse_bool(aval)?),
        "warm" => {
            if aval.trim().eq_ignore_ascii_case("off") {
                RuleAction::SetNightWarm(None)
            } else {
                RuleAction::SetNightWarm(Some(aval.trim().parse().ok()?))
            }
        }
        "wallpaper" => RuleAction::SetWallpaperTag(unesc(aval)),
        _ => return None,
    };
    Some(AutoRule { trigger, action })
}

// ---------------------------------------------------------------- shell presets

/// One-click shell presets: the whole macOS flavour as one package, or back
/// to the plain Windows look. `Mixed` is the honest answer for everything in
/// between — a preset row must never claim a package that is only half on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShellPreset {
    MacOs,
    Windows,
    Mixed,
}

/// Every `macos-*` switch key, in the order the settings rows show them.
const MACOS_KEYS: [&str; 10] = [
    "macos-dock-magnification",
    "macos-dock-stacks",
    "macos-menu-bar",
    "macos-frosted-glass",
    "macos-mission-control",
    "macos-launchpad",
    "macos-spotlight",
    "macos-stage-manager",
    "macos-genie",
    "macos-rounded-icons",
];

/// The glass desktop widgets that belong to the macOS package.
const GLASS_WIDGET_KEYS: [&str; 5] = ["widget-clock", "widget-calendar", "widget-weather", "widget-system", "widget-music"];

/// The whole macOS package as `personal.txt` pairs: every macOS surface on,
/// hot corners with the macOS assignments, the glass taskbar material, and
/// the glass widgets. The caller adds what is not in this file (the Oxid
/// style, the bar at the bottom, the Dynamic Island, the desk cards).
pub fn macos_preset_pairs() -> Vec<(&'static str, String)> {
    let mut pairs: Vec<(&'static str, String)> = MACOS_KEYS.iter().map(|k| (*k, "1".to_string())).collect();
    pairs.push(("taskbar-type", TaskbarType::DockMenu.as_str().to_string()));
    pairs.push(("hot-corners", "1".to_string()));
    pairs.push(("hot-corner-top-left", HotCornerAction::MissionControl.as_str().to_string()));
    pairs.push(("hot-corner-top-right", HotCornerAction::Spotlight.as_str().to_string()));
    pairs.push(("hot-corner-bottom-left", HotCornerAction::Launchpad.as_str().to_string()));
    pairs.push(("hot-corner-bottom-right", HotCornerAction::Desktop.as_str().to_string()));
    pairs.push(("bar-effect-desktop", BarEffect::Acrylic.as_str().to_string()));
    pairs.push(("bar-effect-window", BarEffect::Blur.as_str().to_string()));
    pairs.push(("bar-effect-start", BarEffect::Acrylic.as_str().to_string()));
    pairs.push(("bar-effect-opacity", "55".to_string()));
    pairs.push(("bar-tint", "35".to_string()));
    pairs.extend(GLASS_WIDGET_KEYS.iter().map(|k| (*k, "1".to_string())));
    pairs
}

/// The plain Windows look as `personal.txt` pairs: every macOS surface and
/// hot corner off, the taskbar material back to the bar's own setting, and
/// the package widgets off. Corner assignments, opacity and tint stay as
/// they are — they mean nothing while their switches are off, and keeping
/// them makes switching back lossless.
pub fn windows_preset_pairs() -> Vec<(&'static str, String)> {
    let mut pairs: Vec<(&'static str, String)> = MACOS_KEYS.iter().map(|k| (*k, "0".to_string())).collect();
    pairs.push(("taskbar-type", TaskbarType::Strip.as_str().to_string()));
    pairs.push(("hot-corners", "0".to_string()));
    pairs.push(("bar-effect-desktop", BarEffect::Off.as_str().to_string()));
    pairs.push(("bar-effect-window", BarEffect::Off.as_str().to_string()));
    pairs.push(("bar-effect-start", BarEffect::Off.as_str().to_string()));
    pairs.extend(GLASS_WIDGET_KEYS.iter().map(|k| (*k, "0".to_string())));
    pairs
}

fn macos_surfaces(cfg: &PersonalConfig) -> [bool; 10] {
    [
        cfg.macos_dock_magnification,
        cfg.macos_dock_stacks,
        cfg.macos_menu_bar,
        cfg.macos_frosted_glass,
        cfg.macos_mission_control,
        cfg.macos_launchpad,
        cfg.macos_spotlight,
        cfg.macos_stage_manager,
        cfg.macos_genie,
        cfg.macos_rounded_icons,
    ]
}

fn glass_widgets(cfg: &PersonalConfig) -> [bool; 5] {
    [cfg.widget_clock, cfg.widget_calendar, cfg.widget_weather, cfg.widget_system, cfg.widget_music]
}

/// Which preset the current state honestly is. `MacOs` needs the whole
/// package in the config plus the Oxid style, the bar at the bottom and the
/// Dynamic Island on; `Windows` needs every package surface, material and
/// widget off, a non-macOS style and the island off (the bar's edge is the
/// user's own choice there). Anything else is `Mixed`.
pub fn classify_preset(cfg: &PersonalConfig, style_is_mac: bool, side_bottom: bool, island_on: bool) -> ShellPreset {
    let mac_package = macos_surfaces(cfg).iter().all(|v| *v)
        && cfg.taskbar_type == TaskbarType::DockMenu
        && cfg.hot_corners
        && cfg.hot_corner_top_left == HotCornerAction::MissionControl
        && cfg.hot_corner_top_right == HotCornerAction::Spotlight
        && cfg.hot_corner_bottom_left == HotCornerAction::Launchpad
        && cfg.hot_corner_bottom_right == HotCornerAction::Desktop
        && cfg.bar_effect_desktop == BarEffect::Acrylic
        && cfg.bar_effect_window == BarEffect::Blur
        && cfg.bar_effect_start == BarEffect::Acrylic
        && cfg.bar_effect_opacity_pct == 55
        && cfg.bar_tint_pct == 35
        && glass_widgets(cfg).iter().all(|v| *v);
    if mac_package && style_is_mac && side_bottom && island_on {
        return ShellPreset::MacOs;
    }
    let windows_package = macos_surfaces(cfg).iter().all(|v| !*v)
        && cfg.taskbar_type == TaskbarType::Strip
        && !cfg.hot_corners
        && cfg.bar_effect_desktop == BarEffect::Off
        && cfg.bar_effect_window == BarEffect::Off
        && cfg.bar_effect_start == BarEffect::Off
        && glass_widgets(cfg).iter().all(|v| !*v);
    if windows_package && !style_is_mac && !island_on {
        return ShellPreset::Windows;
    }
    ShellPreset::Mixed
}

// ---------------------------------------------------------------- backup / restore

/// A personalisation backup is the config text with a recognisable header, so restore can
/// refuse a random text file instead of silently resetting everything to defaults.
pub fn backup_text(cfg: &PersonalConfig) -> String {
    format!("# WinRust backup personalisasi\nbackup-version=1\n{}", cfg.to_text())
}

/// Restore a backup. `None` when the header is missing (not our backup); a backup from a
/// newer version still restores the keys this version understands.
pub fn restore_backup(text: &str) -> Option<PersonalConfig> {
    let is_backup = text.lines().any(|l| l.trim().starts_with("backup-version="));
    if !is_backup {
        return None;
    }
    Some(PersonalConfig::from_text(text))
}

// ---------------------------------------------------------------- one-file theme package

/// A shareable one-file theme package: manifest header + the personalisation config +
/// the asset names it needs. Export and import are pure text transforms; the caller
/// decides where the file lives and whether referenced assets exist.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ThemePackage {
    pub name: String,
    pub author: String,
    pub description: String,
    pub wallpaper: String,
    pub config: PersonalConfig,
}

impl ThemePackage {
    pub fn export_text(&self) -> String {
        format!(
            "# WinRust paket tema\npackage-version=1\npackage-name={}\npackage-author={}\npackage-description={}\npackage-wallpaper={}\n{}",
            esc(&self.name),
            esc(&self.author),
            esc(&self.description),
            esc(&self.wallpaper),
            self.config.to_text()
        )
    }

    /// Import a package. The only hard requirement is a non-empty name; everything else
    /// falls back tolerantly like the config parser.
    pub fn import_text(text: &str) -> Result<ThemePackage, String> {
        let mut pkg = ThemePackage::default();
        for raw in text.lines() {
            let line = raw.trim();
            if let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "package-name" => pkg.name = unesc(value.trim()),
                    "package-author" => pkg.author = unesc(value.trim()),
                    "package-description" => pkg.description = unesc(value.trim()),
                    "package-wallpaper" => pkg.wallpaper = unesc(value.trim()),
                    _ => {}
                }
            }
        }
        if pkg.name.trim().is_empty() {
            return Err("paket tema tanpa nama".to_string());
        }
        pkg.config = PersonalConfig::from_text(text);
        Ok(pkg)
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn minute_windows_wrap_and_hhmm() {
        assert!(minute_in_window(23 * 60, 22 * 60, 6 * 60));
        assert!(minute_in_window(5 * 60, 22 * 60, 6 * 60));
        assert!(!minute_in_window(12 * 60, 22 * 60, 6 * 60));
        assert!(minute_in_window(12 * 60, 0, 0)); // whole day
        assert_eq!(parse_hhmm("07:30"), Some(450));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("pagi"), None);
        assert_eq!(format_hhmm(450), "07:30");
        assert_eq!(format_hhmm(1440 + 65), "01:05");
    }

    #[test]
    fn colour_parse_lerp_transition() {
        assert_eq!(Rgb::parse("#2B6CB0"), Some(Rgb::new(0x2B, 0x6C, 0xB0)));
        assert_eq!(Rgb::parse("#abc"), Some(Rgb::new(0xAA, 0xBB, 0xCC)));
        assert_eq!(Rgb::parse("biru"), None);
        let c = Rgb::new(0x2B, 0x6C, 0xB0);
        assert_eq!(Rgb::from_colorref(c.to_colorref()), c);
        assert_eq!(lerp_rgb(Rgb::new(0, 0, 0), Rgb::new(255, 255, 255), 0.5), Rgb::new(128, 128, 128));
        let frames = transition_frames(Rgb::new(0, 0, 0), Rgb::new(100, 0, 0), 4, Ease::Linear);
        assert_eq!(frames.len(), 5);
        assert_eq!(frames[0], Rgb::new(0, 0, 0));
        assert_eq!(frames[4], Rgb::new(100, 0, 0));
        assert_eq!(transition_frames(c, c, 0, Ease::EaseInOut), vec![c]);
        assert!(approx(ease(Ease::EaseInOut, 0.5), 0.5));
    }

    #[test]
    fn accent_average_and_quantised() {
        let pixels = vec![
            Rgb::new(200, 40, 40),
            Rgb::new(210, 50, 45),
            Rgb::new(190, 35, 35),
            Rgb::new(128, 128, 128), // grey: skipped by quantiser
            Rgb::new(40, 40, 200),
        ];
        let accent = accent_from_pixels(&pixels, 4).unwrap();
        assert!(accent.r > 150 && accent.b < 80, "accent {accent:?}");
        assert_eq!(accent_from_pixels(&[], 4), None);
        let grey = vec![Rgb::new(100, 100, 100), Rgb::new(140, 140, 140)];
        assert_eq!(accent_from_pixels(&grey, 4), Some(Rgb::new(120, 120, 120)));
        assert_eq!(average_rgb(&grey), Some(Rgb::new(120, 120, 120)));
        let readable = readable_accent(Rgb::new(240, 240, 240), Rgb::new(250, 250, 250), 0.3);
        assert!(readable.luminance() < 0.65);
        let on_black = readable_accent(Rgb::new(0, 0, 0), Rgb::new(0, 0, 0), 0.3);
        assert!(on_black.luminance() >= 0.3, "on_black {on_black:?}");
        let glass = glass_color(Rgb::new(255, 0, 0), Rgb::new(0, 0, 0), 50);
        assert_eq!(glass.alpha, 127);
    }

    #[test]
    fn scheduled_theme_and_sunset() {
        let sched = ThemeSchedule::default();
        assert!(!sched.dark_at(12 * 60));
        assert!(sched.dark_at(20 * 60));
        assert!(sched.dark_at(3 * 60));
        assert_eq!(sched.minutes_until_flip(17 * 60), 60);
        assert_eq!(sched.minutes_until_flip(20 * 60), 600);
        let sunset = ThemeSchedule { sunset_minute: Some(17 * 60 + 45), ..sched };
        assert!(sunset.dark_at(18 * 60));
        assert!(!sunset.dark_at(17 * 60));
    }

    #[test]
    fn profiles_and_presets() {
        assert_eq!(MoodProfile::parse("Kerja"), Some(MoodProfile::Kerja));
        assert_eq!(MoodProfile::parse("night"), Some(MoodProfile::Malam));
        assert_eq!(MoodProfile::parse("???"), None);
        assert!(profile_preset(MoodProfile::Game).dark);
        assert!(!profile_preset(MoodProfile::Game).notifications);
        assert_eq!(profile_preset(MoodProfile::Malam).night_warm_k, Some(2700));
        let mut cfg = PersonalConfig::default();
        assert!(cfg.effective_preset().is_none());
        cfg.mood_profile = Some(MoodProfile::Kerja);
        cfg.accent = Some(Rgb::new(1, 2, 3));
        assert_eq!(cfg.effective_preset().unwrap().accent, Rgb::new(1, 2, 3));
    }

    #[test]
    fn focus_and_game_modes() {
        let game = mode_decision(true, true, true, true, true);
        assert_eq!(game.mode, ShellMode::Game);
        assert!(game.pause_wallpaper);
        let focus = mode_decision(true, true, true, false, false);
        assert_eq!(focus.mode, ShellMode::Focus);
        assert!(focus.dim_desktop);
        // Windowed game does not trigger game mode; disabled feature never triggers.
        assert_eq!(mode_decision(false, false, true, true, false).mode, ShellMode::Normal);
        assert_eq!(mode_decision(false, false, false, true, true).mode, ShellMode::Normal);
        assert_eq!(focus_remaining(23 * 60 + 30, 60, 15), 15);
        assert_eq!(focus_remaining(9 * 60, 50, 10 * 60), 0);
    }

    #[test]
    fn playlist_specificity_and_rotation() {
        let items = vec![
            PlaylistItem { path: "umum.jpg".into(), ..Default::default() },
            PlaylistItem {
                path: "malam.jpg".into(),
                moods: vec![MoodProfile::Malam],
                ..Default::default()
            },
            PlaylistItem {
                path: "game.jpg".into(),
                app: "game.exe".into(),
                ..Default::default()
            },
            PlaylistItem {
                path: "pagi-a.jpg".into(),
                from_minute: 5 * 60,
                to_minute: 10 * 60,
                ..Default::default()
            },
            PlaylistItem {
                path: "pagi-b.jpg".into(),
                from_minute: 5 * 60,
                to_minute: 10 * 60,
                ..Default::default()
            },
        ];
        let pick = |m, mood, app, rot| {
            pick_playlist_item(&items, m, mood, app, rot).map(|i| i.path.as_str())
        };
        assert_eq!(pick(12 * 60, None, "", 0), Some("umum.jpg"));
        assert_eq!(pick(22 * 60, Some(MoodProfile::Malam), "", 0), Some("malam.jpg"));
        assert_eq!(pick(22 * 60, Some(MoodProfile::Malam), "GAME.EXE", 0), Some("game.jpg"));
        assert_eq!(pick(7 * 60, None, "", 0), Some("pagi-a.jpg"));
        assert_eq!(pick(7 * 60, None, "", 1), Some("pagi-b.jpg"));
        assert_eq!(pick_playlist_item(&[], 0, None, "", 0), None);
    }

    #[test]
    fn desktops_and_window_placements() {
        let bindings = vec![ActivityDesktop {
            activity: "game".into(),
            desktop_index: 2,
            profile: Some(MoodProfile::Game),
        }];
        assert_eq!(desktop_for_activity(&bindings, "Game", 0), 2);
        assert_eq!(desktop_for_activity(&bindings, "kerja", 1), 1);

        let mut list = Vec::new();
        upsert_placement(
            &mut list,
            WindowPlacement {
                profile: MoodProfile::Kerja,
                monitor_id: "mon1".into(),
                app: "code.exe".into(),
                rect: Rect::new(5000, 100, 800, 600),
                maximized: false,
            },
        );
        upsert_placement(
            &mut list,
            WindowPlacement {
                profile: MoodProfile::Kerja,
                monitor_id: "mon1".into(),
                app: "CODE.EXE".into(),
                rect: Rect::new(10, 10, 800, 600),
                maximized: true,
            },
        );
        assert_eq!(list.len(), 1);
        let work = Rect::new(0, 0, 1920, 1040);
        let got = placement_for(&list, MoodProfile::Kerja, "mon2", "code.exe", work).unwrap();
        assert!(got.maximized);
        assert!(work.contains(got.rect.x, got.rect.y));
        assert!(placement_for(&list, MoodProfile::Game, "mon1", "code.exe", work).is_none());
    }

    #[test]
    fn auto_rules_evaluate() {
        let rules = vec![
            AutoRule {
                trigger: RuleTrigger::Time { from_minute: 21 * 60, to_minute: 6 * 60 },
                action: RuleAction::SetProfile(MoodProfile::Malam),
            },
            AutoRule {
                trigger: RuleTrigger::BatteryBelow(20),
                action: RuleAction::SetDark(true),
            },
            AutoRule {
                trigger: RuleTrigger::AppForeground("game.exe".into()),
                action: RuleAction::SetFocus(true),
            },
            AutoRule {
                trigger: RuleTrigger::BatteryBelow(30),
                action: RuleAction::SetDark(true), // duplicate action, deduped
            },
        ];
        let ctx = RuleContext {
            minute: 22 * 60,
            foreground_app: "game.exe",
            battery_pct: Some(15),
            charging: false,
        };
        let actions = evaluate_rules(&rules, &ctx);
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0], RuleAction::SetProfile(MoodProfile::Malam));
        let calm = RuleContext { minute: 12 * 60, foreground_app: "", battery_pct: None, charging: true };
        assert!(evaluate_rules(&rules, &calm).is_empty());
    }

    #[test]
    fn greeting_and_welcome() {
        assert_eq!(greeting(7 * 60, "Rhdevs"), "Selamat pagi, Rhdevs");
        assert_eq!(greeting(13 * 60, ""), "Selamat siang");
        assert_eq!(greeting(16 * 60, "  "), "Selamat sore");
        assert_eq!(greeting(23 * 60, "Rhdevs"), "Selamat malam, Rhdevs");
        let lines = welcome_lines(7 * 60, "Rhdevs", 3, "cerah 29°C", Some(MoodProfile::Kerja));
        assert_eq!(lines.len(), 4);
        assert_eq!(welcome_lines(7 * 60, "", 0, "", None).len(), 1);
    }

    #[test]
    fn clock_calendar_countdown() {
        let angles = clock_angles(6, 30, 0);
        assert!(approx(angles.hour, 195.0));
        assert!(approx(angles.minute, 180.0));
        assert!(is_leap_year(2024) && !is_leap_year(2026) && is_leap_year(2000));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        // 2026-12-21 is a Monday.
        assert_eq!(weekday(2026, 12, 21), 0);
        assert_eq!(day_of_year(2026, 12, 31), 365);
        let grid = month_grid(2026, 12);
        assert_eq!(grid.len() % 7, 0);
        assert_eq!(grid.iter().filter(|c| c.is_some()).count(), 31);
        assert_eq!(grid[0], None); // 1 Dec 2026 is a Tuesday
        assert_eq!(grid[1], Some(1));
        let now = DateTimeParts { year: 2026, month: 12, day: 21, minute_of_day: 600, second: 0 };
        let target = DateTimeParts { year: 2027, month: 1, day: 1, minute_of_day: 0, second: 0 };
        let cd = countdown_between(now, target);
        assert_eq!((cd.days, cd.hours, cd.passed), (10, 14, false));
        assert!(countdown_between(target, now).passed);
    }

    #[test]
    fn weather_wallpaper_pick() {
        assert_eq!(weather_from_code(0), WeatherKind::Cerah);
        assert_eq!(weather_from_code(63), WeatherKind::Hujan);
        assert_eq!(weather_from_code(95), WeatherKind::BadaiPetir);
        assert_eq!(weather_from_code(1234), WeatherKind::Unknown);
        let candidates = vec!["hujan-malam.jpg".to_string(), "cerah.jpg".to_string()];
        assert_eq!(
            pick_weather_wallpaper(&candidates, 61, 22 * 60).map(|s| s.as_str()),
            Some("hujan-malam.jpg")
        );
        assert!(pick_weather_wallpaper(&candidates, 1234, 12 * 60).is_none());
    }

    #[test]
    fn night_warm_gains_and_fade() {
        let (r, g, b) = kelvin_gains(2700);
        assert!(approx(r, 1.0) && g < 0.85 && b < 0.35, "gains {r} {g} {b}");
        let (_, _, b_day) = kelvin_gains(6500);
        assert!(approx(b_day, 1.0));
        let warmed = apply_warm(Rgb::new(255, 255, 255), 2700);
        assert_eq!(warmed.r, 255);
        assert!(warmed.b < 90);
        assert_eq!(night_warm_at(12 * 60, 21 * 60, 6 * 60, 30, 2700), None);
        assert_eq!(night_warm_at(23 * 60, 21 * 60, 6 * 60, 30, 2700), Some(2700));
        let fading = night_warm_at(21 * 60 + 15, 21 * 60, 6 * 60, 30, 2700).unwrap();
        assert!(fading > 2700 && fading < 6500);
    }

    #[test]
    fn warning_cards_thresholds() {
        let t = WarningThresholds::default();
        assert!(warning_cards(t, Some(80), false, Some(50), false).is_empty());
        assert!(warning_cards(t, Some(15), true, Some(50), false).is_empty()); // charging
        let cards = warning_cards(t, Some(8), false, Some(2), true);
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].severity, Severity::Critical);
        assert_eq!(cards[2].kind, WarningKind::UpdateAvailable);
    }

    #[test]
    fn interactive_corner_deterministic() {
        assert_eq!(plant_stage(0, 0), 0);
        assert_eq!(plant_stage(30, 0), 4);
        assert_eq!(plant_stage(30, 6), 2);
        assert!(plant_height_frac(5) > plant_height_frac(0));
        let fish_a = aquarium_fish(4, 100);
        let fish_b = aquarium_fish(4, 100);
        assert_eq!(fish_a, fish_b);
        assert!(fish_a.iter().all(|f| (0.0..=1.0).contains(&f.x_frac)));
        let stars = stars_for_date(2026, 12, 21, 30);
        assert_eq!(stars, stars_for_date(2026, 12, 21, 30));
        assert_ne!(stars, stars_for_date(2026, 12, 22, 30));
    }

    #[test]
    fn memory_photo_on_this_day() {
        let photos = vec![
            PhotoMemory { path: "a.jpg".into(), year: 2024, month: 12, day: 21 },
            PhotoMemory { path: "b.jpg".into(), year: 2023, month: 12, day: 21 },
            PhotoMemory { path: "c.jpg".into(), year: 2025, month: 6, day: 1 },
        ];
        assert_eq!(pick_memory_photo(&photos, 2026, 12, 21).unwrap().path, "b.jpg");
        let rotated = pick_memory_photo(&photos, 2026, 3, 3).unwrap();
        assert_eq!(rotated, pick_memory_photo(&photos, 2026, 3, 3).unwrap());
        assert!(pick_memory_photo(&[], 2026, 1, 1).is_none());
    }

    #[test]
    fn scratch_board_model_and_text() {
        let mut board = ScratchBoard::default();
        board.add(Stroke {
            points: vec![(0, 0), (1, 1), (50, 50), (51, 51), (100, 0)],
            color: Rgb::new(255, 0, 0),
            width: 3,
        });
        board.add(Stroke { points: vec![(0, 0)], color: Rgb::default(), width: 1 }); // dropped
        assert_eq!(board.strokes.len(), 1);
        let simple = board.strokes[0].simplified(10);
        assert_eq!(simple.points.first(), Some(&(0, 0)));
        assert_eq!(simple.points.last(), Some(&(100, 0)));
        assert!(simple.points.len() < 5);
        assert_eq!(board.strokes[0].bounds(), Some(Rect::new(0, 0, 101, 52)));
        let round = ScratchBoard::from_text(&board.to_text());
        assert_eq!(round, board);
        assert_eq!(ScratchBoard::from_text("sampah\n").strokes.len(), 0);
        assert!(board.undo().is_some());
        assert!(board.undo().is_none());
    }

    #[test]
    fn launcher_parse_and_match() {
        let parsed = parse_command("buka \"file saya.txt\" sekarang");
        assert_eq!(parsed.verb, "buka");
        assert_eq!(parsed.args, vec!["file saya.txt".to_string(), "sekarang".to_string()]);
        assert_eq!(parse_command("   ").verb, "");
        let commands = vec![
            Command { name: "Pengaturan".into(), aliases: vec!["settings".into()], action: "open:settings".into() },
            Command { name: "Pengingat".into(), aliases: vec![], action: "open:reminders".into() },
            Command { name: "Terminal".into(), aliases: vec![], action: "open:terminal".into() },
        ];
        assert_eq!(match_commands(&commands, "").len(), 3);
        assert_eq!(match_commands(&commands, "settings")[0].action, "open:settings");
        assert_eq!(match_commands(&commands, "pgtr")[0].name, "Pengaturan");
        assert!(match_commands(&commands, "xyz").is_empty());
        assert!(fuzzy_score("term", "Terminal").unwrap() > fuzzy_score("tml", "Terminal").unwrap());
    }

    #[test]
    fn hot_corners_and_edge_swipes() {
        let screen = Rect::new(0, 0, 1920, 1080);
        assert_eq!(hot_corner_at(2, 2, screen, 4), Some(Corner::TopLeft));
        assert_eq!(hot_corner_at(1919, 1079, screen, 4), Some(Corner::BottomRight));
        assert_eq!(hot_corner_at(960, 540, screen, 4), None);
        assert_eq!(edge_at(0, 540, screen, 2), Some(Edge::Left));
        assert_eq!(edge_at(960, 540, screen, 2), None);
        assert_eq!(edge_swipe((0, 540), (120, 550), screen, 4, 60), Some(Edge::Left));
        assert_eq!(edge_swipe((0, 540), (30, 700), screen, 4, 60), None);
        assert_eq!(edge_swipe((960, 1079), (960, 900), screen, 4, 60), Some(Edge::Bottom));
    }

    #[test]
    fn panic_snapshot_roundtrip() {
        let snap = DesktopSnapshot {
            profile: Some(MoodProfile::Kerja),
            dark: false,
            wallpaper: "C:\\wall,kerja.jpg".into(),
            open_apps: vec!["code.exe".into(), "browser.exe".into()],
            placements: vec![WindowPlacement {
                profile: MoodProfile::Kerja,
                monitor_id: "mon1".into(),
                app: "code.exe".into(),
                rect: Rect::new(10, 20, 800, 600),
                maximized: false,
            }],
            desktop_index: 1,
        };
        assert_eq!(DesktopSnapshot::from_text(&snap.to_text()), snap);
        let state = panic_hide(snap.clone());
        assert_eq!(state.hidden_apps.len(), 2);
        assert_eq!(panic_restore(state), snap);
    }

    #[test]
    fn icons_heatmap_fences() {
        let sets = vec![ProfileIcons {
            profile: MoodProfile::Game,
            set_name: "neon".into(),
            overrides: vec![("steam.exe".into(), "neon/steam-special".into())],
        }];
        assert_eq!(icon_for(&sets, MoodProfile::Game, "steam.exe"), "neon/steam-special");
        assert_eq!(icon_for(&sets, MoodProfile::Game, "discord.exe"), "neon/discord.exe");
        assert_eq!(icon_for(&sets, MoodProfile::Kerja, "discord.exe"), "discord.exe");

        let samples = vec![
            UsageSample { app: "code.exe".into(), hour: 9, minutes: 50 },
            UsageSample { app: "code.exe".into(), hour: 9, minutes: 10 },
            UsageSample { app: "game.exe".into(), hour: 21, minutes: 30 },
        ];
        let cells = heatmap(&samples);
        assert_eq!(cells[0].minutes, 60);
        assert!(approx(cells[0].intensity, 1.0));
        assert_eq!(top_apps(&samples, 1), vec![("code.exe".to_string(), 60)]);

        let mut fence = Fence {
            title: "Kerja".into(),
            rect: Rect::new(100, 100, 300, 200),
            items: Vec::new(),
            collapsed: false,
        };
        assert!(fence.add_item("code.lnk"));
        assert!(!fence.add_item("CODE.LNK"));
        assert_eq!(fence.item_rects(3, 64, 24).len(), 1);
        let fences = vec![fence];
        assert_eq!(fence_at(&fences, 150, 150), Some(0));
        assert_eq!(fence_at(&fences, 10, 10), None);
        assert_eq!(fence_of_item(&fences, "code.lnk"), Some(0));
    }

    #[test]
    fn free_taskbar_geometry() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let bottom = TaskbarLayout::default();
        assert_eq!(bottom.rect_on(screen), Rect::new(0, 1032, 1920, 48));
        assert_eq!(bottom.work_area(screen).h, 1032);
        let floating = TaskbarLayout {
            position: TaskbarPosition::Left,
            thickness: 56,
            length_pct: 60,
            opacity_pct: 80,
            margin: 10,
        };
        let rect = floating.rect_on(screen);
        assert_eq!(rect.x, 10);
        assert_eq!(rect.w, 56);
        assert_eq!(rect.h, 648);
        assert_eq!(floating.work_area(screen), screen); // floating reserves nothing
        let wild = TaskbarLayout { thickness: 9999, length_pct: 1, ..Default::default() }.sanitized();
        assert_eq!(wild.thickness, 160);
        assert_eq!(wild.length_pct, 10);
    }

    #[test]
    fn lock_assets_and_widgets() {
        let lock = lock_theme_for(MoodProfile::Malam, "malam.jpg");
        assert!(lock.dark && !lock.show_agenda);
        let assets = ThemeAssets::default().resolved_for(MoodProfile::Game);
        assert_eq!(assets.sound_pack, "game");
        let kept = ThemeAssets { sound_pack: "punyaku".into(), ..Default::default() }
            .resolved_for(MoodProfile::Game);
        assert_eq!(kept.sound_pack, "punyaku");

        let agenda = vec![
            AgendaItem { title: "Rapat".into(), start_minute: 9 * 60, end_minute: 10 * 60 },
            AgendaItem { title: "Makan".into(), start_minute: 12 * 60, end_minute: 13 * 60 },
        ];
        assert_eq!(upcoming_agenda(&agenda, 9 * 60 + 30, 5).len(), 2);
        assert_eq!(upcoming_agenda(&agenda, 11 * 60, 5)[0].title, "Makan");
        let reminders = vec![Reminder {
            title: "Minum".into(),
            at_minute: 10 * 60,
            lead_minutes: 15,
            done: false,
        }];
        assert_eq!(due_reminders(&reminders, 9 * 60 + 50).len(), 1);
        assert!(due_reminders(&reminders, 9 * 60).is_empty());
        let night = vec![Reminder {
            title: "Tengah malam".into(),
            at_minute: 10,
            lead_minutes: 15,
            done: false,
        }];
        assert_eq!(due_reminders(&night, 23 * 60 + 58).len(), 1);

        let hours = vec![
            HourlyWeather { hour: 9, temp_c: 29.0, code: 0 },
            HourlyWeather { hour: 15, temp_c: 31.0, code: 63 },
            HourlyWeather { hour: 16, temp_c: 28.0, code: 95 },
        ];
        let summary = summarize_hourly(&hours).unwrap();
        assert_eq!(summary.rainy_hours, 2);
        assert_eq!(summary.worst, WeatherKind::BadaiPetir);
        assert!(approx(summary.max_temp_c, 31.0));

        let net = NetworkWidget {
            ssid: "RumahWiFi".into(),
            signal_pct: 82,
            down_mbps: 45.25,
            up_mbps: 9.8,
        };
        assert!(net.label().contains("45,3") || net.label().contains("45,2"));
        assert!(!widgets_for_profile(MoodProfile::Game).agenda);
        assert!(widgets_for_profile(MoodProfile::Kerja).agenda);
    }

    #[test]
    fn macos_dock_menu_mission_launchpad() {
        assert!(approx(dock_scale(0.0, 1.6, 90.0), 1.6));
        assert!(approx(dock_scale(90.0, 1.6, 90.0), 1.0));
        assert!(dock_scale(45.0, 1.6, 90.0) > 1.0 && dock_scale(45.0, 1.6, 90.0) < 1.6);
        let sizes = dock_icon_sizes(&[0.0, 50.0, 100.0], Some(50.0), 48.0, 1.6, 90.0);
        assert!(sizes[1] > sizes[0] && sizes[1] > sizes[2]);
        assert_eq!(dock_icon_sizes(&[0.0], None, 48.0, 1.6, 90.0), vec![48.0]);

        let bar = Rect::new(0, 0, 800, 28);
        let left: Vec<MenuBarItem> = (0..8)
            .map(|i| MenuBarItem { title: format!("Menu{i}"), width: 100, enabled: true })
            .collect();
        let right = vec![MenuBarItem { title: "WiFi".into(), width: 60, enabled: true }];
        let layout = menu_bar_layout(bar, &left, &right, 10);
        assert_eq!(layout.right[0].x + layout.right[0].w, 790);
        assert!(layout.overflow > 0);
        assert_eq!(layout.left.len() + layout.overflow, 8);

        let grid = mission_control_grid(5, Rect::new(0, 0, 1600, 900), 16);
        assert_eq!(grid.len(), 5);
        assert!(grid.iter().all(|r| r.w > 0 && r.h > 0));
        assert!(mission_control_grid(0, Rect::new(0, 0, 100, 100), 8).is_empty());

        assert_eq!(launchpad_pages(50, 35), 2);
        assert_eq!(launchpad_page_items(50, 35, 1).len(), 15);
        assert!(launchpad_page_items(50, 35, 5).is_empty());
        assert_eq!(launchpad_cell(8, 7), (1, 1));
    }

    #[test]
    fn macos_spotlight_stage_genie_glass() {
        let items = vec![
            SpotlightItem { title: "Pengaturan".into(), keywords: vec!["settings".into()], bonus: 0 },
            SpotlightItem { title: "Terminal".into(), keywords: vec!["shell".into()], bonus: 50 },
            SpotlightItem { title: "Foto".into(), keywords: vec![], bonus: 0 },
        ];
        assert_eq!(spotlight_rank(&items, "settings")[0].title, "Pengaturan");
        assert_eq!(spotlight_rank(&items, "shell")[0].title, "Terminal");
        assert!(spotlight_rank(&items, "zzz").is_empty());

        let windows = vec![
            ("code.exe".to_string(), "main.rs".to_string()),
            ("browser.exe".to_string(), "Berita".to_string()),
            ("code.exe".to_string(), "lib.rs".to_string()),
            ("browser.exe".to_string(), "Video".to_string()),
        ];
        let groups = stage_manager_groups(&windows, "code.exe");
        assert_eq!(groups.stage.len(), 2);
        assert_eq!(groups.strip.len(), 1);
        assert_eq!(groups.strip[0].1.len(), 2);

        let window = Rect::new(400, 200, 800, 600);
        let start = genie_frame(window, (800.0, 1040.0), 0.0);
        let end = genie_frame(window, (800.0, 1040.0), 1.0);
        assert!(approx(start.top_width, 800.0));
        assert!(end.bottom_width < start.bottom_width);
        assert!(end.y > start.y);

        assert!(approx(rounded_icon_radius(100.0, 100), 22.5));
        assert!(approx(rounded_icon_radius(100.0, 0), 0.0));
        let frost = frosted_glass(60, true, Some(Rgb::new(255, 0, 0)));
        assert!(frost.blur_radius > 10.0 && frost.alpha > 120);
        assert!(frosted_glass(0, false, None).alpha < frost.alpha);
    }

    #[test]
    fn config_defaults_all_off() {
        let cfg = PersonalConfig::default();
        assert!(!cfg.scheduled_theme && !cfg.focus_mode && !cfg.game_mode && !cfg.playlist);
        assert!(!cfg.macos_dock_magnification && !cfg.macos_spotlight && !cfg.panic_button);
        assert_eq!(cfg.corner, CornerKind::Off);
        assert!(cfg.mood_profile.is_none() && cfg.accent.is_none());
        assert_eq!(PersonalConfig::from_text(""), cfg);
        assert_eq!(PersonalConfig::from_text("kunci-asing=1\nscheduled-theme=maybe\n"), cfg);
    }

    #[test]
    fn config_roundtrip_full() {
        let mut cfg = PersonalConfig::default();
        cfg.user_name = "Rhdevs, sang dev".into();
        cfg.scheduled_theme = true;
        cfg.schedule.sunset_minute = Some(17 * 60 + 45);
        cfg.accent = Some(Rgb::new(0x2B, 0x6C, 0xB0));
        cfg.glass_accent = true;
        cfg.night_warm = true;
        cfg.assets.sound_pack = "paket saya".into();
        cfg.free_taskbar = true;
        cfg.taskbar.position = TaskbarPosition::Left;
        cfg.taskbar.margin = 8;
        cfg.focus_mode = true;
        cfg.playlist = true;
        cfg.playlist_items.push(PlaylistItem {
            path: "C:\\wall\\malam,1|final.jpg".into(),
            moods: vec![MoodProfile::Malam, MoodProfile::Santai],
            from_minute: 21 * 60,
            to_minute: 6 * 60,
            app: String::new(),
        });
        cfg.mood_profile = Some(MoodProfile::Malam);
        cfg.desktop_per_activity = true;
        cfg.activity_desktops.push(ActivityDesktop {
            activity: "game".into(),
            desktop_index: 2,
            profile: Some(MoodProfile::Game),
        });
        cfg.auto_rules = true;
        cfg.rules.push(AutoRule {
            trigger: RuleTrigger::Time { from_minute: 21 * 60, to_minute: 6 * 60 },
            action: RuleAction::SetProfile(MoodProfile::Malam),
        });
        cfg.rules.push(AutoRule {
            trigger: RuleTrigger::BatteryBelow(20),
            action: RuleAction::SetNightWarm(Some(2700)),
        });
        cfg.corner = CornerKind::Akuarium;
        cfg.fences = true;
        cfg.fence_list.push(Fence {
            title: "Kerja, penting".into(),
            rect: Rect::new(10, 20, 300, 200),
            items: vec!["code.lnk".into(), "catatan,1.txt".into()],
            collapsed: true,
        });
        cfg.macos_dock_magnification = true;
        cfg.macos_frosted_glass = true;
        cfg.hot_corners = true;
        cfg.hot_corner_top_left = HotCornerAction::MissionControl;
        cfg.hot_corner_top_right = HotCornerAction::Spotlight;
        cfg.hot_corner_bottom_left = HotCornerAction::Off;
        cfg.hot_corner_bottom_right = HotCornerAction::Launchpad;
        cfg.widget_clock = true;
        cfg.widget_agenda = true;
        cfg.widget_network = true;
        cfg.widget_sun_moon = true;
        cfg.widget_vinyl = true;
        cfg.widget_orbit = true;
        cfg.widget_polaroid = true;
        cfg.widget_plant = true;
        cfg.widget_aquarium = true;
        cfg.widget_rocket = true;
        cfg.widget_living_weather = true;
        cfg.widget_customize_target = "sun-moon".into();
        cfg.island_position = 2;
        cfg.island_size_pct = 130;
        cfg.island_material = 3;
        cfg.island_color = 6;
        cfg.island_animation = 2;
        cfg.island_expression = true;
        cfg.island_show_transfer = false;
        cfg.island_show_music = false;
        cfg.island_show_timer = false;
        cfg.island_show_notes = false;
        cfg.island_show_system = false;
        cfg.island_priority = 3;
        cfg.island_fullscreen = 1;
        cfg.island_maximized = 2;
        cfg.island_click = 2;
        cfg.weather_place = "Jakarta".into();
        cfg.macos_dock_stacks = true;
        cfg.stack_folders = vec![r"C:\Users\x\Downloads".into(), r"D:\Kerja, penting".into()];
        let text = cfg.to_text();
        assert_eq!(PersonalConfig::from_text(&text), cfg, "roundtrip via:\n{text}");
    }

    #[test]
    fn new_widgets_and_island_defaults_clamp_and_roundtrip() {
        let cfg = PersonalConfig::default();
        assert!(!cfg.any_widget());
        assert_eq!(cfg.widget_customize_target, "clock");
        assert_eq!((cfg.island_position, cfg.island_size_pct, cfg.island_material, cfg.island_color, cfg.island_animation), (0, 100, 0, 0, 0));
        assert!(!cfg.island_expression);
        assert!(cfg.island_show_transfer && cfg.island_show_music && cfg.island_show_timer && cfg.island_show_notes && cfg.island_show_system);
        assert_eq!((cfg.island_priority, cfg.island_fullscreen, cfg.island_maximized, cfg.island_click), (0, 0, 0, 0));
        // every new widget alone counts for any_widget
        for key in ["widget-sun-moon", "widget-vinyl", "widget-orbit", "widget-polaroid", "widget-plant", "widget-aquarium", "widget-rocket", "widget-living-weather"] {
            let on = PersonalConfig::from_text(&format!("{key}=1\n"));
            assert!(on.any_widget(), "{key}");
        }
        // out-of-range numbers clamp to the nearest end, broken ones keep the default
        let clamped = PersonalConfig::from_text(
            "island-position=99\nisland-size-pct=999\nisland-material=-4\nisland-color=42\nisland-animation=3\nisland-priority=-1\nisland-fullscreen=7\nisland-maximized=9\nisland-click=-2\n",
        );
        assert_eq!((clamped.island_position, clamped.island_size_pct, clamped.island_material, clamped.island_color, clamped.island_animation), (2, 130, 0, 6, 2));
        assert_eq!((clamped.island_priority, clamped.island_fullscreen, clamped.island_maximized, clamped.island_click), (0, 1, 2, 0));
        let broken = PersonalConfig::from_text("island-position=atas\nisland-size-pct=\nwidget-customize-target=\nisland-show-music=maybe\n");
        assert_eq!(broken, cfg);
        // the low end of the size range clamps too, and a set target survives
        let small = PersonalConfig::from_text("island-size-pct=10\nwidget-customize-target=living-weather\n");
        assert_eq!(small.island_size_pct, 80);
        assert_eq!(small.widget_customize_target, "living-weather");
        assert_eq!(PersonalConfig::from_text(&small.to_text()), small);
    }

    #[test]
    fn backup_and_theme_package() {
        let mut cfg = PersonalConfig::default();
        cfg.mood_profile = Some(MoodProfile::Santai);
        cfg.scheduled_theme = true;
        let backup = backup_text(&cfg);
        assert_eq!(restore_backup(&backup), Some(cfg.clone()));
        assert_eq!(restore_backup("file teks biasa"), None);

        let pkg = ThemePackage {
            name: "Senja".into(),
            author: "Rhdevs".into(),
            description: "Hangat, tenang".into(),
            wallpaper: "senja.jpg".into(),
            config: cfg,
        };
        let imported = ThemePackage::import_text(&pkg.export_text()).unwrap();
        assert_eq!(imported, pkg);
        assert!(ThemePackage::import_text("scheduled-theme=1\n").is_err());
    }

    #[test]
    fn macos_surfaces_default_off_and_corner_actions_parse() {
        let cfg = PersonalConfig::default();
        assert!(!cfg.any_macos_surface());
        assert_eq!(cfg.hot_corner_action(Corner::TopLeft), HotCornerAction::Desktop);
        assert_eq!(HotCornerAction::parse("mission-control"), Some(HotCornerAction::MissionControl));
        assert_eq!(HotCornerAction::parse("stage"), Some(HotCornerAction::StageManager));
        assert_eq!(HotCornerAction::parse("ngawur"), None);
        for a in HotCornerAction::ALL {
            assert_eq!(HotCornerAction::parse(a.as_str()), Some(a));
        }
        let on = PersonalConfig::from_text("widget-weather=1\nmacos-menu-bar=1\n");
        assert!(on.any_macos_surface() && on.widget_weather && on.macos_menu_bar);
    }

    fn preset_cfg(pairs: &[(&str, String)]) -> PersonalConfig {
        let text = pairs.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>();
        PersonalConfig::from_text(&text)
    }

    #[test]
    fn macos_preset_is_the_whole_package() {
        let pairs = macos_preset_pairs();
        assert_eq!(pairs.len(), 26);
        let mut keys: Vec<&str> = pairs.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), pairs.len(), "no key twice");
        let get = |k: &str| pairs.iter().find(|(pk, _)| *pk == k).map(|(_, v)| v.as_str());
        for k in MACOS_KEYS {
            assert_eq!(get(k), Some("1"), "{k}");
        }
        assert_eq!(get("taskbar-type"), Some("a"));
        assert_eq!(get("hot-corners"), Some("1"));
        assert_eq!(get("hot-corner-top-left"), Some("mission-control"));
        assert_eq!(get("hot-corner-top-right"), Some("spotlight"));
        assert_eq!(get("hot-corner-bottom-left"), Some("launchpad"));
        assert_eq!(get("hot-corner-bottom-right"), Some("desktop"));
        assert_eq!(get("bar-effect-desktop"), Some("acrylic"));
        assert_eq!(get("bar-effect-window"), Some("blur"));
        assert_eq!(get("bar-effect-start"), Some("acrylic"));
        assert_eq!(get("bar-effect-opacity"), Some("55"));
        assert_eq!(get("bar-tint"), Some("35"));
        for k in GLASS_WIDGET_KEYS {
            assert_eq!(get(k), Some("1"), "{k}");
        }
        let cfg = preset_cfg(&pairs);
        assert_eq!(classify_preset(&cfg, true, true, true), ShellPreset::MacOs);
        // each leg of the package matters: style, edge, island
        assert_eq!(classify_preset(&cfg, false, true, true), ShellPreset::Mixed);
        assert_eq!(classify_preset(&cfg, true, false, true), ShellPreset::Mixed);
        assert_eq!(classify_preset(&cfg, true, true, false), ShellPreset::Mixed);
        // and so does every part inside the config
        let mut one_off = cfg.clone();
        one_off.macos_genie = false;
        assert_eq!(classify_preset(&one_off, true, true, true), ShellPreset::Mixed);
        let mut corner = cfg.clone();
        corner.hot_corner_bottom_right = HotCornerAction::Settings;
        assert_eq!(classify_preset(&corner, true, true, true), ShellPreset::Mixed);
        let mut material = cfg.clone();
        material.bar_effect_opacity_pct = 70;
        assert_eq!(classify_preset(&material, true, true, true), ShellPreset::Mixed);
        let mut widget = cfg.clone();
        widget.widget_music = false;
        assert_eq!(classify_preset(&widget, true, true, true), ShellPreset::Mixed);
        // the package shape is type A; B/C under the macOS style is mixed
        let mut wide = cfg;
        wide.taskbar_type = TaskbarType::WideDock;
        assert_eq!(classify_preset(&wide, true, true, true), ShellPreset::Mixed);
    }

    #[test]
    fn taskbar_type_legacy_default_and_round_trip() {
        // no key at all: the pre-key Mac desktop keeps type A
        assert_eq!(PersonalConfig::default().taskbar_type, TaskbarType::DockMenu);
        assert_eq!(PersonalConfig::from_text("macos-menu-bar=1\n").taskbar_type, TaskbarType::DockMenu);
        for t in TaskbarType::ALL {
            assert_eq!(TaskbarType::parse(t.as_str()), Some(t));
            let cfg = PersonalConfig::from_text(&format!("taskbar-type={}\n", t.as_str()));
            assert_eq!(cfg.taskbar_type, t);
            assert!(cfg.to_text().contains(&format!("taskbar-type={}\n", t.as_str())));
            assert_eq!(PersonalConfig::from_text(&cfg.to_text()).taskbar_type, t);
        }
        // a broken value keeps the type already there, like every key here
        assert_eq!(PersonalConfig::from_text("taskbar-type=z\n").taskbar_type, TaskbarType::DockMenu);
        assert_eq!(TaskbarType::parse(" B "), Some(TaskbarType::WideDock));
    }

    #[test]
    fn windows_preset_turns_the_package_off() {
        let pairs = windows_preset_pairs();
        assert_eq!(pairs.len(), 20);
        let get = |k: &str| pairs.iter().find(|(pk, _)| *pk == k).map(|(_, v)| v.as_str());
        for k in MACOS_KEYS {
            assert_eq!(get(k), Some("0"), "{k}");
        }
        assert_eq!(get("taskbar-type"), Some("c"));
        assert_eq!(get("hot-corners"), Some("0"));
        assert_eq!(get("bar-effect-desktop"), Some("off"));
        assert_eq!(get("bar-effect-window"), Some("off"));
        assert_eq!(get("bar-effect-start"), Some("off"));
        for k in GLASS_WIDGET_KEYS {
            assert_eq!(get(k), Some("0"), "{k}");
        }
        // corner assignments and material numbers are left alone on purpose
        assert_eq!(get("hot-corner-top-left"), None);
        assert_eq!(get("bar-effect-opacity"), None);
        assert_eq!(get("bar-tint"), None);
        let cfg = preset_cfg(&pairs);
        assert_eq!(classify_preset(&cfg, false, true, false), ShellPreset::Windows);
        assert_eq!(classify_preset(&cfg, false, false, false), ShellPreset::Windows, "the bar edge is free");
        assert_eq!(classify_preset(&cfg, true, true, false), ShellPreset::Mixed, "Oxid alone is not Windows");
        assert_eq!(classify_preset(&cfg, false, true, true), ShellPreset::Mixed, "the island alone is not Windows");
        let mut one_on = cfg.clone();
        one_on.widget_clock = true;
        assert_eq!(classify_preset(&one_on, false, true, false), ShellPreset::Mixed);
        let mut material = cfg.clone();
        material.bar_effect_start = BarEffect::Acrylic;
        assert_eq!(classify_preset(&material, false, true, false), ShellPreset::Mixed);
        // the strip is part of the package: type A/B is not Windows
        let mut dock = cfg;
        dock.taskbar_type = TaskbarType::DockMenu;
        assert_eq!(classify_preset(&dock, false, true, false), ShellPreset::Mixed);
        // a file with no taskbar-type key reads as type A (the legacy Mac
        // shape), so it is honestly mixed until a preset settles it to c
        assert_eq!(classify_preset(&PersonalConfig::default(), false, true, false), ShellPreset::Mixed);
        let half = PersonalConfig::from_text("macos-menu-bar=1\n");
        assert_eq!(classify_preset(&half, false, true, false), ShellPreset::Mixed);
    }
}
