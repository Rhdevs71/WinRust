//! Measurement logging model: frame times per surface (bar, island,
//! dock) and the topbar process CPU, as pure aggregation plus the
//! capped log/summary files under `%LOCALAPPDATA%\WinRust\`.
//!
//! The switch is `perf-log=1` in personal.txt (Settings, off by
//! default). Off means the topbar records nothing, samples no CPU and
//! writes no file; this module only runs while it is on. While on, the
//! topbar flushes one line per window to `perf.log` (rotated at
//! [`LOG_CAP`] bytes, oldest lines dropped) and the last window to
//! `perf-summary.txt`, which Settings reads back for its row. Numbers
//! are measured frame spans, never estimates: a surface with no frames
//! in the window reports zero frames, not a made-up average.

use std::path::PathBuf;

/// The log never grows past this; rotation keeps the newest whole lines.
pub const LOG_CAP: usize = 256 * 1024;

/// A painted surface whose frame span is measured.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Bar,
    Island,
    /// The macOS dock paint, a sub-span of the bar frame that contains it.
    Dock,
    /// Roaming/home pet paint (both passes + alpha conversion).
    Pet,
    /// Full-screen desktop weather sheet paint.
    Weather,
}

impl Surface {
    pub const ALL: [Surface; 5] = [Surface::Bar, Surface::Island, Surface::Dock, Surface::Pet, Surface::Weather];
    pub fn key(self) -> &'static str {
        match self {
            Surface::Bar => "bar",
            Surface::Island => "island",
            Surface::Dock => "dock",
            Surface::Pet => "pet",
            Surface::Weather => "weather",
        }
    }
}

/// Frame spans of one window: count, total and worst, microseconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FrameStats {
    pub frames: u64,
    pub sum_us: u64,
    pub worst_us: u64,
}

impl FrameStats {
    pub const EMPTY: FrameStats = FrameStats { frames: 0, sum_us: 0, worst_us: 0 };
    pub fn record(&mut self, us: u64) {
        self.frames += 1;
        self.sum_us = self.sum_us.saturating_add(us);
        self.worst_us = self.worst_us.max(us);
    }
    /// Mean frame span; 0 when nothing was painted (not a claim).
    pub fn avg_us(&self) -> u64 {
        if self.frames == 0 { 0 } else { self.sum_us / self.frames }
    }
    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }
}

/// One flushed window: the three surfaces plus process CPU as percent
/// of total capacity times ten (83 = 8.3 %), when it was sampled.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Summary {
    pub bar: FrameStats,
    pub island: FrameStats,
    pub dock: FrameStats,
    pub pet: FrameStats,
    pub weather: FrameStats,
    pub cpu_pct_x10: Option<u32>,
}

