//! Video wallpapers: what rs-wallpaper.exe plays and how, written by rust-settings (%APPDATA%\WinRust\wallpaper.txt).
use std::path::PathBuf;

#[derive(Clone, PartialEq, Debug)]
pub struct Live {
    pub volume: u32, // 0..=100
    pub speed: u32,  // percent
    pub fit: bool,   // the whole picture with bars, else it fills the screen and is cropped
    pub pause: bool, // stop while a fullscreen window or a game covers the screen
    /// The video of every display without its own one ("" = none).
    pub video: String,
    /// (monitor key, video) of the displays with their own.
    pub per: Vec<(String, String)>,
    /// The user's collection (video/GIF/picture), in playlist order.
    pub gallery: Vec<Item>,
    /// Rotate the gallery (or a display's own queue) instead of one fixed video.
    pub playlist: bool,
    pub interval_min: u32, // minutes between playlist steps, 1..=1440
    pub shuffle: bool,
    pub fav_only: bool, // the playlist plays favourites only
    /// (monitor key, path) queue entries; a display with entries ignores the gallery.
    pub queue: Vec<(String, String)>,
    pub particles: u8, // 0 off, 1 snow, 2 stars, 3 leaves (overlay, capped count/fps)
    pub parallax: bool,
    pub clock: bool,       // time/date layer
    pub audio_react: bool, // WASAPI loopback visualizer; off by default (privacy)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub path: String,
    pub fav: bool,
}

impl Default for Live {
    fn default() -> Self {
        Live { volume: 0, speed: 100, fit: false, pause: true, video: String::new(), per: vec![], gallery: vec![], playlist: false, interval_min: 15, shuffle: false, fav_only: false, queue: vec![], particles: 0, parallax: false, clock: false, audio_react: false }
    }
}

impl Live {
    pub fn parse(s: &str) -> Live {
        let mut l = Live::default();
        for (k, v) in s.lines().filter_map(|line| line.split_once('=')) {
            match k {
                "volume" => l.volume = v.parse().map_or(l.volume, |n: u32| n.min(100)),
                "speed" => l.speed = v.parse().map_or(l.speed, |n: u32| n.clamp(25, 200)),
                "fit" => l.fit = v == "1",
                "pause" => l.pause = v == "1",
                "video" => l.video = v.into(),
                // a device path holds no tab
                "monitor" => l.per.extend(v.split_once('\t').map(|(m, p)| (m.into(), p.into()))),
                "gallery" => l.gallery.extend(v.split_once('\t').filter(|(_, p)| !p.is_empty()).map(|(f, p)| Item { path: p.into(), fav: f == "1" })),
                "queue" => l.queue.extend(v.split_once('\t').map(|(m, p)| (m.into(), p.into()))),
                "playlist" => l.playlist = v == "1",
                "interval" => l.interval_min = v.parse().map_or(l.interval_min, |n: u32| n.clamp(1, 1440)),
                "shuffle" => l.shuffle = v == "1",
                "favonly" => l.fav_only = v == "1",
                "particles" => l.particles = v.parse().map_or(0, |n: u8| n.min(3)),
                "parallax" => l.parallax = v == "1",
                "clock" => l.clock = v == "1",
                "audio" => l.audio_react = v == "1",
                _ => {}
            }
        }
        l
    }

    pub fn text(&self) -> String {
        let per: String = self.per.iter().map(|(m, v)| format!("monitor={m}\t{v}\n")).collect();
        let gallery: String = self.gallery.iter().map(|i| format!("gallery={}\t{}\n", i.fav as u8, i.path)).collect();
        let queue: String = self.queue.iter().map(|(m, v)| format!("queue={m}\t{v}\n")).collect();
        format!("volume={}\nspeed={}\nfit={}\npause={}\nvideo={}\n{per}playlist={}\ninterval={}\nshuffle={}\nfavonly={}\nparticles={}\nparallax={}\nclock={}\naudio={}\n{gallery}{queue}",
            self.volume, self.speed, self.fit as u8, self.pause as u8, self.video, self.playlist as u8, self.interval_min,
            self.shuffle as u8, self.fav_only as u8, self.particles, self.parallax as u8, self.clock as u8, self.audio_react as u8)
    }

    /// The video for the display `monitor`, if it has one.
    pub fn video_for(&self, monitor: &str) -> Option<&str> {
        let own = self.per.iter().find(|(m, _)| m.eq_ignore_ascii_case(monitor)).map(|(_, v)| v);
        Some(own.unwrap_or(&self.video).as_str()).filter(|v| !v.is_empty())
    }

    /// `monitor`: None = every display (their own choices go).
    pub fn set_video(&mut self, monitor: Option<&str>, video: &str) {
        match monitor {
            None => {
                self.video = video.into();
                self.per.clear();
            }
            Some(m) => {
                self.per.retain(|(k, _)| !k.eq_ignore_ascii_case(m));
                self.per.push((m.into(), video.into()));
            }
        }
    }

    pub fn active(&self) -> bool {
        !self.video.is_empty() || self.per.iter().any(|(_, v)| !v.is_empty()) || self.overlay_on()
            || (self.playlist && (!self.gallery.is_empty() || !self.queue.is_empty()))
    }

    pub fn overlay_on(&self) -> bool {
        self.particles > 0 || self.clock || self.audio_react
    }

    /// Adds to the collection once (case-insensitive path). true = it was new.
    pub fn add_gallery(&mut self, path: &str) -> bool {
        if path.is_empty() || self.gallery.iter().any(|i| i.path.eq_ignore_ascii_case(path)) {
            return false;
        }
        self.gallery.push(Item { path: path.into(), fav: false });
        true
    }

    pub fn remove_gallery(&mut self, path: &str) {
        self.gallery.retain(|i| !i.path.eq_ignore_ascii_case(path));
        self.queue.retain(|(_, p)| !p.eq_ignore_ascii_case(path));
    }

    pub fn toggle_fav(&mut self, path: &str) {
        if let Some(i) = self.gallery.iter_mut().find(|i| i.path.eq_ignore_ascii_case(path)) {
            i.fav = !i.fav;
        }
    }

