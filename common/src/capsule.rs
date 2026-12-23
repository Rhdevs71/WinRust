//! The search capsule: named search profiles, query triggers, and
//! point-and-ask (point at something on screen, optionally attach an
//! image of it, ask), as pure logic. The capsule is the one floating
//! search field; a profile decides what it searches and how results
//! rank, a trigger prefix switches profile mid-typing, and
//! point-and-ask turns a screen point/region plus a question into a
//! sendable payload. The caller owns the window, the screenshot and
//! the actual sending; nothing here touches the network, so an image
//! is only ever described, never uploaded by this module.
//!
//! Motion: the capsule morphs between its resting pill and the open
//! field (width/height interpolated with the same ease as the dock
//! groups), and a pointed-at region pulses once to show what was
//! captured. Reduced motion collapses both to the end state.

use crate::dock_groups::ease_out;
use crate::personal::Rect;

/// What a capsule search looks through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Apps,
    Files,
    Settings,
    Web,
    Clipboard,
    /// Point-and-ask: the answer comes from asking about the screen.
    Ask,
}

impl Scope {
    pub const ALL: [Scope; 6] = [Scope::Apps, Scope::Files, Scope::Settings, Scope::Web, Scope::Clipboard, Scope::Ask];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Apps => "apps",
            Scope::Files => "files",
            Scope::Settings => "settings",
            Scope::Web => "web",
            Scope::Clipboard => "clipboard",
            Scope::Ask => "ask",
        }
    }
    pub fn parse(v: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|s| s.as_str() == v.trim().to_ascii_lowercase())
    }
}

/// One named way the capsule searches: which scopes, in which order
/// (earlier ranks higher), and what the empty field says.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CapsuleProfile {
    pub name: String,
    pub scopes: Vec<Scope>,
    pub placeholder: String,
}

impl CapsuleProfile {
    pub fn new(name: &str, scopes: &[Scope], placeholder: &str) -> CapsuleProfile {
        let mut dedup: Vec<Scope> = Vec::new();
        for s in scopes {
            if !dedup.contains(s) {
                dedup.push(*s);
            }
        }
        CapsuleProfile { name: sanitize(name), scopes: dedup, placeholder: sanitize(placeholder) }
    }

    pub fn has(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }

    /// How strongly a result from `scope` ranks in this profile:
    /// earlier scopes outrank later ones, a scope the profile does
    /// not search scores nothing (the caller drops it).
    pub fn scope_weight(&self, scope: Scope) -> i32 {
        match self.scopes.iter().position(|s| *s == scope) {
            Some(i) => (self.scopes.len() - i) as i32 * 100,
            None => 0,
        }
    }
}

/// The built-in profiles, in cycle order. The first is the default:
/// everything local first, web and ask last.
pub fn builtin_profiles() -> Vec<CapsuleProfile> {
    vec![
        CapsuleProfile::new("Semua", &[Scope::Apps, Scope::Files, Scope::Settings, Scope::Clipboard, Scope::Web, Scope::Ask], "Cari aplikasi, berkas, atau tanya"),
        CapsuleProfile::new("Aplikasi", &[Scope::Apps, Scope::Settings], "Cari aplikasi"),
        CapsuleProfile::new("Berkas", &[Scope::Files], "Cari berkas"),
        CapsuleProfile::new("Web", &[Scope::Web, Scope::Ask], "Cari di web"),
        CapsuleProfile::new("Tanya", &[Scope::Ask], "Tunjuk sesuatu, lalu tanya"),
    ]
}

/// The next profile in the cycle (Tab in the capsule), wrapping.
pub fn cycle_profile(profiles: &[CapsuleProfile], current: usize, forward: bool) -> usize {
    if profiles.is_empty() {
        return 0;
    }
    let n = profiles.len() as i32;
    (current as i32 + if forward { 1 } else { -1 }).rem_euclid(n) as usize
}

/// Free text that survives the `|` field encoding and one-line files.
pub fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '|' | '=' | '\n' | '\r')).collect::<String>().trim().chars().take(64).collect()
}

