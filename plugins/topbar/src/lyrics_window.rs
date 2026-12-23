//! The synced-lyrics window model: word-by-word sweep over the user's own
//! local `.lrc` (found by `winrust_common::media_extras`, parsed by
//! `winrust_common::live_wallpaper::Lrc`), with an optional translation
//! line under the current line, in a window whose shape never shakes.
//!
//! "No shape shake" is a rule of the model, not a painter hope: the
//! window size comes from the config alone (lines visible, font,
//! translation on/off, compact island mode), never from the current
//! line's length or whether this line has a translation. Lines change
//! inside a fixed shape; only opening, closing, or switching compact
//! mode morphs it, on a spring. The sweep itself is monotonic within a
//! line and resets only when the line does.
//!
//! Pure core, host-tested standalone
//! (`rustc --test --cfg lyrics_standalone lyrics_window.rs`); the thin
//! `Lrc`/`LyricsIndex` adapters compile in the real crate. Nothing here
//! fetches lyrics: a track without a local file is an honest empty
//! state, and a translation only ever comes from a second local file
//! the caller pairs with the first.

#![allow(dead_code, unexpected_cfgs)] // standalone host tests use --cfg lyrics_standalone

#[cfg(not(lyrics_standalone))]
use winrust_common::live_wallpaper::Lrc;
#[cfg(not(lyrics_standalone))]
use winrust_common::media_extras::LyricsIndex;

/// Lyrics ready to show: timed lines (sorted, empty text = musical gap),
/// untimed plain lines, the file's offset, and an optional translation
/// aligned by line index (empty string = no translation for that line).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct LyricsSource {
    pub title: String,
    pub artist: String,
    pub offset_ms: i32,
    pub lines: Vec<(u32, String)>,
    pub plain: Vec<String>,
    pub translation: Vec<String>,
}

impl LyricsSource {
    pub fn has_lyrics(&self) -> bool {
        !self.lines.is_empty() || !self.plain.is_empty()
    }
    pub fn translation_at(&self, index: usize) -> Option<&str> {
        self.translation.get(index).map(|s| s.as_str()).filter(|s| !s.trim().is_empty())
    }
}

/// From a parsed `.lrc`, plus its translation twin when the caller found
/// one (same timestamps, aligned by index; a shorter twin just runs out).
#[cfg(not(lyrics_standalone))]
pub fn from_lrc(lrc: &Lrc, translation: Option<&Lrc>) -> LyricsSource {
    LyricsSource {
        title: lrc.title.clone(),
        artist: lrc.artist.clone(),
        offset_ms: lrc.offset_ms,
        lines: lrc.lines.clone(),
        plain: lrc.plain.clone(),
        translation: translation.map(|t| t.lines.iter().map(|(_, s)| s.clone()).collect()).unwrap_or_default(),
    }
}

/// The lyrics for a playing track, from the user's Music folders via
/// `media_extras` (bounded scan, honest None). The caller owns the index
/// and the repaint timer; this only resolves names to a parsed source.
#[cfg(not(lyrics_standalone))]
pub fn load_for_track(index: &mut LyricsIndex, artist: &str, title: &str) -> Option<LyricsSource> {
    let (_, text) = winrust_common::media_extras::lyrics_text(index, artist, title)?;
    let lrc = Lrc::parse(&text);
    lrc.has_lyrics().then(|| from_lrc(&lrc, None))
}

// ---------- word sweep ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WordState {
    Sung,
    Singing,
    Waiting,
}

/// One word of the current line and how far the sweep has eaten it.
/// `frac` is 0..=1 through this word; the painter clips the accent copy
/// of the line to `LyricsFrame::sweep_frac` of its width, and may light
/// the singing word a step brighter.
#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    pub text: String, // with its trailing space, as written
    pub state: WordState,
    pub frac: f32,
}

