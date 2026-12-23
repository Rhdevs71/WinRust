//! Coding-agent activity for the island: Claude Code, Codex, Gemini,
//! Antigravity, Copilot, and Cursor report what they are doing, ask
//! permission with a coloured diff (Allow / Always / Deny, risky commands
//! red with Always locked), ask questions with picture attachments, and
//! show plan segments and quota — without the user babysitting a terminal.
//!
//! Three transports, one model, all pure and standalone-testable
//! (`rustc --test agent_activity.rs`):
//! - an activity *file* (`agent-activity-<agent>-<session>.txt`, plain
//!   key=value like the rest of the shell's config) the island polls;
//! - a *CLI* protocol (`winrust-agent notify|activity|ask|permission|
//!   item|quota|done|fail|--run|--mcp ...`) a script or hook calls;
//! - an *MCP* JSON-RPC server model (tools `notify`, `ask`, `activity`)
//!   the host runs over stdio.
//!
//! Safety rules are in the model, not the painter: a risky request can
//! never be Always-allowed, an unanswered request expires back to the
//! agent's own terminal prompt (never auto-allow), and an Always rule
//! never covers a risky command. Motion follows the Tepi direction: the
//! island card morphs between compact / activity / permission / ask with
//! a spring, progress runs along the island's edge, and an image
//! attachment shows as a real thumbnail, not a generic icon.
//!
//! Hook notes for the integrator are at the bottom; this slice edits no
//! island UI.

/// The CLI/MCP host command name the prompts tell agents to call. The
/// integrator ships it (a small exe, or a `topbar --agent` alias).
pub const AGENT_CLI: &str = "winrust-agent";
/// Activity files live beside the other shell state
/// (`%APPDATA%\WinRust\`); one file per agent+session so parallel agents
/// never overwrite each other.
pub const ACTIVITY_DIR_HINT: &str = r"%APPDATA%\WinRust";
pub const MAX_TITLE: usize = 140;
pub const MAX_DETAIL: usize = 600;
pub const MAX_DIFF_LINES: usize = 120;
pub const MAX_ATTACHMENTS: usize = 4;
pub const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
/// A working session with no heartbeat for this long reads as stale,
/// never as still-working.
pub const STALE_AFTER_MS: u64 = 120_000;
/// Default time a permission/ask card waits before handing the question
/// back to the agent's own prompt.
pub const ASK_TIMEOUT_MS: u64 = 120_000;

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(max).collect::<String>().trim().to_string()
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(48).collect()
}

// ---------- agents ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum AgentKind {
    ClaudeCode,
    Codex,
    Gemini,
    Antigravity,
    Copilot,
    Cursor,
    Generic,
}

impl AgentKind {
    pub const ALL: [AgentKind; 7] = [
        AgentKind::ClaudeCode, AgentKind::Codex, AgentKind::Gemini, AgentKind::Antigravity,
        AgentKind::Copilot, AgentKind::Cursor, AgentKind::Generic,
    ];
    pub fn key(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Gemini => "gemini",
            AgentKind::Antigravity => "antigravity",
            AgentKind::Copilot => "copilot",
            AgentKind::Cursor => "cursor",
            AgentKind::Generic => "agent",
        }
    }
    pub fn display(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "Claude Code",
            AgentKind::Codex => "Codex",
            AgentKind::Gemini => "Gemini",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Copilot => "Copilot",
            AgentKind::Cursor => "Cursor",
            AgentKind::Generic => "Agent",
        }
    }
    pub fn parse(s: &str) -> AgentKind {
        match slug(s).as_str() {
            "claude" | "claude-code" | "claudecode" => AgentKind::ClaudeCode,
            "codex" | "openai-codex" => AgentKind::Codex,
            "gemini" | "gemini-cli" => AgentKind::Gemini,
            "antigravity" | "agy" => AgentKind::Antigravity,
            "copilot" | "github-copilot" | "copilot-cli" => AgentKind::Copilot,
            "cursor" => AgentKind::Cursor,
            _ => AgentKind::Generic,
        }
    }
    /// Where the prompt snippet goes for this agent (a hint for the
    /// settings page; the user pastes it, nothing is written for them).
    pub fn rules_hint(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "CLAUDE.md in the project (or ~/.claude/CLAUDE.md)",
            AgentKind::Codex => "AGENTS.md in the project root",
            AgentKind::Gemini => "GEMINI.md in the project root",
            AgentKind::Antigravity => "AGENTS.md / GEMINI.md in the workspace root",
            AgentKind::Copilot => ".github/muse-instructions.md",
            AgentKind::Cursor => ".cursor/rules/winrust-agent.mdc",
            AgentKind::Generic => "the agent's project rules / instructions file",
        }
    }
}

// ---------- attachments (pictures first) ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttachmentKind {
    Image,
    File,
}

/// A picture (or file) riding along with a notify/ask/activity. Images
/// are the point: an agent asking about a UI attaches the screenshot,
/// and the island shows the real thumbnail.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Attachment {
    pub kind: AttachmentKind,
    /// Local path (the island reads it; nothing is fetched).
    pub path: String,
    pub mime: String,
    pub caption: String,
    pub bytes: u64, // 0 = unknown
}

impl Attachment {
    pub fn image(path: &str, caption: &str) -> Result<Attachment, &'static str> {
        let mime = mime_of(path);
        if !matches!(mime, "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/bmp") {
            return Err("not a picture the island can show (png, jpg, webp, gif, bmp)");
        }
        Attachment::checked(AttachmentKind::Image, path, mime, caption, 0)
    }
    pub fn checked(kind: AttachmentKind, path: &str, mime: &str, caption: &str, bytes: u64) -> Result<Attachment, &'static str> {
        let path = clean(path, 512);
        if path.is_empty() {
            return Err("attachment has no path");
        }
        if path.contains('\n') {
            return Err("attachment path is not one line");
        }
        if kind == AttachmentKind::Image && bytes > MAX_IMAGE_BYTES {
            return Err("picture is too large for the island card");
        }
        Ok(Attachment { kind, path, mime: clean(mime, 64), caption: clean(caption, 140), bytes })
    }
    pub fn file_name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }
}

pub fn mime_of(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

fn cap_attachments(mut v: Vec<Attachment>) -> Vec<Attachment> {
    v.truncate(MAX_ATTACHMENTS);
    v
}

// ---------- activity events + plan ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActivityKind {
    Started,
    Working,
    Waiting,   // waiting on the user, no specific question
    Asking,    // a question is open (see AskRequest)
    Permission, // a permission request is open
    Notify,    // a toast-worthy note
    Done,
    Failed,
    Heartbeat,
}