/// Profiles as tolerant text, one per line:
/// `profile=Kerja|apps,files|Cari untuk kerja`. A line with no known
/// scope is skipped; an empty/absent file means the built-ins.
pub fn parse_profiles(text: &str) -> Vec<CapsuleProfile> {
    let mut out: Vec<CapsuleProfile> = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("profile=") else { continue };
        let parts: Vec<&str> = rest.split('|').collect();
        if parts.len() < 2 || sanitize(parts[0]).is_empty() {
            continue;
        }
        let scopes: Vec<Scope> = parts[1].split(',').filter_map(Scope::parse).collect();
        if scopes.is_empty() {
            continue;
        }
        let profile = CapsuleProfile::new(parts[0], &scopes, parts.get(2).copied().unwrap_or(""));
        if let Some(old) = out.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&profile.name)) {
            *old = profile;
        } else {
            out.push(profile);
        }
    }
    if out.is_empty() { builtin_profiles() } else { out }
}

pub fn format_profiles(profiles: &[CapsuleProfile]) -> String {
    profiles
        .iter()
        .map(|p| {
            let scopes: Vec<&str> = p.scopes.iter().map(|s| s.as_str()).collect();
            format!("profile={}|{}|{}\n", sanitize(&p.name), scopes.join(","), sanitize(&p.placeholder))
        })
        .collect()
}

// ---------------------------------------------------------------- query triggers

/// A query after its trigger prefix is read: which scope it forces
/// (None = the active profile decides) and the text to search.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ParsedQuery {
    pub scope: Option<Scope>,
    pub text: String,
}

/// Trigger prefixes typed at the start of the capsule:
/// `a:` apps, `f:` files, `s:` settings, `w:` web, `v:` clipboard,
/// `?` ask. A prefix only counts at the very start and only when
/// something follows it, so a real query like `a: drive` still works
/// (it searches files for "drive" only if the user meant the trigger;
/// `a:` with nothing after is left alone as typed).
pub fn parse_query(raw: &str) -> ParsedQuery {
    let q = raw.trim_start();
    if let Some(rest) = q.strip_prefix('?') {
        let rest = rest.trim();
        if !rest.is_empty() {
            return ParsedQuery { scope: Some(Scope::Ask), text: rest.to_string() };
        }
    }
    let mut chars = q.chars();
    if let (Some(c), Some(':')) = (chars.next(), chars.next()) {
        let scope = match c.to_ascii_lowercase() {
            'a' => Some(Scope::Apps),
            'f' => Some(Scope::Files),
            's' => Some(Scope::Settings),
            'w' => Some(Scope::Web),
            'v' => Some(Scope::Clipboard),
            _ => None,
        };
        if let Some(scope) = scope {
            let rest = q[2..].trim();
            if !rest.is_empty() {
                return ParsedQuery { scope: Some(scope), text: rest.to_string() };
            }
        }
    }
    ParsedQuery { scope: None, text: q.trim().to_string() }
}

/// The point-and-ask command in the capsule: `? <question>` or
/// `tanya <question>` (either alone opens composing with no question
/// yet). Some(question) only for those two commands — a plain search
/// that merely contains the word stays a search, and `tanya` must be
/// the whole first word, so "tanyakan" is not hijacked.
pub fn point_ask_question(raw: &str) -> Option<String> {
    let q = raw.trim();
    if let Some(rest) = q.strip_prefix('?') {
        return Some(rest.trim().to_string());
    }
    let lower = q.to_ascii_lowercase();
    if lower == "tanya" {
        return Some(String::new());
    }
    lower.strip_prefix("tanya ").map(|_| q[6..].trim().to_string())
}

/// Rank one result: the profile's scope weight plus how the title
/// matches (exact > prefix > word prefix > contains), all
/// case-insensitive. Zero means the profile does not search that
/// scope or the title does not match at all.
pub fn score_result(profile: &CapsuleProfile, scope: Scope, title: &str, query: &str) -> i32 {
    let weight = profile.scope_weight(scope);
    let (title, query) = (title.to_ascii_lowercase(), query.trim().to_ascii_lowercase());
    if weight == 0 || query.is_empty() {
        return 0;
    }
    let matched = if title == query {
        50
    } else if title.starts_with(&query) {
        40
    } else if title.split_whitespace().any(|w| w.starts_with(&query)) {
        25
    } else if title.contains(&query) {
        10
    } else {
        return 0;
    };
    weight + matched
}

// ---------------------------------------------------------------- point-and-ask

/// An image attached to a point-and-ask question: described, never
/// read here. The caller captured/cropped it and owns sending it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AskImage {
    pub path: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// The largest image a question may carry; bigger is refused before
/// sending, with the reason, not silently dropped or shrunk here.
pub const ASK_IMAGE_MAX_BYTES: u64 = 10 * 1024 * 1024;