    /// What rotates on `monitor`: its own queue, else the gallery (favourites only when asked; none favourite = all).
    pub fn queue_for(&self, monitor: &str) -> Vec<&str> {
        let own: Vec<&str> = self.queue.iter().filter(|(m, _)| m.eq_ignore_ascii_case(monitor)).map(|(_, p)| p.as_str()).collect();
        if !own.is_empty() {
            return own;
        }
        let favs: Vec<&str> = self.gallery.iter().filter(|i| i.fav).map(|i| i.path.as_str()).collect();
        if self.fav_only && !favs.is_empty() {
            return favs;
        }
        self.gallery.iter().map(|i| i.path.as_str()).collect()
    }

    pub fn load() -> Live {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Live::parse(&s)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = file().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        // the player reads it twice a second: never a half-written one
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(tmp, f)
    }
}

pub fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\wallpaper.txt"))
}

/// A picture was chosen as the wallpaper: it must not stay hidden behind a video.
pub fn off() {
    let mut l = Live::load();
    if l.active() {
        l.set_video(None, "");
        l.playlist = false; // a chosen picture must not be rotated away either
        let _ = l.save();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Video, Gif, Image, Other }

pub fn kind_of(path: &str) -> Kind {
    let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" | "wmv" | "webm" | "mkv" => Kind::Video,
        "gif" => Kind::Gif,
        "jpg" | "jpeg" | "png" | "bmp" | "webp" => Kind::Image,
        _ => Kind::Other,
    }
}

/// The next playlist index; shuffle never repeats the current one when there is a choice.
pub fn next_pick(len: usize, current: usize, shuffle: bool, seed: u64) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if !shuffle || len == 1 {
        return Some((current + 1) % len);
    }
    let mut x = seed | 1; // xorshift64: no rand dependency for one pick
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    let mut n = (x % len as u64) as usize;
    if n == current % len {
        n = (n + 1) % len;
    }
    Some(n)
}

/// Pause decision: locked/display-off always (nothing is visible); fullscreen/game/covered only when the user asked.
pub fn should_pause(pause_setting: bool, covered: bool, locked: bool, display_off: bool) -> bool {
    locked || display_off || (pause_setting && covered)
}

/// One overlay particle in a `w`x`h` box; `phase` keeps stars twinkling out of sync.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Particle { pub x: f32, pub y: f32, pub speed: f32, pub size: f32, pub phase: f32 }

pub const MAX_PARTICLES: usize = 90; // a layer, not a snowstorm: bounded paint cost

pub fn seed_particles(w: f32, h: f32, seed: u64) -> Vec<Particle> {
    let mut x = seed | 1;
    let mut rnd = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x % 10000) as f32 / 10000.0 };
    (0..MAX_PARTICLES).map(|_| Particle { x: rnd() * w, y: rnd() * h, speed: 12.0 + rnd() * 30.0, size: 1.5 + rnd() * 3.0, phase: rnd() * std::f32::consts::TAU }).collect()
}

/// Advances particles `dt` seconds (snow/leaves fall and sway, stars stay and twinkle via phase).
pub fn step_particles(ps: &mut [Particle], kind: u8, w: f32, h: f32, dt: f32, t: f32) {
    for p in ps.iter_mut() {
        if kind == 2 {
            p.phase += dt * 2.0;
            continue;
        }
        p.y += p.speed * dt * if kind == 3 { 0.7 } else { 1.0 };
        p.x += (t * 0.9 + p.phase).sin() * 14.0 * dt;
        if p.y > h + 6.0 {
            p.y = -6.0;
        }
        if p.x < -6.0 {
            p.x = w + 6.0;
        } else if p.x > w + 6.0 {
            p.x = -6.0;
        }
    }
}

/// RMS level of each of `bars.len()` equal slices of interleaved float samples, clamped 0..=1 (visualizer input).
pub fn audio_bars(samples: &[f32], bars: &mut [f32]) {
    if bars.is_empty() {
        return;
    }
    let slice = (samples.len() / bars.len()).max(1);
    for (i, b) in bars.iter_mut().enumerate() {
        let start = (i * slice).min(samples.len());
        let part = &samples[start..((i + 1) * slice).min(samples.len())];
        let rms = if part.is_empty() { 0.0 } else { (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt() };
        *b = (rms * 2.5).clamp(0.0, 1.0); // loopback music rarely peaks near 1.0 RMS
    }
}

/// "HH:MM" plus a short date line, locale-free (the overlay has no language table of its own).
pub fn clock_lines(hour: u32, minute: u32, day: u32, month: u32, year: u32) -> (String, String) {
    (format!("{:02}:{:02}", hour % 24, minute % 60), format!("{:02}.{:02}.{}", day, month, year))
}

/// The part of an `iw`x`ih` picture that fills `w`x`h` without stretching: centred (x, y, width, height).
pub fn fill_crop(iw: i32, ih: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (iw64, ih64, w64, h64) = (iw as i64, ih as i64, w.max(1) as i64, h.max(1) as i64);
    let cw = (ih64 * w64 / h64).min(iw64) as i32;
    let ch = (iw64 * h64 / w64).min(ih64) as i32;
    ((iw - cw) / 2, (ih - ch) / 2, cw, ch)
}

/// What the overlay layers actually paint on a `w`x`h` display, as one rectangle
/// (left, top, right, bottom): the particles' bounds (plus the parallax shift), the audio
/// bars' strip and the clock's corner. None = nothing to paint. The player invalidates the
/// union of the previous and this rectangle, so a clock-only overlay repaints its corner
/// instead of the whole screen and particles never leave trails outside it.
pub fn overlay_dirty(particles: &[Particle], audio: bool, clock: bool, w: i32, h: i32) -> Option<(i32, i32, i32, i32)> {
    let mut r: Option<(i32, i32, i32, i32)> = None;
    let mut grow = |x0: i32, y0: i32, x1: i32, y1: i32| {
        let c = (x0.clamp(0, w), y0.clamp(0, h), x1.clamp(0, w), y1.clamp(0, h));
        if c.0 < c.2 && c.1 < c.3 {
            r = Some(match r {
                None => c,
                Some(o) => (o.0.min(c.0), o.1.min(c.1), o.2.max(c.2), o.3.max(c.3)),
            });
        }
    };
    for p in particles {
        let s = p.size as i32 + 14; // the dot plus the widest parallax shift
        grow(p.x as i32 - s, p.y as i32 - s, p.x as i32 + s + 1, p.y as i32 + s + 1);
    }
    if audio {
        grow(16, h - 24 - (h as f32 * 0.18) as i32 - 4, 24 + 24 * ((w / 48).max(4) + 4), h - 20);
    }
    if clock {
        grow(w / 2, h - 160, w, h - 20);
    }
    r
}

/// The union of two dirty rectangles (the previous frame's and this one's).
pub fn dirty_union(a: Option<(i32, i32, i32, i32)>, b: Option<(i32, i32, i32, i32)>) -> Option<(i32, i32, i32, i32)> {
    match (a, b) {
        (Some(x), Some(y)) => Some((x.0.min(y.0), x.1.min(y.1), x.2.max(y.2), x.3.max(y.3))),
        (x, None) => x,
        (None, y) => y,
    }
}

/// Measured cost of the player, written to `wallpaper-perf.txt` beside the settings every
/// few seconds while it runs: the owner's PC numbers, not a claim. CPU is this process's own
/// kernel+user time; GPU is this process's share of the busiest GPU engine (the PDH counter
/// Task Manager reads), -1 when the counter is unavailable.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Perf {
    pub ticks: u64,        // 500 ms housekeeping ticks
    pub paused_ticks: u64, // ticks where every surface was paused (covered/locked/off)
    pub frames: u64,       // overlay paints
    pub paint_us: u64,     // total overlay paint time
    pub paint_max_us: u64,
    pub surfaces: usize,
    pub overlay: bool,
}

