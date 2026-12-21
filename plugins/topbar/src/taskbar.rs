//! topbar: hiding the stock Windows taskbar and bringing it back.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) unsafe fn set_state(hwnd: HWND, state: usize) {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    ab.lParam = state as isize;
    SHAppBarMessage(ABM_SETSTATE, &mut ab);
}

/// Hides the real taskbar and sets it to auto-hide so Windows gives its work-area strip back.
pub(super) unsafe fn hide_taskbar() {
    set_state(tray()[0], ABS_AUTOHIDE as usize);
    for t in ours_to_hide() {
        ShowWindow(t, SW_HIDE);
    }
}

/// Explorer's taskbars the bar replaces: the other monitors' ones while it has bars there (a display without a taskbar
/// counts as one), and on a display without a taskbar always.
pub(super) unsafe fn ours_to_hide() -> Vec<HWND> {
    let all = second::enabled();
    tray().into_iter().enumerate().filter(|&(i, t)| !t.is_null() && (i == 0 || all || second::hidden_at(t))).map(|(_, t)| t).collect()
}

pub(super) fn taskbar_state_file() -> PathBuf {
    appdata_file("topbar-taskbar-state.txt")
}

/// The taskbar mode (always on top / auto-hide bits) the user had before the bar hid it. It lives in a file so that
/// `--restore` (reshell's watchdog after a crash) puts back the user's own mode, not the Windows default.
pub(super) fn saved_taskbar_state() -> Option<usize> {
    std::fs::read_to_string(taskbar_state_file()).ok()?.trim().parse().ok()
}

pub(super) fn forget_taskbar_state() {
    let _ = std::fs::remove_file(taskbar_state_file());
}

/// At start: the mode to give back later. A file left by a crashed run wins (explorer's current mode is then our own
/// auto-hide); otherwise the current mode is the user's and is written down. Without explorer's taskbar: the default.
pub(super) unsafe fn remember_taskbar_state() -> usize {
    if let Some(s) = saved_taskbar_state() {
        return s;
    }
    let tb = tray()[0];
    if tb.is_null() {
        return ABS_ALWAYSONTOP as usize;
    }
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = tb;
    let s = SHAppBarMessage(ABM_GETSTATE, &mut ab);
    let _ = std::fs::write(taskbar_state_file(), s.to_string());
    s
}

pub(super) unsafe fn show_taskbar(state: usize) {
    let tb = tray()[0];
    if tb.is_null() {
        // No explorer taskbar (rs-shell): start explorer to bring back the native taskbar (#302).
        let _ = winrust_common::proc::start_shell_explorer();
        return;
    }
    set_state(tb, state);
    for t in tray().into_iter().filter(|t| !t.is_null()) {
        ShowWindow(t, SW_SHOWNA);
    }
}

// explorer re-shows its taskbar on hover / restart; hide it again
pub(super) unsafe fn hide_taskbar_if_shown() {
    if CLOSING.load(Relaxed) {
        return;
    }
    if ours_to_hide().into_iter().any(|t| IsWindowVisible(t) != 0) {
        hide_taskbar();
    }
}

/// WinEvents that can mean Explorer's taskbar just came back: created, shown, state changed, uncloaked.
/// The bar's hook already delivers the first, second and last; the 1 s status tick no longer polls for this.
pub(super) fn taskbar_event(ev: u32) -> bool {
    matches!(ev, 0x8000 | 0x8002 | 0x800A | 0x8018) // EVENT_OBJECT_CREATE / SHOW / STATECHANGE / UNCLOAKED
}

/// Explorer's own taskbar (primary or a secondary monitor's), never our tray host of the same class.
pub(super) unsafe fn is_explorer_taskbar(w: HWND) -> bool {
    if w.is_null() || w == HOST_HWND.load(Relaxed) as HWND {
        return false;
    }
    let mut cls = [0u16; 32];
    let n = GetClassNameW(w, cls.as_mut_ptr(), 32).max(0) as usize;
    matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// `win_event` fast path: true when `w` is Explorer's taskbar coming back, already re-hidden.
pub(super) unsafe fn rehide_on_event(ev: u32, w: HWND) -> bool {
    if !taskbar_event(ev) || !is_explorer_taskbar(w) {
        return false;
    }
    hide_taskbar_if_shown();
    true
}

pub(super) const RESUME_TIMER: usize = 46; // the settle pass after sleep/hibernate (#1071)

thread_local! {
    static LAST_RESUME: Cell<Option<u64>> = const { Cell::new(None) };
}

/// PBT_APMRESUMESUSPEND (the user woke it) and PBT_APMRESUMEAUTOMATIC (any wake) both arrive for one
/// user wake: settle once, not twice. Suspend and the other broadcasts are not a resume.
pub(super) fn resume_due(wp: usize, last: Option<u64>, now: u64) -> bool {
    matches!(wp, 0x0007 | 0x0012) && last.is_none_or(|t| now.saturating_sub(t) >= 5_000)
}

/// WM_POWERBROADCAST on the bar: after a resume the display, Explorer and the tray may need a moment,
/// so the re-assert runs on a short timer instead of inside the broadcast.
pub(super) unsafe fn on_power_broadcast(hwnd: HWND, wp: usize) {
    let now = now_ms();
    if resume_due(wp, LAST_RESUME.get(), now) {
        LAST_RESUME.set(Some(now));
        SetTimer(hwnd, RESUME_TIMER, 800, None);
    }
}

/// One idempotent pass that puts back everything sleep can leave stale (#1071): Explorer's taskbar
/// re-shown over the bar, the work-area strip, a fullscreen verdict from before the lid closed, the
/// clock's date, status readings, and tray icons apps re-registered with Explorer while we slept.
pub(super) unsafe fn resume_settle(hwnd: HWND) {
    KillTimer(hwnd, RESUME_TIMER);
    if CLOSING.load(Relaxed) {
        return;
    }
    clear_clock_date();
    hide_taskbar_if_shown();
    place(hwnd); // also re-syncs the other monitors' bars
    refresh_status();
    refresh_windows();
    fs_update(hwnd);
    announce();
    sync_host();
    InvalidateRect(hwnd, null(), 0);
    second::invalidate();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_taskbar_coming_back_events_rehide() {
        for ev in [0x8000, 0x8002, 0x800A, 0x8018] {
            assert!(taskbar_event(ev), "{ev:#x}");
        }
        for ev in [0x0003, 0x8001, 0x8003, 0x800C, 0x8017] {
            assert!(!taskbar_event(ev), "{ev:#x}"); // foreground, destroyed, hidden, name, cloaked
        }
    }

    #[test]
    fn one_wake_settles_once() {
        assert!(resume_due(0x0012, None, 100_000)); // automatic resume, first wake
        assert!(!resume_due(0x0007, Some(100_000), 100_400)); // the user-resume twin of the same wake
        assert!(resume_due(0x0007, Some(100_000), 106_000)); // a later wake
        assert!(!resume_due(0x0004, None, 100_000)); // PBT_APMSUSPEND is not a resume
        assert!(!resume_due(0x8013, None, 100_000)); // a power-setting change is not a resume
    }
}
