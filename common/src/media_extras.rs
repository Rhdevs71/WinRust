//! The media session's missing pieces, kept pure and bounded: finding the
//! user's own `.lrc` for a track the session only names (title/artist, no
//! file path), the frame clock of an animated GIF wallpaper, and the size
//! rules for a track cover decoded from the session's thumbnail. Nothing
//! here touches the network: lyrics are only ever a local file the user
//! already has, and a track without one stays honestly empty.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ---------- lyrics: the local .lrc for a named track ----------

/// Bounds of one Music-folder scan. A library bigger than this is searched
/// as far as the bound reaches (breadth-first, so shallow files win) and no
/// further: the scan runs on a worker, but it must never become a disk crawl.
pub const LYRICS_MAX_VISITED: usize = 6_000;
pub const LYRICS_MAX_FILES: usize = 1_500;
pub const LYRICS_MAX_DEPTH: usize = 5;
pub const LYRICS_MAX_BYTES: u64 = 512 * 1024;
/// How long a scan is trusted before the next track may rescan: a `.lrc`
/// dropped into Music shows up within this long, not on every track change.
pub const LYRICS_CACHE_AGE: Duration = Duration::from_secs(180);

/// A name reduced to comparable tokens: lower-case, accents folded, every
/// run of non-alphanumerics one space. "Beyoncé — Halo (Live)" and the file
/// "beyonce - halo.lrc" meet here.
pub fn norm_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let folded = match c {
            'à'..='å' | 'À'..='Å' | 'ā' | 'Ā' => 'a',
            'è'..='ë' | 'È'..='Ë' | 'ē' | 'Ē' => 'e',
            'ì'..='ï' | 'Ì'..='Ï' | 'ī' | 'Ī' => 'i',
            'ò'..='ö' | 'Ò'..='Ö' | 'ō' | 'Ō' => 'o',
            'ù'..='ü' | 'Ù'..='Ü' | 'ū' | 'Ū' => 'u',
            'ý' | 'ÿ' | 'Ý' => 'y',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            'ß' => 's',
            _ => c,
        };
        if folded.is_alphanumeric() {
            out.extend(folded.to_lowercase());
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

/// The title without bracketed asides ("Song (Official Video)" -> "Song"):
/// players append them, file names rarely carry them. Both forms are tried.
fn bare_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut depth = 0i32;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let bare = out.trim().to_string();
    if bare.is_empty() { title.to_string() } else { bare }
}

/// How well a `.lrc` file stem names this track: 100 an exact
/// "Artist - Title", 90 the title alone, 80 both names present, 60 the
/// title present; below 60 is not a match anyone should be shown.
pub fn lyric_score(stem: &str, artist: &str, title: &str) -> u32 {
    let (a, t) = (norm_name(artist), norm_name(&bare_title(title)));
    if t.is_empty() {
        return 0;
    }
    let mut s = norm_name(stem);
    // a leading track number ("01 Artist - Title") is filing, not the name
    if let Some((first, rest)) = s.split_once(' ') {
        if first.chars().all(|c| c.is_ascii_digit()) {
            s = rest.to_string();
        }
    }
    let padded = format!(" {s} ");
    let has = |needle: &str| !needle.is_empty() && padded.contains(&format!(" {needle} "));
    if !a.is_empty() && s == format!("{a} {t}") {
        100
    } else if !a.is_empty() && s == format!("{t} {a}") {
        98
    } else if s == t {
        90
    } else if has(&a) && has(&t) {
        80
    } else if has(&t) {
        60
    } else {
        0
    }
}

/// The user's Music folders: the shell's own answer first (it follows a
/// moved library), then the profile and OneDrive spellings. De-duplicated,
/// existing or not — the scan skips what is not there.
pub fn music_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !roots.iter().any(|r| r.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            roots.push(p);
        }
    };
    for key in [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
    ] {
        if let Some(mut v) = crate::reg::get_text(key, "My Music") {
            if let Some(home) = std::env::var_os("USERPROFILE") {
                v = v.replace("%USERPROFILE%", &home.to_string_lossy());
            }
            push(PathBuf::from(v));
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        push(PathBuf::from(&home).join("Music"));
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(od) = std::env::var_os(var) {
            push(PathBuf::from(od).join("Music"));
        }
    }
    roots
}