impl Perf {
    pub fn note_paint(&mut self, us: u64) {
        self.frames += 1;
        self.paint_us += us;
        self.paint_max_us = self.paint_max_us.max(us);
    }
    pub fn paint_avg_us(&self) -> u64 {
        if self.frames == 0 { 0 } else { self.paint_us / self.frames }
    }
    /// `cpu_ms` = process CPU time since start, `cpu_pct` = its share of one core over the
    /// last interval, `gpu_pct` = own GPU share (-1 unknown), `ws_kb` = working set.
    pub fn text(&self, cpu_ms: u64, cpu_pct: f64, gpu_pct: i32, ws_kb: u64) -> String {
        format!(
            "cpu_ms={cpu_ms}\ncpu_pct_one_core={cpu_pct:.1}\ngpu_pct={gpu_pct}\nworking_set_kb={ws_kb}\nsurfaces={}\noverlay={}\nticks={}\npaused_ticks={}\noverlay_frames={}\npaint_avg_us={}\npaint_max_us={}\n",
            self.surfaces, self.overlay as u8, self.ticks, self.paused_ticks, self.frames, self.paint_avg_us(), self.paint_max_us
        )
    }
}

/// A monitor: its stable key (`bar_displays::monitor_key`) and where it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Display {
    pub key: String,
    pub rect: (i32, i32, i32, i32), // screen pixels: left, top, right, bottom
}

pub fn displays() -> Vec<Display> {
    use windows_sys::Win32::{Foundation::{LPARAM, RECT}, Graphics::Gdi::*};
    use std::ptr::{null, null_mut};
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        unsafe {
            let mut mi: MONITORINFOEXW = std::mem::zeroed();
            mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, &mut mi.monitorInfo) != 0 {
                let r = mi.monitorInfo.rcMonitor;
                let key = crate::bar_displays::monitor_key(&mi.szDevice).unwrap_or_default();
                (*(out as *mut Vec<Display>)).push(Display { key, rect: (r.left, r.top, r.right, r.bottom) });
            }
            1
        }
    }
    let mut v: Vec<Display> = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &mut v as *mut _ as LPARAM) };
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let mut l = Live { volume: 50, fit: true, ..Live::default() };
        l.set_video(None, r"C:\a = b.mp4");
        l.set_video(Some(r"\\?\DISPLAY#A"), r"C:\c.mp4");
        assert_eq!(Live::parse(&l.text()), l);
        assert_eq!(l.video_for(r"\\?\display#a"), Some(r"C:\c.mp4"));
        assert_eq!(l.video_for("other"), Some(r"C:\a = b.mp4"));
        l.set_video(None, "");
        assert!(!l.active() && l.video_for(r"\\?\DISPLAY#A").is_none());
        assert_eq!(Live::parse("volume=900\nspeed=x\n"), Live { volume: 100, ..Live::default() });
    }

    #[test]
    fn gallery_playlist_and_overlay_survive_the_file() {
        let mut l = Live { playlist: true, interval_min: 30, shuffle: true, particles: 1, clock: true, ..Live::default() };
        assert!(l.add_gallery(r"C:\a.mp4") && !l.add_gallery(r"c:\A.MP4"));
        l.add_gallery(r"C:\b.gif");
        l.toggle_fav(r"C:\b.gif");
        l.queue.push((r"\\?\DISPLAY#A".into(), r"C:\a.mp4".into()));
        assert_eq!(Live::parse(&l.text()), l);
        assert_eq!(l.queue_for(r"\\?\display#a"), [r"C:\a.mp4"]); // own queue wins
        l.fav_only = true;
        assert_eq!(l.queue_for("other"), [r"C:\b.gif"]);
        l.remove_gallery(r"C:\b.gif");
        assert_eq!(l.queue_for("other"), [r"C:\a.mp4"]); // no favourites left: all, never an empty rotation
        assert!(l.active() && l.overlay_on() && !l.audio_react); // audio reaction is off unless chosen
        assert_eq!(Live::parse("interval=99999\nparticles=9\n"), Live { interval_min: 1440, particles: 3, ..Live::default() });
    }

    #[test]
    fn rotation_pause_and_kinds() {
        assert_eq!(next_pick(0, 0, false, 1), None);
        assert_eq!(next_pick(3, 2, false, 1), Some(0));
        for seed in 0..50 {
            assert_ne!(next_pick(4, 1, true, seed), Some(1));
        }
        assert!(should_pause(false, false, true, false) && should_pause(false, false, false, true));
        assert!(should_pause(true, true, false, false) && !should_pause(false, true, false, false));
        assert_eq!(kind_of(r"C:\x.GIF"), Kind::Gif);
        assert_eq!(kind_of("y.png"), Kind::Image);
        assert_eq!(kind_of("z.mp4"), Kind::Video);
    }

    #[test]
    fn particles_stay_in_the_box_and_bars_clamp() {
        let mut ps = seed_particles(800.0, 600.0, 42);
        assert_eq!(ps.len(), MAX_PARTICLES);
        for i in 0..600 {
            step_particles(&mut ps, 1, 800.0, 600.0, 1.0 / 15.0, i as f32 / 15.0);
        }
        assert!(ps.iter().all(|p| p.y <= 606.0 && (-6.0..=806.0).contains(&p.x)));
        let mut bars = [0.0f32; 4];
        audio_bars(&[0.0; 16], &mut bars);
        assert_eq!(bars, [0.0; 4]);
        audio_bars(&[1.0; 16], &mut bars);
        assert_eq!(bars, [1.0; 4]);
        assert_eq!(clock_lines(9, 5, 3, 1, 2027), ("09:05".into(), "03.01.2027".into()));
    }

    #[test]
    fn dirty_rect_covers_only_what_paints() {
        assert_eq!(overlay_dirty(&[], false, false, 1920, 1080), None);
        // a clock alone repaints its corner, not the screen
        let clock = overlay_dirty(&[], false, true, 1920, 1080).unwrap();
        assert!(clock.0 >= 960 && clock.1 >= 920 && clock.2 == 1920);
        let ps = seed_particles(1920.0, 1080.0, 7);
        let r = overlay_dirty(&ps, false, false, 1920, 1080).unwrap();
        for p in &ps {
            assert!(r.0 <= p.x as i32 && r.2 >= p.x as i32 && r.1 <= p.y as i32 && r.3 >= p.y as i32);
        }
        assert_eq!(dirty_union(Some((0, 0, 10, 10)), Some((5, 20, 30, 40))), Some((0, 0, 30, 40)));
        assert_eq!(dirty_union(None, Some((1, 2, 3, 4))), Some((1, 2, 3, 4)));
        assert_eq!(dirty_union(None, None), None);
        // off-screen particles clamp instead of producing a negative rectangle
        let far = [Particle { x: -500.0, y: -500.0, speed: 0.0, size: 2.0, phase: 0.0 }];
        assert_eq!(overlay_dirty(&far, false, false, 800, 600), None);
    }

    #[test]
    fn perf_text_carries_the_measurements() {
        let mut p = Perf { ticks: 20, paused_ticks: 5, surfaces: 2, overlay: true, ..Perf::default() };
        p.note_paint(100);
        p.note_paint(300);
        assert_eq!((p.frames, p.paint_avg_us(), p.paint_max_us), (2, 200, 300));
        let s = p.text(1234, 2.5, 7, 45678);
        for line in ["cpu_ms=1234", "cpu_pct_one_core=2.5", "gpu_pct=7", "working_set_kb=45678", "surfaces=2", "overlay=1", "paused_ticks=5", "paint_avg_us=200", "paint_max_us=300"] {
            assert!(s.lines().any(|l| l == line), "{line} in {s}");
        }
        assert_eq!(Perf::default().paint_avg_us(), 0); // no frames yet: no division by zero
    }

    #[test]
    fn crop_keeps_the_middle() {
        assert_eq!(fill_crop(400, 100, 16, 9), (111, 0, 177, 100)); // wider than the box: the sides go
        assert_eq!(fill_crop(100, 400, 100, 100), (0, 150, 100, 100)); // taller: top and bottom go
    }
}