/// Split a line into words with timing weights. The `.lrc` format's
/// enhanced word tags are stripped by the parser, so word timing is
/// estimated from word length (longer words take longer to sing) — an
/// honest estimate, labelled as such, never presented as file data.
fn word_weights(line: &str) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32)> = Vec::new();
    let mut cur = String::new();
    for c in line.chars() {
        cur.push(c);
        if c == ' ' {
            let weight = cur.trim().chars().count() as f32 + 1.0;
            out.push((std::mem::take(&mut cur), weight));
        }
    }
    if !cur.is_empty() {
        let weight = cur.trim().chars().count() as f32 + 1.0;
        out.push((cur, weight));
    }
    if out.is_empty() && !line.is_empty() {
        out.push((line.to_string(), 1.0));
    }
    out
}

/// The words of `line` at line-progress 0..=1, plus the sweep position
/// as a fraction of the line's characters (what the clip width uses).
/// Monotonic in progress: the sweep never slides backwards in a line.
pub fn sweep_words(line: &str, progress: f32) -> (Vec<Word>, f32, Option<usize>) {
    let weighted = word_weights(line);
    let total_weight: f32 = weighted.iter().map(|(_, w)| w).sum();
    let total_chars = line.chars().count().max(1) as f32;
    if weighted.is_empty() || total_weight <= 0.0 {
        return (Vec::new(), progress.clamp(0.0, 1.0), None);
    }
    let at_weight = progress.clamp(0.0, 1.0) * total_weight;
    let mut words = Vec::with_capacity(weighted.len());
    let mut acc_weight = 0.0f32;
    let mut acc_chars = 0.0f32;
    let mut active = None;
    let mut sweep_frac = progress.clamp(0.0, 1.0);
    for (i, (text, weight)) in weighted.into_iter().enumerate() {
        let chars = text.chars().count() as f32;
        let (state, frac) = if at_weight >= acc_weight + weight {
            (WordState::Sung, 1.0)
        } else if at_weight > acc_weight {
            active = Some(i);
            (WordState::Singing, (at_weight - acc_weight) / weight)
        } else {
            (WordState::Waiting, 0.0)
        };
        if state == WordState::Singing {
            sweep_frac = (acc_chars + frac * chars) / total_chars;
        } else if state == WordState::Sung && active.is_none() {
            sweep_frac = ((acc_chars + chars) / total_chars).min(1.0);
        }
        acc_weight += weight;
        acc_chars += chars;
        words.push(Word { text, state, frac });
    }
    if progress >= 1.0 {
        sweep_frac = 1.0;
    }
    (words, sweep_frac.clamp(0.0, 1.0), active)
}

// ---------- one frame of lyrics ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FrameState {
    /// No local lyrics for this track: say so, show nothing invented.
    Empty,
    /// Timed, first line not started yet (the intro).
    BeforeFirst,
    /// A line is being sung.
    Line,
    /// An instrumental gap inside the file (empty timed line).
    Gap,
    /// Untimed lyrics: a still block, no sweep to fake.
    Plain,
}

#[derive(Clone, PartialEq, Debug)]
pub struct LyricsFrame {
    pub state: FrameState,
    pub index: Option<usize>,
    pub current: String,
    pub translation: Option<String>,
    pub prev: Option<String>,
    pub next: Option<String>,
    /// 0..=1 through the current line (time).
    pub line_progress: f32,
    /// 0..=1 across the current line's characters (the clip width).
    pub sweep_frac: f32,
    pub words: Vec<Word>,
    pub active_word: Option<usize>,
    pub starts_in_ms: u32, // BeforeFirst only
    pub ms_to_next_line: u32,
    pub ms_to_next_word: u32,
    pub ended: bool, // past the last line's nominal tail
}

impl LyricsFrame {
    fn empty() -> LyricsFrame {
        LyricsFrame {
            state: FrameState::Empty, index: None, current: String::new(), translation: None,
            prev: None, next: None, line_progress: 0.0, sweep_frac: 0.0, words: Vec::new(),
            active_word: None, starts_in_ms: 0, ms_to_next_line: 0, ms_to_next_word: 0, ended: false,
        }
    }
}

