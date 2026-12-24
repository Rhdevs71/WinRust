//! Window tiling zones (halves / thirds / quarters), the end-task
//! escalation rule and the virtual-desktop marker model, as pure logic.
//!
//! The bar already snaps halves and quarters from the keyboard
//! (`plugins/topbar/src/winkeys.rs`) and the pointer edge
//! (`snapview::edge_target`); this module is the shared geometry those
//! callers and any settings preview can ask, extended with thirds and
//! two-thirds, plus the two window models that sit next to tiling in
//! the UI: ending a task without killing the shell by accident, and
//! the row of desktop markers. No window, process or registry access:
//! the caller owns applying a rectangle, closing/terminating a process
//! and switching desktops.

use crate::personal::Rect;

// ---------------------------------------------------------------- zones

/// A place a window can tile to inside one monitor's work area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zone {
    Full,
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    LeftThird,
    CenterThird,
    RightThird,
    LeftTwoThirds,
    RightTwoThirds,
    TopLeftQuarter,
    TopRightQuarter,
    BottomLeftQuarter,
    BottomRightQuarter,
    /// The middle half, full height: a reading column on a wide screen.
    CenterHalf,
}

impl Zone {
    pub const HALVES: [Zone; 4] = [Zone::LeftHalf, Zone::RightHalf, Zone::TopHalf, Zone::BottomHalf];
    pub const THIRDS: [Zone; 5] = [Zone::LeftThird, Zone::CenterThird, Zone::RightThird, Zone::LeftTwoThirds, Zone::RightTwoThirds];
    pub const QUARTERS: [Zone; 4] = [Zone::TopLeftQuarter, Zone::TopRightQuarter, Zone::BottomLeftQuarter, Zone::BottomRightQuarter];
    pub const ALL: [Zone; 15] = [
        Zone::Full, Zone::LeftHalf, Zone::RightHalf, Zone::TopHalf, Zone::BottomHalf,
        Zone::LeftThird, Zone::CenterThird, Zone::RightThird, Zone::LeftTwoThirds, Zone::RightTwoThirds,
        Zone::TopLeftQuarter, Zone::TopRightQuarter, Zone::BottomLeftQuarter, Zone::BottomRightQuarter,
        Zone::CenterHalf,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Zone::Full => "full",
            Zone::LeftHalf => "left-half",
            Zone::RightHalf => "right-half",
            Zone::TopHalf => "top-half",
            Zone::BottomHalf => "bottom-half",
            Zone::LeftThird => "left-third",
            Zone::CenterThird => "center-third",
            Zone::RightThird => "right-third",
            Zone::LeftTwoThirds => "left-two-thirds",
            Zone::RightTwoThirds => "right-two-thirds",
            Zone::TopLeftQuarter => "top-left",
            Zone::TopRightQuarter => "top-right",
            Zone::BottomLeftQuarter => "bottom-left",
            Zone::BottomRightQuarter => "bottom-right",
            Zone::CenterHalf => "center-half",
        }
    }

    pub fn parse(v: &str) -> Option<Zone> {
        let v = v.trim().to_ascii_lowercase().replace('_', "-");
        Zone::ALL.into_iter().find(|z| z.as_str() == v)
    }

    /// `(x0, x1, y0, y1)` as fractions of the work area, numerator over a
    /// shared denominator per axis: `(xn0, xn1, xd, yn0, yn1, yd)`.
    fn fractions(self) -> (i32, i32, i32, i32, i32, i32) {
        use Zone::*;
        match self {
            Full => (0, 1, 1, 0, 1, 1),
            LeftHalf => (0, 1, 2, 0, 1, 1),
            RightHalf => (1, 2, 2, 0, 1, 1),
            TopHalf => (0, 1, 1, 0, 1, 2),
            BottomHalf => (0, 1, 1, 1, 2, 2),
            LeftThird => (0, 1, 3, 0, 1, 1),
            CenterThird => (1, 2, 3, 0, 1, 1),
            RightThird => (2, 3, 3, 0, 1, 1),
            LeftTwoThirds => (0, 2, 3, 0, 1, 1),
            RightTwoThirds => (1, 3, 3, 0, 1, 1),
            TopLeftQuarter => (0, 1, 2, 0, 1, 2),
            TopRightQuarter => (1, 2, 2, 0, 1, 2),
            BottomLeftQuarter => (0, 1, 2, 1, 2, 2),
            BottomRightQuarter => (1, 2, 2, 1, 2, 2),
            CenterHalf => (1, 3, 4, 0, 1, 1),
        }
    }
}