/// A folder slideshow for still pictures (%APPDATA%\WinRust\slideshow.txt): the foundation the settings
/// drive - which picture is due is a pure function of the clock, so any host (settings now, a timer in a
/// resident program later) advances it the same way. Video wallpapers are untouched by it.
#[derive(Clone, PartialEq, Debug)]
pub struct Slideshow {
    pub folder: String,
    pub interval_secs: u32,
    pub shuffle: bool,
}

impl Default for Slideshow {
    fn default() -> Slideshow {
        Slideshow { folder: String::new(), interval_secs: 1800, shuffle: false }
    }
}

pub const SLIDESHOW_INTERVALS: [u32; 6] = [60, 300, 900, 1800, 3600, 86400];

impl Slideshow {
    pub fn parse(s: &str) -> Slideshow {
        let mut sh = Slideshow::default();
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            match k.trim() {
                "folder" => sh.folder = v.into(),
                "interval" => sh.interval_secs = v.trim().parse().map_or(sh.interval_secs, |n: u32| n.clamp(30, 86400)),
                "shuffle" => sh.shuffle = v.trim() == "1",
                _ => {}
            }
        }
        sh
    }
    pub fn text(&self) -> String {
        format!("folder={}\ninterval={}\nshuffle={}\n", self.folder, self.interval_secs, self.shuffle as u8)
    }
    pub fn active(&self) -> bool {
        !self.folder.is_empty()
    }
    pub fn load() -> Slideshow {
        slideshow_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Slideshow::parse(&s)).unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        let f = slideshow_file().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        std::fs::write(f, self.text())
    }
    /// The picture due at `unix_secs` from `images` (sorted): one step per interval, wrapping around;
    /// shuffled order is a stable hash walk, so every host agrees without shared state.
    pub fn pick<'a>(&self, images: &'a [PathBuf], unix_secs: u64) -> Option<&'a PathBuf> {
        if images.is_empty() {
            return None;
        }
        let step = unix_secs / self.interval_secs.max(1) as u64;
        let idx = if self.shuffle {
            let mut x = step.wrapping_mul(0x9E37_79B1_85EB_CA87);
            x ^= x >> 29;
            (x % images.len() as u64) as usize
        } else {
            (step % images.len() as u64) as usize
        };
        images.get(idx)
    }
}

pub fn slideshow_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\slideshow.txt"))
}

/// The pictures of a slideshow folder, sorted by name (the order `pick` walks).
pub fn slideshow_images(folder: &std::path::Path) -> Vec<PathBuf> {
    const EXTS: [&str; 7] = ["jpg", "jpeg", "png", "bmp", "gif", "tif", "webp"];
    let mut v: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x))))
        .collect();
    v.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    v
}

#[cfg(test)]
mod slideshow_tests {
    use super::*;

    #[test]
    fn slideshow_round_trips_and_picks_by_the_clock() {
        let sh = Slideshow { folder: r"C:\Pics".into(), interval_secs: 60, shuffle: true };
        assert_eq!(Slideshow::parse(&sh.text()), sh);
        assert_eq!(Slideshow::parse("interval=x\njunk=1").interval_secs, 1800);
        let imgs: Vec<PathBuf> = ["a.jpg", "b.jpg", "c.jpg"].iter().map(PathBuf::from).collect();
        let plain = Slideshow { interval_secs: 60, ..Slideshow::default() };
        assert_eq!(plain.pick(&imgs, 0), Some(&imgs[0]));
        assert_eq!(plain.pick(&imgs, 61), Some(&imgs[1]));
        assert_eq!(plain.pick(&imgs, 180), Some(&imgs[0])); // wraps
        assert_eq!(plain.pick(&[], 0), None);
        assert!(sh.pick(&imgs, 12345).is_some());
        assert_eq!(sh.pick(&imgs, 12345), sh.pick(&imgs, 12345)); // same clock, same picture
    }
}