impl ActivityKind {
    pub fn key(self) -> &'static str {
        match self {
            ActivityKind::Started => "started",
            ActivityKind::Working => "working",
            ActivityKind::Waiting => "waiting",
            ActivityKind::Asking => "asking",
            ActivityKind::Permission => "permission",
            ActivityKind::Notify => "notify",
            ActivityKind::Done => "done",
            ActivityKind::Failed => "failed",
            ActivityKind::Heartbeat => "heartbeat",
        }
    }
    pub fn parse(s: &str) -> Option<ActivityKind> {
        Some(match slug(s).as_str() {
            "started" | "start" | "running" => ActivityKind::Started,
            "working" | "work" | "progress" => ActivityKind::Working,
            "waiting" | "wait" | "blocked" => ActivityKind::Waiting,
            "asking" | "ask" | "question" => ActivityKind::Asking,
            "permission" | "approve" | "approval" => ActivityKind::Permission,
            "notify" | "note" | "toast" => ActivityKind::Notify,
            "done" | "finished" | "complete" | "completed" | "success" => ActivityKind::Done,
            "failed" | "fail" | "error" => ActivityKind::Failed,
            "heartbeat" | "ping" | "alive" => ActivityKind::Heartbeat,
            _ => return None,
        })
    }
    pub fn label_en(self) -> &'static str {
        match self {
            ActivityKind::Started => "Started",
            ActivityKind::Working => "Working",
            ActivityKind::Waiting => "Waiting for you",
            ActivityKind::Asking => "Asking",
            ActivityKind::Permission => "Needs permission",
            ActivityKind::Notify => "Note",
            ActivityKind::Done => "Done",
            ActivityKind::Failed => "Failed",
            ActivityKind::Heartbeat => "Working",
        }
    }
    pub fn label_id(self) -> &'static str {
        match self {
            ActivityKind::Started => "Mulai",
            ActivityKind::Working => "Bekerja",
            ActivityKind::Waiting => "Menunggumu",
            ActivityKind::Asking => "Bertanya",
            ActivityKind::Permission => "Butuh izin",
            ActivityKind::Notify => "Catatan",
            ActivityKind::Done => "Selesai",
            ActivityKind::Failed => "Gagal",
            ActivityKind::Heartbeat => "Bekerja",
        }
    }
    pub fn terminal(self) -> bool {
        matches!(self, ActivityKind::Done | ActivityKind::Failed)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlanState {
    Pending,
    Active,
    Done,
    Failed,
}

impl PlanState {
    pub fn key(self) -> &'static str {
        match self {
            PlanState::Pending => "pending",
            PlanState::Active => "active",
            PlanState::Done => "done",
            PlanState::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> PlanState {
        match slug(s).as_str() {
            "active" | "doing" | "current" => PlanState::Active,
            "done" | "complete" | "completed" => PlanState::Done,
            "failed" | "fail" | "error" => PlanState::Failed,
            _ => PlanState::Pending,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PlanStep {
    pub label: String,
    pub state: PlanState,
}

/// The agent's plan as island segments: one segment per step, filled as
/// steps complete. This is the progress the card and the island edge show.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Plan {
    pub steps: Vec<PlanStep>,
}

impl Plan {
    pub fn new(labels: &[&str]) -> Plan {
        Plan { steps: labels.iter().take(24).map(|l| PlanStep { label: clean(l, 80), state: PlanState::Pending }).collect() }
    }
    pub fn fraction(&self) -> Option<f32> {
        if self.steps.is_empty() {
            return None;
        }
        let done = self.steps.iter().filter(|s| s.state == PlanState::Done).count();
        let active = self.steps.iter().any(|s| s.state == PlanState::Active);
        Some((done as f32 + if active { 0.5 } else { 0.0 }) / self.steps.len() as f32)
    }
    pub fn current(&self) -> Option<&PlanStep> {
        self.steps.iter().find(|s| s.state == PlanState::Active)
            .or_else(|| self.steps.iter().find(|s| s.state == PlanState::Pending))
    }
    pub fn done_count(&self) -> usize {
        self.steps.iter().filter(|s| s.state == PlanState::Done).count()
    }
    /// Mark one step (by label, else by index) — the `--item` verb.
    pub fn set_item(&mut self, label: &str, state: PlanState) -> bool {
        if let Some(s) = self.steps.iter_mut().find(|s| s.label.eq_ignore_ascii_case(label.trim())) {
            s.state = state;
            return true;
        }
        if let Ok(i) = label.trim().parse::<usize>() {
            if let Some(s) = self.steps.get_mut(i) {
                s.state = state;
                return true;
            }
        }
        self.steps.push(PlanStep { label: clean(label, 80), state });
        true
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct AgentEvent {
    pub agent: AgentKind,
    pub session: String,
    pub kind: ActivityKind,
    pub title: String,
    pub detail: String,
    pub progress_pct: Option<u8>,
    pub plan: Plan,
    pub quota: Option<Quota>,
    pub attachments: Vec<Attachment>,
    pub at_ms: u64,
}

impl AgentEvent {
    pub fn new(agent: AgentKind, kind: ActivityKind, title: &str, at_ms: u64) -> AgentEvent {
        AgentEvent {
            agent, session: "main".into(), kind, title: clean(title, MAX_TITLE), detail: String::new(),
            progress_pct: None, plan: Plan::default(), quota: None, attachments: Vec::new(), at_ms,
        }
    }
    /// Progress for the island edge: explicit percent wins, else plan.
    pub fn fraction(&self) -> Option<f32> {
        self.progress_pct.map(|p| f32::from(p.min(100)) / 100.0).or_else(|| self.plan.fraction())
    }
    /// The one human sentence the card shows.
    pub fn summary(&self) -> String {
        let mut s = format!("{} · {}", self.agent.display(), self.kind.label_en());
        if !self.title.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.title);
        }
        if !self.plan.steps.is_empty() {
            s.push_str(&format!(" ({}/{})", self.plan.done_count(), self.plan.steps.len()));
        }
        s
    }
}

// ---------- quota ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QuotaLevel {
    Ok,
    Warn,     // >= 80%
    Critical, // >= 95%
    Exhausted,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Quota {
    pub agent: AgentKind,
    pub used_pct: u8,
    /// When it resets, as the agent states it ("14:00", "in 2 h"); the
    /// model never invents a reset time.
    pub reset_label: String,
    pub window_label: String, // "5-hour", "weekly", "" unknown
}

impl Quota {
    pub fn new(agent: AgentKind, used_pct: u32, reset_label: &str) -> Quota {
        Quota { agent, used_pct: used_pct.min(100) as u8, reset_label: clean(reset_label, 40), window_label: String::new() }
    }
    pub fn level(&self) -> QuotaLevel {
        match self.used_pct {
            100 => QuotaLevel::Exhausted,
            95..=99 => QuotaLevel::Critical,
            80..=94 => QuotaLevel::Warn,
            _ => QuotaLevel::Ok,
        }
    }
    /// The level newly crossed between two readings, so the 80/95
    /// warnings fire once per crossing, not on every poll.
    pub fn crossed(prev: Option<&Quota>, next: &Quota) -> Option<QuotaLevel> {
        let before = prev.map_or(0, |q| q.used_pct);
        if before < 95 && next.used_pct >= 95 {
            Some(next.level())
        } else if before < 80 && next.used_pct >= 80 {
            Some(QuotaLevel::Warn)
        } else {
            None
        }
    }
    pub fn label_en(&self) -> String {
        let mut s = format!("{} quota {}%", self.agent.display(), self.used_pct);
        if !self.reset_label.is_empty() {
            s.push_str(&format!(", resets {}", self.reset_label));
        }
        s
    }
    pub fn label_id(&self) -> String {
        let mut s = format!("Kuota {} {}%", self.agent.display(), self.used_pct);
        if !self.reset_label.is_empty() {
            s.push_str(&format!(", reset {}", self.reset_label));
        }
        s
    }
}

// ---------- permission: diff, risk, Allow / Always / Deny ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffKind {
    Add,
    Del,
    Context,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

impl DiffLine {
    pub fn add(text: &str) -> DiffLine { DiffLine { kind: DiffKind::Add, text: clean(text, 300) } }
    pub fn del(text: &str) -> DiffLine { DiffLine { kind: DiffKind::Del, text: clean(text, 300) } }
    pub fn context(text: &str) -> DiffLine { DiffLine { kind: DiffKind::Context, text: clean(text, 300) } }
    /// Parse one unified-diff line (`+`, `-`, ` ` prefix; `+++`/`---`
    /// file headers become context).
    pub fn parse(line: &str) -> DiffLine {
        if line.starts_with("+++") || line.starts_with("---") {
            DiffLine::context(line)
        } else if let Some(rest) = line.strip_prefix('+') {
            DiffLine::add(rest)
        } else if let Some(rest) = line.strip_prefix('-') {
            DiffLine::del(rest)
        } else {
            DiffLine::context(line.strip_prefix(' ').unwrap_or(line))
        }
    }
    pub fn sign(&self) -> char {
        match self.kind {
            DiffKind::Add => '+',
            DiffKind::Del => '-',
            DiffKind::Context => ' ',
        }
    }
}

pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    text.lines().take(MAX_DIFF_LINES).map(DiffLine::parse).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    Normal,
    /// Shown red; Always is locked; an Always rule never covers it.
    Risky,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RiskReport {
    pub risk: Risk,
    pub reasons: Vec<&'static str>,
}

/// Heuristic risk read of a command/tool request. Conservative on
/// purpose: a false red costs one extra click, a false calm costs files.
/// This classifies for display and the Always lock; it is not a sandbox.
pub fn classify_risk(tool: &str, command: &str) -> RiskReport {
    let hay = format!("{} {}", tool, command).to_ascii_lowercase();
    let mut reasons: Vec<&'static str> = Vec::new();
    let mut hit = |cond: bool, why: &'static str| {
        if cond && !reasons.contains(&why) {
            reasons.push(why);
        }
    };
    hit(hay.contains("rm -rf") || hay.contains("rm -fr") || hay.contains("rm --recursive"), "recursive force delete");
    hit(hay.contains("del /s") || hay.contains("rmdir /s") || hay.contains("rd /s") || hay.contains("remove-item") && hay.contains("-recurse"), "recursive delete");
    hit(hay.contains("format ") || hay.contains("mkfs") || hay.contains("diskpart") || hay.contains("dd if="), "disk format / raw write");
    hit(hay.contains("git push --force") || hay.contains("git push -f") || hay.contains("push --force-with-lease"), "force push rewrites history");
    hit(hay.contains("git reset --hard") || hay.contains("git clean -fd"), "discards local work");
    hit(hay.contains("drop table") || hay.contains("drop database") || hay.contains("truncate table"), "drops database data");
    hit(hay.contains("shutdown") || hay.contains("restart-computer") || hay.contains("stop-computer"), "shuts the machine down");
    hit(hay.contains("reg delete") || hay.contains("remove-itemproperty hklm"), "deletes registry keys");
    hit((hay.contains("curl") || hay.contains("wget") || hay.contains("invoke-webrequest")) && (hay.contains("| sh") || hay.contains("|sh") || hay.contains("| bash") || hay.contains("iex")), "runs downloaded code");
    hit(hay.contains("-encodedcommand") || hay.contains("powershell -enc"), "encoded command hides its intent");
    hit(hay.contains("chmod 777") || hay.contains("icacls") && hay.contains("everyone"), "opens permissions to everyone");
    hit(hay.contains(".env") || hay.contains("id_rsa") || hay.contains("id_ed25519") || hay.contains("credentials") || hay.contains("api_key") || hay.contains("secret"), "touches secrets");
    hit(hay.contains("system32") || hay.contains("c:\\windows") || hay.contains("program files"), "writes into system folders");
    hit(hay.contains("takeown") || hay.contains("bcdedit") || hay.contains("disable") && hay.contains("defender"), "changes system protection");
    RiskReport { risk: if reasons.is_empty() { Risk::Normal } else { Risk::Risky }, reasons }
}

#[derive(Clone, PartialEq, Debug)]
pub struct PermissionRequest {
    pub id: String,
    pub agent: AgentKind,
    pub session: String,
    pub tool: String,    // "Bash", "Edit", "Write", the agent's own name
    pub command: String, // the command, or the file + action summary
    pub summary: String, // one human sentence: what and why
    pub diff: Vec<DiffLine>,
    pub risk: RiskReport,
    pub attachments: Vec<Attachment>,
    pub asked_at_ms: u64,
    pub timeout_ms: u64,
}

impl PermissionRequest {
    pub fn new(id: &str, agent: AgentKind, tool: &str, command: &str, summary: &str, at_ms: u64) -> PermissionRequest {
        PermissionRequest {
            id: slug(id), agent, session: "main".into(), tool: clean(tool, 60), command: clean(command, 500),
            summary: clean(summary, MAX_TITLE), diff: Vec::new(), risk: classify_risk(tool, command),
            attachments: Vec::new(), asked_at_ms: at_ms, timeout_ms: ASK_TIMEOUT_MS,
        }
    }
    pub fn risky(&self) -> bool {
        self.risk.risk == Risk::Risky
    }
    /// Always is locked for risky requests: the button renders disabled
    /// and `decide` refuses it even if a caller asks.
    pub fn always_locked(&self) -> bool {
        self.risky()
    }
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.asked_at_ms) >= self.timeout_ms
    }
    /// The pattern an Always rule would remember: tool + the command's
    /// first two words, so "cargo test" does not bless "cargo publish".
    pub fn always_pattern(&self) -> String {
        let head: Vec<&str> = self.command.split_whitespace().take(2).collect();
        format!("{}:{}", slug(&self.tool), head.join(" ").to_ascii_lowercase())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    AllowOnce,
    AlwaysAllow,
    Deny,
    /// Nobody answered in time: the agent falls back to its own prompt.
    /// Never an allow.
    Expired,
}

impl Decision {
    pub fn key(self) -> &'static str {
        match self {
            Decision::AllowOnce => "allow",
            Decision::AlwaysAllow => "always",
            Decision::Deny => "deny",
            Decision::Expired => "expired",
        }
    }
    pub fn parse(s: &str) -> Option<Decision> {
        Some(match slug(s).as_str() {
            "allow" | "allow-once" | "izinkan" | "yes" => Decision::AllowOnce,
            "always" | "always-allow" | "selalu" => Decision::AlwaysAllow,
            "deny" | "tolak" | "no" => Decision::Deny,
            "expired" | "timeout" => Decision::Expired,
            _ => return None,
        })
    }
    pub fn label_en(self) -> &'static str {
        match self {
            Decision::AllowOnce => "Allow",
            Decision::AlwaysAllow => "Always",
            Decision::Deny => "Deny",
            Decision::Expired => "No answer",
        }
    }
    pub fn label_id(self) -> &'static str {
        match self {
            Decision::AllowOnce => "Izinkan",
            Decision::AlwaysAllow => "Selalu",
            Decision::Deny => "Tolak",
            Decision::Expired => "Tidak dijawab",
        }
    }
}

/// A remembered Always: same agent, same pattern, normal risk only.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AlwaysRule {
    pub agent: AgentKind,
    pub pattern: String,
}