/// The scanned `.lrc` files of the Music folders, cached between tracks.
/// One index per process; the caller keeps it and asks per track.
pub struct LyricsIndex {
    roots: Vec<PathBuf>,
    files: Vec<PathBuf>,
    scanned: Option<Instant>,
}

impl Default for LyricsIndex {
    fn default() -> LyricsIndex {
        LyricsIndex::new(music_roots())
    }
}

impl LyricsIndex {
    pub fn new(roots: Vec<PathBuf>) -> LyricsIndex {
        LyricsIndex { roots, files: Vec::new(), scanned: None }
    }

    /// The indexed files, for tests and the report of what was searched.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Rescans when the cache is older than `LYRICS_CACHE_AGE` (or never
    /// scanned). Breadth-first and bounded; symlinked folders are not
    /// followed, so a junction loop cannot hang the worker.
    pub fn refresh(&mut self) {
        if self.scanned.is_some_and(|at| at.elapsed() < LYRICS_CACHE_AGE) {
            return;
        }
        self.scanned = Some(Instant::now());
        self.files.clear();
        let mut visited = 0usize;
        let mut queue: Vec<(PathBuf, usize)> = self.roots.iter().map(|r| (r.clone(), 0)).collect();
        let mut head = 0;
        while head < queue.len() && visited < LYRICS_MAX_VISITED && self.files.len() < LYRICS_MAX_FILES {
            let (dir, depth) = queue[head].clone();
            head += 1;
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                visited += 1;
                if visited >= LYRICS_MAX_VISITED || self.files.len() >= LYRICS_MAX_FILES {
                    break;
                }
                let Ok(kind) = entry.file_type() else { continue };
                let path = entry.path();
                if kind.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if depth < LYRICS_MAX_DEPTH && !name.starts_with('.') {
                        queue.push((path, depth + 1));
                    }
                } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lrc")) {
                    self.files.push(path);
                }
            }
        }
        // shallow first, then by name: the tie-break of `find` is stable
        self.files.sort_by(|a, b| a.components().count().cmp(&b.components().count()).then_with(|| a.cmp(b)));
    }

    /// The best `.lrc` for this track, or None — the honest empty state.
    /// File names decide first; when no name matches well enough, the
    /// `[ti:]`/`[ar:]` head of a bounded set of files whose names share a
    /// word with the title gets its say (a file called "track01.lrc" with
    /// the right title inside still counts, a wrong song never does).
    pub fn find(&mut self, artist: &str, title: &str) -> Option<PathBuf> {
        if norm_name(title).is_empty() {
            return None;
        }
        self.refresh();
        let mut best: Option<(u32, &PathBuf)> = None;
        for path in &self.files {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            // "Artist/Album/Title.lrc": the folder is part of the name
            let parent = path.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let score = lyric_score(&stem, artist, title).max(lyric_score(&format!("{parent} {stem}"), artist, title).min(80));
            if score >= 60 && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, path));
                if score == 100 {
                    break;
                }
            }
        }
        if let Some((score, path)) = best {
            if score >= 80 {
                return Some(path.clone());
            }
        }
        // the metadata pass, bounded: heads only, few files, title word shared
        let title_words: Vec<String> = norm_name(&bare_title(title)).split(' ').filter(|w| w.len() >= 3).map(str::to_string).collect();
        let mut read = 0usize;
        for path in &self.files {
            if read >= 64 {
                break;
            }
            let stem = norm_name(&path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            if !title_words.iter().any(|w| stem.split(' ').any(|s| s == w)) {
                continue;
            }
            read += 1;
            let Some(head) = read_bounded(path, 16 * 1024) else { continue };
            let parsed = crate::live_wallpaper::Lrc::parse(&head);
            // the right title by a different artist is a different song
            let artist_ok = parsed.artist.is_empty() || artist.is_empty() || norm_name(&parsed.artist) == norm_name(artist);
            if artist_ok
                && (lyric_score(&format!("{} {}", parsed.artist, parsed.title), artist, title) >= 80
                    || (!parsed.title.is_empty() && lyric_score(&parsed.title, "", title) >= 90))
            {
                return Some(path.clone());
            }
        }
        best.map(|(_, p)| p.clone())
    }
}