// ---------- the live-wallpaper maker (own scenes, no other app needed) ----------

/// What one display shows, chosen in our own settings: a file or folder the
/// user picked, or a scene drawn by the player itself. `Lyrics` is the
/// karaoke wallpaper (the `.lrc` beside the playing track, see `Lrc`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    None,
    Video,
    Gif,
    Image,
    Folder,    // rotate the pictures/videos of a folder
    Gradient,  // a slow drawn gradient, preset in `variant`
    Particles, // snow/stars/leaves, kind in `variant` (1..=3, as `Live::particles`)
    Clock,     // time and date over the still wallpaper
    Slideshow, // the photo folder slideshow
    Lyrics,
}

impl Scene {
    pub fn name(self) -> &'static str {
        match self {
            Scene::None => "none",
            Scene::Video => "video",
            Scene::Gif => "gif",
            Scene::Image => "image",
            Scene::Folder => "folder",
            Scene::Gradient => "gradient",
            Scene::Particles => "particles",
            Scene::Clock => "clock",
            Scene::Slideshow => "slideshow",
            Scene::Lyrics => "lyrics",
        }
    }
    pub fn of(s: &str) -> Option<Scene> {
        [Scene::None, Scene::Video, Scene::Gif, Scene::Image, Scene::Folder, Scene::Gradient,
         Scene::Particles, Scene::Clock, Scene::Slideshow, Scene::Lyrics]
            .into_iter().find(|x| x.name() == s)
    }
    /// A still scene needs no frame timer at all once painted.
    pub fn is_still(self) -> bool {
        matches!(self, Scene::None | Scene::Image)
    }
    /// The scene a picked path suggests: a folder rotates, a file plays or
    /// shows by its kind. The user can still override it in settings.
    pub fn suggest(path: &str, is_dir: bool) -> Scene {
        if is_dir {
            return Scene::Folder;
        }
        match kind_of(path) {
            Kind::Video => Scene::Video,
            Kind::Gif => Scene::Gif,
            Kind::Image => Scene::Image,
            Kind::Other => Scene::None,
        }
    }
}

/// One display's assignment: its scene, the file/folder for it, and the
/// variant (gradient preset, particle kind).
#[derive(Clone, PartialEq, Debug)]
pub struct Assign {
    pub scene: Scene,
    pub source: String,
    pub variant: u8,
}

impl Default for Assign {
    fn default() -> Assign {
        Assign { scene: Scene::None, source: String::new(), variant: 0 }
    }
}

/// The measured-cost ceiling the user allows the player. The player compares
/// its own measured numbers (`Perf`, process CPU, working set) against this
/// and steps its frame rate down instead of silently eating the machine.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Budget {
    pub cpu_pct_x10: u32,  // tenths of a percent of one core, 5..=500
    pub mem_mb: u32,       // working set ceiling, 32..=2048
    pub paint_us: u32,     // average overlay paint ceiling, microseconds
}

impl Default for Budget {
    fn default() -> Budget {
        Budget { cpu_pct_x10: 50, mem_mb: 256, paint_us: 4000 }
    }
}

/// The maker's whole config (`wallpaper-maker.txt` beside `wallpaper.txt`):
/// a default assignment, per-monitor overrides, when to pause, how fast to
/// paint at most, and the budget the measured cost must stay inside. Off, or
/// paused, means no timer and no frames: `timer_ms` says so in one number.
#[derive(Clone, PartialEq, Debug)]
pub struct Maker {
    pub on: bool,
    pub base: Assign,
    pub per: Vec<(String, Assign)>, // (monitor key, assignment)
    pub pause_fullscreen: bool,
    pub pause_lock: bool,   // locked or display off (always honoured in practice)
    pub pause_battery: bool,
    pub battery_below: u8,  // pause on battery under this charge, 5..=90
    pub fps_cap: u8,        // 5..=60; still scenes ignore it (no timer)
    pub accent_follow: bool, // the shell accent follows the wallpaper's colour
    pub budget: Budget,
}

impl Default for Maker {
    fn default() -> Maker {
        Maker {
            on: false, base: Assign::default(), per: vec![],
            pause_fullscreen: true, pause_lock: true, pause_battery: false,
            battery_below: 20, fps_cap: 30, accent_follow: false, budget: Budget::default(),
        }
    }
}

/// What the machine is doing right now, as the player measured it. Pure input
/// to the pause decision, so the rule is testable without a real lock screen.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Env {
    pub fullscreen: bool, // a fullscreen window or game covers the display
    pub locked: bool,
    pub display_off: bool,
    pub on_ac: bool,
    pub battery_pct: i32, // -1: no battery
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Paused {
    Running,
    Off,
    Locked,
    Fullscreen,
    Battery,
}

impl Maker {
    pub fn assign_for(&self, monitor: &str) -> &Assign {
        self.per.iter().find(|(m, _)| m.eq_ignore_ascii_case(monitor)).map_or(&self.base, |(_, a)| a)
    }

    pub fn set_assign(&mut self, monitor: Option<&str>, a: Assign) {
        match monitor {
            None => self.base = a,
            Some(m) => {
                self.per.retain(|(k, _)| !k.eq_ignore_ascii_case(m));
                self.per.push((m.into(), a));
            }
        }
    }

    /// Whether any display would show anything: the switch is on and some
    /// assignment is a real scene.
    pub fn active(&self) -> bool {
        self.on && (self.base.scene != Scene::None || self.per.iter().any(|(_, a)| a.scene != Scene::None))
    }

    /// The pause rule in one place. Locked/display-off always pauses (nothing
    /// is visible, painting would be pure waste); fullscreen and low battery
    /// pause only when the user asked for that.
    pub fn paused(&self, env: Env) -> Paused {
        if !self.active() {
            return Paused::Off;
        }
        if env.locked || env.display_off {
            return Paused::Locked;
        }
        if self.pause_fullscreen && env.fullscreen {
            return Paused::Fullscreen;
        }
        if self.pause_battery && !env.on_ac && env.battery_pct >= 0 && env.battery_pct < self.battery_below as i32 {
            return Paused::Battery;
        }
        Paused::Running
    }