impl AlwaysRule {
    pub fn covers(&self, req: &PermissionRequest) -> bool {
        !req.risky() && self.agent == req.agent && self.pattern == req.always_pattern()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DecideError {
    UnknownId,
    AlwaysLocked, // risky: Always is not on offer
}

/// Pending permissions + Always rules + decided history. The island
/// renders `pending`, the buttons call `decide`, a timer calls `expire`.
#[derive(Clone, Debug, Default)]
pub struct PermissionGate {
    pub pending: Vec<PermissionRequest>,
    pub rules: Vec<AlwaysRule>,
    pub history: Vec<(String, Decision)>,
}

impl PermissionGate {
    /// Submit a request. Returns Some(AllowOnce) when an Always rule
    /// already covers it (normal risk only), else None = ask the user.
    pub fn submit(&mut self, req: PermissionRequest) -> Option<Decision> {
        if self.rules.iter().any(|r| r.covers(&req)) {
            self.history.push((req.id.clone(), Decision::AlwaysAllow));
            return Some(Decision::AllowOnce);
        }
        self.pending.retain(|p| p.id != req.id);
        self.pending.push(req);
        None
    }
    pub fn decide(&mut self, id: &str, decision: Decision) -> Result<PermissionRequest, DecideError> {
        let at = self.pending.iter().position(|p| p.id == id).ok_or(DecideError::UnknownId)?;
        if decision == Decision::AlwaysAllow && self.pending[at].always_locked() {
            return Err(DecideError::AlwaysLocked); // stays pending, red
        }
        let req = self.pending.remove(at);
        if decision == Decision::AlwaysAllow {
            let rule = AlwaysRule { agent: req.agent, pattern: req.always_pattern() };
            if !self.rules.contains(&rule) {
                self.rules.push(rule);
            }
        }
        self.history.push((req.id.clone(), decision));
        Ok(req)
    }
    /// Expire unanswered requests; each returns to the agent's own
    /// terminal prompt. Returns the expired ids.
    pub fn expire(&mut self, now_ms: u64) -> Vec<String> {
        let mut out = Vec::new();
        let mut keep = Vec::new();
        for req in self.pending.drain(..) {
            if req.expired(now_ms) {
                self.history.push((req.id.clone(), Decision::Expired));
                out.push(req.id);
            } else {
                keep.push(req);
            }
        }
        self.pending = keep;
        out
    }
    pub fn revoke(&mut self, agent: AgentKind, pattern: &str) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| !(r.agent == agent && r.pattern == pattern));
        self.rules.len() != before
    }
}

// ---------- ask: a question, options, pictures ----------

#[derive(Clone, PartialEq, Debug)]
pub struct AskRequest {
    pub id: String,
    pub agent: AgentKind,
    pub session: String,
    pub question: String,
    pub options: Vec<String>, // empty = free text answer
    pub attachments: Vec<Attachment>,
    pub asked_at_ms: u64,
    pub timeout_ms: u64,
}

impl AskRequest {
    pub fn new(id: &str, agent: AgentKind, question: &str, at_ms: u64) -> AskRequest {
        AskRequest {
            id: slug(id), agent, session: "main".into(), question: clean(question, 400),
            options: Vec::new(), attachments: Vec::new(), asked_at_ms: at_ms, timeout_ms: ASK_TIMEOUT_MS,
        }
    }
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.asked_at_ms) >= self.timeout_ms
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AskAnswer {
    pub id: String,
    pub choice: Option<usize>,
    pub text: String,
    pub at_ms: u64,
}

// ---------- activity file protocol (key=value) ----------

pub fn activity_file_name(agent: AgentKind, session: &str) -> String {
    let s = slug(session);
    format!("agent-activity-{}-{}.txt", agent.key(), if s.is_empty() { "main" } else { &s })
}
pub fn ask_file_name(id: &str) -> String {
    format!("agent-ask-{}.txt", slug(id))
}
pub fn answer_file_name(id: &str) -> String {
    format!("agent-answer-{}.txt", slug(id))
}
pub fn permission_file_name(id: &str) -> String {
    format!("agent-permission-{}.txt", slug(id))
}
pub fn decision_file_name(id: &str) -> String {
    format!("agent-decision-{}.txt", slug(id))
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}
fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn kv_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (k, v) = line.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), unesc(v.trim())))
        })
        .collect()
}

fn attachments_text(out: &mut String, attachments: &[Attachment]) {
    for a in attachments {
        out.push_str(&format!("image={}\n", esc(&a.path)));
        if !a.caption.is_empty() {
            out.push_str(&format!("image-caption={}\n", esc(&a.caption)));
        }
    }
}

fn attachments_from(pairs: &[(String, String)]) -> Vec<Attachment> {
    let mut out: Vec<Attachment> = Vec::new();
    for (k, v) in pairs {
        match k.as_str() {
            "image" => {
                if let Ok(a) = Attachment::image(v, "") {
                    out.push(a);
                }
            }
            "image-caption" => {
                if let Some(last) = out.last_mut() {
                    last.caption = clean(v, 140);
                }
            }
            _ => {}
        }
    }
    cap_attachments(out)
}

/// One event as an activity file body. Tolerant both ways: unknown keys
/// are ignored on read, so a newer agent never breaks an older island.
pub fn event_to_text(ev: &AgentEvent) -> String {
    let mut out = format!(
        "v=1\nagent={}\nsession={}\nkind={}\ntitle={}\n",
        ev.agent.key(), slug(&ev.session), ev.kind.key(), esc(&ev.title)
    );
    if !ev.detail.is_empty() {
        out.push_str(&format!("detail={}\n", esc(&ev.detail)));
    }
    if let Some(p) = ev.progress_pct {
        out.push_str(&format!("progress={}\n", p.min(100)));
    }
    for s in &ev.plan.steps {
        out.push_str(&format!("step={}|{}\n", s.state.key(), esc(&s.label)));
    }
    if let Some(q) = &ev.quota {
        out.push_str(&format!("quota-pct={}\n", q.used_pct));
        if !q.reset_label.is_empty() {
            out.push_str(&format!("quota-reset={}\n", esc(&q.reset_label)));
        }
        if !q.window_label.is_empty() {
            out.push_str(&format!("quota-window={}\n", esc(&q.window_label)));
        }
    }
    attachments_text(&mut out, &ev.attachments);
    out.push_str(&format!("at={}\n", ev.at_ms));
    out
}

pub fn event_from_text(text: &str) -> Option<AgentEvent> {
    let pairs = kv_pairs(text);
    let get = |k: &str| pairs.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let agent = AgentKind::parse(&get("agent")?);
    let kind = ActivityKind::parse(&get("kind")?)?;
    let mut ev = AgentEvent::new(agent, kind, &get("title").unwrap_or_default(), get("at").and_then(|v| v.parse().ok()).unwrap_or(0));
    ev.session = get("session").map(|s| slug(&s)).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    ev.detail = clean(&get("detail").unwrap_or_default(), MAX_DETAIL);
    ev.progress_pct = get("progress").and_then(|v| v.parse::<u32>().ok()).map(|p| p.min(100) as u8);
    for (k, v) in &pairs {
        if k == "step" {
            if let Some((state, label)) = v.split_once('|') {
                ev.plan.steps.push(PlanStep { label: clean(label, 80), state: PlanState::parse(state) });
            }
        }
    }
    ev.plan.steps.truncate(24);
    if let Some(pct) = get("quota-pct").and_then(|v| v.parse::<u32>().ok()) {
        let mut q = Quota::new(agent, pct, &get("quota-reset").unwrap_or_default());
        q.window_label = clean(&get("quota-window").unwrap_or_default(), 40);
        ev.quota = Some(q);
    }
    ev.attachments = attachments_from(&pairs);
    Some(ev)
}

pub fn ask_to_text(ask: &AskRequest) -> String {
    let mut out = format!(
        "v=1\nid={}\nagent={}\nsession={}\nquestion={}\n",
        ask.id, ask.agent.key(), slug(&ask.session), esc(&ask.question)
    );
    for o in &ask.options {
        out.push_str(&format!("option={}\n", esc(o)));
    }
    attachments_text(&mut out, &ask.attachments);
    out.push_str(&format!("at={}\ntimeout-ms={}\n", ask.asked_at_ms, ask.timeout_ms));
    out
}

pub fn ask_from_text(text: &str) -> Option<AskRequest> {
    let pairs = kv_pairs(text);
    let get = |k: &str| pairs.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let mut ask = AskRequest::new(&get("id")?, AgentKind::parse(&get("agent")?), &get("question")?,
        get("at").and_then(|v| v.parse().ok()).unwrap_or(0));
    ask.session = get("session").map(|s| slug(&s)).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    ask.options = pairs.iter().filter(|(k, _)| k == "option").map(|(_, v)| clean(v, 120)).take(8).collect();
    ask.attachments = attachments_from(&pairs);
    if let Some(t) = get("timeout-ms").and_then(|v| v.parse().ok()) {
        ask.timeout_ms = t;
    }
    Some(ask)
}

pub fn answer_to_text(ans: &AskAnswer) -> String {
    let mut out = format!("v=1\nid={}\n", ans.id);
    if let Some(c) = ans.choice {
        out.push_str(&format!("choice={c}\n"));
    }
    if !ans.text.is_empty() {
        out.push_str(&format!("text={}\n", esc(&ans.text)));
    }
    out.push_str(&format!("at={}\n", ans.at_ms));
    out
}

pub fn answer_from_text(text: &str) -> Option<AskAnswer> {
    let pairs = kv_pairs(text);
    let get = |k: &str| pairs.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    Some(AskAnswer {
        id: slug(&get("id")?),
        choice: get("choice").and_then(|v| v.parse().ok()),
        text: clean(&get("text").unwrap_or_default(), 1000),
        at_ms: get("at").and_then(|v| v.parse().ok()).unwrap_or(0),
    })
}

pub fn permission_to_text(req: &PermissionRequest) -> String {
    let mut out = format!(
        "v=1\nid={}\nagent={}\nsession={}\ntool={}\ncommand={}\nsummary={}\n",
        req.id, req.agent.key(), slug(&req.session), esc(&req.tool), esc(&req.command), esc(&req.summary)
    );
    for line in &req.diff {
        let key = match line.kind {
            DiffKind::Add => "diff-add",
            DiffKind::Del => "diff-del",
            DiffKind::Context => "diff-ctx",
        };
        out.push_str(&format!("{key}={}\n", esc(&line.text)));
    }
    attachments_text(&mut out, &req.attachments);
    out.push_str(&format!("at={}\ntimeout-ms={}\n", req.asked_at_ms, req.timeout_ms));
    out
}

pub fn permission_from_text(text: &str) -> Option<PermissionRequest> {
    let pairs = kv_pairs(text);
    let get = |k: &str| pairs.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let mut req = PermissionRequest::new(
        &get("id")?, AgentKind::parse(&get("agent")?), &get("tool").unwrap_or_default(),
        &get("command").unwrap_or_default(), &get("summary").unwrap_or_default(),
        get("at").and_then(|v| v.parse().ok()).unwrap_or(0),
    );
    req.session = get("session").map(|s| slug(&s)).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    // risk is re-classified here, never trusted from the file: a hand-
    // edited "risk=normal" cannot unlock Always for a risky command
    for (k, v) in &pairs {
        let line = match k.as_str() {
            "diff-add" => Some(DiffLine::add(v)),
            "diff-del" => Some(DiffLine::del(v)),
            "diff-ctx" => Some(DiffLine::context(v)),
            _ => None,
        };
        if let Some(line) = line {
            if req.diff.len() < MAX_DIFF_LINES {
                req.diff.push(line);
            }
        }
    }
    req.attachments = attachments_from(&pairs);
    if let Some(t) = get("timeout-ms").and_then(|v| v.parse().ok()) {
        req.timeout_ms = t;
    }
    Some(req)
}