/// The rectangle `zone` gets inside `work`, with `gap` px between
/// neighbouring tiled windows (half the gap on each side, so two
/// neighbours add up to the whole gap and the outer edge keeps half).
/// Edges are computed from the work area, never by adding widths, so
/// halves/thirds/quarters of an odd-sized area meet exactly: no
/// one-pixel seam and no overlap. A degenerate work area stays
/// degenerate instead of going negative.
pub fn zone_rect(work: Rect, zone: Zone, gap: i32) -> Rect {
    let (xn0, xn1, xd, yn0, yn1, yd) = zone.fractions();
    let edge = |origin: i32, len: i32, n: i32, d: i32| origin + len.max(0) * n / d;
    let (l, r) = (edge(work.x, work.w, xn0, xd), edge(work.x, work.w, xn1, xd));
    let (t, b) = (edge(work.y, work.h, yn0, yd), edge(work.y, work.h, yn1, yd));
    let g = gap.max(0) / 2;
    Rect::new(l + g, t + g, (r - l - 2 * g).max(0), (b - t - 2 * g).max(0))
}

/// Which zone a window frame already fills (each edge within `tol` px,
/// gap included), so a window tiled by hand or another tool counts.
pub fn zone_of(frame: Rect, work: Rect, gap: i32, tol: i32) -> Option<Zone> {
    Zone::ALL.into_iter().find(|&z| {
        let r = zone_rect(work, z, gap);
        (r.x - frame.x).abs() <= tol && (r.y - frame.y).abs() <= tol && (r.w - frame.w).abs() <= tol && (r.h - frame.h).abs() <= tol
    })
}

/// The zone a pointer drop asks for: a corner is that quarter, an edge
/// that half, anywhere else nothing. `edge` is how close to the work
/// area border counts, in px. Corners win over edges.
pub fn zone_at_point(work: Rect, x: i32, y: i32, edge: i32) -> Option<Zone> {
    if work.w <= 0 || work.h <= 0 || !work.contains(x, y) {
        return None;
    }
    let e = edge.clamp(1, (work.w.min(work.h) / 2).max(1));
    let (left, right) = (x < work.x + e, x >= work.x + work.w - e);
    let (top, bottom) = (y < work.y + e, y >= work.y + work.h - e);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => Zone::TopLeftQuarter,
        (_, true, true, _) => Zone::TopRightQuarter,
        (true, _, _, true) => Zone::BottomLeftQuarter,
        (_, true, _, true) => Zone::BottomRightQuarter,
        (true, ..) => Zone::LeftHalf,
        (_, true, ..) => Zone::RightHalf,
        (_, _, true, _) => Zone::TopHalf,
        (_, _, _, true) => Zone::BottomHalf,
        _ => return None,
    })
}

/// Repeated presses of one tiling shortcut walk a column through its
/// widths instead of re-applying the same rectangle: left goes
/// half -> third -> two-thirds -> half, right mirrored. Any other
/// current zone (or none) starts at the half.
pub fn cycle_column(current: Option<Zone>, right: bool) -> Zone {
    match (current, right) {
        (Some(Zone::LeftHalf), false) => Zone::LeftThird,
        (Some(Zone::LeftThird), false) => Zone::LeftTwoThirds,
        (Some(Zone::RightHalf), true) => Zone::RightThird,
        (Some(Zone::RightThird), true) => Zone::RightTwoThirds,
        (_, true) => Zone::RightHalf,
        _ => Zone::LeftHalf,
    }
}

/// Quarters mode (`tiling-zones=quarters`): repeated presses of one
/// side walk that side's half through its quarters and back:
/// left half -> top-left -> bottom-left -> left half, right mirrored.
/// Any other current zone (or none) starts at the side's half, so the
/// first press always lands somewhere predictable.
pub fn cycle_quarter(current: Option<Zone>, right: bool) -> Zone {
    match (current, right) {
        (Some(Zone::LeftHalf), false) => Zone::TopLeftQuarter,
        (Some(Zone::TopLeftQuarter), false) => Zone::BottomLeftQuarter,
        (Some(Zone::RightHalf), true) => Zone::TopRightQuarter,
        (Some(Zone::TopRightQuarter), true) => Zone::BottomRightQuarter,
        (_, true) => Zone::RightHalf,
        _ => Zone::LeftHalf,
    }
}