    /// Frame timer for one display, 0 = no timer exists. A still scene, a
    /// paused player and a switched-off maker all cost exactly nothing; a
    /// clock scene wakes once a second; everything else runs at the fps cap,
    /// halved on battery when the battery pause is armed but not yet hit.
    pub fn timer_ms(&self, monitor: &str, env: Env) -> u32 {
        if self.paused(env) != Paused::Running {
            return 0;
        }
        match self.assign_for(monitor).scene {
            Scene::None | Scene::Image => 0,
            Scene::Clock | Scene::Slideshow => 1000,
            Scene::Lyrics => 250, // the karaoke line moves with the music
            _ => {
                let fps = self.fps_cap.clamp(5, 60) as u32;
                let fps = if self.pause_battery && !env.on_ac { (fps / 2).max(5) } else { fps };
                (1000 / fps).max(1)
            }
        }
    }

    /// True when the measured cost broke the budget: the player then halves
    /// its frame rate (and says so in its perf file) instead of carrying on.
    pub fn over_budget(&self, perf: &Perf, cpu_pct: f64, ws_kb: u64) -> bool {
        cpu_pct * 10.0 > self.budget.cpu_pct_x10 as f64
            || ws_kb > self.budget.mem_mb as u64 * 1024
            || (perf.frames > 30 && perf.paint_avg_us() > self.budget.paint_us as u64)
    }

    pub fn parse(s: &str) -> Maker {
        let mut m = Maker::default();
        let assign = |v: &str| -> Option<Assign> {
            let f: Vec<&str> = v.split('\t').collect();
            if f.len() < 2 {
                return None;
            }
            Some(Assign {
                scene: Scene::of(f[0].trim()).unwrap_or(Scene::None),
                // u32, not u8: "999" must clamp to the cap, not overflow the parse and fall back
                variant: f[1].trim().parse().map_or(0, |n: u32| n.min(15) as u8),
                source: f[2..].join("\t"),
            })
        };
        for (k, v) in s.lines().filter_map(|line| line.split_once('=')) {
            match k.trim() {
                "on" => m.on = v.trim() == "1",
                "base" => {
                    if let Some(a) = assign(v) {
                        m.base = a;
                    }
                }
                "monitor" => {
                    // key, scene, variant, source (a device path holds no tab)
                    let f: Vec<&str> = v.split('\t').collect();
                    if f.len() >= 3 {
                        if let Some(a) = assign(&f[1..].join("\t")) {
                            m.set_assign(Some(f[0]), a);
                        }
                    }
                }
                "pause-fullscreen" => m.pause_fullscreen = v.trim() == "1",
                "pause-lock" => m.pause_lock = v.trim() == "1",
                "pause-battery" => m.pause_battery = v.trim() == "1",
                "battery-below" => m.battery_below = v.trim().parse().map_or(m.battery_below, |n: u32| n.clamp(5, 90) as u8),
                "fps" => m.fps_cap = v.trim().parse().map_or(m.fps_cap, |n: u32| n.clamp(5, 60) as u8),
                "accent-follow" => m.accent_follow = v.trim() == "1",
                "budget-cpu" => m.budget.cpu_pct_x10 = v.trim().parse().map_or(m.budget.cpu_pct_x10, |n: u32| n.clamp(5, 500)),
                "budget-mem" => m.budget.mem_mb = v.trim().parse().map_or(m.budget.mem_mb, |n: u32| n.clamp(32, 2048)),
                "budget-paint" => m.budget.paint_us = v.trim().parse().map_or(m.budget.paint_us, |n: u32| n.clamp(500, 50_000)),
                _ => {}
            }
        }
        m
    }

    pub fn text(&self) -> String {
        let line = |a: &Assign| format!("{}\t{}\t{}", a.scene.name(), a.variant.min(15), a.source);
        let per: String = self.per.iter().map(|(k, a)| format!("monitor={k}\t{}\n", line(a))).collect();
        format!(
            "on={}\nbase={}\n{per}pause-fullscreen={}\npause-lock={}\npause-battery={}\nbattery-below={}\nfps={}\naccent-follow={}\nbudget-cpu={}\nbudget-mem={}\nbudget-paint={}\n",
            self.on as u8, line(&self.base), self.pause_fullscreen as u8, self.pause_lock as u8,
            self.pause_battery as u8, self.battery_below.clamp(5, 90), self.fps_cap.clamp(5, 60),
            self.accent_follow as u8, self.budget.cpu_pct_x10, self.budget.mem_mb, self.budget.paint_us,
        )
    }

    pub fn load() -> Maker {
        maker_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Maker::parse(&s)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = maker_file().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(tmp, f)
    }
}

pub fn maker_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\wallpaper-maker.txt"))
}

/// The drawn gradient presets: (top, bottom) 0xRRGGBB pairs, our own colours.
pub const GRADIENTS: [(u32, u32); 6] = [
    (0x1E3A5F, 0x7FB2D9), // dawn blue
    (0x2E2A6E, 0xE8793E), // sunset
    (0x0E4D3C, 0x9AD1B4), // meadow
    (0x3A2E5E, 0xB48BE0), // violet dusk
    (0x101418, 0x3A4A5A), // graphite
    (0x6E2A3A, 0xE8A87C), // rose
];

fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        (x + (y - x) * t.clamp(0.0, 1.0)).round() as u32
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// The gradient colours at time `t_secs`: the pair breathes slowly between
/// the preset and its swap over two minutes, so the wallpaper lives without
/// ever distracting. Pure: the same clock gives the same colours.
pub fn gradient_at(preset: u8, t_secs: f32) -> (u32, u32) {
    let (top, bottom) = GRADIENTS[preset as usize % GRADIENTS.len()];
    let k = 0.5 - 0.5 * (t_secs / 60.0 * std::f32::consts::PI).cos(); // 0..1, two-minute period, opposite at half period
    (mix_rgb(top, bottom, k * 0.35), mix_rgb(bottom, top, k * 0.35))
}

// ---------- karaoke lyrics: the local .lrc beside the track ----------