pub fn decision_to_text(id: &str, decision: Decision, at_ms: u64) -> String {
    format!("v=1\nid={}\ndecision={}\nat={}\n", slug(id), decision.key(), at_ms)
}

pub fn decision_from_text(text: &str) -> Option<(String, Decision)> {
    let pairs = kv_pairs(text);
    let get = |k: &str| pairs.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    Some((slug(&get("id")?), Decision::parse(&get("decision")?)?))
}

// ---------- session registry ----------

#[derive(Clone, Debug)]
pub struct Session {
    pub agent: AgentKind,
    pub session: String,
    pub kind: ActivityKind,
    pub title: String,
    pub detail: String,
    pub progress_pct: Option<u8>,
    pub plan: Plan,
    pub quota: Option<Quota>,
    pub attachments: Vec<Attachment>,
    pub updated_ms: u64,
}

impl Session {
    pub fn fraction(&self) -> Option<f32> {
        self.progress_pct.map(|p| f32::from(p.min(100)) / 100.0).or_else(|| self.plan.fraction())
    }
    /// Working but silent too long: show stale, not a fake live spinner.
    pub fn stale(&self, now_ms: u64) -> bool {
        !self.kind.terminal() && now_ms.saturating_sub(self.updated_ms) > STALE_AFTER_MS
    }
    pub fn summary(&self) -> String {
        let mut s = format!("{} · {}", self.agent.display(), self.kind.label_en());
        if !self.title.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.title);
        }
        if !self.plan.steps.is_empty() {
            s.push_str(&format!(" ({}/{})", self.plan.done_count(), self.plan.steps.len()));
        }
        s
    }
}

/// Every agent session the island knows, newest first for display.
#[derive(Clone, Debug, Default)]
pub struct AgentRegistry {
    pub sessions: Vec<Session>,
}

impl AgentRegistry {
    pub fn apply(&mut self, ev: AgentEvent) -> Option<QuotaLevel> {
        let at = self.sessions.iter().position(|s| s.agent == ev.agent && s.session == ev.session);
        let crossed = match (&ev.quota, at.and_then(|i| self.sessions[i].quota.as_ref())) {
            (Some(next), prev) => Quota::crossed(prev, next),
            _ => None,
        };
        let session = Session {
            agent: ev.agent, session: ev.session.clone(), kind: ev.kind, title: ev.title,
            detail: ev.detail, progress_pct: ev.progress_pct,
            plan: match at { Some(i) if ev.plan.steps.is_empty() => self.sessions[i].plan.clone(), _ => ev.plan },
            quota: ev.quota.or_else(|| at.and_then(|i| self.sessions[i].quota.clone())),
            attachments: ev.attachments, updated_ms: ev.at_ms,
        };
        match at {
            Some(i) => self.sessions[i] = session,
            None => self.sessions.push(session),
        }
        self.sessions.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
        crossed
    }
    pub fn active(&self, now_ms: u64) -> Vec<&Session> {
        self.sessions.iter().filter(|s| !s.kind.terminal() && !s.stale(now_ms)).collect()
    }
    /// The session the compact pill speaks for: asking/permission first,
    /// then the most recently updated active one.
    pub fn headline(&self, now_ms: u64) -> Option<&Session> {
        let active = self.active(now_ms);
        active.iter().copied().find(|s| matches!(s.kind, ActivityKind::Asking | ActivityKind::Permission | ActivityKind::Waiting))
            .or_else(|| active.first().copied())
    }
}

// ---------- CLI protocol ----------

#[derive(Clone, Debug, PartialEq)]
pub enum CliCommand {
    Event(AgentEvent),
    Ask(AskRequest),
    Permission(PermissionRequest),
    Item { agent: AgentKind, session: String, label: String, state: PlanState },
    Quota(Quota),
    /// `--run -- <command...>`: the host runs it and reports
    /// started/done/failed around it. The model only parses.
    Run { agent: AgentKind, session: String, argv: Vec<String> },
    Mcp { agent: AgentKind },
    Help,
}

pub fn cli_usage() -> String {
    format!(
        "{AGENT_CLI} — report coding-agent activity to the island\n\
         \n\
         {AGENT_CLI} notify     --agent claude --title \"Tests pass\" [--detail ..] [--image shot.png]\n\
         {AGENT_CLI} activity   --agent codex --status working --title \"Fixing CI\" [--progress 40]\n\
         \x20                      [--step \"plan:done\"] [--step \"fix:active\"] [--quota 82 --quota-reset 14:00]\n\
         {AGENT_CLI} ask        --agent claude --question \"Ship it?\" [--option Yes --option No] [--image ui.png]\n\
         {AGENT_CLI} permission --agent claude --tool Bash --command \"cargo test\" [--summary ..]\n\
         \x20                      [--diff-add \"line\"] [--diff-del \"line\"] [--image shot.png]\n\
         {AGENT_CLI} item       --agent codex --label \"tests\" --state done\n\
         {AGENT_CLI} quota      --agent claude --used 82 [--reset 14:00] [--window weekly]\n\
         {AGENT_CLI} done|fail  --agent claude --title \"One-sentence summary\"\n\
         {AGENT_CLI} --run -- <command...>     run it, report started/done/failed\n\
         {AGENT_CLI} --mcp [--agent claude]    MCP JSON-RPC server on stdio (notify/ask/activity)\n\
         \n\
         Flag forms --notify/--activity/--item also work. --session names parallel sessions.\n\
         Permission: risky commands show red and Always stays locked; no answer in time\n\
         hands the question back to the agent's own prompt, never an automatic allow."
    )
}

struct Flags {
    map: Vec<(String, String)>,
    positional: Vec<String>,
}

impl Flags {
    fn get(&self, key: &str) -> Option<&str> {
        self.map.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    fn all(&self, key: &str) -> Vec<&str> {
        self.map.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }
}

fn parse_flags(args: &[String]) -> Flags {
    let mut flags = Flags { map: Vec::new(), positional: Vec::new() };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some(flag) = arg.strip_prefix("--") {
            if let Some((k, v)) = flag.split_once('=') {
                flags.map.push((k.to_ascii_lowercase(), v.to_string()));
            } else if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                flags.map.push((flag.to_ascii_lowercase(), args[i + 1].clone()));
                i += 1;
            } else {
                flags.map.push((flag.to_ascii_lowercase(), "1".to_string()));
            }
        } else {
            flags.positional.push(arg.clone());
        }
        i += 1;
    }
    flags
}

fn cli_attachments(flags: &Flags) -> Result<Vec<Attachment>, String> {
    let mut out = Vec::new();
    for path in flags.all("image") {
        out.push(Attachment::image(path, flags.get("image-caption").unwrap_or("")).map_err(str::to_string)?);
    }
    Ok(cap_attachments(out))
}

/// Parse one CLI invocation (without argv[0]). `now_ms` and `id_seed`
/// come from the host so ids are unique without a clock in the model.
pub fn parse_cli(args: &[String], now_ms: u64, id_seed: u64) -> Result<CliCommand, String> {
    if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
        return Ok(CliCommand::Help);
    }
    // --run -- <command...>
    if args[0] == "--run" || args[0] == "run" {
        let rest: Vec<String> = args[1..].iter().skip_while(|a| a.as_str() == "--").cloned().collect();
        // leading --agent/--session may precede the command
        let mut agent = AgentKind::Generic;
        let mut session = "main".to_string();
        let mut argv = rest.clone();
        while argv.len() >= 2 && matches!(argv[0].as_str(), "--agent" | "--session") {
            if argv[0] == "--agent" {
                agent = AgentKind::parse(&argv[1]);
            } else {
                session = slug(&argv[1]);
            }
            argv.drain(..2);
        }
        if argv.first().is_some_and(|a| a == "--") {
            argv.drain(..1);
        }
        if argv.is_empty() {
            return Err("--run needs a command after --".into());
        }
        return Ok(CliCommand::Run { agent, session, argv });
    }
    let verb = args[0].trim_start_matches('-').to_ascii_lowercase();
    let flags = parse_flags(&args[1..]);
    let agent = AgentKind::parse(flags.get("agent").unwrap_or("agent"));
    let session = flags.get("session").map(slug).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    let id = |prefix: &str| format!("{prefix}-{}-{id_seed}", agent.key());
    match verb.as_str() {
        "mcp" => Ok(CliCommand::Mcp { agent }),
        "notify" | "activity" | "done" | "fail" | "failed" | "started" | "working" | "waiting" => {
            let kind = match verb.as_str() {
                "notify" => ActivityKind::Notify,
                "done" => ActivityKind::Done,
                "fail" | "failed" => ActivityKind::Failed,
                "started" => ActivityKind::Started,
                "waiting" => ActivityKind::Waiting,
                _ => flags.get("status").and_then(ActivityKind::parse).unwrap_or(ActivityKind::Working),
            };
            let title = flags.get("title").map(str::to_string)
                .unwrap_or_else(|| flags.positional.join(" "));
            let mut ev = AgentEvent::new(agent, kind, &title, now_ms);
            ev.session = session;
            ev.detail = clean(flags.get("detail").unwrap_or(""), MAX_DETAIL);
            ev.progress_pct = flags.get("progress").and_then(|v| v.parse::<u32>().ok()).map(|p| p.min(100) as u8);
            for step in flags.all("step") {
                if let Some((label, state)) = step.rsplit_once(':') {
                    ev.plan.steps.push(PlanStep { label: clean(label, 80), state: PlanState::parse(state) });
                } else {
                    ev.plan.steps.push(PlanStep { label: clean(step, 80), state: PlanState::Pending });
                }
            }
            if let Some(pct) = flags.get("quota").and_then(|v| v.parse::<u32>().ok()) {
                let mut q = Quota::new(agent, pct, flags.get("quota-reset").unwrap_or(""));
                q.window_label = clean(flags.get("quota-window").unwrap_or(""), 40);
                ev.quota = Some(q);
            }
            ev.attachments = cli_attachments(&flags)?;
            Ok(CliCommand::Event(ev))
        }
        "ask" => {
            let question = flags.get("question").map(str::to_string)
                .unwrap_or_else(|| flags.positional.join(" "));
            if question.trim().is_empty() {
                return Err("ask needs --question".into());
            }
            let mut ask = AskRequest::new(&id("ask"), agent, &question, now_ms);
            ask.session = session;
            ask.options = flags.all("option").iter().map(|o| clean(o, 120)).take(8).collect();
            ask.attachments = cli_attachments(&flags)?;
            Ok(CliCommand::Ask(ask))
        }
        "permission" | "approve" => {
            let command = flags.get("command").map(str::to_string)
                .unwrap_or_else(|| flags.positional.join(" "));
            if command.trim().is_empty() {
                return Err("permission needs --command".into());
            }
            let mut req = PermissionRequest::new(&id("perm"), agent, flags.get("tool").unwrap_or("tool"),
                &command, flags.get("summary").unwrap_or(""), now_ms);
            req.session = session;
            for line in flags.all("diff-add") {
                req.diff.push(DiffLine::add(line));
            }
            for line in flags.all("diff-del") {
                req.diff.push(DiffLine::del(line));
            }
            for line in flags.all("diff-ctx") {
                req.diff.push(DiffLine::context(line));
            }
            if let Some(diff) = flags.get("diff") {
                req.diff = parse_diff(diff);
            }
            req.diff.truncate(MAX_DIFF_LINES);
            req.attachments = cli_attachments(&flags)?;
            Ok(CliCommand::Permission(req))
        }
        "item" => {
            let label = flags.get("label").map(str::to_string)
                .unwrap_or_else(|| flags.positional.join(" "));
            if label.trim().is_empty() {
                return Err("item needs --label".into());
            }
            Ok(CliCommand::Item {
                agent, session, label: clean(&label, 80),
                state: PlanState::parse(flags.get("state").unwrap_or("done")),
            })
        }
        "quota" => {
            let used = flags.get("used").or_else(|| flags.get("quota"))
                .and_then(|v| v.parse::<u32>().ok())
                .ok_or("quota needs --used <percent>")?;
            let mut q = Quota::new(agent, used, flags.get("reset").unwrap_or(""));
            q.window_label = clean(flags.get("window").unwrap_or(""), 40);
            Ok(CliCommand::Quota(q))
        }
        other => Err(format!("unknown verb '{other}'\n{}", cli_usage())),
    }
}

