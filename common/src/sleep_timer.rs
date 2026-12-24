//! Sleep timer model: pause the music and/or lock the PC after
//! 15/30/60/90 minutes (or a custom span), with a warning card in the
//! last minute that carries a Cancel button ("Lagu akan dijeda, 0:42"
//! [Batal]) and an extend action. Pure state machine on an injected
//! millisecond clock, so the island/topbar owner only renders
//! [`SleepTimer::card`] and executes the [`SleepEvent::Fire`] action:
//! pause via the existing media controls, lock via the same
//! LockWorkStation path the launcher already uses. Nothing here touches
//! Windows, and a cancelled timer fires nothing, ever.
//!
//! The card is one banner with one primary action (Cancel), matching the
//! island banner pattern; progress for the edge light is
//! [`SleepTimer::progress`]. Persistence across a restart is the owner's
//! choice: [`SleepTimer::to_kv`] stores the wall-clock deadline, and a
//! deadline already passed while the program was closed is reported by
//! [`SleepTimer::from_kv`] as expired instead of firing late silently.

/// Preset spans the UI offers, minutes.
pub const PRESETS_MIN: [u32; 4] = [15, 30, 60, 90];
/// The warning card appears this long before firing.
pub const WARN_MS: u64 = 60_000;
pub const MAX_MINUTES: u32 = 12 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SleepAction {
    PauseMusic,
    Lock,
    PauseAndLock,
}