/// The frame at a playback position. Same timing rules as `Lrc::at`
/// (offset shifts lines sooner, last line rests after a nominal five
/// seconds), plus the word sweep and the neighbours the window shows.
pub fn frame_at(source: &LyricsSource, position_ms: u32) -> LyricsFrame {
    if source.lines.is_empty() {
        if source.plain.is_empty() {
            return LyricsFrame::empty();
        }
        let mut frame = LyricsFrame::empty();
        frame.state = FrameState::Plain;
        frame.current = source.plain.first().cloned().unwrap_or_default();
        frame.next = source.plain.get(1).cloned();
        return frame;
    }
    let pos = (position_ms as i64 + i64::from(source.offset_ms)).max(0) as u32;
    let idx = source.lines.partition_point(|(t, _)| *t <= pos);
    if idx == 0 {
        let mut frame = LyricsFrame::empty();
        frame.state = FrameState::BeforeFirst;
        frame.current = source.lines[0].1.clone();
        frame.translation = source.translation_at(0).map(str::to_string);
        frame.starts_in_ms = source.lines[0].0 - pos;
        frame.ms_to_next_line = frame.starts_in_ms;
        return frame;
    }
    let i = idx - 1;
    let start = source.lines[i].0;
    let next = source.lines.get(i + 1);
    let end = next.map_or(start.saturating_add(5000), |(t, _)| *t).max(start + 1);
    let progress = ((pos.saturating_sub(start)) as f32 / (end - start) as f32).clamp(0.0, 1.0);
    let current = source.lines[i].1.clone();
    let (words, sweep_frac, active_word) = sweep_words(&current, progress);
    // when the sweep crosses into the next word, for an exact timer
    let ms_to_next_word = {
        let weighted = word_weights(&current);
        let total: f32 = weighted.iter().map(|(_, w)| w).sum();
        if total <= 0.0 {
            0
        } else {
            let mut acc = 0.0f32;
            let mut boundary = None;
            for (_, w) in &weighted {
                acc += w;
                let at = start as f32 + (acc / total) * (end - start) as f32;
                if at > pos as f32 {
                    boundary = Some((at - pos as f32).ceil() as u32);
                    break;
                }
            }
            boundary.unwrap_or(0)
        }
    };
    LyricsFrame {
        state: if current.trim().is_empty() { FrameState::Gap } else { FrameState::Line },
        index: Some(i),
        translation: source.translation_at(i).map(str::to_string),
        prev: (0..i).rev().find(|j| !source.lines[*j].1.trim().is_empty()).map(|j| source.lines[j].1.clone()),
        next: next.map(|(_, t)| t.clone()).filter(|t| !t.trim().is_empty())
            .or_else(|| source.lines.iter().skip(i + 1).find(|(_, t)| !t.trim().is_empty()).map(|(_, t)| t.clone())),
        current,
        line_progress: progress,
        sweep_frac,
        words,
        active_word,
        starts_in_ms: 0,
        ms_to_next_line: end.saturating_sub(pos),
        ms_to_next_word,
        ended: next.is_none() && pos >= end,
    }
}

/// Milliseconds until the frame visibly changes: the next word boundary
/// or line change, capped so the sweep stays smooth, 0 = no timer
/// (paused, empty, plain, or ended — idle costs nothing).
pub fn wake_ms(frame: &LyricsFrame, playing: bool) -> u32 {
    if !playing || frame.ended || matches!(frame.state, FrameState::Empty | FrameState::Plain) {
        return 0;
    }
    let next = [frame.ms_to_next_word, frame.ms_to_next_line]
        .into_iter().filter(|ms| *ms > 0).min().unwrap_or(250);
    next.clamp(16, 250)
}

// ---------- window shape: fixed, morphing only on open/close ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LyricsWindowConfig {
    pub width: i32,          // logical px at 100%
    pub lines_visible: u8,   // 1..=5 (prev/current/next around the middle)
    pub font_px: i32,        // current line size
    pub translation: bool,   // reserve the translation row
    pub compact: bool,       // island pill mode: one line, fixed pill
}

impl Default for LyricsWindowConfig {
    fn default() -> LyricsWindowConfig {
        LyricsWindowConfig { width: 520, lines_visible: 3, font_px: 28, translation: true, compact: false }
    }
}

/// Boxes inside the window: (x, y, w, h). Computed from config only —
/// the same for every frame, which is the whole anti-shake point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LyricsLayout {
    pub w: i32,
    pub h: i32,
    pub prev: (i32, i32, i32, i32),
    pub current: (i32, i32, i32, i32),
    pub translation: (i32, i32, i32, i32),
    pub next: (i32, i32, i32, i32),
    pub bar: (i32, i32, i32, i32),
    pub current_px: i32,
    pub side_px: i32,
    pub translation_px: i32,
}