// ---------- minimal JSON (no serde in this crate) ----------

#[derive(Clone, PartialEq, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn obj(pairs: Vec<(&str, Json)>) -> Json {
        Json::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 9.0e15 {
                    out.push_str(&format!("{}", *n as i64));
                } else {
                    out.push_str(&format!("{n}"));
                }
            }
            Json::Str(s) => write_json_string(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Obj(pairs) => {
                out.push('{');
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
    /// Bounded parse: input size and nesting are capped, so a hostile or
    /// broken client cannot make the island allocate without limit.
    pub fn parse(text: &str) -> Option<Json> {
        if text.len() > 256 * 1024 {
            return None;
        }
        let bytes: Vec<char> = text.chars().collect();
        let mut at = 0usize;
        let value = parse_value(&bytes, &mut at, 0)?;
        skip_ws(&bytes, &mut at);
        (at == bytes.len()).then_some(value)
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn skip_ws(chars: &[char], at: &mut usize) {
    while *at < chars.len() && chars[*at].is_whitespace() {
        *at += 1;
    }
}

fn parse_value(chars: &[char], at: &mut usize, depth: usize) -> Option<Json> {
    if depth > 32 {
        return None;
    }
    skip_ws(chars, at);
    match *chars.get(*at)? {
        '{' => {
            *at += 1;
            let mut pairs = Vec::new();
            skip_ws(chars, at);
            if chars.get(*at) == Some(&'}') {
                *at += 1;
                return Some(Json::Obj(pairs));
            }
            loop {
                let key = match parse_value(chars, at, depth + 1)? {
                    Json::Str(s) => s,
                    _ => return None,
                };
                skip_ws(chars, at);
                if chars.get(*at) != Some(&':') {
                    return None;
                }
                *at += 1;
                let value = parse_value(chars, at, depth + 1)?;
                pairs.push((key, value));
                if pairs.len() > 512 {
                    return None;
                }
                skip_ws(chars, at);
                match chars.get(*at) {
                    Some(',') => *at += 1,
                    Some('}') => {
                        *at += 1;
                        return Some(Json::Obj(pairs));
                    }
                    _ => return None,
                }
            }
        }
        '[' => {
            *at += 1;
            let mut items = Vec::new();
            skip_ws(chars, at);
            if chars.get(*at) == Some(&']') {
                *at += 1;
                return Some(Json::Arr(items));
            }
            loop {
                items.push(parse_value(chars, at, depth + 1)?);
                if items.len() > 1024 {
                    return None;
                }
                skip_ws(chars, at);
                match chars.get(*at) {
                    Some(',') => *at += 1,
                    Some(']') => {
                        *at += 1;
                        return Some(Json::Arr(items));
                    }
                    _ => return None,
                }
            }
        }
        '"' => parse_string(chars, at).map(Json::Str),
        't' => parse_lit(chars, at, "true", Json::Bool(true)),
        'f' => parse_lit(chars, at, "false", Json::Bool(false)),
        'n' => parse_lit(chars, at, "null", Json::Null),
        c if c == '-' || c.is_ascii_digit() => {
            let start = *at;
            while *at < chars.len() && matches!(chars[*at], '-' | '+' | '.' | 'e' | 'E' | '0'..='9') {
                *at += 1;
            }
            let text: String = chars[start..*at].iter().collect();
            text.parse::<f64>().ok().map(Json::Num)
        }
        _ => None,
    }
}

fn parse_lit(chars: &[char], at: &mut usize, lit: &str, value: Json) -> Option<Json> {
    let end = *at + lit.len();
    if end <= chars.len() && chars[*at..end].iter().collect::<String>() == lit {
        *at = end;
        Some(value)
    } else {
        None
    }
}

fn parse_string(chars: &[char], at: &mut usize) -> Option<String> {
    if chars.get(*at) != Some(&'"') {
        return None;
    }
    *at += 1;
    let mut out = String::new();
    loop {
        let c = *chars.get(*at)?;
        *at += 1;
        match c {
            '"' => return Some(out),
            '\\' => {
                let e = *chars.get(*at)?;
                *at += 1;
                match e {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hex = |chars: &[char], at: &mut usize| -> Option<u32> {
                            let mut n = 0u32;
                            for _ in 0..4 {
                                n = n * 16 + chars.get(*at)?.to_digit(16)?;
                                *at += 1;
                            }
                            Some(n)
                        };
                        let first = hex(chars, at)?;
                        if (0xD800..0xDC00).contains(&first) {
                            // surrogate pair, when the low half follows
                            if chars.get(*at) == Some(&'\\') && chars.get(*at + 1) == Some(&'u') {
                                *at += 2;
                                let second = hex(chars, at)?;
                                let cp = 0x10000 + ((first - 0xD800) << 10) + second.saturating_sub(0xDC00);
                                out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                            } else {
                                out.push('\u{FFFD}');
                            }
                        } else {
                            out.push(char::from_u32(first).unwrap_or('\u{FFFD}'));
                        }
                    }
                    _ => return None,
                }
            }
            c => out.push(c),
        }
        if out.len() > 64 * 1024 {
            return None;
        }
    }
}

// ---------- MCP JSON-RPC server model ----------

pub const MCP_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub const MCP_SERVER_NAME: &str = "winrust-agent";

fn tool_schema(name: &str, description: &str, properties: Vec<(&str, Json)>, required: &[&str]) -> Json {
    Json::obj(vec![
        ("name", Json::Str(name.into())),
        ("description", Json::Str(description.into())),
        ("inputSchema", Json::obj(vec![
            ("type", Json::Str("object".into())),
            ("properties", Json::Obj(properties.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
            ("required", Json::Arr(required.iter().map(|r| Json::Str(r.to_string())).collect())),
        ])),
    ])
}

fn prop(kind: &str, description: &str) -> Json {
    Json::obj(vec![("type", Json::Str(kind.into())), ("description", Json::Str(description.into()))])
}

pub fn mcp_tools() -> Json {
    let image = prop("string", "Local path of a picture (screenshot) to show as a thumbnail on the island card");
    Json::Arr(vec![
        tool_schema("notify",
            "Show a note from the coding agent on the island (toast with one action). Attach a picture with `image` when it helps.",
            vec![
                ("title", prop("string", "One short sentence")),
                ("detail", prop("string", "Optional longer text")),
                ("image", image.clone()),
                ("session", prop("string", "Session name, default main")),
            ],
            &["title"]),
        tool_schema("activity",
            "Report session status, plan steps, progress and quota. The island shows plan segments and edge progress; quota warns at 80/95%.",
            vec![
                ("status", prop("string", "started|working|waiting|done|failed|heartbeat")),
                ("title", prop("string", "What the agent is doing now, one sentence")),
                ("detail", prop("string", "Optional longer text")),
                ("progress", prop("number", "0-100, optional when plan steps are given")),
                ("steps", Json::obj(vec![
                    ("type", Json::Str("array".into())),
                    ("description", Json::Str("Plan steps: [{label, state: pending|active|done|failed}]".into())),
                    ("items", Json::obj(vec![("type", Json::Str("object".into()))])),
                ])),
                ("quota_pct", prop("number", "Quota used percent, when known")),
                ("quota_reset", prop("string", "Quota reset time as stated by the provider")),
                ("image", image.clone()),
                ("session", prop("string", "Session name, default main")),
            ],
            &["status", "title"]),
        tool_schema("ask",
            "Ask the user on the island and wait for the answer file. With `command`+`tool` it is a permission request: the diff is shown coloured, Allow/Always/Deny, risky commands are red with Always locked, and no answer in time returns the question to your own prompt (never an automatic allow). Attach a screenshot with `image` when asking about UI.",
            vec![
                ("question", prop("string", "The question, or what permission is for")),
                ("options", Json::obj(vec![
                    ("type", Json::Str("array".into())),
                    ("description", Json::Str("Answer choices; empty means free text".into())),
                    ("items", Json::obj(vec![("type", Json::Str("string".into()))])),
                ])),
                ("tool", prop("string", "Permission only: tool name, e.g. Bash or Edit")),
                ("command", prop("string", "Permission only: the exact command or file action")),
                ("diff", prop("string", "Permission only: unified diff text, shown coloured")),
                ("image", image),
                ("session", prop("string", "Session name, default main")),
            ],
            &["question"]),
    ])
}

/// The MCP server's state. The host feeds it one JSON-RPC line at a time
/// (stdio) and writes back the returned line, when there is one.
/// Notifications return None, as JSON-RPC requires.
#[derive(Debug)]
pub struct McpServer {
    pub agent: AgentKind,
    pub registry: AgentRegistry,
    pub gate: PermissionGate,
    pub asks: Vec<AskRequest>,
    pub answers: Vec<AskAnswer>,
    pub initialized: bool,
    next_id: u64,
}

impl McpServer {
    pub fn new(agent: AgentKind) -> McpServer {
        McpServer {
            agent, registry: AgentRegistry::default(), gate: PermissionGate::default(),
            asks: Vec::new(), answers: Vec::new(), initialized: false, next_id: 1,
        }
    }

    fn result(id: Json, value: Json) -> String {
        Json::obj(vec![("jsonrpc", Json::Str("2.0".into())), ("id", id), ("result", value)]).stringify()
    }
    fn error(id: Json, code: i64, message: &str) -> String {
        Json::obj(vec![
            ("jsonrpc", Json::Str("2.0".into())), ("id", id),
            ("error", Json::obj(vec![("code", Json::Num(code as f64)), ("message", Json::Str(message.into()))])),
        ]).stringify()
    }
    fn tool_result(text: &str, structured: Json, is_error: bool) -> Json {
        Json::obj(vec![
            ("content", Json::Arr(vec![Json::obj(vec![
                ("type", Json::Str("text".into())), ("text", Json::Str(text.into())),
            ])])),
            ("structuredContent", structured),
            ("isError", Json::Bool(is_error)),
        ])
    }

    pub fn handle_line(&mut self, line: &str, now_ms: u64) -> Option<String> {
        let parsed = Json::parse(line.trim());
        let Some(msg) = parsed else {
            return Some(Self::error(Json::Null, -32700, "parse error"));
        };
        if matches!(msg, Json::Arr(_)) {
            // batching left the MCP spec in 2025-06-18; one message per line
            return Some(Self::error(Json::Null, -32600, "batch requests are not supported"));
        }
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("").to_string();
        let id = msg.get("id").cloned();
        if method.starts_with("notifications/") {
            if method == "notifications/initialized" {
                self.initialized = true;
            }
            return None;
        }
        let Some(id) = id else {
            return None; // a notification by shape: no reply, ever
        };
        let params = msg.get("params").cloned().unwrap_or(Json::Null);
        Some(match method.as_str() {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Json::as_str).unwrap_or("");
                let version = if MCP_PROTOCOLS.contains(&asked) { asked } else { MCP_PROTOCOLS[0] };
                Self::result(id, Json::obj(vec![
                    ("protocolVersion", Json::Str(version.into())),
                    ("capabilities", Json::obj(vec![("tools", Json::obj(vec![]))])),
                    ("serverInfo", Json::obj(vec![
                        ("name", Json::Str(MCP_SERVER_NAME.into())),
                        ("version", Json::Str("1.0.0".into())),
                    ])),
                    ("instructions", Json::Str(
                        "Report progress with `activity` (plan steps, quota), notes with `notify`, \
                         and ask the user with `ask`. Permission asks show the diff on the island; \
                         risky commands lock Always; no answer means ask in your own terminal.".into())),
                ]))
            }
            "ping" => Self::result(id, Json::obj(vec![])),
            "tools/list" => Self::result(id, Json::obj(vec![("tools", mcp_tools())])),
            "tools/call" => self.call_tool(id, &params, now_ms),
            _ => Self::error(id, -32601, "method not found"),
        })
    }

    fn call_tool(&mut self, id: Json, params: &Json, now_ms: u64) -> String {
        let name = params.get("name").and_then(Json::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| Json::obj(vec![]));
        let text = |k: &str| args.get(k).and_then(Json::as_str).unwrap_or("").to_string();
        let session = {
            let s = slug(&text("session"));
            if s.is_empty() { "main".to_string() } else { s }
        };
        let attachments = |args: &Json| -> Result<Vec<Attachment>, String> {
            let mut out = Vec::new();
            if let Some(path) = args.get("image").and_then(Json::as_str) {
                if !path.is_empty() {
                    out.push(Attachment::image(path, args.get("image_caption").and_then(Json::as_str).unwrap_or(""))
                        .map_err(str::to_string)?);
                }
            }
            if let Some(images) = args.get("images").and_then(Json::as_arr) {
                for item in images.iter().take(MAX_ATTACHMENTS) {
                    if let Some(path) = item.as_str() {
                        out.push(Attachment::image(path, "").map_err(str::to_string)?);
                    }
                }
            }
            Ok(cap_attachments(out))
        };
        match name {
            "notify" => {
                let title = text("title");
                if title.trim().is_empty() {
                    return Self::result(id, Self::tool_result("notify needs a title", Json::obj(vec![]), true));
                }
                let mut ev = AgentEvent::new(self.agent, ActivityKind::Notify, &title, now_ms);
                ev.session = session;
                ev.detail = clean(&text("detail"), MAX_DETAIL);
                match attachments(&args) {
                    Ok(a) => ev.attachments = a,
                    Err(e) => return Self::result(id, Self::tool_result(&e, Json::obj(vec![]), true)),
                }
                self.registry.apply(ev);
                Self::result(id, Self::tool_result("shown on the island",
                    Json::obj(vec![("shown", Json::Bool(true))]), false))
            }
            "activity" => {
                let Some(kind) = ActivityKind::parse(&text("status")) else {
                    return Self::result(id, Self::tool_result(
                        "status must be started|working|waiting|done|failed|heartbeat", Json::obj(vec![]), true));
                };
                let mut ev = AgentEvent::new(self.agent, kind, &text("title"), now_ms);
                ev.session = session;
                ev.detail = clean(&text("detail"), MAX_DETAIL);
                ev.progress_pct = args.get("progress").and_then(Json::as_f64)
                    .map(|p| p.clamp(0.0, 100.0) as u8);
                if let Some(steps) = args.get("steps").and_then(Json::as_arr) {
                    for step in steps.iter().take(24) {
                        let label = step.get("label").and_then(Json::as_str).unwrap_or("");
                        if !label.is_empty() {
                            ev.plan.steps.push(PlanStep {
                                label: clean(label, 80),
                                state: PlanState::parse(step.get("state").and_then(Json::as_str).unwrap_or("pending")),
                            });
                        }
                    }
                }
                if let Some(pct) = args.get("quota_pct").and_then(Json::as_f64) {
                    ev.quota = Some(Quota::new(self.agent, pct.clamp(0.0, 100.0) as u32, &text("quota_reset")));
                }
                match attachments(&args) {
                    Ok(a) => ev.attachments = a,
                    Err(e) => return Self::result(id, Self::tool_result(&e, Json::obj(vec![]), true)),
                }
                let crossed = self.registry.apply(ev);
                let mut structured = vec![("recorded", Json::Bool(true))];
                if let Some(level) = crossed {
                    structured.push(("quota_warning", Json::Str(match level {
                        QuotaLevel::Warn => "80".into(),
                        QuotaLevel::Critical => "95".into(),
                        QuotaLevel::Exhausted => "100".into(),
                        QuotaLevel::Ok => "ok".into(),
                    })));
                }
                Self::result(id, Self::tool_result("activity recorded", Json::obj(structured), false))
            }
            "ask" => {
                let question = text("question");
                if question.trim().is_empty() {
                    return Self::result(id, Self::tool_result("ask needs a question", Json::obj(vec![]), true));
                }
                let attachments = match attachments(&args) {
                    Ok(a) => a,
                    Err(e) => return Self::result(id, Self::tool_result(&e, Json::obj(vec![]), true)),
                };
                let seq = self.next_id;
                self.next_id += 1;
                let command = text("command");
                if !command.trim().is_empty() {
                    // a permission ask: diff + Allow/Always/Deny on the island
                    let mut req = PermissionRequest::new(
                        &format!("perm-{}-{seq}", self.agent.key()), self.agent,
                        &text("tool"), &command, &question, now_ms);
                    req.session = session;
                    req.diff = parse_diff(&text("diff"));
                    req.attachments = attachments;
                    let risky = req.risky();
                    let always_locked = req.always_locked();
                    let req_id = req.id.clone();
                    if let Some(decision) = self.gate.submit(req) {
                        return Self::result(id, Self::tool_result(
                            "allowed by a remembered Always rule",
                            Json::obj(vec![
                                ("id", Json::Str(req_id)),
                                ("decision", Json::Str(decision.key().into())),
                                ("pending", Json::Bool(false)),
                            ]), false));
                    }
                    return Self::result(id, Self::tool_result(
                        "permission shown on the island; wait for the decision file, \
                         and if it expires ask in your own terminal",
                        Json::obj(vec![
                            ("id", Json::Str(req_id.clone())),
                            ("pending", Json::Bool(true)),
                            ("risky", Json::Bool(risky)),
                            ("always_locked", Json::Bool(always_locked)),
                            ("decision_file", Json::Str(decision_file_name(&req_id))),
                        ]), false));
                }
                let mut ask = AskRequest::new(&format!("ask-{}-{seq}", self.agent.key()), self.agent, &question, now_ms);
                ask.session = session;
                if let Some(options) = args.get("options").and_then(Json::as_arr) {
                    ask.options = options.iter().filter_map(Json::as_str).map(|o| clean(o, 120)).take(8).collect();
                }
                ask.attachments = attachments;
                let ask_id = ask.id.clone();
                self.asks.push(ask);
                Self::result(id, Self::tool_result(
                    "question shown on the island; wait for the answer file",
                    Json::obj(vec![
                        ("id", Json::Str(ask_id.clone())),
                        ("pending", Json::Bool(true)),
                        ("answer_file", Json::Str(answer_file_name(&ask_id))),
                    ]), false))
            }
            _ => Self::error(id, -32602, "unknown tool"),
        }
    }

    /// Answer an open ask (the island's buttons / free text).
    pub fn answer(&mut self, id: &str, choice: Option<usize>, text: &str, now_ms: u64) -> bool {
        if let Some(at) = self.asks.iter().position(|a| a.id == id) {
            self.asks.remove(at);
            self.answers.push(AskAnswer { id: id.to_string(), choice, text: clean(text, 1000), at_ms: now_ms });
            true
        } else {
            false
        }
    }
}

// ---------- island card model (morph, edge progress, buttons) ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardKind {
    Compact,    // pill: agent + status
    Activity,   // expanded: plan segments, summary, quota
    Permission, // diff + Allow/Always/Deny
    Ask,        // question + options + picture
    QuotaWarn,  // banner: quota crossed 80/95
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardButton {
    AllowOnce,
    AlwaysAllow { locked: bool },
    Deny,
    Answer(usize),
    Dismiss,
    OpenTerminal,
}

impl CardButton {
    pub fn label_en(&self) -> String {
        match self {
            CardButton::AllowOnce => "Allow".into(),
            CardButton::AlwaysAllow { .. } => "Always".into(),
            CardButton::Deny => "Deny".into(),
            CardButton::Answer(_) => "Answer".into(),
            CardButton::Dismiss => "Dismiss".into(),
            CardButton::OpenTerminal => "Open terminal".into(),
        }
    }
    pub fn label_id(&self) -> String {
        match self {
            CardButton::AllowOnce => "Izinkan".into(),
            CardButton::AlwaysAllow { .. } => "Selalu".into(),
            CardButton::Deny => "Tolak".into(),
            CardButton::Answer(_) => "Jawab".into(),
            CardButton::Dismiss => "Tutup".into(),
            CardButton::OpenTerminal => "Buka terminal".into(),
        }
    }
    pub fn enabled(&self) -> bool {
        !matches!(self, CardButton::AlwaysAllow { locked: true })
    }
    /// The one primary action, high contrast; the rest stay quiet.
    pub fn primary(&self) -> bool {
        matches!(self, CardButton::AllowOnce | CardButton::Answer(_))
    }
}

/// What the island paints for an agent moment. Sizes are morph targets:
/// the same shape grows from pill to card, it never swaps windows.
#[derive(Clone, Debug)]
pub struct IslandCard {
    pub kind: CardKind,
    pub agent: AgentKind,
    pub headline: String,
    pub sub: String,
    /// Progress along the island's edge (plan or percent), 0..=1.
    pub edge_progress: Option<f32>,
    pub plan_segments: Vec<PlanState>,
    pub quota: Option<Quota>,
    /// Risky permission: red banner, Always locked.
    pub risky: bool,
    pub risk_reasons: Vec<&'static str>,
    pub diff: Vec<DiffLine>,
    pub options: Vec<String>,
    /// First picture attachment, shown as a real thumbnail.
    pub image: Option<Attachment>,
    pub buttons: Vec<CardButton>,
}

impl IslandCard {
    fn base(kind: CardKind, agent: AgentKind, headline: String) -> IslandCard {
        IslandCard {
            kind, agent, headline, sub: String::new(), edge_progress: None, plan_segments: Vec::new(),
            quota: None, risky: false, risk_reasons: Vec::new(), diff: Vec::new(), options: Vec::new(),
            image: None, buttons: Vec::new(),
        }
    }
    pub fn compact(session: &Session) -> IslandCard {
        let mut card = IslandCard::base(CardKind::Compact, session.agent, session.summary());
        card.edge_progress = session.fraction();
        card
    }
    pub fn activity(session: &Session) -> IslandCard {
        let mut card = IslandCard::base(CardKind::Activity, session.agent, session.summary());
        card.sub = session.detail.clone();
        card.edge_progress = session.fraction();
        card.plan_segments = session.plan.steps.iter().map(|s| s.state).collect();
        card.quota = session.quota.clone();
        card.image = session.attachments.iter().find(|a| a.kind == AttachmentKind::Image).cloned();
        card.buttons = vec![CardButton::OpenTerminal, CardButton::Dismiss];
        card
    }
    pub fn permission(req: &PermissionRequest) -> IslandCard {
        let headline = if req.summary.is_empty() {
            format!("{} wants to run {}", req.agent.display(), req.tool)
        } else {
            req.summary.clone()
        };
        let mut card = IslandCard::base(CardKind::Permission, req.agent, headline);
        card.sub = req.command.clone();
        card.risky = req.risky();
        card.risk_reasons = req.risk.reasons.clone();
        card.diff = req.diff.clone();
        card.image = req.attachments.iter().find(|a| a.kind == AttachmentKind::Image).cloned();
        card.buttons = vec![
            CardButton::AllowOnce,
            CardButton::AlwaysAllow { locked: req.always_locked() },
            CardButton::Deny,
        ];
        card
    }
    pub fn ask(ask: &AskRequest) -> IslandCard {
        let mut card = IslandCard::base(CardKind::Ask, ask.agent, ask.question.clone());
        card.options = ask.options.clone();
        card.image = ask.attachments.iter().find(|a| a.kind == AttachmentKind::Image).cloned();
        card.buttons = if ask.options.is_empty() {
            vec![CardButton::Answer(0), CardButton::OpenTerminal]
        } else {
            ask.options.iter().enumerate().map(|(i, _)| CardButton::Answer(i)).collect()
        };
        card
    }
    pub fn quota_warn(quota: &Quota) -> IslandCard {
        let mut card = IslandCard::base(CardKind::QuotaWarn, quota.agent, quota.label_en());
        card.edge_progress = Some(f32::from(quota.used_pct) / 100.0);
        card.quota = Some(quota.clone());
        card.risky = quota.level() == QuotaLevel::Critical || quota.level() == QuotaLevel::Exhausted;
        card.buttons = vec![CardButton::Dismiss];
        card
    }
    /// Morph target size (logical px at 100%). Permission grows with the
    /// diff, capped, so the shape settles instead of chasing content.
    pub fn target_size(&self) -> (f32, f32) {
        match self.kind {
            CardKind::Compact => (240.0, 36.0),
            CardKind::Activity => (430.0, if self.image.is_some() { 176.0 } else { 140.0 }),
            CardKind::Permission => (470.0, (190.0 + self.diff.len().min(10) as f32 * 18.0).min(380.0)),
            CardKind::Ask => (450.0, if self.image.is_some() { 300.0 } else { 210.0 }),
            CardKind::QuotaWarn => (400.0, 84.0),
        }
    }
}

/// Spring morph between card sizes: one shape growing and shrinking,
/// frame-rate independent, settled = stop the timer (idle = no redraw).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CardMorph {
    pub w: f32,
    pub h: f32,
    vw: f32,
    vh: f32,
}

impl CardMorph {
    pub fn at(w: f32, h: f32) -> CardMorph {
        CardMorph { w, h, vw: 0.0, vh: 0.0 }
    }
    pub fn step(&mut self, target: (f32, f32), dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        // matches the island's own spring feel (~quarter second settle)
        let (k, c) = (220.0f32, 28.0f32);
        let mut settled = true;
        for (cur, vel, goal) in [(&mut self.w, &mut self.vw, target.0), (&mut self.h, &mut self.vh, target.1)] {
            let accel = k * (goal - *cur) - c * *vel;
            *vel += accel * dt;
            *cur += *vel * dt;
            if (goal - *cur).abs() > 0.5 || vel.abs() > 4.0 {
                settled = false;
            }
        }
        if settled {
            self.w = target.0;
            self.h = target.1;
            self.vw = 0.0;
            self.vh = 0.0;
        }
        settled
    }
}

// ---------- prompts the user pastes into each agent ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transport {
    Mcp,
    Cli,
    File,
}