impl SleepAction {
    pub fn pauses_music(self) -> bool {
        matches!(self, SleepAction::PauseMusic | SleepAction::PauseAndLock)
    }
    pub fn locks(self) -> bool {
        matches!(self, SleepAction::Lock | SleepAction::PauseAndLock)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            SleepAction::PauseMusic => "pause",
            SleepAction::Lock => "lock",
            SleepAction::PauseAndLock => "pause-lock",
        }
    }
    pub fn parse(s: &str) -> Option<SleepAction> {
        match s.trim() {
            "pause" => Some(SleepAction::PauseMusic),
            "lock" => Some(SleepAction::Lock),
            "pause-lock" => Some(SleepAction::PauseAndLock),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SleepEvent {
    /// Entered the last minute: show the cancel card.
    Warn { remaining_ms: u64 },
    /// Deadline reached: execute the action now. Emitted exactly once.
    Fire { action: SleepAction },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    Running,
    Warned,
    Done,
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SleepTimer {
    phase: Phase,
    action: SleepAction,
    started_ms: u64,
    deadline_ms: u64,
}

impl Default for SleepTimer {
    fn default() -> SleepTimer {
        SleepTimer { phase: Phase::Idle, action: SleepAction::PauseMusic, started_ms: 0, deadline_ms: 0 }
    }
}

impl SleepTimer {
    pub const fn new() -> SleepTimer {
        SleepTimer { phase: Phase::Idle, action: SleepAction::PauseMusic, started_ms: 0, deadline_ms: 0 }
    }

    /// Start (or replace) the timer. Minutes are clamped to
    /// 1..=[`MAX_MINUTES`]; the UI presets are [`PRESETS_MIN`].
    pub fn start(&mut self, now_ms: u64, minutes: u32, action: SleepAction) {
        let span = minutes.clamp(1, MAX_MINUTES) as u64 * 60_000;
        self.phase = Phase::Running;
        self.action = action;
        self.started_ms = now_ms;
        self.deadline_ms = now_ms.saturating_add(span);
    }

    /// The Cancel button. True when a live timer was cancelled; a fired
    /// or idle timer has nothing to cancel.
    pub fn cancel(&mut self) -> bool {
        if matches!(self.phase, Phase::Running | Phase::Warned) {
            self.phase = Phase::Cancelled;
            true
        } else {
            false
        }
    }

    /// "+10 menit" from the warning card (or anywhere while running).
    /// Extending out of the warning window re-arms the warning.
    pub fn extend(&mut self, now_ms: u64, minutes: u32) -> bool {
        if !matches!(self.phase, Phase::Running | Phase::Warned) {
            return false;
        }
        let add = minutes.clamp(1, MAX_MINUTES) as u64 * 60_000;
        self.deadline_ms = self.deadline_ms.max(now_ms).saturating_add(add);
        if self.deadline_ms.saturating_sub(now_ms) > WARN_MS {
            self.phase = Phase::Running;
        }
        true
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Warned)
    }
    pub fn action(&self) -> SleepAction {
        self.action
    }
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        if self.is_active() {
            self.deadline_ms.saturating_sub(now_ms)
        } else {
            0
        }
    }
    /// 0.0 at start to 1.0 at the deadline, for the island edge light.
    pub fn progress(&self, now_ms: u64) -> f32 {
        if !self.is_active() || self.deadline_ms <= self.started_ms {
            return if self.phase == Phase::Done { 1.0 } else { 0.0 };
        }
        let done = now_ms.saturating_sub(self.started_ms) as f64;
        let span = (self.deadline_ms - self.started_ms) as f64;
        (done / span).clamp(0.0, 1.0) as f32
    }

    /// Advance the clock. Returns at most one event per call: `Warn`
    /// once when the last minute begins (a timer started under a minute
    /// warns on the first tick), then `Fire` once at the deadline. If a
    /// tick jumps straight past the deadline, only `Fire` is returned.
    pub fn tick(&mut self, now_ms: u64) -> Option<SleepEvent> {
        if !self.is_active() {
            return None;
        }
        if now_ms >= self.deadline_ms {
            self.phase = Phase::Done;
            return Some(SleepEvent::Fire { action: self.action });
        }
        let remaining = self.deadline_ms - now_ms;
        if remaining <= WARN_MS && self.phase == Phase::Running {
            self.phase = Phase::Warned;
            return Some(SleepEvent::Warn { remaining_ms: remaining });
        }
        None
    }

    /// What the warning/countdown card shows right now, or None when no
    /// card belongs on screen (idle, done, cancelled, or still far out
    /// and `always` is false). The card always carries Cancel; the
    /// countdown text is `m:ss` under an hour, `h:mm:ss` past it.
    pub fn card(&self, now_ms: u64, always: bool) -> Option<SleepCard> {
        if !self.is_active() {
            return None;
        }
        let remaining = self.remaining_ms(now_ms);
        if !always && remaining > WARN_MS {
            return None;
        }
        Some(SleepCard {
            action: self.action,
            remaining_ms: remaining,
            countdown: fmt_countdown(remaining),
            warning: remaining <= WARN_MS,
            show_cancel: true,
        })
    }

    /// Persist as `sleep-timer-*` lines against a wall-clock deadline
    /// (unix ms). `now_wall_ms` is the caller's wall clock paired with
    /// the monotonic `now_ms` the timer runs on.
    pub fn to_kv(&self, now_ms: u64, now_wall_ms: u64) -> String {
        if !self.is_active() {
            return String::new();
        }
        let deadline_wall = now_wall_ms.saturating_add(self.remaining_ms(now_ms));
        format!("sleep-timer-action={}\nsleep-timer-deadline-ms={}\n", self.action.as_str(), deadline_wall)
    }

    /// Restore from [`SleepTimer::to_kv`] lines. `Err(action)` means the
    /// deadline passed while away: the caller tells the user instead of
    /// pausing/locking out of nowhere. `Ok(None)`: nothing stored.
    pub fn from_kv(text: &str, now_ms: u64, now_wall_ms: u64) -> Result<Option<SleepTimer>, SleepAction> {
        let (mut action, mut deadline) = (None, None);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "sleep-timer-action" => action = SleepAction::parse(v),
                "sleep-timer-deadline-ms" => deadline = v.trim().parse::<u64>().ok(),
                _ => {}
            }
        }
        let (Some(action), Some(deadline)) = (action, deadline) else {
            return Ok(None);
        };
        if deadline <= now_wall_ms {
            return Err(action);
        }
        let remaining = deadline - now_wall_ms;
        Ok(Some(SleepTimer {
            phase: if remaining <= WARN_MS { Phase::Warned } else { Phase::Running },
            action,
            started_ms: now_ms,
            deadline_ms: now_ms.saturating_add(remaining),
        }))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SleepCard {
    pub action: SleepAction,
    pub remaining_ms: u64,
    pub countdown: String,
    /// Inside the last minute: the card is a warning, not a status.
    pub warning: bool,
    pub show_cancel: bool,
}

/// `m:ss`, or `h:mm:ss` past an hour. Rounds up, so the card never shows
/// 0:00 while time remains.
pub fn fmt_countdown(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_warn_then_fire_once() {
        for minutes in PRESETS_MIN {
            let mut t = SleepTimer::new();
            t.start(0, minutes, SleepAction::PauseAndLock);
            let deadline = minutes as u64 * 60_000;
            assert_eq!(t.tick(deadline - WARN_MS - 1), None);
            assert_eq!(t.tick(deadline - WARN_MS), Some(SleepEvent::Warn { remaining_ms: WARN_MS }));
            assert_eq!(t.tick(deadline - 1), None);
            assert_eq!(t.tick(deadline), Some(SleepEvent::Fire { action: SleepAction::PauseAndLock }));
            assert_eq!(t.tick(deadline + 60_000), None);
            assert!(!t.is_active());
        }
    }

    #[test]
    fn cancel_card_and_extend() {
        let mut t = SleepTimer::new();
        t.start(0, 15, SleepAction::PauseMusic);
        assert!(t.card(0, false).is_none());
        let card = t.card(14 * 60_000 + 18_000, false).unwrap();
        assert_eq!(card.countdown, "0:42");
        assert!(card.warning && card.show_cancel);
        // extend out of the warning window re-arms it
        assert!(matches!(t.tick(14 * 60_000 + 18_000), Some(SleepEvent::Warn { .. })));
        assert!(t.extend(14 * 60_000 + 18_000, 10));
        assert_eq!(t.tick(15 * 60_000), None);
        assert!(matches!(t.tick(24 * 60_000 + 18_000), Some(SleepEvent::Warn { .. })));
        assert!(t.cancel());
        assert_eq!(t.tick(99 * 60_000), None);
        assert!(!t.cancel());
    }

    #[test]
    fn jump_past_deadline_fires_without_warn() {
        let mut t = SleepTimer::new();
        t.start(0, 30, SleepAction::Lock);
        assert_eq!(t.tick(31 * 60_000), Some(SleepEvent::Fire { action: SleepAction::Lock }));
        assert_eq!(t.progress(31 * 60_000), 1.0);
        assert_eq!(fmt_countdown(90 * 60_000), "1:30:00");
        assert_eq!(fmt_countdown(1), "0:01");
    }

    #[test]
    fn persistence_and_expired_while_away() {
        let mut t = SleepTimer::new();
        t.start(1_000, 30, SleepAction::PauseMusic);
        let kv = t.to_kv(1_000, 1_700_000_000_000);
        let back = SleepTimer::from_kv(&kv, 5_000, 1_700_000_600_000).unwrap().unwrap();
        assert_eq!(back.remaining_ms(5_000), 20 * 60_000);
        assert_eq!(
            SleepTimer::from_kv(&kv, 5_000, 1_700_002_000_000),
            Err(SleepAction::PauseMusic)
        );
        assert_eq!(SleepTimer::from_kv("other=1\n", 0, 0).unwrap(), None);
        assert_eq!(SleepTimer::new().to_kv(0, 0), "");
    }
}