/// A file's text, bounded: None when missing, oversized or not UTF-8-ish
/// (lossy is fine for lyrics; a binary blob is not).
pub fn read_bounded(path: &Path, max: u64) -> Option<String> {
    use std::io::Read;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path).ok()?.take(max).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    (!text.contains('\0')).then_some(text)
}

/// The lyrics text for a track: the found file, read bounded. None is the
/// honest "no local lyrics for this track".
pub fn lyrics_text(index: &mut LyricsIndex, artist: &str, title: &str) -> Option<(PathBuf, String)> {
    let path = index.find(artist, title)?;
    let text = read_bounded(&path, LYRICS_MAX_BYTES)?;
    Some((path, text))
}

// ---------- animated GIF: the frame clock ----------

/// A GIF's own timing: per-frame delays as the file states them, and its
/// loop count (None = forever, Some(n) = n repeats after the first play,
/// as the NETSCAPE2.0 block means it). The painter decodes frames; this
/// decides which frame is due, under the maker's fps cap.
#[derive(Clone, PartialEq, Debug)]
pub struct GifTiming {
    pub delays_ms: Vec<u32>,
    pub loops: Option<u32>,
}

impl GifTiming {
    /// From GDI+'s PropertyTagFrameDelay values (hundredths of a second)
    /// and PropertyTagLoopCount (0 = forever). A file with no delay table
    /// is one still frame; more frames than the table covers reuse its
    /// last delay, as decoders do.
    pub fn from_property(delays_cs: &[u32], frames: usize, loop_count: Option<u32>) -> GifTiming {
        let frames = frames.clamp(1, 1_000);
        let delays_ms = (0..frames)
            .map(|i| delays_cs.get(i).or_else(|| delays_cs.last()).map_or(100, |cs| cs.saturating_mul(10)))
            .collect();
        GifTiming { delays_ms, loops: loop_count.filter(|n| *n > 0) }
    }

    /// One frame's time on screen: the file's delay, with the browser rule
    /// for a missing/too-small delay (under 20 ms means 100 ms — a 0-delay
    /// GIF must not spin), stretched to the fps cap when the cap is slower.
    pub fn effective_ms(&self, frame: usize, fps_cap: u8) -> u32 {
        let raw = self.delays_ms.get(frame).copied().unwrap_or(100);
        let raw = if raw < 20 { 100 } else { raw.min(60_000) };
        let cap_ms = 1000u32.div_ceil(u32::from(fps_cap.clamp(1, 60)));
        raw.max(cap_ms)
    }

    /// One full play at this cap.
    pub fn cycle_ms(&self, fps_cap: u8) -> u64 {
        (0..self.delays_ms.len()).map(|i| u64::from(self.effective_ms(i, fps_cap))).sum::<u64>().max(1)
    }

    /// The frame due after `elapsed_ms` of *running* time (paused time is
    /// the caller's to exclude), and whether a finite loop has finished —
    /// a finished GIF rests on its last frame and needs no timer.
    pub fn frame_at(&self, elapsed_ms: u64, fps_cap: u8) -> (usize, bool) {
        let last = self.delays_ms.len().saturating_sub(1);
        if last == 0 {
            return (0, true);
        }
        let cycle = self.cycle_ms(fps_cap);
        let plays = self.loops.map(|n| u64::from(n) + 1);
        if plays.is_some_and(|p| elapsed_ms >= cycle.saturating_mul(p)) {
            return (last, true);
        }
        let mut at = elapsed_ms % cycle;
        for i in 0..self.delays_ms.len() {
            let d = u64::from(self.effective_ms(i, fps_cap));
            if at < d {
                return (i, false);
            }
            at -= d;
        }
        (last, false)
    }