/// The tiling-zones choice as stored (`tiling-zones` in personal.txt):
/// the last recognised value wins, anything else is halves, the
/// behaviour the shell has always had.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZoneMode {
    Halves,
    Thirds,
    Quarters,
}

pub fn zone_mode_in(text: &str) -> ZoneMode {
    let mut mode = ZoneMode::Halves;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("tiling-zones") {
                mode = match v.trim().to_ascii_lowercase().as_str() {
                    "thirds" => ZoneMode::Thirds,
                    "quarters" => ZoneMode::Quarters,
                    _ => ZoneMode::Halves,
                };
            }
        }
    }
    mode
}

/// Lay `count` windows out with no choice asked of the user: one fills,
/// two split in halves, three take thirds, four take quarters, more
/// wrap into a grid of thirds by rows. Returns one zone per window
/// for the first four; beyond that the caller grids by index.
pub fn auto_zones(count: usize) -> Vec<Zone> {
    match count {
        0 => Vec::new(),
        1 => vec![Zone::Full],
        2 => vec![Zone::LeftHalf, Zone::RightHalf],
        3 => vec![Zone::LeftThird, Zone::CenterThird, Zone::RightThird],
        _ => Zone::QUARTERS.to_vec(),
    }
}

// ---------------------------------------------------------------- end task

/// Why an end-task request must not run as asked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EndTaskRefusal {
    /// PID 0/4 and the critical system processes: ending one bugchecks
    /// or logs the user out, it never "closes an app".
    SystemProcess,
    /// Our own process: the shell ending itself from its own menu.
    OwnProcess,
}

/// What the UI may do with an end-task request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EndTaskVerdict {
    /// Ask the window to close first, terminate only if it stays.
    Graceful,
    /// The shell / a host other windows live in: confirm by name first.
    Confirm,
    Refuse(EndTaskRefusal),
}

/// Processes Windows cannot lose and stay up. Compared without the
/// `.exe`, case-insensitively, as process lists report them both ways.
const CRITICAL: [&str; 9] = ["system", "registry", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "fontdrvhost"];
/// Ending one takes the desktop or many apps with it: confirm, not refuse.
const CONFIRM: [&str; 5] = ["explorer", "dwm", "svchost", "sihost", "taskhostw"];

fn bare_name(name: &str) -> String {
    let n = name.trim().rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

/// Judge an end-task request. `own_pid` is the caller's process; a
/// request for it is refused rather than confirmed, because the menu
/// that would show the confirmation dies with the process.
pub fn end_task_verdict(pid: u32, name: &str, own_pid: u32) -> EndTaskVerdict {
    if pid == own_pid && pid != 0 {
        return EndTaskVerdict::Refuse(EndTaskRefusal::OwnProcess);
    }
    let bare = bare_name(name);
    if pid <= 4 || CRITICAL.contains(&bare.as_str()) {
        return EndTaskVerdict::Refuse(EndTaskRefusal::SystemProcess);
    }
    if CONFIRM.contains(&bare.as_str()) {
        return EndTaskVerdict::Confirm;
    }
    EndTaskVerdict::Graceful
}

/// One step of ending a task, in order. The caller performs the step
/// and reports back through [`EndTaskRun::advance`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EndTaskStep {
    /// Post the close message and start the grace clock.
    CloseWindow,
    /// Still alive inside the grace period: wait, show progress.
    Wait,
    /// Grace expired and it is still alive: terminate it.
    Terminate,
    /// It exited (or was already gone): done, nothing to force.
    Done,
}

/// The graceful-then-force run: close, wait `grace_ms`, terminate only
/// what ignored the close. Never terminates a process that exited on
/// its own, and never asks twice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EndTaskRun {
    pub grace_ms: u32,
    started: bool,
    terminated: bool,
}

impl EndTaskRun {
    pub fn new(grace_ms: u32) -> EndTaskRun {
        EndTaskRun { grace_ms: grace_ms.clamp(500, 30_000), started: false, terminated: false }
    }