/// Parsed lyrics. Only ever the user's own local file (the `.lrc` beside the
/// audio file, or text the user pasted): nothing is fetched, and a track
/// without lyrics stays honestly empty instead of showing invented lines.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lrc {
    pub title: String,
    pub artist: String,
    pub offset_ms: i32,               // the file's [offset:] shift, applied to every line
    pub lines: Vec<(u32, String)>,    // (start ms, text), sorted; empty text = a musical gap
    pub plain: Vec<String>,           // untimed text, when the file has no timestamps
}

/// What the karaoke painter shows at one playback position.
#[derive(Clone, PartialEq, Debug)]
pub enum LyricView<'a> {
    /// No lyrics for this track: the painter says so, plainly.
    None,
    /// Lyrics exist but are untimed: show them as a still block.
    Plain(&'a [String]),
    /// Timed, but the first line has not started yet.
    BeforeFirst { next: &'a str, starts_in_ms: u32 },
    /// The line being sung, how far through it (0..1), and the next line.
    Line { index: usize, current: &'a str, next: Option<&'a str>, progress: f32 },
}

/// One `[mm:ss.xx]` tag's time in ms, None when the tag is not a timestamp.
fn lrc_time(tag: &str) -> Option<u32> {
    let (m, rest) = tag.split_once(':')?;
    let minutes: u32 = m.trim().parse().ok()?;
    let (secs, frac) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, f),
        None => (rest, "0"),
    };
    let seconds: u32 = secs.trim().parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    // .5, .50 and .500 are the same half second; more digits are truncated
    let mut digits = String::from(frac.trim());
    digits.retain(|c| c.is_ascii_digit());
    while digits.len() < 3 {
        digits.push('0');
    }
    let ms: u32 = digits[..3].parse().ok()?;
    Some(minutes * 60_000 + seconds * 1000 + ms)
}

impl Lrc {
    pub fn parse(s: &str) -> Lrc {
        let mut l = Lrc::default();
        for raw in s.trim_start_matches('\u{FEFF}').lines() {
            let mut rest = raw.trim();
            let mut stamps: Vec<u32> = Vec::new();
            // leading [..] tags: timestamps (several = the line repeats) or metadata
            while rest.starts_with('[') {
                let Some(close) = rest.find(']') else { break };
                let tag = &rest[1..close];
                if let Some(t) = lrc_time(tag) {
                    stamps.push(t);
                } else if let Some((k, v)) = tag.split_once(':') {
                    match k.trim().to_ascii_lowercase().as_str() {
                        "ti" => l.title = v.trim().chars().take(120).collect(),
                        "ar" => l.artist = v.trim().chars().take(120).collect(),
                        "offset" => l.offset_ms = v.trim().parse().map_or(0, |n: i32| n.clamp(-30_000, 30_000)),
                        _ => {} // al/by/length/unknown: read past, never shown as lyrics
                    }
                }
                rest = rest[close + 1..].trim_start();
            }
            // enhanced word tags <mm:ss.xx> are timing, not words: strip them
            let mut text = String::new();
            let mut tail = rest;
            while let Some(open) = tail.find('<') {
                text += &tail[..open];
                match tail[open..].find('>') {
                    Some(close) if lrc_time(&tail[open + 1..open + close]).is_some() => tail = &tail[open + close + 1..],
                    _ => {
                        text.push('<');
                        tail = &tail[open + 1..];
                    }
                }
            }
            text += tail;
            let text = text.trim().chars().take(300).collect::<String>();
            if stamps.is_empty() {
                if !text.is_empty() && l.plain.len() < 500 {
                    l.plain.push(text);
                }
            } else {
                for t in stamps {
                    if l.lines.len() < 2000 {
                        l.lines.push((t, text.clone()));
                    }
                }
            }
        }
        l.lines.sort_by_key(|(t, _)| *t);
        // a file with timestamps is timed; its untimed scraps are not lyrics
        if !l.lines.is_empty() {
            l.plain.clear();
        }
        l
    }

    pub fn has_lyrics(&self) -> bool {
        !self.lines.is_empty() || !self.plain.is_empty()
    }

    /// The view at `position_ms` of the playing track (the caller passes the
    /// media session's position; the file's offset shifts the lines, so a
    /// positive offset makes them appear sooner, as the format means it).
    pub fn at(&self, position_ms: u32) -> LyricView<'_> {
        if self.lines.is_empty() {
            return if self.plain.is_empty() { LyricView::None } else { LyricView::Plain(&self.plain) };
        }
        let pos = (position_ms as i64 + self.offset_ms as i64).max(0) as u32;
        let idx = self.lines.partition_point(|(t, _)| *t <= pos);
        if idx == 0 {
            return LyricView::BeforeFirst { next: &self.lines[0].1, starts_in_ms: self.lines[0].0 - pos };
        }
        let i = idx - 1;
        let start = self.lines[i].0;
        let next = self.lines.get(i + 1);
        // the last line sings for a nominal five seconds, then rests full
        let end = next.map_or(start + 5000, |(t, _)| *t).max(start + 1);
        LyricView::Line {
            index: i,
            current: &self.lines[i].1,
            next: next.map(|(_, t)| t.as_str()),
            progress: ((pos - start) as f32 / (end - start) as f32).clamp(0.0, 1.0),
        }
    }
}

/// The lyrics file for an audio file: the same name with `.lrc` beside it.
pub fn lrc_path_for(audio: &std::path::Path) -> PathBuf {
    audio.with_extension("lrc")
}

/// Loads the `.lrc` beside `audio`; None when there is none or it is empty of
/// lyrics, so the caller shows the honest no-lyrics state.
pub fn load_lrc(audio: &std::path::Path) -> Option<Lrc> {
    let text = std::fs::read_to_string(lrc_path_for(audio)).ok()?;
    let l = Lrc::parse(&text);
    l.has_lyrics().then_some(l)
}

#[cfg(test)]
mod maker_tests {
    use super::*;

    fn maker() -> Maker {
        let mut m = Maker { on: true, pause_battery: true, fps_cap: 30, ..Maker::default() };
        m.set_assign(None, Assign { scene: Scene::Gradient, source: String::new(), variant: 1 });
        m.set_assign(Some(r"\\?\DISPLAY#A"), Assign { scene: Scene::Video, source: r"C:\sea = calm.mp4".into(), variant: 0 });
        m
    }