impl AskImage {
    /// Build from a captured file's facts. None when the type is not
    /// an image the ask endpoint can take, the size is over the cap,
    /// or the dimensions are degenerate.
    pub fn new(path: &str, width: u32, height: u32, bytes: u64) -> Option<AskImage> {
        let lower = path.trim().to_ascii_lowercase();
        let mime = if lower.ends_with(".png") {
            "image/png"
        } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            "image/jpeg"
        } else if lower.ends_with(".webp") {
            "image/webp"
        } else if lower.ends_with(".bmp") {
            "image/bmp"
        } else {
            return None;
        };
        if width == 0 || height == 0 || bytes == 0 || bytes > ASK_IMAGE_MAX_BYTES {
            return None;
        }
        Some(AskImage { path: path.trim().to_string(), mime: mime.to_string(), width, height, bytes })
    }
}

/// Where a point-and-ask stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AskState {
    #[default]
    Composing,
    Sending,
    Sent,
    Failed,
}

/// One point-and-ask: the screen point (and optional region) the user
/// pointed at, their question, and an optional image of the region.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PointAsk {
    pub point: (i32, i32),
    pub region: Option<Rect>,
    pub question: String,
    pub image: Option<AskImage>,
    pub state: AskState,
}

impl PointAsk {
    pub fn new(point: (i32, i32)) -> PointAsk {
        PointAsk { point, region: None, question: String::new(), image: None, state: AskState::Composing }
    }

    /// Attach a region the user dragged around the point. A region
    /// that does not contain the point, or has no area, is refused:
    /// the image must show what was pointed at.
    pub fn set_region(&mut self, region: Rect) -> bool {
        if region.w <= 0 || region.h <= 0 || !region.contains(self.point.0, self.point.1) {
            return false;
        }
        self.region = Some(region);
        true
    }

    pub fn attach(&mut self, image: AskImage) {
        self.image = Some(image);
    }

    pub fn detach(&mut self) {
        self.image = None;
    }

    /// Sendable when there is something to ask about: a question, an
    /// image, or both. An image alone asks the default question.
    pub fn can_send(&self) -> bool {
        self.state == AskState::Composing && (!self.question.trim().is_empty() || self.image.is_some())
    }

    /// The question as sent: the user's words, or the default for an
    /// image-only ask. Never empty when `can_send`.
    pub fn effective_question(&self) -> String {
        let q = self.question.trim();
        if q.is_empty() {
            "Apa ini? Jelaskan yang ditunjuk di gambar.".to_string()
        } else {
            q.to_string()
        }
    }

    /// The payload description the sender hands to its transport:
    /// question, point, region and image facts. The image bytes are
    /// the sender's to read from `image.path`; they are not embedded
    /// in this text.
    pub fn payload(&self) -> String {
        let mut out = format!("question={}\npoint={},{}", self.effective_question(), self.point.0, self.point.1);
        if let Some(r) = self.region {
            out.push_str(&format!("\nregion={},{},{}x{}", r.x, r.y, r.w, r.h));
        }
        if let Some(img) = &self.image {
            out.push_str(&format!("\nimage={}|{}|{}x{}|{}", img.path, img.mime, img.width, img.height, img.bytes));
        }
        out
    }

    /// Composing -> Sending -> Sent/Failed. A failed ask returns to
    /// composing with everything intact so the user can retry; a sent
    /// one is final.
    pub fn begin_send(&mut self) -> bool {
        if !self.can_send() {
            return false;
        }
        self.state = AskState::Sending;
        true
    }
    pub fn finish_send(&mut self, ok: bool) {
        if self.state == AskState::Sending {
            self.state = if ok { AskState::Sent } else { AskState::Failed };
        }
    }
    pub fn retry(&mut self) -> bool {
        if self.state != AskState::Failed {
            return false;
        }
        self.state = AskState::Composing;
        true
    }
}

// ---------------------------------------------------------------- motion

/// The capsule's size while it morphs between the resting pill and
/// the open field at `progress` (0 resting, 1 open). Width leads,
/// height follows slightly behind, so it reads as one surface
/// stretching open rather than a box swapping in.
pub fn capsule_size(rest: (i32, i32), open: (i32, i32), progress: f32, reduced_motion: bool) -> (i32, i32) {
    if reduced_motion {
        return open;
    }
    let p = ease_out(progress);
    let late = ease_out((progress * 1.25 - 0.25).clamp(0.0, 1.0));
    let lerp = |a: i32, b: i32, t: f32| a + ((b - a) as f32 * t).round() as i32;
    (lerp(rest.0, open.0, p), lerp(rest.1, open.1, late))
}

