//! Safety net for topbar: if the bar process is gone while the real taskbar is still hidden (crash, kill, bad boot),
//! the user would have no taskbar at all. reshell is already running from the Run key, so it watches: first
//! `topbar.exe --restore` (the taskbar is back at once), then it starts the bar again. A bar that keeps dying is given up
//! after `MAX_RESTARTS` tries in a row, so a bar that crashes on start cannot loop forever; the taskbar then stays.
use std::{os::windows::process::CommandExt, process::Command, thread, time::{Duration, Instant}};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};

const MAX_RESTARTS: u32 = 3;
const STABLE: Duration = Duration::from_secs(60); // a minute of a running bar: it was a one-off crash, the tries start over
const BROKEN_GRACE: Duration = Duration::from_secs(5); // broken this long in a row before recovering (see Guard::step)

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Broken = no bar, and a taskbar that exists but is hidden.
fn broken(bar_up: bool, tray_present: bool, tray_visible: bool) -> bool {
    !bar_up && tray_present && !tray_visible
}

#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// Bring the taskbar back, then start the bar again.
    Recover,
}

#[derive(Default)]
struct Guard {
    broken_since: Option<Duration>,
    restarts: u32,
    stable_since: Option<Duration>,
}

impl Guard {
    /// One look (every second now; `now` is how long the watchdog has been running): what to do now. The
    /// graces are durations, not check counts, so the finer look only finds a broken bar sooner (5-6 s after
    /// it breaks, not the old 5 s tick's 5-10 s) without shortening the proof either grace asks for.
    fn step(&mut self, bar_up: bool, broke: bool, now: Duration) -> Act {
        if bar_up {
            let since = *self.stable_since.get_or_insert(now);
            if now.saturating_sub(since) >= STABLE {
                self.restarts = 0;
            }
        } else {
            self.stable_since = None;
        }
        if !broke {
            self.broken_since = None;
            return Act::Nothing;
        }
        let since = *self.broken_since.get_or_insert(now);
        // broken continuously for the grace: a bar that is only just starting must not be "restored" under its feet
        if now.saturating_sub(since) >= BROKEN_GRACE && self.restarts < MAX_RESTARTS {
            self.restarts += 1;
            self.broken_since = None;
            return Act::Recover;
        }
        Act::Nothing
    }
}

pub fn run() {
    let mut g = Guard::default();
    let began = Instant::now();
    loop {
        // two FindWindow calls a second is not a poll worth saving; the old 5 s sleep also delayed the first
        // look, so a bar broken from the start of sign-in waited that long before the grace even began
        let (bar, tray) = unsafe { (FindWindowW(wide("topbar").as_ptr(), std::ptr::null()), FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null())) };
        let broke = broken(!bar.is_null(), !tray.is_null(), !tray.is_null() && unsafe { IsWindowVisible(tray) } != 0);
        if g.step(!bar.is_null(), broke, began.elapsed()) == Act::Recover {
            if let Ok(exe) = std::env::current_exe() {
                let topbar = exe.with_file_name("topbar.exe");
                let _ = Command::new(&topbar).arg("--restore").creation_flags(0x0800_0000).status();
                let _ = Command::new(&topbar).creation_flags(0x0800_0000).spawn(); // detached: the bar outlives this call
            }
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_bar_gone_and_taskbar_hidden_is_broken() {
        assert!(broken(false, true, false));
        assert!(!broken(true, true, false)); // bar running: taskbar is meant to be hidden
        assert!(!broken(false, true, true)); // taskbar already back
        assert!(!broken(false, false, false)); // explorer restarting
    }

    #[test]
    fn recovers_after_the_broken_grace() {
        let s = Duration::from_secs;
        let mut g = Guard::default();
        assert_eq!(g.step(false, true, s(0)), Act::Nothing);
        assert_eq!(g.step(false, true, s(4)), Act::Nothing); // a bar only just starting
        assert_eq!(g.step(false, true, s(5)), Act::Recover);
        // a moment of health restarts the grace
        assert_eq!(g.step(false, true, s(6)), Act::Nothing);
        assert_eq!(g.step(true, false, s(7)), Act::Nothing);
        assert_eq!(g.step(false, true, s(8)), Act::Nothing);
        assert_eq!(g.step(false, true, s(12)), Act::Nothing);
        assert_eq!(g.step(false, true, s(13)), Act::Recover);
    }

    #[test]
    fn a_bar_that_keeps_crashing_is_given_up() {
        let mut g = Guard::default();
        let mut recovered = 0;
        for t in 0..40 {
            // the bar starts, dies at once: broken again
            if g.step(false, true, Duration::from_secs(t)) == Act::Recover {
                recovered += 1;
            }
        }
        assert_eq!(recovered, MAX_RESTARTS);
    }

    #[test]
    fn a_stable_bar_gives_the_tries_back() {
        let s = Duration::from_secs;
        let mut g = Guard::default();
        for t in [0, 5, 6, 11] {
            g.step(false, true, s(t));
        }
        assert_eq!(g.restarts, 2);
        g.step(true, false, s(12));
        g.step(true, false, s(71)); // not yet a stable minute
        assert_eq!(g.restarts, 2);
        g.step(true, false, s(72));
        assert_eq!(g.restarts, 0);
    }
}
