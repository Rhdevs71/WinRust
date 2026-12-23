//! Custom reminders and countdowns model: many named reminders (once,
//! daily, weekdays, weekly, monthly) with lead time and snooze, and many
//! named countdowns (once, or yearly for birthdays/anniversaries), for
//! the island Pengingat tab and the summary cards ("Tenggat terdekat,
//! 5 jam lagi"). Pure model on unix-second instants injected by the
//! caller; the owner renders banners (one primary action: Selesai) and
//! persists [`ReminderStore::to_text`].
//!
//! Honest clock note: occurrences advance in UTC civil time. Indonesia
//! has no daylight saving, so a daily 07:00 reminder stays 07:00 there;
//! in a DST zone a repeating reminder can drift an hour across a change
//! until the owner re-anchors it from local wall time. That trade keeps
//! this module free of a time-zone database; the picked place's zone is
//! in `cities::PlaceSelection` for the owner that wants to re-anchor.
//!
//! Firing is exactly-once per occurrence: [`ReminderStore::due`] returns
//! each occurrence once and records it, so a 1-second tick loop cannot
//! banner the same reminder twice, and an occurrence missed while the
//! program was closed fires once on return (marked late), not silently
//! dropped and not replayed per missed day.

pub const MAX_REMINDERS: usize = 200;
pub const MAX_COUNTDOWNS: usize = 50;
pub const MAX_TITLE: usize = 80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Once,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    pub fn as_str(self) -> &'static str {
        match self {
            Repeat::Once => "once",
            Repeat::Daily => "daily",
            Repeat::Weekdays => "weekdays",
            Repeat::Weekly => "weekly",
            Repeat::Monthly => "monthly",
            Repeat::Yearly => "yearly",
        }
    }
    pub fn parse(s: &str) -> Option<Repeat> {
        match s.trim() {
            "once" => Some(Repeat::Once),
            "daily" => Some(Repeat::Daily),
            "weekdays" => Some(Repeat::Weekdays),
            "weekly" => Some(Repeat::Weekly),
            "monthly" => Some(Repeat::Monthly),
            "yearly" => Some(Repeat::Yearly),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CustomReminder {
    pub id: u64,
    pub title: String,
    pub note: String,
    /// Next occurrence (unix seconds, UTC civil for repeats).
    pub at_unix: i64,
    pub repeat: Repeat,
    /// Banner this many minutes before `at_unix`.
    pub lead_minutes: u32,
    pub enabled: bool,
    /// Snoozed until this instant; the occurrence itself does not move.
    pub snooze_until_unix: i64,
    /// The occurrence last handed out by `due`, for exactly-once.
    pub last_fired_unix: i64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NamedCountdown {
    pub id: u64,
    pub label: String,
    pub target_unix: i64,
    /// Yearly roll-over (birthday); otherwise it stays passed.
    pub yearly: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Remaining {
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub passed: bool,
}

impl NamedCountdown {
    /// The target as it currently counts: a yearly countdown whose day
    /// has passed rolls to next year; a plain one stays in the past.
    pub fn effective_target(&self, now_unix: i64) -> i64 {
        let mut target = self.target_unix;
        if self.yearly {
            while target <= now_unix {
                target = add_months(target, 12);
            }
        }
        target
    }
    pub fn remaining(&self, now_unix: i64) -> Remaining {
        let diff = self.effective_target(now_unix) - now_unix;
        if diff <= 0 {
            return Remaining { passed: true, ..Remaining::default() };
        }
        Remaining {
            days: diff / 86_400,
            hours: diff % 86_400 / 3600,
            minutes: diff % 3600 / 60,
            seconds: diff % 60,
            passed: false,
        }
    }
    /// Short card text: "5 jam lagi", "3 hari lagi", "12 menit lagi",
    /// "sudah lewat". Indonesian first, like the summary cards.
    pub fn card_text(&self, now_unix: i64) -> String {
        let r = self.remaining(now_unix);
        if r.passed {
            "sudah lewat".to_string()
        } else if r.days >= 1 {
            format!("{} hari lagi", r.days)
        } else if r.hours >= 1 {
            format!("{} jam lagi", r.hours)
        } else if r.minutes >= 1 {
            format!("{} menit lagi", r.minutes)
        } else {
            format!("{} detik lagi", r.seconds.max(1))
        }
    }
}

/// One due occurrence handed to the banner layer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DueReminder {
    pub id: u64,
    pub title: String,
    pub note: String,
    pub at_unix: i64,
    /// Seconds past the moment (lead time excluded); >0 means late.
    pub late_seconds: i64,
}

#[derive(Clone, Default, Debug)]
pub struct ReminderStore {
    pub reminders: Vec<CustomReminder>,
    pub countdowns: Vec<NamedCountdown>,
    next_id: u64,
}

impl ReminderStore {
    pub fn new() -> ReminderStore {
        ReminderStore { reminders: Vec::new(), countdowns: Vec::new(), next_id: 1 }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    /// Add a reminder; None when the title is empty or the store is full.
    pub fn add_reminder(
        &mut self,
        title: &str,
        note: &str,
        at_unix: i64,
        repeat: Repeat,
        lead_minutes: u32,
    ) -> Option<u64> {
        let title: String = title.trim().chars().take(MAX_TITLE).collect();
        if title.is_empty() || self.reminders.len() >= MAX_REMINDERS {
            return None;
        }
        let id = self.alloc_id();
        self.reminders.push(CustomReminder {
            id,
            title,
            note: note.trim().chars().take(200).collect(),
            at_unix,
            repeat,
            lead_minutes: lead_minutes.min(7 * 24 * 60),
            enabled: true,
            snooze_until_unix: 0,
            last_fired_unix: 0,
        });
        Some(id)
    }

    pub fn add_countdown(&mut self, label: &str, target_unix: i64, yearly: bool) -> Option<u64> {
        let label: String = label.trim().chars().take(MAX_TITLE).collect();
        if label.is_empty() || self.countdowns.len() >= MAX_COUNTDOWNS {
            return None;
        }
        let id = self.alloc_id();
        self.countdowns.push(NamedCountdown { id, label, target_unix, yearly });
        Some(id)
    }

    pub fn remove_reminder(&mut self, id: u64) -> bool {
        let before = self.reminders.len();
        self.reminders.retain(|r| r.id != id);
        self.reminders.len() != before
    }
    pub fn remove_countdown(&mut self, id: u64) -> bool {
        let before = self.countdowns.len();
        self.countdowns.retain(|c| c.id != id);
        self.countdowns.len() != before
    }
    pub fn set_enabled(&mut self, id: u64, enabled: bool) -> bool {
        match self.reminders.iter_mut().find(|r| r.id == id) {
            Some(r) => {
                r.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Occurrences due at `now_unix` (lead time included), each handed
    /// out exactly once. A repeating reminder that was missed for days
    /// hands out its oldest missed occurrence once, then jumps to the
    /// next future one: no replay storm after a holiday.
    pub fn due(&mut self, now_unix: i64) -> Vec<DueReminder> {
        let mut out = Vec::new();
        for r in self.reminders.iter_mut() {
            if !r.enabled || r.at_unix == r.last_fired_unix {
                continue;
            }
            let fire_at = r.at_unix - r.lead_minutes as i64 * 60;
            if now_unix < fire_at || now_unix < r.snooze_until_unix {
                continue;
            }
            out.push(DueReminder {
                id: r.id,
                title: r.title.clone(),
                note: r.note.clone(),
                at_unix: r.at_unix,
                late_seconds: (now_unix - r.at_unix).max(0),
            });
            r.last_fired_unix = r.at_unix;
            r.snooze_until_unix = 0;
            if r.repeat != Repeat::Once {
                r.at_unix = next_occurrence(r.at_unix, r.repeat, now_unix);
            }
        }
        out.sort_by_key(|d| d.at_unix);
        out
    }

    /// "Tunda 10 menit" on the banner. The same occurrence banners again
    /// after the snooze; completing it is [`ReminderStore::complete`].
    pub fn snooze(&mut self, id: u64, now_unix: i64, minutes: u32) -> bool {
        match self.reminders.iter_mut().find(|r| r.id == id && r.enabled) {
            Some(r) => {
                // Re-arm the occurrence that just fired so it can banner
                // again once the snooze runs out.
                if r.last_fired_unix == r.at_unix && r.repeat == Repeat::Once {
                    r.last_fired_unix = 0;
                } else if r.last_fired_unix != 0 && r.repeat != Repeat::Once {
                    r.at_unix = r.last_fired_unix;
                    r.last_fired_unix = 0;
                }
                r.snooze_until_unix = now_unix + minutes.clamp(1, 24 * 60) as i64 * 60;
                true
            }
            None => false,
        }
    }

    /// The banner's primary action (Selesai): a one-off reminder is
    /// removed, a repeating one moves to its next occurrence.
    pub fn complete(&mut self, id: u64, now_unix: i64) -> bool {
        let Some(pos) = self.reminders.iter().position(|r| r.id == id) else {
            return false;
        };
        if self.reminders[pos].repeat == Repeat::Once {
            self.reminders.remove(pos);
        } else {
            let r = &mut self.reminders[pos];
            let from = r.at_unix.max(now_unix);
            r.at_unix = next_occurrence(from, r.repeat, now_unix);
            r.snooze_until_unix = 0;
        }
        true
    }

    /// Enabled reminders soonest first, for the Pengingat tab list.
    pub fn upcoming(&self, limit: usize) -> Vec<&CustomReminder> {
        let mut out: Vec<&CustomReminder> = self.reminders.iter().filter(|r| r.enabled).collect();
        out.sort_by_key(|r| r.at_unix);
        out.truncate(limit);
        out
    }

    /// The nearest countdown that has not passed (yearly ones roll), for
    /// the summary card. None when every countdown is in the past.
    pub fn nearest_countdown(&self, now_unix: i64) -> Option<&NamedCountdown> {
        self.countdowns
            .iter()
            .filter(|c| c.effective_target(now_unix) > now_unix)
            .min_by_key(|c| c.effective_target(now_unix))
    }

    /// One line per item, `|` separated with `\` escaping, tolerant to
    /// hand edits: bad lines are skipped on read, never fatal.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for r in &self.reminders {
            out.push_str(&format!(
                "reminder|{}|{}|{}|{}|{}|{}|{}|{}|{}\n",
                r.id,
                esc(&r.title),
                esc(&r.note),
                r.at_unix,
                r.repeat.as_str(),
                r.lead_minutes,
                u8::from(r.enabled),
                r.snooze_until_unix,
                r.last_fired_unix
            ));
        }
        for c in &self.countdowns {
            out.push_str(&format!(
                "countdown|{}|{}|{}|{}\n",
                c.id,
                esc(&c.label),
                c.target_unix,
                u8::from(c.yearly)
            ));
        }
        out
    }

    pub fn from_text(text: &str) -> ReminderStore {
        let mut store = ReminderStore::new();
        for line in text.lines() {
            let f = split_escaped(line);
            match f.first().map(|s| s.as_str()) {
                Some("reminder") if f.len() == 10 && store.reminders.len() < MAX_REMINDERS => {
                    let parsed = (|| {
                        Some(CustomReminder {
                            id: f[1].parse().ok()?,
                            title: f[2].chars().take(MAX_TITLE).collect(),
                            note: f[3].chars().take(200).collect(),
                            at_unix: f[4].parse().ok()?,
                            repeat: Repeat::parse(&f[5])?,
                            lead_minutes: f[6].parse::<u32>().ok()?.min(7 * 24 * 60),
                            enabled: f[7] != "0",
                            snooze_until_unix: f[8].parse().unwrap_or(0),
                            last_fired_unix: f[9].parse().unwrap_or(0),
                        })
                    })();
                    if let Some(r) = parsed {
                        if !r.title.trim().is_empty() {
                            store.next_id = store.next_id.max(r.id + 1);
                            store.reminders.push(r);
                        }
                    }
                }
                Some("countdown") if f.len() == 5 && store.countdowns.len() < MAX_COUNTDOWNS => {
                    let parsed = (|| {
                        Some(NamedCountdown {
                            id: f[1].parse().ok()?,
                            label: f[2].chars().take(MAX_TITLE).collect(),
                            target_unix: f[3].parse().ok()?,
                            yearly: f[4] == "1",
                        })
                    })();
                    if let Some(c) = parsed {
                        if !c.label.trim().is_empty() {
                            store.next_id = store.next_id.max(c.id + 1);
                            store.countdowns.push(c);
                        }
                    }
                }
                _ => {}
            }
        }
        store
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('|', "\\|").replace('\n', "\\n")
}

fn split_escaped(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('n') => cur.push('\n'),
                Some(other) => cur.push(other),
                None => cur.push('\\'),
            },
            '|' => fields.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    fields.push(cur);
    fields
}

/// The first occurrence of `repeat` strictly after both `from_unix` and
/// `after_unix`. Monthly/yearly clamp the day (Jan 31 -> Feb 28, and a
/// Feb 29 yearly lands Feb 28 in common years, back to Feb 29 is not
/// recovered: the clamped date becomes the new anchor, stated honestly).
pub fn next_occurrence(from_unix: i64, repeat: Repeat, after_unix: i64) -> i64 {
    let mut t = from_unix;
    loop {
        t = match repeat {
            Repeat::Once => return t,
            Repeat::Daily => t + 86_400,
            Repeat::Weekly => t + 7 * 86_400,
            Repeat::Weekdays => {
                let mut next = t + 86_400;
                while matches!(weekday(next), 0 | 6) {
                    next += 86_400;
                }
                next
            }
            Repeat::Monthly => add_months(t, 1),
            Repeat::Yearly => add_months(t, 12),
        };
        if t > after_unix {
            return t;
        }
    }
}

/// Weekday of a unix instant in UTC: 0 = Sunday .. 6 = Saturday.
pub fn weekday(unix: i64) -> u32 {
    ((unix.div_euclid(86_400) + 4).rem_euclid(7)) as u32 // 1970-01-01 was Thursday
}

fn add_months(unix: i64, months: i64) -> i64 {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let total = y * 12 + (m as i64 - 1) + months;
    let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    let nd = d.min(days_in_month(ny, nm));
    days_from_civil(ny, nm, nd) * 86_400 + secs
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date for days since 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    // 2026-12-24 07:00 UTC
    fn t0() -> i64 {
        days_from_civil(2026, 12, 24) * DAY + 7 * 3600
    }

    #[test]
    fn civil_math_round_trips() {
        for (y, m, d) in [(1970, 1, 1), (2024, 2, 29), (2026, 12, 24), (2000, 3, 1), (1900, 3, 1)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        assert_eq!(weekday(0), 4); // Thursday
        assert_eq!(weekday(t0()), 4); // 2026-12-24 is a Thursday
    }

    #[test]
    fn due_is_exactly_once_with_lead_and_late() {
        let mut s = ReminderStore::new();
        let id = s.add_reminder("Minum vitamin", "", t0(), Repeat::Daily, 10).unwrap();
        assert!(s.due(t0() - 11 * 60).is_empty());
        let due = s.due(t0() - 10 * 60);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].late_seconds, 0);
        assert!(s.due(t0()).is_empty(), "same occurrence must not banner twice");
        // missed three days: one late banner, then the next future day
        let due = s.due(t0() + 3 * DAY + 3600);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].at_unix, t0() + DAY);
        assert_eq!(s.reminders[0].at_unix, t0() + 4 * DAY);
        assert!(s.complete(id, t0() + 3 * DAY));
        assert_eq!(s.reminders[0].at_unix, t0() + 5 * DAY);
    }

    #[test]
    fn snooze_rebanners_and_once_completes() {
        let mut s = ReminderStore::new();
        let id = s.add_reminder("Kirim berkas", "ke dosen", t0(), Repeat::Once, 0).unwrap();
        assert_eq!(s.due(t0() + 60).len(), 1);
        assert!(s.snooze(id, t0() + 60, 10));
        assert!(s.due(t0() + 9 * 60).is_empty());
        assert_eq!(s.due(t0() + 11 * 60).len(), 1);
        assert!(s.complete(id, t0() + 11 * 60));
        assert!(s.reminders.is_empty());
        assert!(s.add_reminder("  ", "", t0(), Repeat::Once, 0).is_none());
    }

    #[test]
    fn repeats_weekdays_monthly_yearly() {
        // Friday 2026-12-25 -> next weekday is Monday 2026-12-28
        let fri = days_from_civil(2026, 12, 25) * DAY;
        assert_eq!(weekday(fri), 5);
        assert_eq!(next_occurrence(fri, Repeat::Weekdays, fri), fri + 3 * DAY);
        let jan31 = days_from_civil(2027, 1, 31) * DAY;
        let feb = next_occurrence(jan31, Repeat::Monthly, jan31);
        assert_eq!(civil_from_days(feb / DAY), (2027, 2, 28));
        let leap = days_from_civil(2024, 2, 29) * DAY;
        let next = next_occurrence(leap, Repeat::Yearly, leap);
        assert_eq!(civil_from_days(next / DAY), (2025, 2, 28));
    }

    #[test]
    fn countdowns_card_and_nearest() {
        let mut s = ReminderStore::new();
        s.add_countdown("Tenggat tugas", t0() + 5 * 3600, false).unwrap();
        s.add_countdown("Ulang tahun", t0() - DAY, true).unwrap();
        s.add_countdown("Sudah lewat", t0() - DAY, false).unwrap();
        assert_eq!(s.nearest_countdown(t0()).unwrap().label, "Tenggat tugas");
        assert_eq!(s.countdowns[0].card_text(t0()), "5 jam lagi");
        assert_eq!(s.countdowns[2].card_text(t0()), "sudah lewat");
        // yearly rolled almost a full year ahead, not passed
        assert!(!s.countdowns[1].remaining(t0()).passed);
        assert!(s.countdowns[1].remaining(t0()).days > 300);
    }

    #[test]
    fn text_round_trip_with_escapes_and_junk() {
        let mut s = ReminderStore::new();
        s.add_reminder("Rapat | penting \\ pagi", "baris\nbaru", t0(), Repeat::Weekly, 15).unwrap();
        s.add_countdown("Libur", t0() + DAY, false).unwrap();
        let text = format!("junk line\n{}", s.to_text());
        let back = ReminderStore::from_text(&text);
        assert_eq!(back.reminders.len(), 1);
        assert_eq!(back.reminders[0].title, "Rapat | penting \\ pagi");
        assert_eq!(back.reminders[0].note, "baris\nbaru");
        assert_eq!(back.countdowns.len(), 1);
        // ids keep climbing after a restore, never collide
        let mut back = back;
        let id = back.add_reminder("Baru", "", t0(), Repeat::Once, 0).unwrap();
        assert!(id > 2);
    }
}