/// The corner radius that keeps the capsule a capsule at any size:
/// half the shorter side, so the ends stay round through the morph.
pub fn capsule_radius(w: i32, h: i32) -> i32 {
    (w.min(h).max(0)) / 2
}

/// One pulse around a captured region: the outline inset at
/// `elapsed_ms` of the pulse (negative = outside the region, closing
/// in), and its opacity. After the pulse, or with reduced motion,
/// there is nothing to paint.
pub fn region_pulse(elapsed_ms: u32, duration_ms: u32, reduced_motion: bool) -> Option<(i32, f32)> {
    if reduced_motion || duration_ms == 0 || elapsed_ms >= duration_ms {
        return None;
    }
    let p = elapsed_ms as f32 / duration_ms as f32;
    Some(((-10.0 * (1.0 - ease_out(p))).round() as i32, 1.0 - p))
}

// ---------------------------------------------------------------- thumbnail + send progress

impl AskImage {
    /// The thumbnail size shown in the capsule chip: the image's own
    /// aspect fitted into the chip box, never upscaled, so a wide
    /// capture and a tall one both read as themselves, not as a
    /// generic icon and not cropped.
    pub fn thumbnail_fit(&self, max_w: i32, max_h: i32) -> (i32, i32) {
        if max_w <= 0 || max_h <= 0 {
            return (0, 0);
        }
        let scale = (max_w as f32 / self.width as f32).min(max_h as f32 / self.height as f32).min(1.0);
        (((self.width as f32 * scale).round() as i32).max(1), ((self.height as f32 * scale).round() as i32).max(1))
    }

    /// The chip label under the thumbnail: dimensions and size in
    /// plain units ("300×200 · 48 KB"), decimal comma as Indonesian
    /// writes it.
    pub fn chip_label(&self) -> String {
        let size = if self.bytes < 1000 {
            format!("{} B", self.bytes)
        } else if self.bytes < 1000 * 1000 {
            format!("{} KB", self.bytes / 1000)
        } else {
            let mb = self.bytes as f64 / 1_000_000.0;
            format!("{} MB", format!("{mb:.1}").replace('.', ","))
        };
        format!("{}×{} · {size}", self.width, self.height)
    }
}

impl PointAsk {
    /// Fraction of the attached image sent so far, 0..1; without an
    /// image the question itself is the whole send (0 until sent).
    pub fn send_progress(&self, sent_bytes: u64) -> f32 {
        match (&self.image, self.state) {
            (_, AskState::Sent) => 1.0,
            (Some(img), AskState::Sending) => (sent_bytes as f32 / img.bytes as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// What the honest send target puts on the clipboard next to the
    /// image itself: the question, and where the capture was saved, so
    /// pasting into any chat carries both. Nothing is uploaded.
    pub fn clipboard_text(&self) -> String {
        match &self.image {
            Some(img) => format!("{}\n[{}]", self.effective_question(), img.path),
            None => self.effective_question(),
        }
    }

    /// Cancel a send in flight: back to composing with the question
    /// and image intact, distinct from a failure (nothing went wrong,
    /// the user changed their mind).
    pub fn cancel_send(&mut self) -> bool {
        if self.state != AskState::Sending {
            return false;
        }
        self.state = AskState::Composing;
        true
    }
}

// ---------------------------------------------------------------- banner, one action

/// A banner over the dock / in the capsule: a title, a line of body,
/// and exactly one primary action, always visible. There is no
/// second button to hunt for; dismissing is the banner's own close,
/// and acting or dismissing ends it. Progress, when there is any,
/// runs along the banner's edge as part of its shape.
#[derive(Clone, PartialEq, Debug)]
pub struct Banner {
    pub title: String,
    pub body: String,
    /// The one action's label ("Selesai", "Batal", "Buka").
    pub action: String,
    /// 0..1 along the edge; None = no progress to show.
    pub progress: Option<f32>,
    /// Milliseconds before it folds away on its own; 0 = stays.
    pub ttl_ms: u32,
}

impl Banner {
    pub fn new(title: &str, body: &str, action: &str) -> Banner {
        Banner { title: sanitize(title), body: sanitize(body), action: sanitize(action), progress: None, ttl_ms: 0 }
    }

    pub fn with_progress(mut self, progress: f32) -> Banner {
        self.progress = Some(progress.clamp(0.0, 1.0));
        self
    }

    /// The edge progress line's filled fraction, 0 when none.
    pub fn edge_fraction(&self) -> f32 {
        self.progress.unwrap_or(0.0).clamp(0.0, 1.0)
    }

    pub fn expired(&self, shown_ms: u32) -> bool {
        self.ttl_ms > 0 && shown_ms >= self.ttl_ms
    }
}

/// What the user did with the banner on show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerOutcome {
    Acted,
    Dismissed,
    Expired,
}

/// One banner at a time: a new one queues behind the shown one
/// instead of stacking, and the queue is capped so a burst of events
/// cannot bury the dock. Acting/dismissing/expiring advances it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BannerQueue {
    shown: Option<Banner>,
    waiting: Vec<Banner>,
}

pub const BANNER_QUEUE_MAX: usize = 4;

impl BannerQueue {
    /// Show now when free, else queue. False when the queue is full:
    /// the caller drops (or merges) rather than stacking higher.
    pub fn push(&mut self, banner: Banner) -> bool {
        if self.shown.is_none() {
            self.shown = Some(banner);
            true
        } else if self.waiting.len() < BANNER_QUEUE_MAX {
            self.waiting.push(banner);
            true
        } else {
            false
        }
    }