pub fn layout(cfg: &LyricsWindowConfig) -> LyricsLayout {
    if cfg.compact {
        // island pill: one line, translation row reserved at zero —
        // compact never shows it, so its height is simply not there
        let w = cfg.width.clamp(220, 640);
        let h = 44;
        return LyricsLayout {
            w, h,
            prev: (0, 0, 0, 0),
            current: (18, 6, w - 36, 26),
            translation: (0, 0, 0, 0),
            next: (0, 0, 0, 0),
            bar: (18, h - 7, w - 36, 3),
            current_px: 17, side_px: 13, translation_px: 12,
        };
    }
    let w = cfg.width.clamp(280, 960);
    let font = cfg.font_px.clamp(16, 56);
    let side = (font * 62 / 100).clamp(12, 34);
    let trans_px = (font * 58 / 100).clamp(12, 32);
    let pad = 20;
    let inner = w - 2 * pad;
    let lines = cfg.lines_visible.clamp(1, 5);
    let side_h = if lines >= 3 { side + 12 } else { 0 };
    let current_h = font + 18;
    // reserved whether or not this line has a translation: the row
    // appearing and vanishing is exactly the shake being designed out
    let trans_h = if cfg.translation { trans_px + 10 } else { 0 };
    let bar_h = 4;
    let h = pad + side_h + current_h + trans_h + side_h + 12 + bar_h + pad;
    let mut y = pad;
    let prev = (pad, y, inner, side_h);
    y += side_h;
    let current = (pad, y, inner, current_h);
    y += current_h;
    let translation = (pad, y, inner, trans_h);
    y += trans_h;
    let next = (pad, y, inner, side_h);
    y += side_h + 12;
    LyricsLayout {
        w, h, prev, current, translation, next,
        bar: (pad, y, inner, bar_h),
        current_px: font, side_px: side, translation_px: trans_px,
    }
}

/// The window state: config + spring morph for open/close/compact.
/// `target_size` never depends on the frame, so a line change, a long
/// word, or a missing translation cannot move the shape.
#[derive(Clone, Copy, Debug)]
pub struct LyricsWindow {
    pub cfg: LyricsWindowConfig,
    pub open: bool,
    w: f32,
    h: f32,
    vw: f32,
    vh: f32,
    pub opacity: f32,
}

impl LyricsWindow {
    pub fn new(cfg: LyricsWindowConfig) -> LyricsWindow {
        let lay = layout(&cfg);
        LyricsWindow { cfg, open: false, w: lay.w as f32 * 0.92, h: lay.h as f32 * 0.92, vw: 0.0, vh: 0.0, opacity: 0.0 }
    }
    pub fn target_size(&self) -> (f32, f32) {
        let lay = layout(&self.cfg);
        (lay.w as f32, lay.h as f32)
    }
    pub fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }
    /// One morph frame; true when settled (stop the timer). Opening
    /// springs from a slightly smaller, transparent shape; closing
    /// shrinks and fades. Content changes never call this.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        let (tw, th) = self.target_size();
        let goal = if self.open { (tw, th, 1.0f32) } else { (tw * 0.92, th * 0.92, 0.0f32) };
        let (k, c) = (200.0f32, 27.0f32);
        let mut settled = true;
        for (cur, vel, g) in [(&mut self.w, &mut self.vw, goal.0), (&mut self.h, &mut self.vh, goal.1)] {
            let accel = k * (g - *cur) - c * *vel;
            *vel += accel * dt;
            *cur += *vel * dt;
            if (g - *cur).abs() > 0.5 || vel.abs() > 4.0 {
                settled = false;
            }
        }
        // opacity eases, it does not spring (no overshoot past visible)
        let rate = 1.0 - (-dt * 14.0).exp();
        self.opacity += (goal.2 - self.opacity) * rate;
        if (goal.2 - self.opacity).abs() < 0.01 {
            self.opacity = goal.2;
        } else {
            settled = false;
        }
        if settled {
            self.w = goal.0;
            self.h = goal.1;
            self.vw = 0.0;
            self.vh = 0.0;
        }
        settled
    }
    /// Does this frame need a repaint over the previous one? Sweep
    /// movement below a pixel-ish epsilon and identical lines do not.
    pub fn needs_redraw(prev: Option<&LyricsFrame>, frame: &LyricsFrame) -> bool {
        match prev {
            None => true,
            Some(p) => {
                p.state != frame.state
                    || p.index != frame.index
                    || p.current != frame.current
                    || p.translation != frame.translation
                    || p.active_word != frame.active_word
                    || (p.sweep_frac - frame.sweep_frac).abs() > 0.002
            }
        }
    }
}