    /// `elapsed_ms` since the close was posted, `alive` whether the
    /// process still exists at this check.
    pub fn advance(&mut self, elapsed_ms: u32, alive: bool) -> EndTaskStep {
        if !self.started {
            self.started = true;
            return if alive { EndTaskStep::CloseWindow } else { EndTaskStep::Done };
        }
        if !alive || self.terminated {
            return EndTaskStep::Done;
        }
        if elapsed_ms >= self.grace_ms {
            self.terminated = true;
            return EndTaskStep::Terminate;
        }
        EndTaskStep::Wait
    }
}

// ---------------------------------------------------------------- desktop markers

/// One virtual desktop as the marker row shows it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DesktopMarker {
    pub index: usize,
    /// The user's name for it; empty shows the number instead.
    pub name: String,
    pub windows: usize,
    pub active: bool,
    /// Something on it wants attention (a flashing taskbar button).
    pub urgent: bool,
}

impl DesktopMarker {
    /// What the marker reads: the name when there is one, else the
    /// 1-based number. Long names are cut so the row keeps its width.
    pub fn label(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            return (self.index + 1).to_string();
        }
        name.chars().take(12).collect()
    }

    /// The window-count badge, empty for none, capped so it stays a badge.
    pub fn badge(&self) -> String {
        match self.windows {
            0 => String::new(),
            1..=9 => self.windows.to_string(),
            _ => "9+".to_string(),
        }
    }
}

/// Build the marker row: `count` desktops (at least one, at most
/// `MAX_DESKTOPS`), `active` clamped into range, names and window
/// counts taken by index and padded with empties when short.
pub const MAX_DESKTOPS: usize = 16;

pub fn desktop_markers(count: usize, active: usize, names: &[String], windows: &[usize], urgent: &[bool]) -> Vec<DesktopMarker> {
    let count = count.clamp(1, MAX_DESKTOPS);
    let active = active.min(count - 1);
    (0..count)
        .map(|index| DesktopMarker {
            index,
            name: names.get(index).cloned().unwrap_or_default(),
            windows: windows.get(index).copied().unwrap_or(0),
            active: index == active,
            urgent: urgent.get(index).copied().unwrap_or(false),
        })
        .collect()
}

/// The desktop a wheel / arrow step lands on, wrapping at both ends.
/// A single desktop stays itself; `by` may be any step size.
pub fn desktop_step(current: usize, count: usize, by: i32) -> usize {
    let count = count.clamp(1, MAX_DESKTOPS) as i32;
    (current as i32 + by).rem_euclid(count) as usize
}

/// Desktop names as one tolerant text line each (`desktop-name-1=kerja`),
/// the same key=value spirit as the other personalisation files.
/// Separators and newlines cannot survive in a name.
pub fn sanitize_desktop_name(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '=' | ';' | '|' | '\n' | '\r')).collect::<String>().trim().chars().take(24).collect()
}

pub fn parse_desktop_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let Some(n) = key.trim().strip_prefix("desktop-name-").and_then(|s| s.parse::<usize>().ok()) else { continue };
        if n == 0 || n > MAX_DESKTOPS {
            continue;
        }
        if names.len() < n {
            names.resize(n, String::new());
        }
        names[n - 1] = sanitize_desktop_name(value);
    }
    while names.last().is_some_and(|s| s.is_empty()) {
        names.pop();
    }
    names
}