    pub fn shown(&self) -> Option<&Banner> {
        self.shown.as_ref()
    }

    /// End the shown banner and bring the next one up, if any.
    pub fn resolve(&mut self, _outcome: BannerOutcome) -> Option<&Banner> {
        self.shown = if self.waiting.is_empty() { None } else { Some(self.waiting.remove(0)) };
        self.shown.as_ref()
    }

    pub fn len(&self) -> usize {
        self.shown.is_some() as usize + self.waiting.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---------------------------------------------------------------- spring + hover intent

/// One spring step for the capsule morph: position/velocity toward
/// `target`, the same damped shape the island uses, so the capsule
/// grows as one surface with a hint of settle instead of a linear
/// resize. Returns the new `(position, velocity)`; the caller stops
/// when both are within its epsilon, and reduced motion skips
/// straight to the target.
pub fn spring_step(pos: f32, vel: f32, target: f32, dt_s: f32, reduced_motion: bool) -> (f32, f32) {
    if reduced_motion || dt_s <= 0.0 {
        return (target, 0.0);
    }
    let (stiffness, damping) = (700.0f32, 48.0f32);
    let dt = dt_s.min(0.05); // a stalled frame must not fling it
    let accel = stiffness * (target - pos) - damping * vel;
    let vel = vel + accel * dt;
    (pos + vel * dt, vel)
}

/// Whether a hover may open the capsule/panel yet: a configurable
/// intent delay (330 ms is the studied example) so passing over the
/// edge does not open it, while a click always opens at once.
pub fn hover_opens(hovered_ms: u32, delay_ms: u32, clicked: bool) -> bool {
    clicked || hovered_ms >= delay_ms.min(2000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_rank_local_before_web() {
        let profiles = builtin_profiles();
        assert_eq!(profiles.len(), 5);
        let all = &profiles[0];
        assert!(all.scope_weight(Scope::Apps) > all.scope_weight(Scope::Web));
        assert_eq!(profiles[1].scope_weight(Scope::Files), 0); // Aplikasi does not search files
        assert_eq!(cycle_profile(&profiles, 4, true), 0);
        assert_eq!(cycle_profile(&profiles, 0, false), 4);
        assert_eq!(cycle_profile(&[], 3, true), 0);
    }

    #[test]
    fn profiles_round_trip_and_empty_means_builtins() {
        assert_eq!(parse_profiles(""), builtin_profiles());
        assert_eq!(parse_profiles("profile=Rusak|ngawur|x\n"), builtin_profiles());
        let text = "profile=Kerja|apps,files,apps|Cari kerja\nprofile=kerja|web|Ulang\n";
        let profiles = parse_profiles(text);
        assert_eq!(profiles.len(), 1); // same name replaces, scopes dedupe on build
        assert_eq!(profiles[0].scopes, vec![Scope::Web]);
        let custom = vec![CapsuleProfile::new("Kerja", &[Scope::Apps, Scope::Apps, Scope::Files], "Cari")];
        assert_eq!(custom[0].scopes, vec![Scope::Apps, Scope::Files]);
        assert_eq!(parse_profiles(&format_profiles(&custom)), custom);
    }

    #[test]
    fn triggers_force_a_scope_only_at_the_start() {
        assert_eq!(parse_query("f: laporan"), ParsedQuery { scope: Some(Scope::Files), text: "laporan".into() });
        assert_eq!(parse_query("? ini error apa"), ParsedQuery { scope: Some(Scope::Ask), text: "ini error apa".into() });
        assert_eq!(parse_query("v: alamat"), ParsedQuery { scope: Some(Scope::Clipboard), text: "alamat".into() });
        assert_eq!(parse_query("laporan f: x"), ParsedQuery { scope: None, text: "laporan f: x".into() });
        assert_eq!(parse_query("a:"), ParsedQuery { scope: None, text: "a:".into() });
        assert_eq!(parse_query("  nota  "), ParsedQuery { scope: None, text: "nota".into() });
    }

    #[test]
    fn point_ask_command_is_question_mark_or_tanya_only() {
        assert_eq!(point_ask_question("? ini error apa").as_deref(), Some("ini error apa"));
        assert_eq!(point_ask_question("?").as_deref(), Some(""));
        assert_eq!(point_ask_question("tanya tombol ini buat apa").as_deref(), Some("tombol ini buat apa"));
        assert_eq!(point_ask_question("Tanya").as_deref(), Some(""));
        assert_eq!(point_ask_question("tanyakan ke dia"), None);
        assert_eq!(point_ask_question("cara tanya guru"), None);
        assert_eq!(point_ask_question("nota"), None);
        let mut ask = PointAsk::new((1, 2));
        ask.question = "Ini apa?".into();
        ask.attach(AskImage::new(r"C:\cap\a.png", 10, 10, 100).unwrap());
        assert_eq!(ask.clipboard_text(), "Ini apa?\n[C:\\cap\\a.png]");
    }

    #[test]
    fn scoring_prefers_exact_then_prefix_then_scope() {
        let all = &builtin_profiles()[0];
        assert!(score_result(all, Scope::Apps, "Nota", "nota") > score_result(all, Scope::Apps, "Notaris", "nota"));
        assert!(score_result(all, Scope::Apps, "Buku Nota", "nota") > score_result(all, Scope::Apps, "Anotasi", "nota"));
        assert!(score_result(all, Scope::Apps, "Nota", "nota") > score_result(all, Scope::Web, "Nota", "nota"));
        assert_eq!(score_result(all, Scope::Apps, "Lain", "nota"), 0);
        assert_eq!(score_result(&builtin_profiles()[1], Scope::Files, "Nota", "nota"), 0);
    }

    #[test]
    fn point_ask_needs_a_question_or_an_image_and_keeps_the_point_in_frame() {
        let mut ask = PointAsk::new((500, 400));
        assert!(!ask.can_send());
        assert!(!ask.set_region(Rect::new(0, 0, 100, 100))); // point outside
        assert!(ask.set_region(Rect::new(400, 300, 300, 200)));
        let img = AskImage::new(r"C:\cap\region.png", 300, 200, 48_000).unwrap();
        assert_eq!(img.mime, "image/png");
        ask.attach(img);
        assert!(ask.can_send()); // image alone asks the default
        assert!(ask.effective_question().contains("Apa ini"));
        let payload = ask.payload();
        assert!(payload.contains("point=500,400"));
        assert!(payload.contains("region=400,300,300x200"));
        assert!(payload.contains("image/png"));
        ask.question = "Tombol ini buat apa?".into();
        assert_eq!(ask.effective_question(), "Tombol ini buat apa?");
        assert!(ask.begin_send());
        assert!(!ask.can_send());
        ask.finish_send(false);
        assert_eq!(ask.state, AskState::Failed);
        assert!(ask.retry());
        assert!(ask.begin_send());
        ask.finish_send(true);
        assert_eq!(ask.state, AskState::Sent);
        assert!(!ask.retry());
    }

    #[test]
    fn ask_image_refuses_wrong_type_oversize_and_degenerate() {
        assert!(AskImage::new("x.gif", 10, 10, 100).is_none());
        assert!(AskImage::new("x.png", 0, 10, 100).is_none());
        assert!(AskImage::new("x.jpg", 10, 10, ASK_IMAGE_MAX_BYTES + 1).is_none());
        assert!(AskImage::new("x.webp", 10, 10, ASK_IMAGE_MAX_BYTES).is_some());
    }

    #[test]
    fn capsule_morphs_as_one_surface_and_reduced_motion_snaps() {
        assert_eq!(capsule_size((180, 40), (560, 320), 0.0, false), (180, 40));
        assert_eq!(capsule_size((180, 40), (560, 320), 1.0, false), (560, 320));
        assert_eq!(capsule_size((180, 40), (560, 320), 0.0, true), (560, 320));
        let (w, h) = capsule_size((180, 40), (560, 320), 0.5, false);
        assert!(w > 180 && w < 560 && (40..320).contains(&h));
        assert_eq!(capsule_radius(560, 44), 22);
        let (inset, alpha) = region_pulse(0, 400, false).unwrap();
        assert_eq!(inset, -10);
        assert_eq!(alpha, 1.0);
        assert!(region_pulse(400, 400, false).is_none());
        assert!(region_pulse(0, 400, true).is_none());
    }

    #[test]
    fn thumbnail_keeps_aspect_and_the_chip_reads_plainly() {
        let wide = AskImage::new("a.png", 1920, 1080, 2_800_000).unwrap();
        assert_eq!(wide.thumbnail_fit(96, 64), (96, 54));
        assert_eq!(wide.chip_label(), "1920×1080 · 2,8 MB");
        let small = AskImage::new("a.png", 300, 200, 48_000).unwrap();
        assert_eq!(small.thumbnail_fit(96, 64), (96, 64));
        assert_eq!(small.chip_label(), "300×200 · 48 KB");
        let tiny = AskImage::new("a.png", 40, 30, 900).unwrap();
        assert_eq!(tiny.thumbnail_fit(96, 64), (40, 30)); // never upscaled
    }

    #[test]
    fn send_progress_and_cancel_keep_the_ask_intact() {
        let mut ask = PointAsk::new((10, 10));
        ask.attach(AskImage::new("a.png", 100, 100, 1000).unwrap());
        assert_eq!(ask.send_progress(500), 0.0); // not sending yet
        assert!(ask.begin_send());
        assert_eq!(ask.send_progress(250), 0.25);
        assert_eq!(ask.send_progress(9999), 1.0);
        assert!(ask.cancel_send());
        assert_eq!(ask.state, AskState::Composing);
        assert!(ask.image.is_some() && ask.can_send());
        assert!(!ask.cancel_send()); // nothing in flight
    }

    #[test]
    fn banner_has_one_action_and_the_queue_shows_one_at_a_time() {
        let mut q = BannerQueue::default();
        assert!(q.push(Banner::new("Minum vitamin", "07.00", "Selesai")));
        assert!(q.push(Banner::new("Lagu akan dijeda", "3 detik", "Batal").with_progress(0.5)));
        assert_eq!(q.len(), 2);
        assert_eq!(q.shown().unwrap().action, "Selesai");
        assert_eq!(q.shown().unwrap().edge_fraction(), 0.0);
        let next = q.resolve(BannerOutcome::Acted).unwrap();
        assert_eq!(next.action, "Batal");
        assert_eq!(next.edge_fraction(), 0.5);
        assert!(q.resolve(BannerOutcome::Dismissed).is_none());
        assert!(q.is_empty());
        let mut ttl = Banner::new("x", "", "Buka");
        ttl.ttl_ms = 5000;
        assert!(!ttl.expired(4999) && ttl.expired(5000));
        // the queue caps instead of stacking without bound
        let mut q = BannerQueue::default();
        for _ in 0..=BANNER_QUEUE_MAX {
            assert!(q.push(Banner::new("x", "", "Buka")));
        }
        assert!(!q.push(Banner::new("x", "", "Buka")));
    }

    #[test]
    fn spring_settles_on_target_and_hover_waits_for_intent() {
        let (mut pos, mut vel) = (0.0f32, 0.0f32);
        for _ in 0..240 {
            (pos, vel) = spring_step(pos, vel, 1.0, 1.0 / 120.0, false);
        }
        assert!((pos - 1.0).abs() < 0.01, "{pos}");
        assert_eq!(spring_step(0.0, 0.0, 1.0, 0.016, true), (1.0, 0.0));
        assert!(!hover_opens(200, 330, false));
        assert!(hover_opens(330, 330, false));
        assert!(hover_opens(0, 330, true)); // a click opens at once
    }
}