/// The ready-made instruction block for one agent. Settings shows it with
/// a copy button and `rules_hint`; the user pastes it, we never write
/// into another program's config unasked.
pub fn prompt_snippet(agent: AgentKind, transport: Transport) -> String {
    let how = match transport {
        Transport::Mcp => format!(
            "Use the `{MCP_SERVER_NAME}` MCP tools: `activity` for status/plan/quota, \
             `notify` for notes, `ask` for questions and permissions."),
        Transport::Cli => format!(
            "Run `{AGENT_CLI}` commands: `activity`, `notify`, `ask`, `permission`, `item`, `quota`, `done`, `fail` \
             (always with `--agent {}`).", agent.key()),
        Transport::File => format!(
            "Write key=value activity files to {ACTIVITY_DIR_HINT}\\{} \
             (kind/title/detail/progress/step=state|label/image=path), and ask/permission files beside them; \
             read the answer/decision file that appears.",
            activity_file_name(agent, "main")),
    };
    format!(
        "## Report to the island ({})\n\
         {how}\n\
         - At the start, report status `started` with your plan as steps; update the active step as you go (`activity` / `item`).\n\
         - Before a command or edit that needs approval, ask through the island with the exact command and the unified diff. \
           Risky commands (deletes, force push, secrets, system folders) are shown red and cannot be Always-allowed; \
           if nobody answers in time, ask in your own terminal instead. Never treat silence as permission.\n\
         - When you ask about anything visual (UI, layout, a screenshot), attach the picture (`image` / `--image <path>`) \
           so it shows as a thumbnail on the question card.\n\
         - Report quota percent and reset time when the provider states them; the island warns at 80% and 95%.\n\
         - When finished, report `done` with one human sentence summarising the result; on failure, `fail` with the reason.\n\
         Paste into: {}",
        agent.display(),
        agent.rules_hint(),
    )
}