pub fn format_desktop_names(names: &[String]) -> String {
    names
        .iter()
        .take(MAX_DESKTOPS)
        .enumerate()
        .filter_map(|(i, n)| {
            let n = sanitize_desktop_name(n);
            (!n.is_empty()).then(|| format!("desktop-name-{}={n}\n", i + 1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect::new(0, 0, 1920, 1040);

    #[test]
    fn halves_thirds_quarters_meet_exactly() {
        assert_eq!(zone_rect(WORK, Zone::LeftHalf, 0), Rect::new(0, 0, 960, 1040));
        assert_eq!(zone_rect(WORK, Zone::RightHalf, 0), Rect::new(960, 0, 960, 1040));
        assert_eq!(zone_rect(WORK, Zone::CenterThird, 0), Rect::new(640, 0, 640, 1040));
        assert_eq!(zone_rect(WORK, Zone::RightTwoThirds, 0), Rect::new(640, 0, 1280, 1040));
        assert_eq!(zone_rect(WORK, Zone::BottomRightQuarter, 0), Rect::new(960, 520, 960, 520));
        // odd work area on a second monitor: neighbours share the edge
        let odd = Rect::new(-1919, 30, 1919, 1039);
        let l = zone_rect(odd, Zone::LeftThird, 0);
        let c = zone_rect(odd, Zone::CenterThird, 0);
        let r = zone_rect(odd, Zone::RightThird, 0);
        assert_eq!(l.x + l.w, c.x);
        assert_eq!(c.x + c.w, r.x);
        assert_eq!(r.x + r.w, odd.x + odd.w);
        let tl = zone_rect(odd, Zone::TopLeftQuarter, 0);
        let bl = zone_rect(odd, Zone::BottomLeftQuarter, 0);
        assert_eq!(tl.y + tl.h, bl.y);
        assert_eq!(bl.y + bl.h, odd.y + odd.h);
    }

    #[test]
    fn gap_is_shared_between_neighbours() {
        let l = zone_rect(WORK, Zone::LeftHalf, 8);
        let r = zone_rect(WORK, Zone::RightHalf, 8);
        assert_eq!(r.x - (l.x + l.w), 8);
        assert_eq!(l.x, 4); // half the gap at the outer edge
        assert_eq!(zone_rect(Rect::new(0, 0, 0, 0), Zone::Full, 8).w, 0);
        assert_eq!(zone_rect(WORK, Zone::Full, -4), WORK); // a negative gap is no gap
    }

    #[test]
    fn zone_names_round_trip_and_frames_are_recognised() {
        for z in Zone::ALL {
            assert_eq!(Zone::parse(z.as_str()), Some(z));
            assert_eq!(zone_of(zone_rect(WORK, z, 8), WORK, 8, 2), Some(z));
        }
        assert_eq!(Zone::parse("left_half"), Some(Zone::LeftHalf));
        assert_eq!(Zone::parse("ngawur"), None);
        assert_eq!(zone_of(Rect::new(100, 100, 800, 600), WORK, 0, 2), None);
    }

    #[test]
    fn pointer_drop_picks_corner_quarter_then_edge_half() {
        assert_eq!(zone_at_point(WORK, 2, 2, 6), Some(Zone::TopLeftQuarter));
        assert_eq!(zone_at_point(WORK, 1918, 1038, 6), Some(Zone::BottomRightQuarter));
        assert_eq!(zone_at_point(WORK, 2, 520, 6), Some(Zone::LeftHalf));
        assert_eq!(zone_at_point(WORK, 960, 2, 6), Some(Zone::TopHalf));
        assert_eq!(zone_at_point(WORK, 960, 520, 6), None);
        assert_eq!(zone_at_point(WORK, 5000, 520, 6), None);
    }

    #[test]
    fn repeated_shortcut_cycles_column_widths() {
        assert_eq!(cycle_column(None, false), Zone::LeftHalf);
        assert_eq!(cycle_column(Some(Zone::LeftHalf), false), Zone::LeftThird);
        assert_eq!(cycle_column(Some(Zone::LeftThird), false), Zone::LeftTwoThirds);
        assert_eq!(cycle_column(Some(Zone::LeftTwoThirds), false), Zone::LeftHalf);
        assert_eq!(cycle_column(Some(Zone::RightThird), true), Zone::RightTwoThirds);
        assert_eq!(cycle_column(Some(Zone::LeftHalf), true), Zone::RightHalf);
        assert_eq!(auto_zones(0), Vec::<Zone>::new());
        assert_eq!(auto_zones(3), vec![Zone::LeftThird, Zone::CenterThird, Zone::RightThird]);
        assert_eq!(auto_zones(9), Zone::QUARTERS.to_vec());
    }

    #[test]
    fn quarters_mode_cycles_half_through_quarters() {
        assert_eq!(cycle_quarter(None, false), Zone::LeftHalf);
        assert_eq!(cycle_quarter(Some(Zone::LeftHalf), false), Zone::TopLeftQuarter);
        assert_eq!(cycle_quarter(Some(Zone::TopLeftQuarter), false), Zone::BottomLeftQuarter);
        assert_eq!(cycle_quarter(Some(Zone::BottomLeftQuarter), false), Zone::LeftHalf);
        assert_eq!(cycle_quarter(Some(Zone::RightHalf), true), Zone::TopRightQuarter);
        assert_eq!(cycle_quarter(Some(Zone::TopRightQuarter), true), Zone::BottomRightQuarter);
        assert_eq!(cycle_quarter(Some(Zone::BottomRightQuarter), true), Zone::RightHalf);
        // pressing the other side starts at that side's half
        assert_eq!(cycle_quarter(Some(Zone::TopLeftQuarter), true), Zone::RightHalf);
        assert_eq!(zone_mode_in(""), ZoneMode::Halves);
        assert_eq!(zone_mode_in("tiling-zones=quarters\n"), ZoneMode::Quarters);
        assert_eq!(zone_mode_in("tiling-zones=thirds\ntiling-zones=halves\n"), ZoneMode::Halves);
        assert_eq!(zone_mode_in("tiling-zones=junk\n"), ZoneMode::Halves);
    }

    #[test]
    fn end_task_refuses_system_and_own_confirms_shell() {
        assert_eq!(end_task_verdict(4, "System", 100), EndTaskVerdict::Refuse(EndTaskRefusal::SystemProcess));
        assert_eq!(end_task_verdict(800, r"C:\Windows\System32\csrss.exe", 100), EndTaskVerdict::Refuse(EndTaskRefusal::SystemProcess));
        assert_eq!(end_task_verdict(100, "topbar.exe", 100), EndTaskVerdict::Refuse(EndTaskRefusal::OwnProcess));
        assert_eq!(end_task_verdict(900, "explorer.exe", 100), EndTaskVerdict::Confirm);
        assert_eq!(end_task_verdict(901, "svchost.exe", 100), EndTaskVerdict::Confirm);
        assert_eq!(end_task_verdict(902, "notepad.exe", 100), EndTaskVerdict::Graceful);
    }

    #[test]
    fn end_task_closes_first_and_terminates_only_what_stays() {
        let mut run = EndTaskRun::new(3000);
        assert_eq!(run.advance(0, true), EndTaskStep::CloseWindow);
        assert_eq!(run.advance(1000, true), EndTaskStep::Wait);
        assert_eq!(run.advance(3000, true), EndTaskStep::Terminate);
        assert_eq!(run.advance(4000, true), EndTaskStep::Done); // never twice
        let mut gone = EndTaskRun::new(3000);
        assert_eq!(gone.advance(0, true), EndTaskStep::CloseWindow);
        assert_eq!(gone.advance(500, false), EndTaskStep::Done);
        let mut already = EndTaskRun::new(10); // grace is clamped up
        assert_eq!(already.grace_ms, 500);
        assert_eq!(already.advance(0, false), EndTaskStep::Done);
    }

    #[test]
    fn desktop_markers_label_badge_and_wrap() {
        let names = vec!["kerja".to_string(), String::new(), "game-yang-panjang-sekali".to_string()];
        let m = desktop_markers(3, 1, &names, &[2, 0, 14], &[false, false, true]);
        assert_eq!(m[0].label(), "kerja");
        assert_eq!(m[1].label(), "2");
        assert_eq!(m[2].label().chars().count(), 12);
        assert_eq!(m[0].badge(), "2");
        assert_eq!(m[1].badge(), "");
        assert_eq!(m[2].badge(), "9+");
        assert!(m[1].active && m[2].urgent);
        assert_eq!(desktop_markers(0, 5, &[], &[], &[]).len(), 1);
        assert_eq!(desktop_step(0, 3, -1), 2);
        assert_eq!(desktop_step(2, 3, 1), 0);
        assert_eq!(desktop_step(1, 1, 7), 0);
    }

    #[test]
    fn desktop_names_round_trip_tolerantly() {
        let text = "desktop-name-2=game\ndesktop-name-1=kerja\nasing=1\ndesktop-name-99=jauh\n";
        let names = parse_desktop_names(text);
        assert_eq!(names, vec!["kerja".to_string(), "game".to_string()]);
        assert_eq!(parse_desktop_names(&format_desktop_names(&names)), names);
        assert_eq!(sanitize_desktop_name(" a=b;c\nd "), "abcd");
    }
}