impl Summary {
    pub const EMPTY: Summary = Summary { bar: FrameStats::EMPTY, island: FrameStats::EMPTY, dock: FrameStats::EMPTY, pet: FrameStats::EMPTY, weather: FrameStats::EMPTY, cpu_pct_x10: None };
    pub fn stats(&mut self, surface: Surface) -> &mut FrameStats {
        match surface {
            Surface::Bar => &mut self.bar,
            Surface::Island => &mut self.island,
            Surface::Dock => &mut self.dock,
            Surface::Pet => &mut self.pet,
            Surface::Weather => &mut self.weather,
        }
    }
    pub fn get(&self, surface: Surface) -> FrameStats {
        match surface {
            Surface::Bar => self.bar,
            Surface::Island => self.island,
            Surface::Dock => self.dock,
            Surface::Pet => self.pet,
            Surface::Weather => self.weather,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.bar.is_empty() && self.island.is_empty() && self.dock.is_empty() && self.pet.is_empty() && self.weather.is_empty() && self.cpu_pct_x10.is_none()
    }
    /// `key=value` lines, the summary file Settings reads.
    pub fn to_text(&self, ts_unix: u64) -> String {
        let mut out = format!("ts={ts_unix}\n");
        for surface in Surface::ALL {
            let s = self.get(surface);
            out += &format!(
                "{}_frames={}\n{}_avg_us={}\n{}_worst_us={}\n",
                surface.key(), s.frames, surface.key(), s.avg_us(), surface.key(), s.worst_us
            );
        }
        if let Some(cpu) = self.cpu_pct_x10 {
            out += &format!("cpu_pct_x10={cpu}\n");
        }
        out
    }
    /// One log line: the same numbers, space separated.
    pub fn to_log_line(&self, ts_unix: u64) -> String {
        let mut out = format!("ts={ts_unix}");
        for surface in Surface::ALL {
            let s = self.get(surface);
            out += &format!(" {}_frames={} {}_avg_us={} {}_worst_us={}", surface.key(), s.frames, surface.key(), s.avg_us(), surface.key(), s.worst_us);
        }
        if let Some(cpu) = self.cpu_pct_x10 {
            out += &format!(" cpu_pct_x10={cpu}");
        }
        out.push('\n');
        out
    }
    /// Tolerant inverse of `to_text`; junk lines are skipped, a missing
    /// surface stays empty. The average is rebuilt as sum = avg*frames
    /// so `avg_us()` round-trips.
    pub fn from_text(text: &str) -> Summary {
        let mut out = Summary::default();
        let (mut frames, mut avg, mut worst) = ([0u64; 5], [0u64; 5], [0u64; 5]);
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else { continue };
            let Ok(n) = v.trim().parse::<u64>() else { continue };
            for (i, surface) in Surface::ALL.iter().enumerate() {
                match k.trim() {
                    x if x == format!("{}_frames", surface.key()) => frames[i] = n,
                    x if x == format!("{}_avg_us", surface.key()) => avg[i] = n,
                    x if x == format!("{}_worst_us", surface.key()) => worst[i] = n,
                    _ => {}
                }
            }
            if k.trim() == "cpu_pct_x10" {
                out.cpu_pct_x10 = Some(n.min(1000) as u32);
            }
        }
        for (i, surface) in Surface::ALL.iter().enumerate() {
            *out.stats(*surface) = FrameStats { frames: frames[i], sum_us: avg[i].saturating_mul(frames[i]), worst_us: worst[i] };
        }
        out
    }
}

/// Process CPU between two samples, percent of total capacity times
/// ten. CPU times are 100 ns units (GetProcessTimes), `wall_ms` the
/// elapsed wall time, `cores` the processor count. None when the
/// window is degenerate; clamped to 100.0 %.
pub fn cpu_pct_x10(prev_cpu_100ns: u64, cpu_100ns: u64, wall_ms: u64, cores: u32) -> Option<u32> {
    if wall_ms == 0 || cores == 0 || cpu_100ns < prev_cpu_100ns {
        return None;
    }
    let cpu_ms = (cpu_100ns - prev_cpu_100ns) as f64 / 10_000.0;
    let pct = cpu_ms / (wall_ms as f64 * cores as f64) * 1000.0;
    Some(pct.round().clamp(0.0, 1000.0) as u32)
}

/// The tail of `text` that fits `cap` bytes, cut on a line boundary so
/// rotation never leaves half a record. A single line longer than the
/// cap is dropped whole rather than kept partial.
pub fn trim_log(text: &str, cap: usize) -> &str {
    if text.len() <= cap {
        return text;
    }
    let mut cut = text.len() - cap;
    while cut < text.len() && !text.is_char_boundary(cut) {
        cut += 1;
    }
    // A cut landing exactly on a line start keeps that whole line;
    // it already fits the cap, so do not skip to the next one.
    if cut == 0 || text.as_bytes()[cut - 1] == b'\n' {
        return &text[cut..];
    }
    match text[cut..].find('\n') {
        Some(at) => &text[cut + at + 1..],
        None => "",
    }
}

/// `perf-log` in personal.txt text: last line wins, `1`/`true`/`on`
/// switch it on, everything else (including absent) is off.
pub fn enabled_in(text: &str) -> bool {
    let mut on = false;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("perf-log") {
                on = matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on");
            }
        }
    }
    on
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("WinRust"))
}

pub fn log_path() -> Option<PathBuf> {
    dir().map(|d| d.join("perf.log"))
}

pub fn summary_path() -> Option<PathBuf> {
    dir().map(|d| d.join("perf-summary.txt"))
}