    #[test]
    fn maker_round_trips_and_assigns_per_monitor() {
        let m = maker();
        assert_eq!(Maker::parse(&m.text()), m);
        assert_eq!(m.assign_for(r"\\?\display#a").scene, Scene::Video);
        assert_eq!(m.assign_for("other").scene, Scene::Gradient);
        assert!(m.active());
        assert_eq!(Maker::parse("fps=999\nbattery-below=1\nbase=nope\t99\tx\n").fps_cap, 60);
        assert_eq!(Maker::parse("battery-below=1\n").battery_below, 5);
        assert_eq!(Maker::parse("battery-below=999\n").battery_below, 90); // clamps, never overflows the parse
        assert!(!Maker::default().active()); // off until chosen
        assert_eq!(Scene::suggest(r"C:\a.mp4", false), Scene::Video);
        assert_eq!(Scene::suggest(r"C:\Pics", true), Scene::Folder);
        assert_eq!(Scene::suggest("x.txt", false), Scene::None);
    }

    #[test]
    fn pause_rules_and_zero_timers() {
        let m = maker();
        let ac = Env { on_ac: true, battery_pct: 100, ..Env::default() };
        assert_eq!(m.paused(ac), Paused::Running);
        assert_eq!(m.timer_ms("other", ac), 33); // gradient at the 30 fps cap
        assert_eq!(m.timer_ms(r"\\?\DISPLAY#A", ac), 33); // video likewise
        // locked always pauses, fullscreen and battery only when armed
        assert_eq!(m.paused(Env { locked: true, ..ac }), Paused::Locked);
        assert_eq!(m.timer_ms("other", Env { locked: true, ..ac }), 0);
        assert_eq!(m.paused(Env { display_off: true, ..ac }), Paused::Locked);
        assert_eq!(m.paused(Env { fullscreen: true, ..ac }), Paused::Fullscreen);
        let mut no_fs = maker();
        no_fs.pause_fullscreen = false;
        assert_eq!(no_fs.paused(Env { fullscreen: true, ..ac }), Paused::Running);
        let low = Env { on_ac: false, battery_pct: 10, ..Env::default() };
        assert_eq!(m.paused(low), Paused::Battery); // below the 20% line, armed
        assert_eq!(m.paused(Env { battery_pct: 50, ..low }), Paused::Running);
        assert_eq!(m.timer_ms("other", Env { battery_pct: 50, ..low }), 66); // halved on battery
        assert_eq!(m.paused(Env { battery_pct: -1, ..low }), Paused::Running); // no battery: never battery-paused
        // off and still scenes cost nothing
        assert_eq!(Maker::default().timer_ms("other", ac), 0);
        let mut still = maker();
        still.set_assign(None, Assign { scene: Scene::Image, source: r"C:\a.jpg".into(), variant: 0 });
        assert_eq!(still.timer_ms("other", ac), 0);
        still.set_assign(None, Assign { scene: Scene::Clock, source: String::new(), variant: 0 });
        assert_eq!(still.timer_ms("other", ac), 1000);
        still.set_assign(None, Assign { scene: Scene::Lyrics, source: String::new(), variant: 0 });
        assert_eq!(still.timer_ms("other", ac), 250);
    }

    #[test]
    fn budget_and_gradient() {
        let m = maker();
        let mut perf = Perf::default();
        for _ in 0..40 {
            perf.note_paint(9000);
        }
        assert!(m.over_budget(&perf, 1.0, 10_000)); // paint average over the ceiling
        assert!(m.over_budget(&Perf::default(), 9.0, 10_000)); // 9% of a core over a 5% budget
        assert!(m.over_budget(&Perf::default(), 1.0, 300 * 1024)); // working set over
        assert!(!m.over_budget(&Perf::default(), 1.0, 10_000));
        // the gradient breathes and comes back; a wild preset wraps, never panics
        assert_eq!(gradient_at(0, 0.0), gradient_at(0, 120.0));
        assert_ne!(gradient_at(0, 0.0), gradient_at(0, 60.0));
        assert_eq!(gradient_at(99, 0.0), gradient_at(99 % 6, 0.0));
    }

    #[test]
    fn lrc_parses_and_sings_in_sync() {
        let l = Lrc::parse("[ti:Song]\n[ar:Singer]\n[offset:+500]\n[00:01.00]first line\n[00:03.50][00:10.00]chorus <00:03.70>again\n[00:06.25]\nnot timed scrap\n");
        assert_eq!((l.title.as_str(), l.artist.as_str(), l.offset_ms), ("Song", "Singer", 500));
        assert_eq!(l.lines.len(), 4); // the chorus repeats, the gap line stays
        assert!(l.plain.is_empty()); // timed file: scraps are not lyrics
        // before the first line (the +500 offset brings it half a second sooner)
        assert_eq!(l.at(0), LyricView::BeforeFirst { next: "first line", starts_in_ms: 500 });
        match l.at(500) {
            LyricView::Line { index: 0, current: "first line", next: Some("chorus again"), progress } => {
                assert!(progress < 0.01, "{progress}");
            }
            v => panic!("{v:?}"),
        }
        match l.at(3000) {
            LyricView::Line { index: 1, current: "chorus again", progress, .. } => {
                assert!((0.0..1.0).contains(&progress), "{progress}");
            }
            v => panic!("{v:?}"),
        }
        // the gap line is current during the instrumental break
        match l.at(6000) {
            LyricView::Line { current: "", .. } => {}
            v => panic!("{v:?}"),
        }
        // long past the end: the last line rests at full progress
        match l.at(999_000) {
            LyricView::Line { index: 3, progress: 1.0, next: None, .. } => {}
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn lrc_honest_empty_and_plain() {
        assert_eq!(Lrc::parse("").at(1000), LyricView::None);
        assert!(!Lrc::parse("[ti:Only a title]\n").has_lyrics());
        let plain = Lrc::parse("just words\nmore words\n");
        assert!(matches!(plain.at(0), LyricView::Plain(lines) if lines.len() == 2));
        // a bad timestamp is metadata-shaped noise, not a line at a wrong time
        let bad = Lrc::parse("[00:99.00]never\n[01:02.5]ok\n");
        assert_eq!(bad.lines, vec![(62_500, "ok".to_string())]);
        assert_eq!(lrc_path_for(std::path::Path::new(r"C:\Music\song.flac")), PathBuf::from(r"C:\Music\song.lrc"));
    }
}
