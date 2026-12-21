//! Fase 12 control center, the pure logic only: task-manager history and heavy-app detection, global
//! search ranking, clipboard history, the notification queue, camera/microphone/location access read
//! from the ConsentStore values, personalization restore points, and the themed warning cards those
//! feed. Nothing here touches Windows, the registry, files or threads: callers sample processes, read
//! registry values and read file bytes, then hand plain data in and act on plain data out. That keeps
//! every rule unit-testable off Windows and keeps the background watchers opt-in (see `ControlConfig`,
//! all off by default). Not wired into any UI yet; wiring is a later slice.
use std::collections::{HashMap, VecDeque};

/// Which background parts may run. Everything that watches in the background is off until the user
/// turns it on; parsing an absent or unknown key keeps it off, never on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ControlConfig {
    /// Sample processes and warn about a heavy app running quietly in the background.
    pub heavy_watch: bool,
    /// Keep a searchable clipboard history.
    pub clipboard_history: bool,
    /// Queue notifications per app instead of letting every toast through.
    pub notification_center: bool,
    /// Watch ConsentStore for camera/microphone/location use.
    pub privacy_watch: bool,
    /// Take a personalization restore point before an update.
    pub auto_snapshot: bool,
}

impl ControlConfig {
    /// `key=1` lines, the same shape as the other WinRust config files; anything else is off.
    pub fn parse(s: &str) -> ControlConfig {
        let mut c = ControlConfig::default();
        for (k, v) in s.lines().filter_map(|line| line.split_once('=')) {
            let on = v.trim() == "1";
            match k.trim() {
                "heavy_watch" => c.heavy_watch = on,
                "clipboard_history" => c.clipboard_history = on,
                "notification_center" => c.notification_center = on,
                "privacy_watch" => c.privacy_watch = on,
                "auto_snapshot" => c.auto_snapshot = on,
                _ => {}
            }
        }
        c
    }

    pub fn text(&self) -> String {
        format!(
            "heavy_watch={}\nclipboard_history={}\nnotification_center={}\nprivacy_watch={}\nauto_snapshot={}\n",
            self.heavy_watch as u8, self.clipboard_history as u8, self.notification_center as u8,
            self.privacy_watch as u8, self.auto_snapshot as u8
        )
    }
}

/// Lowercase, trimmed, inner whitespace collapsed: the one normalization search, dedup and app
/// grouping all share, so "Code.exe" and " code.exe " are the same thing everywhere.
fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

// ---------------------------------------------------------------- task manager

/// One system sample. `cpu_pct` is percent of the whole machine (0..=100), as Task Manager shows it;
/// a caller with per-core numbers divides before handing it in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sample {
    pub at: u64,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
}

/// Bounded CPU/RAM history for the control-center graph. Oldest samples fall off the front; a sample
/// older than the newest one is refused, so a late timer tick cannot rewind the graph.
#[derive(Clone, Debug)]
pub struct History {
    cap: usize,
    samples: VecDeque<Sample>,
}

impl History {
    pub fn new(cap: usize) -> History {
        History { cap: cap.max(1), samples: VecDeque::new() }
    }