/// Appends one window to the capped log and rewrites the summary.
/// Only called while logging is on. Rotation: when the log is over
/// the cap it is rewritten as its newest [`LOG_CAP`] bytes of whole
/// lines before the new line lands, so the file stays bounded.
pub fn flush(summary: &Summary, ts_unix: u64) -> bool {
    use std::io::Write;
    let (Some(log), Some(sum)) = (log_path(), summary_path()) else { return false };
    if let Some(d) = log.parent() {
        if std::fs::create_dir_all(d).is_err() {
            return false;
        }
    }
    let line = summary.to_log_line(ts_unix);
    let existing = std::fs::read_to_string(&log).unwrap_or_default();
    let ok = if existing.len() + line.len() > LOG_CAP {
        let kept = trim_log(&existing, LOG_CAP.saturating_sub(line.len()));
        std::fs::write(&log, format!("{kept}{line}")).is_ok()
    } else {
        std::fs::OpenOptions::new().create(true).append(true).open(&log)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .is_ok()
    };
    ok && std::fs::write(&sum, summary.to_text(ts_unix)).is_ok()
}

/// The last flushed window, for the Settings row. None = never logged.
pub fn read_summary() -> Option<Summary> {
    let text = std::fs::read_to_string(summary_path()?).ok()?;
    let summary = Summary::from_text(&text);
    (!summary.is_empty()).then_some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_avg_worst_and_empty_is_zero() {
        let mut s = FrameStats::default();
        assert_eq!(s.avg_us(), 0);
        s.record(1000);
        s.record(3000);
        s.record(2000);
        assert_eq!((s.frames, s.avg_us(), s.worst_us), (3, 2000, 3000));
    }

    #[test]
    fn summary_round_trips_through_text_and_log_line() {
        let mut sum = Summary::default();
        sum.stats(Surface::Bar).record(1500);
        sum.stats(Surface::Bar).record(2500);
        sum.stats(Surface::Island).record(800);
        sum.stats(Surface::Pet).record(4200);
        sum.stats(Surface::Weather).record(9000);
        sum.cpu_pct_x10 = Some(83);
        let back = Summary::from_text(&sum.to_text(123));
        assert_eq!(back.bar.avg_us(), 2000);
        assert_eq!(back.bar.worst_us, 2500);
        assert_eq!(back.island.frames, 1);
        assert_eq!(back.dock.frames, 0);
        assert_eq!(back.pet.avg_us(), 4200);
        assert_eq!(back.weather.worst_us, 9000);
        assert_eq!(back.cpu_pct_x10, Some(83));
        let line = sum.to_log_line(123);
        assert!(line.starts_with("ts=123 bar_frames=2 bar_avg_us=2000"), "{line}");
        assert!(line.contains("cpu_pct_x10=83"));
        assert!(Summary::from_text("junk\nbar_frames=x\n").is_empty());
    }

    #[test]
    fn cpu_percent_is_of_total_capacity_and_clamped() {
        // 500 ms of CPU in 1000 ms wall on 4 cores = 12.5 % of total
        assert_eq!(cpu_pct_x10(0, 5_000_000, 1000, 4), Some(125));
        assert_eq!(cpu_pct_x10(0, u64::MAX / 2, 1000, 1), Some(1000));
        assert_eq!(cpu_pct_x10(10, 5, 1000, 4), None); // went backwards
        assert_eq!(cpu_pct_x10(0, 5, 0, 4), None);
        assert_eq!(cpu_pct_x10(0, 5, 1000, 0), None);
    }

    #[test]
    fn rotation_keeps_whole_newest_lines_within_cap() {
        let text = "aaaa\nbbbb\ncccc\ndddd\n";
        assert_eq!(trim_log(text, 100), text);
        assert_eq!(trim_log(text, 10), "cccc\ndddd\n");
        assert_eq!(trim_log(text, 5), "dddd\n");
        assert_eq!(trim_log(text, 9), "dddd\n");
        assert_eq!(trim_log(text, 4), "");
        assert_eq!(trim_log("one-very-long-line\n", 8), "");
    }

    #[test]
    fn switch_is_off_unless_switched_on_last_line_wins() {
        assert!(!enabled_in(""));
        assert!(!enabled_in("perf-log=0\n"));
        assert!(enabled_in("perf-log=1\n"));
        assert!(enabled_in("PERF-LOG = on\n"));
        assert!(!enabled_in("perf-log=1\nperf-log=0\n"));
        assert!(enabled_in("perf-log=0\nperf-log=true\n"));
        assert!(!enabled_in("perf-logging=1\n"));
    }
}