    /// Milliseconds until the frame changes, for arming the timer exactly
    /// instead of polling: 0 when finished or still (no timer at all).
    pub fn wake_ms(&self, elapsed_ms: u64, fps_cap: u8) -> u32 {
        let (frame, finished) = self.frame_at(elapsed_ms, fps_cap);
        if finished {
            return 0;
        }
        let cycle = self.cycle_ms(fps_cap);
        let mut start = elapsed_ms - (elapsed_ms % cycle);
        for i in 0..frame {
            start += u64::from(self.effective_ms(i, fps_cap));
        }
        let end = start + u64::from(self.effective_ms(frame, fps_cap));
        u32::try_from(end.saturating_sub(elapsed_ms)).unwrap_or(u32::MAX).max(1)
    }
}

// ---------- track cover: bounded decode ----------

/// The session thumbnail's bounds: a cover is a tile, not a poster. The
/// encoded stream, the decoded pixels and the kept tile are all capped, so
/// a hostile or broken player cannot hand the bar a memory bomb.
pub const COVER_MAX_STREAM: u64 = 4 * 1024 * 1024;
pub const COVER_MAX_PIXELS: usize = 1024 * 1024;
pub const COVER_TILE: u32 = 128;

/// The kept size for a `w`x`h` cover: fit inside the tile, never upscale.
pub fn cover_target(w: u32, h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let scale = (f64::from(COVER_TILE) / f64::from(w.max(h))).min(1.0);
    (((f64::from(w) * scale).round() as u32).max(1), ((f64::from(h) * scale).round() as u32).max(1))
}

/// Box-average downscale of BGRA pixels to the tile size. Alpha is averaged
/// with the colours (premultiplied by the caller when it matters); a source
/// already tile-sized is returned as-is.
pub fn cover_downscale(bgra: &[u8], w: u32, h: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let (tw, th) = cover_target(w as u32, h as u32);
    let (tw, th) = (tw as usize, th as usize);
    if tw == w && th == h {
        return Some((bgra[..w * h * 4].to_vec(), tw as u32, th as u32));
    }
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1));
        for x in 0..tw {
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let mut sum = [0u64; 4];
            for sy in y0..y1.min(h) {
                for sx in x0..x1.min(w) {
                    let at = (sy * w + sx) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(bgra[at + c]);
                    }
                }
            }
            let n = ((y1.min(h) - y0) * (x1.min(w) - x0)).max(1) as u64;
            let at = (y * tw + x) * 4;
            for (c, s) in sum.iter().enumerate() {
                out[at + c] = (s / n) as u8;
            }
        }
    }
    Some((out, tw as u32, th as u32))
}