    /// False when the sample was refused as out of order.
    pub fn push(&mut self, mut s: Sample) -> bool {
        if let Some(last) = self.samples.back() {
            if s.at < last.at {
                return false;
            }
        }
        s.cpu_pct = if s.cpu_pct.is_finite() { s.cpu_pct.clamp(0.0, 100.0) } else { 0.0 };
        self.samples.push_back(s);
        while self.samples.len() > self.cap {
            self.samples.pop_front();
        }
        true
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn latest(&self) -> Option<Sample> {
        self.samples.back().copied()
    }

    pub fn avg_cpu(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        self.samples.iter().map(|s| s.cpu_pct).sum::<f32>() / self.samples.len() as f32
    }

    pub fn peak_cpu(&self) -> f32 {
        self.samples.iter().map(|s| s.cpu_pct).fold(0.0, f32::max)
    }

    pub fn avg_ram(&self) -> u64 {
        if self.samples.is_empty() {
            return 0;
        }
        (self.samples.iter().map(|s| s.ram_bytes as u128).sum::<u128>() / self.samples.len() as u128) as u64
    }

    /// CPU downsampled to at most `points` values for a sparkline, keeping each bucket's peak so a
    /// short spike stays visible instead of being averaged away.
    pub fn cpu_series(&self, points: usize) -> Vec<f32> {
        if points == 0 || self.samples.is_empty() {
            return Vec::new();
        }
        if self.samples.len() <= points {
            return self.samples.iter().map(|s| s.cpu_pct).collect();
        }
        let bucket = self.samples.len().div_ceil(points);
        self.samples.iter().collect::<Vec<_>>().chunks(bucket).map(|c| c.iter().map(|s| s.cpu_pct).fold(0.0, f32::max)).collect()
    }
}

/// One process as sampled. `name` is the image name ("code.exe"); grouping is by that name.
#[derive(Clone, PartialEq, Debug)]
pub struct ProcStat {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    pub foreground: bool,
}

/// Processes of one app summed, the row the control center actually shows.
#[derive(Clone, PartialEq, Debug)]
pub struct AppLoad {
    pub name: String,
    pub pids: Vec<u32>,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    pub foreground: bool,
}

/// Sum processes by image name (case-insensitive). A repeated pid keeps its heaviest reading, so a
/// sampler that lists a process twice cannot double-count it.
pub fn aggregate(procs: &[ProcStat]) -> Vec<AppLoad> {
    let mut by_pid: HashMap<u32, &ProcStat> = HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    for p in procs {
        if !by_pid.contains_key(&p.pid) {
            order.push(p.pid);
        }
        let keep = match by_pid.get(&p.pid) {
            Some(old) => p.cpu_pct > old.cpu_pct || (p.cpu_pct == old.cpu_pct && p.ram_bytes > old.ram_bytes),
            None => true,
        };
        if keep {
            by_pid.insert(p.pid, p);
        }
    }
    let mut apps: Vec<AppLoad> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    // First-seen order, not hash order: the display name and row order stay stable between samples.
    for p in order.iter().filter_map(|pid| by_pid.get(pid)) {
        let key = norm(&p.name);
        let i = match at.get(&key) {
            Some(&i) => i,
            None => {
                apps.push(AppLoad { name: p.name.clone(), pids: Vec::new(), cpu_pct: 0.0, ram_bytes: 0, foreground: false });
                at.insert(key, apps.len() - 1);
                apps.len() - 1
            }
        };
        let a = &mut apps[i];
        a.pids.push(p.pid);
        a.cpu_pct += if p.cpu_pct.is_finite() { p.cpu_pct.max(0.0) } else { 0.0 };
        a.ram_bytes = a.ram_bytes.saturating_add(p.ram_bytes);
        a.foreground |= p.foreground;
    }
    for a in &mut apps {
        a.pids.sort_unstable();
    }
    apps
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RankBy {
    Cpu,
    Ram,
    /// CPU share plus RAM share, so an app heavy on either floats up.
    Combined,
}

/// Heaviest apps first, at most `limit` (0 = all). Ties break by name, so the list never shuffles
/// between two identical samples.
pub fn rank_apps(procs: &[ProcStat], by: RankBy, total_ram: u64, limit: usize) -> Vec<AppLoad> {
    let mut apps = aggregate(procs);
    let score = |a: &AppLoad| -> f64 {
        match by {
            RankBy::Cpu => a.cpu_pct as f64,
            RankBy::Ram => a.ram_bytes as f64,
            RankBy::Combined => {
                let ram = if total_ram > 0 { a.ram_bytes as f64 / total_ram as f64 } else { 0.0 };
                a.cpu_pct as f64 / 100.0 + ram
            }
        }
    };
    apps.sort_by(|a, b| score(b).total_cmp(&score(a)).then_with(|| norm(&a.name).cmp(&norm(&b.name))));
    if limit > 0 {
        apps.truncate(limit);
    }
    apps
}

/// Thresholds for "this app is quietly eating the machine". Either leg can trip it; a leg at 0 is off.
#[derive(Clone, PartialEq, Debug)]
pub struct HeavyConfig {
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    /// How long the app must stay over a threshold before it counts. A compile spike is not a hog.
    pub min_duration_secs: u64,
    /// Image names never flagged (the shell, audio, the user's game...), matched case-insensitively.
    pub exempt: Vec<String>,
}

impl Default for HeavyConfig {
    fn default() -> Self {
        HeavyConfig { cpu_pct: 25.0, ram_bytes: 0, min_duration_secs: 120, exempt: Vec::new() }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct HeavyAlert {
    pub name: String,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    /// Seconds it had already been over the threshold when the alert fired.
    pub over_secs: u64,
}

/// Stateful detector: feed it each sample, it alerts once per continuous over-threshold stretch of a
/// background app. The foreground app is never "quietly" heavy, and dropping under the threshold
/// rearms the alert. Nothing runs while `enabled` is false, and turning it off forgets all state.
#[derive(Clone, Debug)]
pub struct HeavyWatch {
    pub enabled: bool,
    pub config: HeavyConfig,
    since: HashMap<String, u64>,
    alerted: HashMap<String, bool>,
}

impl HeavyWatch {
    pub fn new(enabled: bool, config: HeavyConfig) -> HeavyWatch {
        HeavyWatch { enabled, config, since: HashMap::new(), alerted: HashMap::new() }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.since.clear();
            self.alerted.clear();
        }
    }

    fn over(&self, a: &AppLoad) -> bool {
        (self.config.cpu_pct > 0.0 && a.cpu_pct >= self.config.cpu_pct)
            || (self.config.ram_bytes > 0 && a.ram_bytes >= self.config.ram_bytes)
    }

    pub fn observe(&mut self, at: u64, procs: &[ProcStat]) -> Vec<HeavyAlert> {
        if !self.enabled {
            return Vec::new();
        }
        let exempt: Vec<String> = self.config.exempt.iter().map(|e| norm(e)).collect();
        let mut alerts = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for a in aggregate(procs) {
            let key = norm(&a.name);
            seen.push(key.clone());
            if a.foreground || exempt.contains(&key) || !self.over(&a) {
                self.since.remove(&key);
                self.alerted.remove(&key);
                continue;
            }
            let start = *self.since.entry(key.clone()).or_insert(at);
            let over_secs = at.saturating_sub(start);
            if over_secs >= self.config.min_duration_secs && !self.alerted.get(&key).copied().unwrap_or(false) {
                self.alerted.insert(key, true);
                alerts.push(HeavyAlert { name: a.name, cpu_pct: a.cpu_pct, ram_bytes: a.ram_bytes, over_secs });
            }
        }
        // An app that exited forgets its stretch; coming back starts the clock again.
        self.since.retain(|k, _| seen.contains(k));
        self.alerted.retain(|k, _| seen.contains(k));
        alerts.sort_by(|a, b| norm(&a.name).cmp(&norm(&b.name)));
        alerts
    }
}

// ---------------------------------------------------------------- global search

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HitKind {
    App,
    File,
    Setting,
    Command,
}

impl HitKind {
    /// Small nudge only: on an equal text match an app beats a file, never enough to beat a better match.
    fn weight(self) -> i32 {
        match self {
            HitKind::App => 40,
            HitKind::Command => 30,
            HitKind::Setting => 20,
            HitKind::File => 10,
        }
    }

    fn order(self) -> u8 {
        match self {
            HitKind::App => 0,
            HitKind::Command => 1,
            HitKind::Setting => 2,
            HitKind::File => 3,
        }
    }
}

/// One candidate from one source. `key` is the source's stable id (path, setting id, command id);
/// the same app arriving from the Start menu and from recent files shares a key and dedups to one row.
#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    pub kind: HitKind,
    pub title: String,
    pub subtitle: String,
    pub key: String,
    pub last_used: u64,
    pub uses: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ScoredHit {
    pub hit: Hit,
    pub score: i32,
}

/// True when every char of `q` appears in `s` in order ("vsc" in "visual studio code").
fn subsequence(q: &str, s: &str) -> bool {
    let mut chars = s.chars();
    q.chars().all(|c| chars.by_ref().any(|x| x == c))
}

/// Text-match score, or None for no match. Exact > prefix > word prefix > substring > subsequence;
/// a subtitle-only match counts, but below any title match.
fn match_score(q: &str, title: &str, subtitle: &str) -> Option<i32> {
    let t = norm(title);
    if t == q {
        return Some(1000);
    }
    if t.starts_with(q) {
        return Some(800);
    }
    if t.split(' ').any(|w| w.starts_with(q)) {
        return Some(650);
    }
    if let Some(i) = t.find(q) {
        return Some(500 - (i.min(100) as i32));
    }
    if norm(subtitle).contains(q) {
        return Some(300);
    }
    let compact: String = q.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 2 && subsequence(&compact, &t) {
        return Some(200);
    }
    None
}

/// Merge apps, files, settings and commands into one ranked list. Duplicates (same kind and key, or
/// same kind, title and subtitle when a source has no key) collapse to the best-scored copy, keeping
/// the highest use count and latest use. An empty query is the launcher home: most used and most
/// recent first. `now` is unix seconds; the recency bonus is capped so it can reorder near-equals,
/// never bury an exact match.
pub fn merge_search(query: &str, hits: &[Hit], now: u64, limit: usize) -> Vec<ScoredHit> {
    let q = norm(query);
    let mut best: HashMap<String, ScoredHit> = HashMap::new();
    for h in hits {
        let base = if q.is_empty() {
            0
        } else {
            match match_score(&q, &h.title, &h.subtitle) {
                Some(s) => s,
                None => continue,
            }
        };
        let age_days = now.saturating_sub(h.last_used) / 86_400;
        let recency = if h.last_used == 0 { 0 } else { 30i32.saturating_sub(age_days.min(30) as i32) };
        let score = base + h.kind.weight() + (h.uses.min(50) as i32) + recency;
        let id = if h.key.trim().is_empty() {
            format!("{:?}|{}|{}", h.kind, norm(&h.title), norm(&h.subtitle))
        } else {
            format!("{:?}|{}", h.kind, norm(&h.key))
        };
        match best.get_mut(&id) {
            Some(old) => {
                old.hit.uses = old.hit.uses.max(h.uses);
                old.hit.last_used = old.hit.last_used.max(h.last_used);
                if score > old.score {
                    let (uses, last) = (old.hit.uses, old.hit.last_used);
                    *old = ScoredHit { hit: h.clone(), score };
                    old.hit.uses = uses;
                    old.hit.last_used = last;
                }
            }
            None => {
                best.insert(id, ScoredHit { hit: h.clone(), score });
            }
        }
    }
    let mut out: Vec<ScoredHit> = best.into_values().collect();
    out.sort_by(|a, b| {
        b.score.cmp(&a.score)
            .then_with(|| a.hit.kind.order().cmp(&b.hit.kind.order()))
            .then_with(|| norm(&a.hit.title).cmp(&norm(&b.hit.title)))
    });
    if limit > 0 {
        out.truncate(limit);
    }
    out
}

// ---------------------------------------------------------------- clipboard

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipKind {
    Text,
    Image,
    File,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ClipEntry {
    pub id: u64,
    /// Profile the copy belongs to; pins and clearing are per profile, so work pins never leak home.
    pub profile: String,
    pub kind: ClipKind,
    /// Text itself (or a short label for an image); what search matches and the row shows.
    pub preview: String,
    /// Copied file paths for `ClipKind::File`, empty otherwise.
    pub paths: Vec<String>,
    pub bytes: u64,
    pub at: u64,
    pub pinned: bool,
    /// Content hash (FNV-1a of the payload); copying the same thing again refreshes, not duplicates.
    pub hash: u64,
}

/// Searchable clipboard history with a count cap and a byte cap. Eviction takes the oldest unpinned
/// entry first; pinned entries are never evicted, and an unpinned entry that cannot fit even after
/// evicting everything evictable is refused rather than silently breaking the cap.
#[derive(Clone, Debug)]
pub struct ClipHistory {
    pub cap_entries: usize,
    pub cap_bytes: u64,
    entries: VecDeque<ClipEntry>,
    next_id: u64,
}

impl Default for ClipHistory {
    fn default() -> Self {
        ClipHistory::new(100, 64 * 1024 * 1024)
    }
}

impl ClipHistory {
    pub fn new(cap_entries: usize, cap_bytes: u64) -> ClipHistory {
        ClipHistory { cap_entries: cap_entries.max(1), cap_bytes, entries: VecDeque::new(), next_id: 1 }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    /// Add a copy, newest first. `hash` is the payload hash when the caller has the bytes (an image);
    /// without one it is derived from preview and paths, which is exact for text and file lists.
    /// Returns the entry id, or None when refused by the caps. Re-copying known content moves it to
    /// the front, refreshes its time and keeps its pin.
    pub fn push(&mut self, profile: &str, kind: ClipKind, preview: &str, paths: Vec<String>, bytes: u64, at: u64, hash: Option<u64>) -> Option<u64> {
        let hash = hash.unwrap_or_else(|| fnv1a64(format!("{:?}\0{}\0{}", kind, preview, paths.join("\0")).as_bytes()));
        if let Some(i) = self.entries.iter().position(|e| e.profile == profile && e.hash == hash) {
            let mut e = self.entries.remove(i).expect("position found");
            e.at = at;
            e.bytes = bytes;
            let id = e.id;
            self.entries.push_front(e);
            self.evict();
            return if self.entries.iter().any(|e| e.id == id) { Some(id) } else { None };
        }
        if bytes > self.cap_bytes {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push_front(ClipEntry {
            id, profile: profile.to_string(), kind, preview: preview.to_string(), paths, bytes, at, pinned: false, hash,
        });
        self.evict();
        if self.entries.iter().any(|e| e.id == id) {
            Some(id)
        } else {
            None
        }
    }

    fn evict(&mut self) {
        while self.entries.len() > self.cap_entries || self.total_bytes() > self.cap_bytes {
            // Oldest unpinned: entries are newest-first, so scan from the back.
            let victim = self.entries.iter().rposition(|e| !e.pinned);
            match victim {
                Some(i) => {
                    self.entries.remove(i);
                }
                None => break, // everything pinned: the cap yields to the pins, honestly
            }
        }
    }

    /// Pin or unpin within its own profile; an id from another profile is not touched.
    pub fn set_pinned(&mut self, profile: &str, id: u64, pinned: bool) -> bool {
        for e in &mut self.entries {
            if e.id == id && e.profile == profile {
                e.pinned = pinned;
                return true;
            }
        }
        false
    }

    /// Drop one profile's unpinned entries (the Win+V clear); other profiles and pins stay.
    pub fn clear_unpinned(&mut self, profile: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.profile != profile || e.pinned);
        before - self.entries.len()
    }

    /// Pinned first, then newest. `profile` None searches every profile; an empty query lists all.
    pub fn search(&self, profile: Option<&str>, query: &str) -> Vec<ClipEntry> {
        let q = norm(query);
        let mut out: Vec<ClipEntry> = self
            .entries
            .iter()
            .filter(|e| profile.is_none_or(|p| e.profile == p))
            .filter(|e| {
                q.is_empty()
                    || norm(&e.preview).contains(&q)
                    || e.paths.iter().any(|p| norm(p).contains(&q))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.at.cmp(&a.at)).then_with(|| b.id.cmp(&a.id)));
        out
    }

    pub fn counts(&self, profile: &str) -> (usize, usize, usize) {
        let (mut t, mut i, mut f) = (0, 0, 0);
        for e in self.entries.iter().filter(|e| e.profile == profile) {
            match e.kind {
                ClipKind::Text => t += 1,
                ClipKind::Image => i += 1,
                ClipKind::File => f += 1,
            }
        }
        (t, i, f)
    }
}

// ---------------------------------------------------------------- notifications

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Priority {
    Low,
    Normal,
    High,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notif {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    pub at: u64,
    pub priority: Priority,
    /// Thread/group inside the app (a chat, a channel); grouping falls back to the app.
    pub group: Option<String>,
    /// Already surfaced to the user once; held ones flip when released.
    pub shown: bool,
}

/// What the caller should do with a notification it just handed in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Delivery {
    Show,
    /// Focus mode is holding it; it surfaces when focus ends.
    HeldFocus,
    /// The app (or this notification) is snoozed until the given time.
    HeldSnooze(u64),
    /// The queue was full of things that matter more; it was not kept.
    Dropped,
}

/// Per-app notification queue with snooze, a focus mode that holds toasts, and grouping for the
/// center list. High priority breaks focus only when `urgent_breaks_focus` is on; snooze holds even
/// high priority, because the user asked for that app to be quiet. Nothing is shown twice: a held
/// notification surfaces exactly once, from `release`.
#[derive(Clone, Debug)]
pub struct NotifCenter {
    pub focus: bool,
    pub urgent_breaks_focus: bool,
    pub cap: usize,
    queue: VecDeque<Notif>,
    snoozed_apps: HashMap<String, u64>,
    next_id: u64,
}

impl Default for NotifCenter {
    fn default() -> Self {
        NotifCenter { focus: false, urgent_breaks_focus: true, cap: 200, queue: VecDeque::new(), snoozed_apps: HashMap::new(), next_id: 1 }
    }
}

impl NotifCenter {
    pub fn new(cap: usize) -> NotifCenter {
        NotifCenter { cap: cap.max(1), ..NotifCenter::default() }
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn snoozed_until(&self, app: &str, at: u64) -> Option<u64> {
        match self.snoozed_apps.get(&norm(app)) {
            Some(&until) if until > at => Some(until),
            _ => None,
        }
    }

    fn held(&self, n: &Notif, at: u64) -> Option<Delivery> {
        if let Some(until) = self.snoozed_until(&n.app, at) {
            return Some(Delivery::HeldSnooze(until));
        }
        if self.focus && !(self.urgent_breaks_focus && n.priority == Priority::High) {
            return Some(Delivery::HeldFocus);
        }
        None
    }

    pub fn push(&mut self, app: &str, title: &str, body: &str, at: u64, priority: Priority, group: Option<&str>) -> (u64, Delivery) {
        let id = self.next_id;
        self.next_id += 1;
        let mut n = Notif {
            id,
            app: app.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            at,
            priority,
            group: group.map(|g| g.to_string()),
            shown: false,
        };
        let delivery = self.held(&n, at).unwrap_or(Delivery::Show);
        n.shown = delivery == Delivery::Show;
        self.queue.push_back(n);
        // Over cap, the oldest lowest-priority entry goes; if that is the new one, it was dropped.
        while self.queue.len() > self.cap {
            let victim = self
                .queue
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.priority.cmp(&b.priority).then_with(|| a.at.cmp(&b.at)).then_with(|| a.id.cmp(&b.id)))
                .map(|(i, _)| i)
                .expect("queue over cap is not empty");
            let gone = self.queue.remove(victim).expect("victim index");
            if gone.id == id {
                return (id, Delivery::Dropped);
            }
        }
        (id, delivery)
    }

    /// Quiet one app until `until` (unix seconds); already-queued unshown ones are held too.
    pub fn snooze_app(&mut self, app: &str, until: u64) {
        self.snoozed_apps.insert(norm(app), until);
    }

    pub fn unsnooze_app(&mut self, app: &str) {
        self.snoozed_apps.remove(&norm(app));
    }

    /// Notifications that became showable by `at` (focus ended, snooze expired), oldest first, each
    /// returned once. Call after toggling focus off and on a timer for snooze expiry.
    pub fn release(&mut self, at: u64) -> Vec<Notif> {
        self.snoozed_apps.retain(|_, until| *until > at);
        let (focus, urgent, snoozed) = (self.focus, self.urgent_breaks_focus, self.snoozed_apps.clone());
        let mut out = Vec::new();
        for n in &mut self.queue {
            let snooze = match snoozed.get(&norm(&n.app)) {
                Some(&until) if until > at => Some(until),
                _ => None,
            };
            let held = snooze.is_some() || (focus && !(urgent && n.priority == Priority::High));
            if !n.shown && !held {
                n.shown = true;
                out.push(n.clone());
            }
        }
        out.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn held_count(&self, at: u64) -> usize {
        self.queue.iter().filter(|n| !n.shown && self.held(n, at).is_some()).count()
    }

    pub fn dismiss(&mut self, id: u64) -> bool {
        match self.queue.iter().position(|n| n.id == id) {
            Some(i) => {
                self.queue.remove(i);
                true
            }
            None => false,
        }
    }

    pub fn clear_app(&mut self, app: &str) -> usize {
        let before = self.queue.len();
        let key = norm(app);
        self.queue.retain(|n| norm(&n.app) != key);
        before - self.queue.len()
    }

    /// The center list: groups (app, or app + thread) newest-activity first, entries newest first
    /// inside a group. Returns (app, group, entries).
    pub fn grouped(&self) -> Vec<(String, Option<String>, Vec<Notif>)> {
        let mut groups: Vec<(String, Option<String>, Vec<Notif>)> = Vec::new();
        for n in &self.queue {
            let pos = groups.iter().position(|(a, g, _)| norm(a) == norm(&n.app) && g.as_deref().map(norm) == n.group.as_deref().map(norm));
            match pos {
                Some(i) => groups[i].2.push(n.clone()),
                None => groups.push((n.app.clone(), n.group.clone(), vec![n.clone()])),
            }
        }
        for (_, _, entries) in &mut groups {
            entries.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
        }
        groups.sort_by(|a, b| {
            let (la, lb) = (a.2.first().map(|n| n.at).unwrap_or(0), b.2.first().map(|n| n.at).unwrap_or(0));
            lb.cmp(&la).then_with(|| norm(&a.0).cmp(&norm(&b.0)))
        });
        groups
    }

    /// Unread counts per app, busiest first.
    pub fn counts_by_app(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for n in &self.queue {
            match counts.iter_mut().find(|(a, _)| norm(a) == norm(&n.app)) {
                Some((_, c)) => *c += 1,
                None => counts.push((n.app.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| norm(&a.0).cmp(&norm(&b.0))));
        counts
    }
}

// ---------------------------------------------------------------- privacy

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capability {
    Camera,
    Microphone,
    Location,
}

impl Capability {
    /// The ConsentStore subkey name under
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore`.
    pub fn consent_store_key(self) -> &'static str {
        match self {
            Capability::Camera => "webcam",
            Capability::Microphone => "microphone",
            Capability::Location => "location",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Capability::Camera => "Camera",
            Capability::Microphone => "Microphone",
            Capability::Location => "Location",
        }
    }
}

/// What the ConsentStore `Value` string actually says. Anything that is not exactly "Allow" or
/// "Deny" is `Unknown`, reported as unknown: guessing a permission state would be a lie either way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Consent {
    Allow,
    Deny,
    Unknown,
}

impl Consent {
    pub fn parse(value: Option<&str>) -> Consent {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("allow") => Consent::Allow,
            Some(v) if v.eq_ignore_ascii_case("deny") => Consent::Deny,
            _ => Consent::Unknown,
        }
    }
}

/// One app's access to one capability, as read from its ConsentStore subkey. `app` empty is the
/// capability-wide switch at the ConsentStore root. Times are unix seconds; convert the registry
/// FILETIME qwords with `filetime_to_unix`.
#[derive(Clone, PartialEq, Debug)]
pub struct AppAccess {
    pub app: String,
    pub capability: Capability,
    pub consent: Consent,
    pub last_start: Option<u64>,
    pub last_stop: Option<u64>,
}

impl AppAccess {
    pub fn is_global(&self) -> bool {
        self.app.trim().is_empty()
    }

    /// In use right now, the way Windows records it: a start with no stop after it
    /// (`LastUsedTimeStop` is 0 while the device is open).
    pub fn in_use(&self) -> bool {
        match self.last_start {
            Some(start) if start > 0 => self.last_stop.is_none_or(|stop| stop < start),
            _ => false,
        }
    }
}

/// Registry FILETIME (100 ns ticks since 1601) to unix seconds. 0 and pre-1970 values are None:
/// 0 is how ConsentStore says "never / still open", not a real time.
pub fn filetime_to_unix(ft: u64) -> Option<u64> {
    const EPOCH_TICKS: u64 = 116_444_736_000_000_000; // 1601 -> 1970 in 100 ns ticks
    if ft <= EPOCH_TICKS {
        return None;
    }
    Some((ft - EPOCH_TICKS) / 10_000_000)
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct CapabilitySummary {
    pub capability: Option<Capability>,
    pub allow: usize,
    pub deny: usize,
    pub unknown: usize,
    /// The capability-wide switch, when the caller read it.
    pub global: Option<Consent>,
    /// Apps using it right now, by name.
    pub in_use: Vec<String>,
    /// Apps allowed, by name, whether or not they ever used it.
    pub allowed_apps: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PrivacySummary {
    pub camera: CapabilitySummary,
    pub microphone: CapabilitySummary,
    pub location: CapabilitySummary,
}

impl PrivacySummary {
    pub fn get(&self, cap: Capability) -> &CapabilitySummary {
        match cap {
            Capability::Camera => &self.camera,
            Capability::Microphone => &self.microphone,
            Capability::Location => &self.location,
        }
    }

    /// Anything using camera or microphone right now: the one line the control center must not bury.
    pub fn live_capture(&self) -> Vec<(Capability, String)> {
        let mut out = Vec::new();
        for cap in [Capability::Camera, Capability::Microphone] {
            for app in &self.get(cap).in_use {
                out.push((cap, app.clone()));
            }
        }
        out
    }
}

/// Summarize ConsentStore rows as read. Honest limits, for the UI copy to keep: an app missing from
/// ConsentStore is not proof it cannot reach a device (desktop apps appear under `NonPackaged` only
/// once Windows has recorded them, and the global switch still applies), and `Unknown` means the
/// value was absent or unrecognized, not "ask".
pub fn summarize_privacy(rows: &[AppAccess]) -> PrivacySummary {
    let one = |cap: Capability| -> CapabilitySummary {
        let mut s = CapabilitySummary { capability: Some(cap), ..CapabilitySummary::default() };
        for r in rows.iter().filter(|r| r.capability == cap) {
            if r.is_global() {
                s.global = Some(r.consent);
                continue;
            }
            match r.consent {
                Consent::Allow => {
                    s.allow += 1;
                    s.allowed_apps.push(r.app.clone());
                }
                Consent::Deny => s.deny += 1,
                Consent::Unknown => s.unknown += 1,
            }
            if r.in_use() {
                s.in_use.push(r.app.clone());
            }
        }
        s.in_use.sort_by(|a, b| norm(a).cmp(&norm(b)));
        s.allowed_apps.sort_by(|a, b| norm(a).cmp(&norm(b)));
        s
    };
    PrivacySummary { camera: one(Capability::Camera), microphone: one(Capability::Microphone), location: one(Capability::Location) }
}

// ---------------------------------------------------------------- update / rollback

/// FNV-1a 64-bit. A change detector for restore points, not a security hash: it proves a file is
/// the same as at snapshot time well enough to plan a rollback, and nothing about who wrote it.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A manifest path must stay inside the personalization folder it is relative to: no drive, no
/// leading slash, no `..`. A rollback that follows a poisoned manifest out of its folder is worse
/// than no rollback.
pub fn valid_rel_path(path: &str) -> bool {
    let p = path.trim();
    if p.is_empty() || p.starts_with(['/', '\\']) || p.contains(':') {
        return false;
    }
    p.split(['/', '\\']).all(|part| !part.is_empty() && part != "." && part != "..")
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ManifestEntry {
    pub path: String,
    pub len: u64,
    pub hash: u64,
}

/// A personalization restore point: which files existed, how big, and their hashes. The file bytes
/// themselves live wherever the caller copied them; this is the checklist a rollback is planned and
/// verified against.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Manifest {
    pub label: String,
    pub created_at: u64,
    pub entries: Vec<ManifestEntry>,
}

impl Manifest {
    /// Build from (relative path, bytes) pairs. Invalid paths and later duplicates of a path are
    /// dropped; entries come out sorted by path so two snapshots of the same state are identical.
    pub fn build(label: &str, created_at: u64, files: &[(&str, &[u8])]) -> Manifest {
        let mut entries: Vec<ManifestEntry> = Vec::new();
        for (path, bytes) in files {
            let path = path.replace('\\', "/");
            if !valid_rel_path(&path) || entries.iter().any(|e| e.path == path) {
                continue;
            }
            entries.push(ManifestEntry { path, len: bytes.len() as u64, hash: fnv1a64(bytes) });
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Manifest { label: label.to_string(), created_at, entries }
    }

    /// Line format: a `label`/`created` header, then `hash len path` per file, hash in hex.
    /// Backslash, tab and newline in text are escaped, so any label or path round-trips.
    pub fn to_text(&self) -> String {
        let mut s = format!("label={}\ncreated={}\n", escape(&self.label), self.created_at);
        for e in &self.entries {
            s.push_str(&format!("{:016x} {} {}\n", e.hash, e.len, escape(&e.path)));
        }
        s
    }

    /// Parse `to_text` output. Malformed lines and invalid paths are skipped, not fatal: a partly
    /// damaged manifest still restores what it can prove.
    pub fn parse(s: &str) -> Manifest {
        let mut m = Manifest { label: String::new(), created_at: 0, entries: Vec::new() };
        for line in s.lines() {
            if let Some(v) = line.strip_prefix("label=") {
                m.label = unescape(v);
            } else if let Some(v) = line.strip_prefix("created=") {
                m.created_at = v.trim().parse().unwrap_or(0);
            } else {
                let mut parts = line.splitn(3, ' ');
                let (hash, len, path) = (parts.next(), parts.next(), parts.next());
                if let (Some(hash), Some(len), Some(path)) = (hash, len, path) {
                    let path = unescape(path);
                    if let (Ok(hash), Ok(len)) = (u64::from_str_radix(hash, 16), len.parse::<u64>()) {
                        if valid_rel_path(&path) && !m.entries.iter().any(|e| e.path == path) {
                            m.entries.push(ManifestEntry { path, len, hash });
                        }
                    }
                }
            }
        }
        m.entries.sort_by(|a, b| a.path.cmp(&b.path));
        m
    }

    /// Compare the folder as it is now against the snapshot.
    pub fn verify(&self, current: &[(&str, &[u8])]) -> VerifyReport {
        let mut report = VerifyReport::default();
        for e in &self.entries {
            match current.iter().find(|(p, _)| p.replace('\\', "/") == e.path) {
                Some((_, bytes)) => {
                    if bytes.len() as u64 == e.len && fnv1a64(bytes) == e.hash {
                        report.ok.push(e.path.clone());
                    } else {
                        report.changed.push(e.path.clone());
                    }
                }
                None => report.missing.push(e.path.clone()),
            }
        }
        for (p, _) in current {
            let p = p.replace('\\', "/");
            if valid_rel_path(&p) && !self.entries.iter().any(|e| e.path == p) && !report.added.contains(&p) {
                report.added.push(p);
            }
        }
        report.added.sort();
        report
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct VerifyReport {
    pub ok: Vec<String>,
    pub changed: Vec<String>,
    pub missing: Vec<String>,
    /// Files present now that the snapshot never had.
    pub added: Vec<String>,
}

impl VerifyReport {
    /// The folder is exactly the snapshot again. Added files count against it: a rollback that
    /// leaves new files behind has not restored the old state.
    pub fn is_clean(&self) -> bool {
        self.changed.is_empty() && self.missing.is_empty() && self.added.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RollbackStep {
    /// Copy the snapshot's version back over the changed or missing file.
    Restore(String),
    /// A file the snapshot never had. Only planned when the caller opts in: deleting files the
    /// user may have created since is not a rollback's default business.
    RemoveAdded(String),
}

/// The plan to get back to the snapshot, restores first (sorted), removals last. Executing it and
/// re-running `Manifest::verify` until `is_clean` is the caller's proof the rollback worked.
pub fn rollback_plan(report: &VerifyReport, remove_added: bool) -> Vec<RollbackStep> {
    let mut restore: Vec<&String> = report.changed.iter().chain(report.missing.iter()).collect();
    restore.sort();
    restore.dedup();
    let mut steps: Vec<RollbackStep> = restore.into_iter().map(|p| RollbackStep::Restore(p.clone())).collect();
    if remove_added {
        let mut added = report.added.clone();
        added.sort();
        added.dedup();
        steps.extend(added.into_iter().map(RollbackStep::RemoveAdded));
    }
    steps
}

// ---------------------------------------------------------------- warning cards

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Severity {
    Info,
    Warn,
    Danger,
}

/// One themed card for the control center. `accent` is a theme token name, not a colour: the UI maps
/// it through the active theme, so the card follows light/dark and user themes instead of hardcoding.
#[derive(Clone, PartialEq, Debug)]
pub struct WarningCard {
    pub severity: Severity,
    pub accent: &'static str,
    pub title: String,
    pub body: String,
    pub action: Option<&'static str>,
}

impl WarningCard {
    fn new(severity: Severity, title: String, body: String, action: Option<&'static str>) -> WarningCard {
        let accent = match severity {
            Severity::Info => "accent",
            Severity::Warn => "warn",
            Severity::Danger => "danger",
        };
        WarningCard { severity, accent, title, body, action }
    }
}

/// Cards worth showing, worst first; an empty vec means nothing needs the user's attention and the
/// UI shows no card at all. Text is plain data for the caller to localize.
pub fn warning_cards(heavy: &[HeavyAlert], privacy: &PrivacySummary, verify: Option<&VerifyReport>, held_notifications: usize) -> Vec<WarningCard> {
    let mut cards = Vec::new();
    for (cap, app) in privacy.live_capture() {
        cards.push(WarningCard::new(
            Severity::Danger,
            format!("{} is using your {}", app, cap.label().to_lowercase()),
            "It is open right now, according to Windows' own access record.".to_string(),
            Some("Review privacy"),
        ));
    }
    for a in heavy {
        cards.push(WarningCard::new(
            Severity::Warn,
            format!("{} is heavy in the background", a.name),
            format!("{:.0}% CPU for {} minutes while not in front.", a.cpu_pct, a.over_secs / 60),
            Some("Open task manager"),
        ));
    }
    if let Some(v) = verify {
        if !v.is_clean() {
            cards.push(WarningCard::new(
                Severity::Warn,
                "Personalization changed since the restore point".to_string(),
                format!("{} changed, {} missing, {} added.", v.changed.len(), v.missing.len(), v.added.len()),
                Some("Roll back"),
            ));
        }
    }
    if held_notifications > 0 {
        cards.push(WarningCard::new(
            Severity::Info,
            format!("{} notifications held", held_notifications),
            "Focus mode or snooze is keeping them quiet.".to_string(),
            Some("Open notifications"),
        ));
    }
    cards.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.title.cmp(&b.title)));
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, cpu: f32, ram: u64, fg: bool) -> ProcStat {
        ProcStat { pid, name: name.to_string(), cpu_pct: cpu, ram_bytes: ram, foreground: fg }
    }

    #[test]
    fn config_defaults_off_and_round_trips() {
        let c = ControlConfig::default();
        assert!(!c.heavy_watch && !c.clipboard_history && !c.notification_center && !c.privacy_watch && !c.auto_snapshot);
        assert_eq!(ControlConfig::parse(&c.text()), c);
        let on = ControlConfig::parse("heavy_watch=1\nprivacy_watch=1\nunknown=1\nclipboard_history=yes\n");
        assert!(on.heavy_watch && on.privacy_watch && !on.clipboard_history && !on.notification_center);
        assert_eq!(ControlConfig::parse(""), ControlConfig::default());
    }

    #[test]
    fn history_evicts_oldest_and_refuses_rewind() {
        let mut h = History::new(3);
        for (at, cpu) in [(1, 10.0), (2, 20.0), (3, 60.0), (4, 40.0)] {
            assert!(h.push(Sample { at, cpu_pct: cpu, ram_bytes: at * 100 }));
        }
        assert_eq!(h.len(), 3);
        assert_eq!(h.latest().unwrap().at, 4);
        assert!(!h.push(Sample { at: 2, cpu_pct: 99.0, ram_bytes: 0 }));
        assert_eq!(h.peak_cpu(), 60.0);
        assert_eq!(h.avg_cpu(), 40.0);
        assert_eq!(h.avg_ram(), 300);
        // NaN and over-100 readings are clamped, not propagated into the graph.
        assert!(h.push(Sample { at: 5, cpu_pct: f32::NAN, ram_bytes: 0 }));
        assert_eq!(h.latest().unwrap().cpu_pct, 0.0);
        assert!(History::new(2).is_empty());
    }

    #[test]
    fn cpu_series_keeps_peaks() {
        let mut h = History::new(100);
        for i in 0..10u64 {
            h.push(Sample { at: i, cpu_pct: if i == 3 { 90.0 } else { 10.0 }, ram_bytes: 0 });
        }
        assert_eq!(h.cpu_series(5), vec![10.0, 90.0, 10.0, 10.0, 10.0]);
        assert_eq!(h.cpu_series(0), Vec::<f32>::new());
        assert_eq!(h.cpu_series(50).len(), 10);
    }

    #[test]
    fn ranking_aggregates_by_app_and_dedups_pid() {
        let procs = vec![
            proc(1, "Code.exe", 10.0, 500, false),
            proc(2, "code.exe", 15.0, 700, true),
            proc(2, "code.exe", 1.0, 1, false), // duplicate pid, lighter reading loses
            proc(3, "game.exe", 40.0, 100, false),
            proc(4, "browser.exe", 5.0, 2000, false),
        ];
        let by_cpu = rank_apps(&procs, RankBy::Cpu, 10_000, 0);
        assert_eq!(by_cpu[0].name, "game.exe");
        assert_eq!(by_cpu[1].cpu_pct, 25.0);
        assert_eq!(by_cpu[1].pids, vec![1, 2]);
        assert!(by_cpu[1].foreground);
        let by_ram = rank_apps(&procs, RankBy::Ram, 10_000, 2);
        assert_eq!(by_ram.len(), 2);
        assert_eq!(by_ram[0].name, "browser.exe");
        assert_eq!(by_ram[1].ram_bytes, 1200);
        // Combined: browser 0.05 + 0.20 beats game 0.40 + 0.01? No: game 0.41 > code 0.37 > browser 0.25.
        let combined = rank_apps(&procs, RankBy::Combined, 10_000, 0);
        assert_eq!(combined[0].name, "game.exe");
        assert_eq!(combined[1].name, "Code.exe");
        // Zero total RAM must not divide by zero.
        assert_eq!(rank_apps(&procs, RankBy::Combined, 0, 1)[0].name, "game.exe");
    }

    #[test]
    fn heavy_watch_needs_duration_and_alerts_once() {
        let cfg = HeavyConfig { cpu_pct: 25.0, ram_bytes: 0, min_duration_secs: 120, exempt: vec!["dwm.exe".into()] };
        let mut w = HeavyWatch::new(true, cfg);
        let hog = vec![proc(1, "miner.exe", 60.0, 0, false), proc(2, "dwm.exe", 90.0, 0, false)];
        assert!(w.observe(0, &hog).is_empty());
        assert!(w.observe(60, &hog).is_empty());
        let alerts = w.observe(120, &hog);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].name, "miner.exe");
        assert_eq!(alerts[0].over_secs, 120);
        assert!(w.observe(300, &hog).is_empty(), "no repeat while still over");
        // Drops under, then over again: the clock restarts and it can alert again.
        assert!(w.observe(360, &[proc(1, "miner.exe", 5.0, 0, false)]).is_empty());
        assert!(w.observe(400, &hog).is_empty());
        assert_eq!(w.observe(520, &hog).len(), 1);
        // Foreground is not "quietly" heavy, however long it runs.
        let front = vec![proc(1, "miner.exe", 60.0, 0, true)];
        assert!(w.observe(600, &front).is_empty());
        assert!(w.observe(900, &front).is_empty());
        // Exiting forgets the stretch.
        assert!(w.observe(1000, &hog).is_empty());
        assert!(w.observe(1100, &[]).is_empty());
        assert!(w.observe(1200, &hog).is_empty());
        assert_eq!(w.observe(1320, &hog).len(), 1);
    }

    #[test]
    fn heavy_watch_off_by_default_and_ram_leg() {
        let cfg = HeavyConfig { cpu_pct: 0.0, ram_bytes: 1_000, min_duration_secs: 0, exempt: vec![] };
        let mut w = HeavyWatch::new(ControlConfig::default().heavy_watch, cfg);
        let fat = vec![proc(1, "leak.exe", 1.0, 5_000, false)];
        assert!(w.observe(0, &fat).is_empty(), "disabled watch never alerts");
        w.set_enabled(true);
        assert_eq!(w.observe(10, &fat).len(), 1);
        w.set_enabled(false);
        w.set_enabled(true);
        assert_eq!(w.observe(20, &fat).len(), 1, "state was forgotten while off");
    }

    fn hit(kind: HitKind, title: &str, sub: &str, key: &str, uses: u32, last: u64) -> Hit {
        Hit { kind, title: title.into(), subtitle: sub.into(), key: key.into(), uses, last_used: last }
    }

    #[test]
    fn search_merges_kinds_ranks_and_dedups() {
        let now = 1_000_000;
        let hits = vec![
            hit(HitKind::File, "notes.txt", "C:/docs", "c:/docs/notes.txt", 0, 0),
            hit(HitKind::App, "Notes", "", "app:notes", 3, now),
            hit(HitKind::App, "Notes", "recent", "app:notes", 9, now), // same app, other source
            hit(HitKind::Setting, "Sticky Notes settings", "", "set:sticky", 0, 0),
            hit(HitKind::Command, "Open notes folder", "", "cmd:notes", 0, 0),
            hit(HitKind::App, "Calculator", "", "app:calc", 99, now),
        ];
        let out = merge_search("notes", &hits, now, 0);
        let titles: Vec<&str> = out.iter().map(|s| s.hit.title.as_str()).collect();
        // Equal word-prefix match: the command outranks the setting by kind weight.
        assert_eq!(titles, vec!["Notes", "notes.txt", "Open notes folder", "Sticky Notes settings"]);
        assert_eq!(out[0].hit.uses, 9, "dedup keeps the highest use count");
        assert_eq!(merge_search("notes", &hits, now, 2).len(), 2);
        // Subsequence fuzzy, and a miss is a miss.
        assert_eq!(merge_search("nts", &hits, now, 0)[0].hit.title, "Notes");
        assert_eq!(merge_search("clc", &hits, now, 0)[0].hit.title, "Calculator");
        assert!(merge_search("zzz", &hits, now, 0).is_empty());
    }

    #[test]
    fn search_empty_query_is_most_used_first() {
        let now = 10 * 86_400;
        let hits = vec![
            hit(HitKind::App, "Old favorite", "", "a", 50, 0),
            hit(HitKind::App, "New app", "", "b", 1, now),
            hit(HitKind::File, "report.docx", "", "c", 0, now),
        ];
        let out = merge_search("  ", &hits, now, 0);
        assert_eq!(out[0].hit.title, "Old favorite");
        assert_eq!(out[1].hit.title, "New app");
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn clipboard_dedup_pin_search_and_profiles() {
        let mut c = ClipHistory::new(10, 1_000_000);
        let a = c.push("home", ClipKind::Text, "hello world", vec![], 11, 1, None).unwrap();
        let b = c.push("home", ClipKind::File, "report.docx", vec!["C:/docs/report.docx".into()], 500, 2, None).unwrap();
        let img = c.push("work", ClipKind::Image, "screenshot", vec![], 9000, 3, Some(42)).unwrap();
        // Same text again: refreshed to the front, not duplicated, pin kept.
        assert!(c.set_pinned("home", a, true));
        assert_eq!(c.push("home", ClipKind::Text, "hello world", vec![], 11, 4, None), Some(a));
        assert_eq!(c.len(), 3);
        let home = c.search(Some("home"), "");
        assert_eq!(home[0].id, a);
        assert!(home[0].pinned);
        assert_eq!(home[1].id, b);
        assert_eq!(c.search(Some("home"), "REPORT").len(), 1);
        assert_eq!(c.search(None, "screen")[0].id, img);
        assert_eq!(c.counts("home"), (1, 0, 1));
        assert_eq!(c.counts("work"), (0, 1, 0));
        // A pin cannot be flipped from another profile; clearing spares pins and other profiles.
        assert!(!c.set_pinned("work", a, false));
        assert_eq!(c.clear_unpinned("home"), 1);
        assert_eq!(c.len(), 2);
        assert_eq!(c.search(Some("home"), "")[0].id, a);
    }

    #[test]
    fn clipboard_caps_evict_oldest_unpinned() {
        let mut c = ClipHistory::new(3, 100);
        let pin = c.push("p", ClipKind::Text, "keep me", vec![], 10, 1, None).unwrap();
        c.set_pinned("p", pin, true);
        for i in 0..5u64 {
            c.push("p", ClipKind::Text, &format!("item {i}"), vec![], 10, 2 + i, None);
        }
        assert_eq!(c.len(), 3);
        let titles: Vec<String> = c.search(Some("p"), "").iter().map(|e| e.preview.clone()).collect();
        assert_eq!(titles, vec!["keep me", "item 4", "item 3"]);
        // Byte cap: one entry bigger than the whole cap is refused outright.
        assert_eq!(c.push("p", ClipKind::Image, "huge", vec![], 101, 99, Some(7)), None);
        // Pins fill the cap: an unpinned newcomer that cannot fit beside them is refused.
        let mut d = ClipHistory::new(2, 1000);
        let x = d.push("p", ClipKind::Text, "x", vec![], 1, 1, None).unwrap();
        let y = d.push("p", ClipKind::Text, "y", vec![], 1, 2, None).unwrap();
        d.set_pinned("p", x, true);
        d.set_pinned("p", y, true);
        assert_eq!(d.push("p", ClipKind::Text, "z", vec![], 1, 3, None), None);
        assert_eq!(d.len(), 2);
        // The cap shrinks under the pins: pins still win, nothing pinned is silently dropped.
        d.cap_entries = 1;
        assert_eq!(d.push("p", ClipKind::Text, "w", vec![], 1, 4, None), None);
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn notifications_focus_snooze_and_release_once() {
        let mut n = NotifCenter::new(10);
        n.focus = true;
        let (_, d) = n.push("Chat", "hi", "", 100, Priority::Normal, None);
        assert_eq!(d, Delivery::HeldFocus);
        let (_, d) = n.push("Chat", "urgent", "", 101, Priority::High, None);
        assert_eq!(d, Delivery::Show, "high priority breaks focus");
        n.snooze_app("Mail", 500);
        let (_, d) = n.push("Mail", "inbox", "", 102, Priority::High, None);
        assert_eq!(d, Delivery::HeldSnooze(500), "snooze holds even high priority");
        assert_eq!(n.held_count(200), 2);
        assert!(n.release(200).is_empty());
        n.focus = false;
        let out = n.release(200);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "hi");
        assert!(n.release(200).is_empty(), "released once, not again");
        let out = n.release(500);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].app, "Mail");
        assert_eq!(n.held_count(500), 0);
    }

    #[test]
    fn notifications_groups_counts_dismiss_and_cap() {
        let mut n = NotifCenter::new(3);
        n.push("Chat", "a", "", 1, Priority::Low, Some("family"));
        n.push("Chat", "b", "", 2, Priority::Normal, Some("family"));
        let (mail, _) = n.push("Mail", "c", "", 3, Priority::Normal, None);
        // Over cap: the oldest low-priority entry goes first.
        n.push("News", "d", "", 4, Priority::Normal, None);
        assert_eq!(n.len(), 3);
        assert_eq!(n.counts_by_app(), vec![("Chat".to_string(), 1), ("Mail".to_string(), 1), ("News".to_string(), 1)]);
        let groups = n.grouped();
        assert_eq!(groups[0].0, "News", "newest activity first");
        assert_eq!(groups[2].1.as_deref(), Some("family"));
        assert!(n.dismiss(mail));
        assert!(!n.dismiss(mail));
        assert_eq!(n.clear_app("chat"), 1);
        // A low-priority newcomer into a full queue of normal ones drops itself.
        let mut m = NotifCenter::new(1);
        m.push("A", "keep", "", 1, Priority::Normal, None);
        let (_, d) = m.push("B", "drop", "", 2, Priority::Low, None);
        assert_eq!(d, Delivery::Dropped);
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn privacy_consent_parse_in_use_and_summary() {
        assert_eq!(Consent::parse(Some("Allow")), Consent::Allow);
        assert_eq!(Consent::parse(Some(" deny ")), Consent::Deny);
        assert_eq!(Consent::parse(Some("Prompt")), Consent::Unknown);
        assert_eq!(Consent::parse(None), Consent::Unknown);
        assert_eq!(Capability::Camera.consent_store_key(), "webcam");
        let rows = vec![
            AppAccess { app: "".into(), capability: Capability::Camera, consent: Consent::Allow, last_start: None, last_stop: None },
            AppAccess { app: "Zoom".into(), capability: Capability::Camera, consent: Consent::Allow, last_start: Some(100), last_stop: None },
            AppAccess { app: "Browser".into(), capability: Capability::Camera, consent: Consent::Allow, last_start: Some(50), last_stop: Some(60) },
            AppAccess { app: "Shady".into(), capability: Capability::Microphone, consent: Consent::Unknown, last_start: Some(100), last_stop: Some(90) },
            AppAccess { app: "Maps".into(), capability: Capability::Location, consent: Consent::Deny, last_start: None, last_stop: None },
        ];
        let s = summarize_privacy(&rows);
        assert_eq!(s.camera.global, Some(Consent::Allow));
        assert_eq!((s.camera.allow, s.camera.deny, s.camera.unknown), (2, 0, 0));
        assert_eq!(s.camera.in_use, vec!["Zoom".to_string()]);
        assert_eq!(s.microphone.unknown, 1);
        assert_eq!(s.microphone.in_use, vec!["Shady".to_string()], "stop before start means still open");
        assert_eq!(s.location.deny, 1);
        assert_eq!(s.live_capture().len(), 2);
    }

    #[test]
    fn filetime_conversion() {
        assert_eq!(filetime_to_unix(0), None);
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), None);
        // 2024-01-01T00:00:00Z = 1704067200.
        assert_eq!(filetime_to_unix(116_444_736_000_000_000 + 1_704_067_200 * 10_000_000), Some(1_704_067_200));
    }

    #[test]
    fn fnv_known_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn manifest_round_trip_verify_and_rollback_plan() {
        let m = Manifest::build(
            "before update\tv2",
            123,
            &[
                ("theme.txt", b"dark".as_slice()),
                ("icons\\a.png", b"PNG".as_slice()),
                ("../escape.txt", b"no".as_slice()),
                ("C:/abs.txt", b"no".as_slice()),
                ("theme.txt", b"duplicate".as_slice()),
            ],
        );
        assert_eq!(m.entries.len(), 2);
        assert_eq!(m.entries[0].path, "icons/a.png");
        let parsed = Manifest::parse(&m.to_text());
        assert_eq!(parsed, m);
        // Damaged lines are skipped, the rest still parses.
        let damaged = format!("{}garbage line\nzzzz 1 x.txt\n", m.to_text());
        assert_eq!(Manifest::parse(&damaged), m);

        let now: Vec<(&str, &[u8])> = vec![("theme.txt", b"light".as_slice()), ("new.txt", b"x".as_slice())];
        let report = m.verify(&now);
        assert_eq!(report.changed, vec!["theme.txt".to_string()]);
        assert_eq!(report.missing, vec!["icons/a.png".to_string()]);
        assert_eq!(report.added, vec!["new.txt".to_string()]);
        assert!(!report.is_clean());
        assert_eq!(
            rollback_plan(&report, false),
            vec![RollbackStep::Restore("icons/a.png".into()), RollbackStep::Restore("theme.txt".into())]
        );
        assert_eq!(rollback_plan(&report, true).len(), 3);
        // After restoring, verification is clean.
        let restored: Vec<(&str, &[u8])> = vec![("theme.txt", b"dark".as_slice()), ("icons/a.png", b"PNG".as_slice())];
        assert!(m.verify(&restored).is_clean());
        assert!(rollback_plan(&m.verify(&restored), true).is_empty());
        assert!(!valid_rel_path("a/../../b"));
        assert!(!valid_rel_path("/etc/passwd"));
        assert!(valid_rel_path("a/b c.txt"));
    }

    #[test]
    fn warning_cards_only_when_relevant_worst_first() {
        let quiet = summarize_privacy(&[]);
        assert!(warning_cards(&[], &quiet, None, 0).is_empty());
        let rows = vec![AppAccess {
            app: "Zoom".into(),
            capability: Capability::Camera,
            consent: Consent::Allow,
            last_start: Some(10),
            last_stop: None,
        }];
        let heavy = vec![HeavyAlert { name: "miner.exe".into(), cpu_pct: 61.0, ram_bytes: 0, over_secs: 600 }];
        let verify = VerifyReport { ok: vec![], changed: vec!["theme.txt".into()], missing: vec![], added: vec![] };
        let cards = warning_cards(&heavy, &summarize_privacy(&rows), Some(&verify), 3);
        assert_eq!(cards.len(), 4);
        assert_eq!(cards[0].severity, Severity::Danger);
        assert_eq!(cards[0].accent, "danger");
        assert!(cards[0].title.contains("Zoom"));
        assert_eq!(cards[3].severity, Severity::Info);
        assert!(cards.iter().any(|c| c.body.contains("10 minutes")));
        // A clean verify adds no card.
        assert_eq!(warning_cards(&[], &quiet, Some(&VerifyReport::default()), 0).len(), 0);
    }
}