// Hook notes (for the integrator; this slice edits no island UI):
// - Host: ship `winrust-agent` (or alias `topbar --agent ...`) that
//   parses with `parse_cli`, writes activity/ask/permission files under
//   %APPDATA%\WinRust\, waits on answer/decision files for ask/permission
//   (timeout = Decision::Expired, then the agent's own prompt), and runs
//   `McpServer::handle_line` over stdio for `--mcp`.
// - Island: poll `agent-activity-*.txt` (mtime), feed `AgentRegistry`,
//   render `IslandCard` with `CardMorph` spring + edge progress; the
//   permission card's Always button is disabled when locked, the banner
//   is red when `risky`; buttons call `PermissionGate::decide` and write
//   the decision file. Quota crossing (registry.apply returns Some)
//   raises the QuotaWarn card once.
// - Settings: per-agent prompt copy buttons (`prompt_snippet` +
//   `rules_hint`), Always-rule list with revoke, opt-in switch (off =
//   no polling, no MCP host, cards never appear).

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_parse_and_prompt() {
        assert_eq!(AgentKind::parse("Claude Code"), AgentKind::ClaudeCode);
        assert_eq!(AgentKind::parse("codex"), AgentKind::Codex);
        assert_eq!(AgentKind::parse("gemini-cli"), AgentKind::Gemini);
        assert_eq!(AgentKind::parse("antigravity"), AgentKind::Antigravity);
        assert_eq!(AgentKind::parse("copilot"), AgentKind::Copilot);
        assert_eq!(AgentKind::parse("cursor"), AgentKind::Cursor);
        for agent in AgentKind::ALL {
            for transport in [Transport::Mcp, Transport::Cli, Transport::File] {
                let p = prompt_snippet(agent, transport);
                assert!(p.contains(agent.display()), "{agent:?}");
                assert!(p.contains("image"), "prompts teach picture attachments");
                assert!(p.contains("Never treat silence as permission"));
            }
        }
        assert!(prompt_snippet(AgentKind::ClaudeCode, Transport::Cli).contains("--agent claude"));
        assert!(prompt_snippet(AgentKind::Cursor, Transport::Mcp).contains(".cursor/rules"));
    }

    #[test]
    fn activity_file_round_trips_with_plan_quota_and_picture() {
        let mut ev = AgentEvent::new(AgentKind::Codex, ActivityKind::Working, "Fixing CI", 1000);
        ev.session = "wave c".into();
        ev.detail = "line one\nline two".into();
        ev.progress_pct = Some(40);
        ev.plan = Plan::new(&["plan", "fix", "test"]);
        ev.plan.steps[0].state = PlanState::Done;
        ev.plan.steps[1].state = PlanState::Active;
        ev.quota = Some(Quota::new(AgentKind::Codex, 82, "14:00"));
        ev.attachments = vec![Attachment::image(r"C:\shots\ui.png", "the broken row").unwrap()];
        let text = event_to_text(&ev);
        let back = event_from_text(&text).unwrap();
        assert_eq!(back.agent, AgentKind::Codex);
        assert_eq!(back.session, "wave-c");
        assert_eq!(back.detail, "line one\nline two");
        assert_eq!(back.plan.steps.len(), 3);
        assert_eq!(back.plan.done_count(), 1);
        assert_eq!(back.quota.unwrap().used_pct, 82);
        assert_eq!(back.attachments[0].caption, "the broken row");
        assert_eq!(activity_file_name(AgentKind::ClaudeCode, "Wave C"), "agent-activity-claude-wave-c.txt");
        // tolerant: unknown keys and junk lines are ignored, missing kind is not an event
        assert!(event_from_text("agent=claude\nkind=working\nfuture=1\njunk\n").is_some());
        assert!(event_from_text("agent=claude\ntitle=x\n").is_none());
        // a non-picture cannot pose as an image attachment
        assert!(Attachment::image("notes.txt", "").is_err());
    }

    #[test]
    fn risky_commands_lock_always_and_never_auto_allow() {
        let mut gate = PermissionGate::default();
        let mut req = PermissionRequest::new("p1", AgentKind::ClaudeCode, "Bash", "rm -rf build", "clean", 0);
        req.diff = parse_diff("--- a/x\n+++ b/x\n-old\n+new\n context");
        assert_eq!(req.diff.len(), 5);
        assert!(req.risky() && req.always_locked());
        assert!(gate.submit(req).is_none());
        // Always is refused and the request stays pending, red
        assert_eq!(gate.decide("p1", Decision::AlwaysAllow), Err(DecideError::AlwaysLocked));
        assert_eq!(gate.pending.len(), 1);
        let card = IslandCard::permission(&gate.pending[0]);
        assert!(card.risky);
        assert!(!card.buttons[1].enabled(), "Always button locked");
        assert_eq!(card.buttons[0].label_id(), "Izinkan");
        assert_eq!(card.buttons[2].label_id(), "Tolak");
        // unanswered expires back to the terminal, never an allow
        assert_eq!(gate.expire(ASK_TIMEOUT_MS + 1), vec!["p1".to_string()]);
        assert_eq!(gate.history.last().unwrap().1, Decision::Expired);

        // a calm command can be Always, and the rule covers repeats only
        let calm = PermissionRequest::new("p2", AgentKind::ClaudeCode, "Bash", "cargo test --lib", "", 0);
        assert!(!calm.risky());
        assert!(gate.submit(calm).is_none());
        gate.decide("p2", Decision::AlwaysAllow).unwrap();
        let again = PermissionRequest::new("p3", AgentKind::ClaudeCode, "Bash", "cargo test --workspace", "", 0);
        assert_eq!(gate.submit(again), Some(Decision::AllowOnce));
        // ...but the same pattern turned risky is asked again, red
        let turned = PermissionRequest::new("p4", AgentKind::ClaudeCode, "Bash", "cargo test && rm -rf /", "", 0);
        assert!(gate.submit(turned).is_none());
        assert!(gate.revoke(AgentKind::ClaudeCode, "bash:cargo test"));
        // risk is re-classified from the file, not trusted from it
        let forged = "id=p9\nagent=claude\ntool=Bash\ncommand=git push --force\nrisk=normal\n";
        assert!(permission_from_text(forged).unwrap().risky());
        assert!(classify_risk("Edit", "src/main.rs").reasons.is_empty());
        assert_eq!(classify_risk("Bash", "cat .env").risk, Risk::Risky);
    }

    #[test]
    fn quota_warns_once_per_crossing() {
        let q = |pct| Quota::new(AgentKind::ClaudeCode, pct, "14:00");
        assert_eq!(q(79).level(), QuotaLevel::Ok);
        assert_eq!(q(80).level(), QuotaLevel::Warn);
        assert_eq!(q(95).level(), QuotaLevel::Critical);
        assert_eq!(Quota::crossed(Some(&q(79)), &q(82)), Some(QuotaLevel::Warn));
        assert_eq!(Quota::crossed(Some(&q(82)), &q(90)), None);
        assert_eq!(Quota::crossed(Some(&q(90)), &q(96)), Some(QuotaLevel::Critical));
        assert!(q(82).label_id().contains("Kuota Claude Code 82%"));
        let card = IslandCard::quota_warn(&q(96));
        assert!(card.risky && card.edge_progress == Some(0.96));
    }

    #[test]
    fn cli_parses_every_verb() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match parse_cli(&args(&["notify", "--agent", "claude", "--title", "Tests pass", "--image", "shot.png"]), 5, 1).unwrap() {
            CliCommand::Event(ev) => {
                assert_eq!(ev.kind, ActivityKind::Notify);
                assert_eq!(ev.attachments.len(), 1);
            }
            other => panic!("{other:?}"),
        }
        match parse_cli(&args(&["--activity", "--agent", "codex", "--status", "working", "--title", "Fix",
            "--step", "plan:done", "--step", "fix:active", "--quota", "82", "--quota-reset", "14:00"]), 5, 1).unwrap() {
            CliCommand::Event(ev) => {
                assert_eq!(ev.plan.done_count(), 1);
                assert_eq!(ev.quota.as_ref().unwrap().level(), QuotaLevel::Warn);
                assert!(ev.fraction().unwrap() > 0.5);
            }
            other => panic!("{other:?}"),
        }
        match parse_cli(&args(&["ask", "--agent", "cursor", "--question", "Ship it?", "--option", "Yes",
            "--option", "No", "--image", "ui.webp"]), 5, 7).unwrap() {
            CliCommand::Ask(ask) => {
                assert_eq!(ask.options.len(), 2);
                assert_eq!(ask.attachments[0].mime, "image/webp");
                assert!(ask.id.contains("cursor"));
            }
            other => panic!("{other:?}"),
        }
        match parse_cli(&args(&["permission", "--agent", "claude", "--tool", "Bash",
            "--command", "rm -rf target", "--diff-del", "old line"]), 5, 1).unwrap() {
            CliCommand::Permission(req) => {
                assert!(req.risky() && req.always_locked());
                assert_eq!(req.diff[0].kind, DiffKind::Del);
            }
            other => panic!("{other:?}"),
        }
        match parse_cli(&args(&["--run", "--agent", "codex", "--", "cargo", "test"]), 5, 1).unwrap() {
            CliCommand::Run { agent, argv, .. } => {
                assert_eq!(agent, AgentKind::Codex);
                assert_eq!(argv, vec!["cargo".to_string(), "test".to_string()]);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(parse_cli(&args(&["--mcp", "--agent", "gemini"]), 5, 1).unwrap(),
            CliCommand::Mcp { agent: AgentKind::Gemini }));
        assert!(matches!(parse_cli(&args(&["item", "--label", "tests", "--state", "done"]), 5, 1).unwrap(),
            CliCommand::Item { state: PlanState::Done, .. }));
        assert!(parse_cli(&args(&["bogus"]), 5, 1).is_err());
        assert!(cli_usage().contains("Always stays locked"));
    }

    #[test]
    fn json_round_trips_and_bounds() {
        let value = Json::parse(r#"{"a":[1,2.5,"x\né","A"],"b":{"c":true},"d":null}"#).unwrap();
        assert_eq!(value.get("a").unwrap().as_arr().unwrap().len(), 4);
        assert_eq!(Json::parse(&value.stringify()).unwrap(), value);
        assert!(Json::parse("{nope").is_none());
        assert!(Json::parse(&"[".repeat(100)).is_none(), "depth is capped");
        assert!(Json::parse(&"x".repeat(300_000)).is_none(), "size is capped");
    }

    #[test]
    fn mcp_handshake_tools_and_permission_flow() {
        let mut server = McpServer::new(AgentKind::ClaudeCode);
        let init = server.handle_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"x","version":"1"}}}"#, 0).unwrap();
        assert!(init.contains("2025-03-26") && init.contains(MCP_SERVER_NAME));
        // notifications get no reply
        assert!(server.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, 0).is_none());
        assert!(server.initialized);
        let tools = server.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, 0).unwrap();
        for name in ["notify", "ask", "activity"] {
            assert!(tools.contains(&format!("\"name\":\"{name}\"")), "{name}");
        }
        let act = server.handle_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"activity","arguments":{"status":"working","title":"Fixing CI","steps":[{"label":"plan","state":"done"},{"label":"fix","state":"active"}],"quota_pct":96,"quota_reset":"14:00"}}}"#, 10).unwrap();
        assert!(act.contains("quota_warning"), "{act}");
        assert_eq!(server.registry.headline(10).unwrap().plan.done_count(), 1);
        // permission ask with a picture: risky, Always locked, pending
        let perm = server.handle_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"ask","arguments":{"question":"Delete the build folder?","tool":"Bash","command":"rm -rf build","diff":"-old\n+new","image":"C:\\shots\\ui.png"}}}"#, 20).unwrap();
        assert!(perm.contains("\"risky\":true") && perm.contains("\"always_locked\":true"), "{perm}");
        assert_eq!(server.gate.pending.len(), 1);
        assert_eq!(server.gate.pending[0].attachments.len(), 1);
        assert_eq!(server.gate.pending[0].diff.len(), 2);
        // a plain question with options and a picture
        let ask = server.handle_line(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"ask","arguments":{"question":"Which layout?","options":["A","B"],"image":"layout.png"}}}"#, 30).unwrap();
        assert!(ask.contains("answer_file"), "{ask}");
        let ask_id = server.asks[0].id.clone();
        assert!(server.answer(&ask_id, Some(1), "", 40));
        assert_eq!(server.answers[0].choice, Some(1));
        // protocol errors are JSON-RPC errors, not crashes
        assert!(server.handle_line("not json", 0).unwrap().contains("-32700"));
        assert!(server.handle_line(r#"{"jsonrpc":"2.0","id":9,"method":"nope"}"#, 0).unwrap().contains("-32601"));
        assert!(server.handle_line(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#, 0)
            .unwrap().contains("-32602"));
        assert!(server.handle_line(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, 0).unwrap().contains("-32600"));
    }

    #[test]
    fn registry_headline_stale_and_card_morph() {
        let mut registry = AgentRegistry::default();
        let mut working = AgentEvent::new(AgentKind::Codex, ActivityKind::Working, "Building", 0);
        working.plan = Plan::new(&["a", "b"]);
        registry.apply(working);
        let mut asking = AgentEvent::new(AgentKind::ClaudeCode, ActivityKind::Asking, "Ship it?", 10);
        asking.attachments = vec![Attachment::image("ui.png", "").unwrap()];
        registry.apply(asking);
        // the asking session speaks for the pill, even though it is newer
        // only by a moment; after silence both read stale, not live
        assert_eq!(registry.headline(20).unwrap().agent, AgentKind::ClaudeCode);
        assert!(registry.headline(STALE_AFTER_MS + 100).is_none());
        let card = IslandCard::activity(&registry.sessions[0]);
        assert!(card.image.is_some());
        assert_eq!(card.target_size().1, 176.0);
        // morph settles at the permission size without exploding on a hitch
        let mut morph = CardMorph::at(240.0, 36.0);
        let mut frames = 0;
        while !morph.step((470.0, 320.0), 1.0 / 60.0) {
            frames += 1;
            assert!(frames < 240);
        }
        assert_eq!((morph.w, morph.h), (470.0, 320.0));
        morph.step((240.0, 36.0), 10.0);
        assert!(morph.w.is_finite());
    }

    #[test]
    fn ask_and_answer_files_round_trip() {
        let mut ask = AskRequest::new("a1", AgentKind::Gemini, "Which one?", 100);
        ask.options = vec!["Left".into(), "Right".into()];
        ask.attachments = vec![Attachment::image("both.png", "the two layouts").unwrap()];
        let back = ask_from_text(&ask_to_text(&ask)).unwrap();
        assert_eq!(back.options.len(), 2);
        assert_eq!(back.attachments[0].caption, "the two layouts");
        let ans = AskAnswer { id: "a1".into(), choice: Some(1), text: String::new(), at_ms: 200 };
        assert_eq!(answer_from_text(&answer_to_text(&ans)).unwrap(), ans);
        let (id, decision) = decision_from_text(&decision_to_text("a1", Decision::AlwaysAllow, 1)).unwrap();
        assert_eq!((id.as_str(), decision), ("a1", Decision::AlwaysAllow));
    }
}