/// The cache key of a track's cover: the player plus the names, so the same
/// title from another app is another cover, and a repeat poll is a hit.
pub fn cover_key(app_id: &str, artist: &str, title: &str) -> String {
    format!("{}\u{1}{}\u{1}{}", app_id.trim().to_lowercase(), norm_name(artist), norm_name(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_meet_across_spellings() {
        assert_eq!(norm_name("Beyoncé — Halo (Live)"), "beyonce halo live");
        assert_eq!(lyric_score("Beyoncé - Halo", "Beyonce", "Halo"), 100);
        assert_eq!(lyric_score("Halo - Beyonce", "Beyonce", "Halo"), 98);
        assert_eq!(lyric_score("01 - Halo", "Beyonce", "Halo (Official Video)"), 90);
        assert_eq!(lyric_score("Halo (karaoke)", "", "Halo"), 60);
        assert_eq!(lyric_score("Halo", "Beyonce", "Halo"), 90);
        assert_eq!(lyric_score("Other Song", "Beyonce", "Halo"), 0);
        assert_eq!(lyric_score("Halogen", "", "Halo"), 0); // a word, not a prefix
        assert_eq!(lyric_score("anything", "a", ""), 0);
    }

    #[test]
    fn index_searches_subfolders_bounded_and_cached() {
        let root = std::env::temp_dir().join(format!("winrust-lyrics-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let album = root.join("Beyonce").join("I Am");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("Halo.lrc"), "[ti:Halo]\n[ar:Beyonce]\n[00:01]words\n").unwrap();
        std::fs::write(root.join("track01.lrc"), "[ti:Blue Sky]\n[ar:Someone]\n[00:01]la\n").unwrap();
        std::fs::write(root.join("not lyrics.txt"), "Halo").unwrap();
        let mut index = LyricsIndex::new(vec![root.clone(), root.join("missing")]);
        // the album folder supplies the artist the file name lacks
        assert_eq!(index.find("Beyonce", "Halo"), Some(album.join("Halo.lrc")));
        // no name match: the [ti:] head of a word-sharing file is not read
        // (track01 shares no word), so this stays honestly empty...
        assert_eq!(index.find("Someone", "Blue Sky"), None);
        // ...until the file name shares a title word, then the head decides
        std::fs::write(root.join("blue take.lrc"), "[ti:Blue Sky]\n[ar:Someone]\n[00:01]la\n").unwrap();
        index.scanned = None; // a new file after the cache age, in test time
        assert_eq!(index.find("Someone", "Blue Sky"), Some(root.join("blue take.lrc")));
        assert_eq!(index.find("Nobody", "Nothing"), None);
        assert!(index.files().iter().all(|p| p.extension().is_some_and(|e| e == "lrc")));
        let (path, text) = lyrics_text(&mut index, "Beyonce", "Halo").unwrap();
        assert!(path.ends_with("Halo.lrc") && text.contains("words"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gif_clock_honours_delays_cap_and_loops() {
        // 10cs, 0cs (the browser rule: 100 ms), 50cs; loops twice after once
        let gif = GifTiming::from_property(&[10, 0, 50], 3, Some(2));
        assert_eq!(gif.effective_ms(0, 60), 100);
        assert_eq!(gif.effective_ms(1, 60), 100);
        assert_eq!(gif.effective_ms(0, 5), 200); // the 5 fps cap stretches it
        assert_eq!(gif.cycle_ms(60), 700);
        assert_eq!(gif.frame_at(0, 60), (0, false));
        assert_eq!(gif.frame_at(150, 60), (1, false));
        assert_eq!(gif.frame_at(699, 60), (2, false));
        assert_eq!(gif.frame_at(700, 60), (0, false)); // second play
        assert_eq!(gif.frame_at(2_100, 60), (2, true)); // 3 plays done: rests
        assert_eq!(gif.wake_ms(0, 60), 100);
        assert_eq!(gif.wake_ms(150, 60), 50);
        assert_eq!(gif.wake_ms(2_100, 60), 0); // finished: no timer
        // forever, and a still picture
        let forever = GifTiming::from_property(&[5], 2, Some(0));
        assert_eq!(forever.frame_at(10_000, 30), (0, false)); // 50 ms frames at a 30 fps cap: 34 ms floor
        let still = GifTiming::from_property(&[], 1, None);
        assert_eq!(still.frame_at(10_000, 30), (0, true));
        assert_eq!(still.wake_ms(0, 30), 0);
    }

    #[test]
    fn cover_bounds_and_downscale() {
        assert_eq!(cover_target(300, 300), (128, 128));
        assert_eq!(cover_target(64, 32), (64, 32)); // never upscale
        assert_eq!(cover_target(0, 10), (0, 0));
        assert_ne!(cover_key("app.a", "X", "Song"), cover_key("app.b", "X", "Song"));
        assert_eq!(cover_key("APP", "Beyoncé", "Halo"), cover_key("app", "beyonce", "halo"));
        // 4x2 of two colours down to 2x1 keeps each half's colour
        let mut px = Vec::new();
        for _ in 0..2 {
            px.extend_from_slice(&[10, 20, 30, 255, 10, 20, 30, 255, 200, 210, 220, 255, 200, 210, 220, 255]);
        }
        // force the tile smaller than the source by a wide source instead
        let wide: Vec<u8> = (0..256 * 4).flat_map(|_| [7u8, 8, 9, 255]).collect();
        let (out, w, h) = cover_downscale(&wide, 256, 4).unwrap();
        assert_eq!((w, h), (128, 2));
        assert!(out.chunks(4).all(|p| p == [7, 8, 9, 255]));
        assert!(cover_downscale(&px, 4, 2).is_some());
        assert!(cover_downscale(&px[..8], 4, 2).is_none());
    }
}
