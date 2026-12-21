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