/// Why the window is empty, for the honest empty state. The painter
/// words it (see `lyricwall::lyrics_empty_text`); these are the plain
/// EN/ID forms for surfaces without `t!`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EmptyReason {
    NoLocalFile,
    FileHasNoLyrics,
}

impl EmptyReason {
    pub fn text_en(self) -> &'static str {
        match self {
            EmptyReason::NoLocalFile => "No lyrics file (.lrc) in your Music folders",
            EmptyReason::FileHasNoLyrics => "The lyrics file for this track has no lines",
        }
    }
    pub fn text_id(self) -> &'static str {
        match self {
            EmptyReason::NoLocalFile => "Tidak ada file lirik (.lrc) di folder Musikmu",
            EmptyReason::FileHasNoLyrics => "File lirik lagu ini tidak punya baris",
        }
    }
}

// Hook notes (for the integrator; this slice edits no island UI):
// - Island Music tab / lyrics window: keep one `LyricsIndex`, resolve
//   the track with `load_for_track` on track change, feed the media
//   session position to `frame_at`, paint `layout(cfg)` boxes with the
//   accent copy of the current line clipped to `sweep_frac`, translation
//   under it (empty row stays reserved), prev/next dimmed, edge/bar at
//   `line_progress`. Timer = `wake_ms(frame, playing)`; 0 = no timer.
// - Translation twin: a second local `.lrc` the caller pairs (e.g.
//   `<name>.id.lrc` beside `<name>.lrc`) parsed and passed to
//   `from_lrc`; no network lyrics in this slice — an online source, if
//   ever added, must be opt-in and off by default like the study says.
// - Shape: size the window from `LyricsWindow::target_size` only and
//   morph with `tick` on open/close/compact; never resize per line.

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> LyricsSource {
        LyricsSource {
            title: "Song".into(),
            artist: "Singer".into(),
            offset_ms: 0,
            lines: vec![
                (1000, "first line here".into()),
                (3000, "second much longer line of words".into()),
                (6000, String::new()), // instrumental gap
                (8000, "last".into()),
            ],
            plain: Vec::new(),
            translation: vec!["baris pertama".into(), String::new(), String::new(), "terakhir".into()],
        }
    }

    #[test]
    fn frame_follows_position_with_neighbours_and_translation() {
        let s = source();
        let before = frame_at(&s, 0);
        assert_eq!(before.state, FrameState::BeforeFirst);
        assert_eq!(before.starts_in_ms, 1000);
        assert_eq!(before.translation.as_deref(), Some("baris pertama"));

        let line = frame_at(&s, 2000); // halfway through line 0
        assert_eq!(line.state, FrameState::Line);
        assert_eq!(line.index, Some(0));
        assert_eq!(line.next.as_deref(), Some("second much longer line of words"));
        assert!((line.line_progress - 0.5).abs() < 0.01);

        let second = frame_at(&s, 4500);
        assert_eq!(second.prev.as_deref(), Some("first line here"));
        assert_eq!(second.translation, None, "untranslated line: row stays, text empty");

        let gap = frame_at(&s, 7000);
        assert_eq!(gap.state, FrameState::Gap);
        assert_eq!(gap.next.as_deref(), Some("last"));

        let last = frame_at(&s, 20_000);
        assert_eq!(last.index, Some(3));
        assert!(last.ended && last.line_progress == 1.0);
        assert_eq!(wake_ms(&last, true), 0, "ended: no timer");
        assert_eq!(wake_ms(&line, false), 0, "paused: no timer");
        assert!(wake_ms(&line, true) >= 16);
    }

    #[test]
    fn word_sweep_is_monotonic_and_weighted() {
        let line = "a muchlongerword end";
        let mut last_frac = 0.0f32;
        let mut last_active = 0usize;
        for step in 0..=20 {
            let progress = step as f32 / 20.0;
            let (words, frac, active) = sweep_words(line, progress);
            assert_eq!(words.len(), 3);
            assert!(frac >= last_frac, "sweep never slides back: {frac} < {last_frac}");
            if let Some(a) = active {
                assert!(a >= last_active, "active word only moves forward");
                last_active = a;
                assert_eq!(words[a].state, WordState::Singing);
            }
            last_frac = frac;
        }
        assert_eq!(last_frac, 1.0);
        // the long word owns most of the time: at 30% we are inside it
        let (_, _, active) = sweep_words(line, 0.30);
        assert_eq!(active, Some(1));
        let (words, frac, _) = sweep_words("", 0.5);
        assert!(words.is_empty() && frac == 0.5);
    }

    #[test]
    fn shape_never_shakes_between_lines() {
        let cfg = LyricsWindowConfig::default();
        let lay = layout(&cfg);
        let s = source();
        // every frame of the song, long lines, gaps, missing
        // translations: one shape, from config alone
        for pos in (0..14_000).step_by(250) {
            let _frame = frame_at(&s, pos);
            assert_eq!(layout(&cfg), lay, "layout moved at {pos} ms");
        }
        // translation row is reserved even when the line has none
        assert!(lay.translation.3 > 0);
        let no_trans = layout(&LyricsWindowConfig { translation: false, ..cfg });
        assert_eq!(no_trans.translation.3, 0);
        assert!(no_trans.h < lay.h);
        // compact island pill: fixed, one line
        let compact = layout(&LyricsWindowConfig { compact: true, ..cfg });
        assert_eq!(compact.h, 44);
        assert_eq!(compact.prev.3, 0);
        // boxes stay inside the window
        for b in [lay.prev, lay.current, lay.translation, lay.next, lay.bar] {
            assert!(b.0 >= 0 && b.1 >= 0 && b.0 + b.2 <= lay.w && b.1 + b.3 <= lay.h, "{b:?}");
        }
    }

    #[test]
    fn window_morphs_open_and_close_then_rests() {
        let mut win = LyricsWindow::new(LyricsWindowConfig::default());
        assert_eq!(win.opacity, 0.0);
        win.open = true;
        let mut frames = 0;
        while !win.tick(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 240, "settles within four seconds");
        }
        assert_eq!(win.size(), win.target_size());
        assert_eq!(win.opacity, 1.0);
        // a line change is not a morph: target is config-only
        let before = win.target_size();
        let _ = frame_at(&source(), 4500);
        assert_eq!(win.target_size(), before);
        win.open = false;
        while !win.tick(1.0 / 60.0) {}
        assert_eq!(win.opacity, 0.0);
        assert!(win.size().0 < before.0, "closed rests smaller, ready to grow");
    }

    #[test]
    fn plain_and_empty_are_honest() {
        let plain = LyricsSource { plain: vec!["one".into(), "two".into()], ..Default::default() };
        let frame = frame_at(&plain, 60_000);
        assert_eq!(frame.state, FrameState::Plain);
        assert_eq!(frame.sweep_frac, 0.0, "untimed text gets no fake sweep");
        assert_eq!(wake_ms(&frame, true), 0);
        let empty = frame_at(&LyricsSource::default(), 0);
        assert_eq!(empty.state, FrameState::Empty);
        assert!(EmptyReason::NoLocalFile.text_id().contains("folder Musik"));
        // redraw only on visible change
        let a = frame_at(&source(), 2000);
        let b = frame_at(&source(), 2001);
        assert!(!LyricsWindow::needs_redraw(Some(&a), &b) || (a.sweep_frac - b.sweep_frac).abs() > 0.002);
        assert!(LyricsWindow::needs_redraw(None, &a));
        assert!(LyricsWindow::needs_redraw(Some(&a), &frame_at(&source(), 4500)));
    }
}
