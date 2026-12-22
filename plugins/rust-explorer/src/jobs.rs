//! Background file jobs, faster than the shell's: copying (several files at once on SSDs, unbuffered I/O for big files),
//! ZIP packing (files compressed on all cores, by our own deflate) and unpacking ZIP / 7z. Progress shows in the status line (`status_text`),
//! the end comes to the window as WM_JOB. Jobs run one at a time (the disk is the bottleneck, parallel jobs only
//! thrash it); later jobs wait in a queue where each can be paused, resumed or cancelled on its own (Fase 6).
//! The running (or first waiting) job is also published for the topbar's Dynamic Island
//! (`%APPDATA%\WinRust\island-filejob.txt`, one `kind|title|pct|until_unix_ms` line, pct empty while
//! the percent is not known yet), written only when it changes or its deadline nears.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed},
    },
    time::Instant,
};
use winrust_common::{t, tf};
use super::undo::UndoAction;

/// What a job does, as the Dynamic Island names it. Delete covers the bin jobs too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    Copy,
    Move,
    Delete,
    Pack,
    Extract,
}

impl JobKind {
    fn tag(self) -> &'static str {
        match self {
            JobKind::Copy => "copy",
            JobKind::Move => "move",
            JobKind::Delete => "delete",
            JobKind::Pack => "pack",
            JobKind::Extract => "extract",
        }
    }
}

pub struct Progress {
    pub id: u64,
    pub kind: JobKind,
    pub what: String, // "Copying", "Packing x.zip"...
    pub current: Mutex<String>, // the file being worked on now
    pub files: Arc<AtomicU64>,
    pub total_files: Arc<AtomicU64>,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    cancel: Arc<AtomicBool>, // the dialog's Cancel button / Esc: every job stops at its next step
    pause: Arc<AtomicBool>, // the dialog's Pause button: workers wait at the next step
    started: Instant,
    paused_at_ms: AtomicU64, // when the pause began (milliseconds since `started`; 0 = running)
    paused_total_ms: AtomicU64, // all completed pauses, so speed and ETA ignore paused time
}

impl Progress {
    fn new(id: u64, kind: JobKind, what: String) -> Arc<Progress> {
        Arc::new(Progress {
            id, kind, what, current: Mutex::new(String::new()),
            files: Arc::new(0.into()), total_files: Arc::new(0.into()),
            bytes: 0.into(), total_bytes: 0.into(),
            cancel: Arc::new(AtomicBool::new(false)), pause: Arc::new(AtomicBool::new(false)),
            started: Instant::now(), paused_at_ms: 0.into(), paused_total_ms: 0.into(),
        })
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    fn is_paused(&self) -> bool {
        self.pause.load(Relaxed)
    }

    /// Blocks while the job is paused; false when it was cancelled. Workers call this at every step, and file
    /// callbacks call it to hold a copy in place.
    pub(super) fn wait(&self) -> bool {
        loop {
            if self.cancelled() { return false; }
            if !self.pause.load(Relaxed) { return true; }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }

    fn set_current(&self, p: &Path) {
        if let Ok(mut s) = self.current.lock() {
            *s = p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        }
    }

    /// Time the job was actually running (pauses excluded), in seconds.
    fn active_secs(&self) -> f64 {
        let elapsed = self.started.elapsed().as_millis() as u64;
        let running_pause = if self.pause.load(Relaxed) { elapsed.saturating_sub(self.paused_at_ms.load(Relaxed)) } else { 0 };
        let active = elapsed.saturating_sub(self.paused_total_ms.load(Relaxed)).saturating_sub(running_pause);
        active as f64 / 1000.0
    }
}

static JOB: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A job waiting its turn. Paused jobs keep their place and are passed by later ones.
struct Queued {
    id: u64,
    h: isize,
    kind: JobKind,
    what: String,
    paused: bool,
    f: Box<dyn FnOnce(&Progress) -> Result<JobProduct, JobError> + Send>,
}
static QUEUE: Mutex<std::collections::VecDeque<Queued>> = Mutex::new(std::collections::VecDeque::new());

/// One job as the progress dialog lists it: the running one first, then the queue.
#[derive(Clone)]
pub struct JobInfo {
    pub id: u64,
    pub what: String,
    pub paused: bool,
    pub running: bool,
}

pub fn job_list() -> Vec<JobInfo> {
    let mut out = Vec::new();
    if let Some(p) = JOB.lock().unwrap().as_ref() {
        out.push(JobInfo { id: p.id, what: p.what.clone(), paused: p.is_paused(), running: true });
    }
    out.extend(QUEUE.lock().unwrap().iter().map(|q| JobInfo { id: q.id, what: q.what.clone(), paused: q.paused, running: false }));
    out
}
static LAST_CANCELLED: AtomicBool = AtomicBool::new(false); // the last finished job was cancelled: the dialog says so

/// The status line text while a job runs.
pub fn status_text() -> Option<String> {
    let Some(p) = JOB.lock().unwrap().clone() else {
        // nothing running: a queue held by paused jobs still says so, instead of looking idle
        let q = QUEUE.lock().unwrap();
        let first = q.front()?;
        return Some(tf!("{} — пауза (в очереди: {})", "{} — paused ({} in queue)", ja: "{} — 一時停止中 (キューに {})", pt: "{} — pausado ({} na fila)", zh: "{} — 已暂停（队列中 {} 个）", es: "{} — en pausa ({} en cola)", de: "{} — angehalten ({} in der Warteschlange)", fr: "{} — en pause ({} en file)", tr: "{} — duraklatıldı (kuyrukta {})", tw: "{} — 已暫停（佇列中 {} 個）", first.what, q.len()));
    };
    let (b, tb, f, tf) = (p.bytes.load(Relaxed), p.total_bytes.load(Relaxed), p.files.load(Relaxed), p.total_files.load(Relaxed));
    let secs = p.active_secs().max(0.1);
    let mut s = p.what.clone();
    if tf > 0 {
        let count = tf!("файлов: {} из {}", "{} of {} files", ja: "{} 個中 {}", pt: "{} de {} arquivos", zh: "第 {} 个文件，共 {} 个", es: "{} de {} archivos", de: "{} von {} Dateien", fr: "{} sur {} fichiers", tr: "{} / {} dosya", tw: "第 {} 個檔案，共 {} 個", f, tf);
        s += &format!("  \u{00B7}  {count}");
    }
    if tb > 0 {
        s += &format!("  \u{00B7}  {}", tf!("{} из {} ({}%)  \u{00B7}  {}/с", "{} of {} ({}%)  \u{00B7}  {}/s", ja: "{}/{} ({}%)  \u{00B7}  {}/秒", pt: "{} de {} ({}%)  \u{00B7}  {}/s", zh: "{} / {}（{}%）  \u{00B7}  {}/秒", es: "{} de {} ({}%)  \u{00B7}  {}/s", de: "{} von {} ({}%)  ·  {}/s", fr: "{} sur {} ({} %)  ·  {}/s", tr: "{} / {} (%{})  ·  {}/sn", tw: "{} / {}（{}%）  \u{00B7}  {}/秒", super::size_text(b), super::size_text(tb), b * 100 / tb.max(1), super::size_text((b as f64 / secs) as u64)));
    }
    if p.is_paused() {
        s += &format!("  \u{00B7}  {}", t!("пауза", "Paused", ja: "一時停止中", pt: "Pausado", zh: "已暂停", es: "En pausa", de: "Angehalten", fr: "En pause", tr: "Duraklatıldı", tw: "已暫停"));
    }
    let queued = QUEUE.lock().unwrap().len();
    if queued > 0 {
        s += &format!("  \u{00B7}  {}", tf!("в очереди: {}", "{} in queue", ja: "キューに {}", pt: "{} na fila", zh: "队列中 {} 个", es: "{} en cola", de: "{} in der Warteschlange", fr: "{} en file", tr: "kuyrukta {}", tw: "佇列中 {} 個", queued));
    }
    Some(s + "\u{2026}")
}

/// A job is running or waiting: callers that must not race file work check this.
pub fn busy() -> bool {
    RUNNING.load(Relaxed) || !QUEUE.lock().unwrap().is_empty()
}

/// What the progress dialog shows: operation, current file, counts, speed and remaining time.
#[derive(Clone)]
pub struct Snapshot {
    pub what: String,
    pub current: String,
    pub files: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub pct: u32,
    pub paused: bool,
    pub speed: u64, // bytes per second
    pub eta: Option<u64>, // seconds
    pub queue: Vec<JobInfo>, // running first, then waiting (each pausable on its own)
}

/// A snapshot of the running job for the progress dialog; None only when nothing runs or waits.
pub fn progress() -> Option<Snapshot> {
    let queue = job_list();
    let j = JOB.lock().unwrap();
    let Some(p) = j.as_ref() else {
        // only paused jobs waiting: the dialog stays up so they can be resumed or cancelled
        let first = queue.first()?;
        return Some(Snapshot {
            what: first.what.clone(), current: String::new(), files: 0, total_files: 0, bytes: 0, total_bytes: 0,
            pct: 0, paused: true, speed: 0, eta: None, queue,
        });
    };
    let (b, tb) = (p.bytes.load(Relaxed), p.total_bytes.load(Relaxed));
    let (f, tf) = (p.files.load(Relaxed), p.total_files.load(Relaxed));
    let pct = if tb > 0 { (b * 100 / tb) as u32 } else if tf > 0 { (f * 100 / tf) as u32 } else { 0 };
    let active = p.active_secs();
    let (mut speed, mut eta) = (0u64, None);
    if active >= 0.15 {
        if tb > 0 {
            speed = (b as f64 / active) as u64;
            if speed > 0 { eta = Some(((tb.saturating_sub(b) as f64 / speed as f64).ceil() as u64).min(359_999)); }
        } else if tf > 0 && f > 0 {
            let rate = f as f64 / active;
            if rate > 0.0 { eta = Some(((tf.saturating_sub(f) as f64 / rate).ceil() as u64).min(359_999)); }
        }
    }
    Some(Snapshot {
        what: p.what.clone(),
        current: p.current.lock().ok().map(|s| s.clone()).unwrap_or_default(),
        files: f, total_files: tf, bytes: b, total_bytes: tb,
        pct: pct.min(100), paused: p.is_paused(), speed, eta, queue,
    })
}

/// A job title as one field of the island activity line: no separators, no newlines, bounded.
fn island_name(name: &str) -> String {
    name.chars().map(|c| if matches!(c, '|' | '\r' | '\n') { ' ' } else { c }).take(160).collect::<String>().trim().to_string()
}

/// The island line for one job: `kind|title|pct|until_unix_ms`, the title naming the work and the
/// file it is on, a pause and the queue behind it; pct empty while no percent is known yet (the
/// island shows its loading segment then). Pure apart from the texts.
fn island_line(kind: JobKind, what: &str, current: &str, pct: Option<u32>, paused: bool, queued: usize, until_unix_ms: u64) -> String {
    let mut title = what.to_string();
    if !current.is_empty() && !what.contains(current) {
        title += &format!(" \u{00B7} {current}");
    }
    if paused {
        title += &format!(" \u{00B7} {}", t!("пауза", "Paused", ja: "一時停止中", pt: "Pausado", zh: "已暂停", cs: "Pozastaveno", es: "En pausa", de: "Angehalten", fr: "En pause", tr: "Duraklatıldı", tw: "已暫停", ko: "일시 중지됨"));
    }
    if queued > 0 {
        title += &format!(" \u{00B7} {}", tf!("в очереди: {}", "{} in queue", ja: "キューに {}", pt: "{} na fila", zh: "队列中 {} 个", cs: "{} ve frontě", es: "{} en cola", de: "{} in der Warteschlange", fr: "{} en file", tr: "kuyrukta {}", tw: "佇列中 {} 個", ko: "대기 중 {}개", queued));
    }
    let pct = pct.map_or_else(String::new, |p| p.min(100).to_string());
    format!("{}|{}|{pct}|{until_unix_ms}", kind.tag(), island_name(&title))
}

/// Publishes the running job (else the first waiting one) for the Dynamic Island, or the empty line
/// when nothing runs or waits. The ticker (and the progress dialog, for a paused queue with no
/// ticker) calls this a few times a second, so the
/// file is written only when the line itself changed (kind, title or percent) — plus a renewal
/// shortly before its 15 s deadline, so a paused job does not expire off the island.
pub(super) fn publish_island() {
    static LAST: Mutex<Option<(String, u64)>> = Mutex::new(None); // (signature without the deadline, deadline)
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let queued = QUEUE.lock().unwrap().len();
    let line = if let Some(p) = JOB.lock().unwrap().as_ref() {
        let (b, tb, f, tf) = (p.bytes.load(Relaxed), p.total_bytes.load(Relaxed), p.files.load(Relaxed), p.total_files.load(Relaxed));
        // no total yet (still walking the tree, unpacking a 7z): the percent is honestly unknown
        let pct = if tb > 0 { Some((b * 100 / tb).min(100) as u32) } else if tf > 0 && f > 0 { Some((f * 100 / tf).min(100) as u32) } else { None };
        let current = p.current.lock().ok().map(|s| s.clone()).unwrap_or_default();
        island_line(p.kind, &p.what, &current, pct, p.is_paused(), queued, now + 15_000)
    } else if let Some(q) = QUEUE.lock().unwrap().front() {
        island_line(q.kind, &q.what, "", None, q.paused, queued - 1, now + 15_000)
    } else {
        String::new()
    };
    let sig = line.rsplit_once('|').map_or_else(String::new, |(s, _)| s.to_string());
    {
        let mut last = LAST.lock().unwrap();
        if let Some((old_sig, until)) = last.as_ref() {
            if *old_sig == sig && (sig.is_empty() || now + 5_000 < *until) {
                return; // unchanged and nowhere near expiring: no write
            }
        }
        *last = Some((sig, now + 15_000));
    }
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join("WinRust");
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join("island-filejob.txt"), line);
    }
}

/// Asks the running job to stop (copy/move, delete, pack, unpack). Half-made files or archives are cleaned up.
/// With nothing running, the first waiting job is dropped from the queue instead.
pub fn cancel() {
    if let Some(p) = JOB.lock().unwrap().as_ref() {
        p.cancel.store(true, Relaxed);
        return;
    }
    if QUEUE.lock().unwrap().pop_front().is_some() {
        LAST_CANCELLED.store(true, Relaxed);
    }
    publish_island();
}

/// Cancels one job by id: the running one stops at its next step, a waiting one leaves the queue.
pub fn cancel_job(id: u64) {
    if let Some(p) = JOB.lock().unwrap().as_ref().filter(|p| p.id == id) {
        p.cancel.store(true, Relaxed);
        return;
    }
    let before = QUEUE.lock().unwrap().len();
    QUEUE.lock().unwrap().retain(|q| q.id != id);
    if QUEUE.lock().unwrap().len() != before {
        LAST_CANCELLED.store(true, Relaxed);
    }
    publish_island();
}

/// Whether the last finished job stopped because it was cancelled.
pub fn last_cancelled() -> bool {
    LAST_CANCELLED.load(Relaxed)
}

/// Pauses or resumes one job by id. A waiting job that is resumed starts at once when
/// nothing is running; a paused waiting job is passed by the jobs behind it.
pub fn set_job_paused(id: u64, on: bool) {
    {
        let j = JOB.lock().unwrap();
        if let Some(p) = j.as_ref().filter(|p| p.id == id) {
            let was = p.pause.swap(on, Relaxed);
            let elapsed = p.started.elapsed().as_millis() as u64;
            if on && !was {
                p.paused_at_ms.store(elapsed, Relaxed);
            } else if !on && was {
                let at = p.paused_at_ms.load(Relaxed);
                p.paused_total_ms.fetch_add(elapsed.saturating_sub(at), Relaxed);
                p.paused_at_ms.store(0, Relaxed);
            }
            drop(j); // publish_island takes the job lock itself
            publish_island();
            return;
        }
    }
    if let Some(q) = QUEUE.lock().unwrap().iter_mut().find(|q| q.id == id) {
        q.paused = on;
    }
    if !on {
        pump();
    }
    publish_island();
}

/// Flips pause on one job and returns its new state.
pub fn toggle_job_pause(id: u64) -> bool {
    let on = !job_list().iter().find(|j| j.id == id).is_some_and(|j| j.paused);
    set_job_paused(id, on);
    on
}

/// Pauses or resumes the running job (or the first waiting one, when only paused jobs wait).
pub fn set_paused(on: bool) {
    if let Some(first) = job_list().first() {
        set_job_paused(first.id, on);
    }
}

/// Flips pause on the running job and returns the new state.
pub fn toggle_pause() -> bool {
    let on = !job_list().first().is_some_and(|j| j.paused);
    set_paused(on);
    on
}

/// Resumes everything (the process is closing: queued work must not be stranded paused).
pub fn resume_all() {
    for q in QUEUE.lock().unwrap().iter_mut() {
        q.paused = false;
    }
    let running = JOB.lock().unwrap().as_ref().map(|p| p.id);
    if let Some(id) = running {
        set_job_paused(id, false);
    }
    pump();
}

/// What a job posts back to the window as WM_JOB: the error (if any), an undo record for a finished file
/// operation, and whether a failed job already changed the disk (so older undo entries must be blocked).
pub(crate) struct JobDone { pub err: Option<String>, pub undo: Option<UndoAction>, pub invalidate_undo: bool }

pub(super) enum JobProduct { Undo(UndoAction), Invalidate, None }

struct JobError { message: String, invalidate_undo: bool }

impl From<String> for JobError {
    fn from(message: String) -> Self { Self { message, invalidate_undo: false } }
}

/// Queues `f` as a job and starts it at once when nothing else runs. Its error and undo
/// record are posted to `h` as WM_JOB (wp = Box<JobDone>) when it finishes. Always accepted:
/// a second copy/delete/pack waits in the queue instead of being refused or racing the disk.
fn spawn(h: isize, kind: JobKind, what: String, f: impl FnOnce(&Progress) -> Result<JobProduct, JobError> + Send + 'static) -> bool {
    let id = NEXT_ID.fetch_add(1, Relaxed);
    QUEUE.lock().unwrap().push_back(Queued { id, h, kind, what: what.clone(), paused: false, f: Box::new(f) });
    unsafe { super::progress::show(&what); } // the progress dialog reads the queue on its own timer
    publish_island();
    pump();
    true
}

/// Starts the first waiting job that is not paused, when none is running.
fn pump() {
    if RUNNING.swap(true, Relaxed) {
        return;
    }
    let next = {
        let mut q = QUEUE.lock().unwrap();
        let paused: Vec<bool> = q.iter().map(|j| j.paused).collect();
        super::fase6::next_runnable(&paused).and_then(|i| q.remove(i))
    };
    let Some(job) = next else {
        RUNNING.store(false, Relaxed);
        // a job queued between the swap and here saw RUNNING set and did not pump: look again
        if QUEUE.lock().unwrap().iter().any(|j| !j.paused) {
            pump();
        }
        return;
    };
    start(job);
}

fn start(job: Queued) {
    let Queued { id, h, kind, what, f, .. } = job;
    let p = Progress::new(id, kind, what);
    LAST_CANCELLED.store(false, Relaxed);
    *JOB.lock().unwrap() = Some(p.clone());
    let ticker = std::thread::spawn({
        let p = p.clone();
        move || {
            // repaint the status line a few times a second while this job runs
            while JOB.lock().unwrap().as_ref().is_some_and(|j| j.id == p.id) {
                unsafe { super::ui::status_dirty(h as _) };
                publish_island(); // throttled inside: a write only on change or a nearing deadline
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            drop(p);
        }
    });
    std::thread::spawn(move || {
        let r = f(&p);
        LAST_CANCELLED.store(p.cancelled(), Relaxed);
        *JOB.lock().unwrap() = None;
        publish_island(); // the island lets go of this job before the next one starts
        RUNNING.store(false, Relaxed);
        let _ = ticker.join();
        let (err, undo, invalidate_undo) = match r {
            Ok(JobProduct::Undo(undo)) => (None, Some(undo), false),
            Ok(JobProduct::Invalidate) => (None, None, true),
            Ok(JobProduct::None) => (None, None, false),
            Err(e) => (Some(e.message), None, e.invalidate_undo),
        };
        let msg = Box::new(JobDone { err, undo, invalidate_undo });
        let raw = Box::into_raw(msg);
        unsafe {
            if windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, super::WM_JOB, raw as usize, 0) == 0 {
                drop(Box::from_raw(raw)); // the window is gone: reclaim the payload instead of leaking it
            }
        }
        pump(); // the next waiting job starts without waiting for the window to ask
    });
}

// ---------- walking ----------

/// A file or folder to create: (source, path relative to the destination, size; None = folder).
type Entry = (PathBuf, PathBuf, Option<u64>);

fn is_folder_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| std::os::windows::fs::FileTypeExt::is_symlink_dir(&m.file_type()))
}

/// The first junction or folder link directly inside `dir` (walk skips them: following could loop or copy a whole drive).
fn folder_link_in(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| is_folder_link(p))
}

/// Everything under `src`, folders before their contents. Links and junctions to folders are not followed (no loops).
fn walk(src: &Path, rel: PathBuf, out: &mut Vec<Entry>) -> std::io::Result<()> {
    walk_in(src, rel, out, None)
}

/// Like `walk`, but stops early (returning no error) as soon as `stop` is set, so cancelling a huge tree is quick.
fn walk_in(src: &Path, rel: PathBuf, out: &mut Vec<Entry>, stop: Option<&AtomicBool>) -> std::io::Result<()> {
    if stop.is_some_and(|s| s.load(Relaxed)) {
        return Ok(());
    }
    let md = fs::symlink_metadata(src)?;
    if md.is_dir() {
        out.push((src.to_path_buf(), rel.clone(), None));
        for e in fs::read_dir(src)? {
            let e = e?;
            if stop.is_some_and(|s| s.load(Relaxed)) {
                break;
            }
            walk_in(&e.path(), rel.join(e.file_name()), out, stop)?;
        }
    } else if md.file_type().is_symlink() && fs::metadata(src).is_ok_and(|m| m.is_dir()) {
        // a directory link: skipped on purpose
    } else {
        out.push((src.to_path_buf(), rel, Some(fs::metadata(src).map_or(md.len(), |m| m.len()))));
    }
    Ok(())
}

/// `name`, or "name (2).ext", "name (3).ext"... the first that does not exist in `dir`.
pub fn free_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (1..).map(|n| dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") })).find(|p| fs::symlink_metadata(p).is_err()).unwrap()
}

/// Plain paths on a drive (not shell items like a phone or a library), and the destination not inside a source.
pub fn can_fast_copy(from: &[PathBuf], to: &Path) -> bool {
    to.is_dir() && to.has_root() && !from.is_empty() && from.iter().all(|p| p.has_root() && fs::symlink_metadata(p).is_ok() && !to.starts_with(p))
}

/// `p` is the very item sitting at `dst` (same folder, maybe spelled differently: clipboard and address bar can differ).
fn is_itself(p: &Path, dst: &Path) -> bool {
    fs::canonicalize(p).ok().zip(fs::canonicalize(dst).ok()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Some source's name is already taken in `to` by another item. Copying a file into the folder it sits in is no clash:
/// our copier gives the new file " (2)" (Explorer's " - Copy"), while the shell refuses with "source and destination names
/// are the same". A file from elsewhere with a taken name still goes to the shell, which asks what to do (#433).
pub fn clashes(from: &[PathBuf], to: &Path) -> bool {
    from.iter().any(|p| {
        let Some(name) = p.file_name() else { return false };
        let dst = to.join(name);
        fs::symlink_metadata(&dst).is_ok() && !is_itself(p, &dst)
    })
}

/// The destination accepts new files without elevation (otherwise the shell copy asks for it).
pub fn writable(dir: &Path) -> bool {
    let t = dir.join(format!(".winrust-{}.tmp", std::process::id()));
    let ok = fs::File::create(&t).is_ok();
    let _ = fs::remove_file(&t);
    ok
}

/// Same volume: a move is a rename there, the shell does that instantly.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    root(a).is_some() && root(a) == root(b)
}

// ---------- copying ----------

static SEEK_CACHE: [AtomicU8; 26] = [const { AtomicU8::new(0) }; 26]; // 0 unknown, 1 SSD, 2 spinning HDD

fn drive_slot(p: &Path) -> Option<usize> {
    use std::path::{Component, Prefix};
    let b = match p.components().next()? {
        Component::Prefix(pre) => match pre.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => b,
            _ => return None,
        },
        _ => return None,
    };
    let u = b.to_ascii_uppercase();
    u.is_ascii_uppercase().then(|| (u - b'A') as usize)
}

/// Drops cached seek-penalty results (e.g. when drives arrive or leave).
pub(crate) fn clear_seek_cache() {
    for c in &SEEK_CACHE {
        c.store(0, Relaxed);
    }
}

/// Whether the volume of `p` is a spinning disk (seeking costs time: avoid parallel I/O and background tree walks).
pub(crate) fn seek_penalty(p: &Path) -> bool {
    use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::{IO::DeviceIoControl, Ioctl::*}};
    let Some(slot) = drive_slot(p) else { return false };
    match SEEK_CACHE[slot].load(Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    let letter = (b'A' + slot as u8) as char;
    let dev: Vec<u16> = format!(r"\\.\{letter}:").encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut d: DEVICE_SEEK_PENALTY_DESCRIPTOR = std::mem::zeroed();
        let mut n = 0u32;
        let ok = DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, &q as *const _ as _, size_of::<STORAGE_PROPERTY_QUERY>() as u32, &mut d as *mut _ as _, size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32, &mut n, std::ptr::null_mut()) != 0;
        CloseHandle(h);
        if ok {
            SEEK_CACHE[slot].store(if d.IncursSeekPenalty { 2 } else { 1 }, Relaxed);
            d.IncursSeekPenalty
        } else {
            false
        }
    }
}

const BIG: u64 = 256 << 20;

/// How many files copy at once: one on a spinning or removable disk (parallel streams there thrash the
/// device and starve the rest of the system, #1109/#1015), a few on an SSD. Pure, so it is testable.
fn copy_threads(slow_src: bool, slow_dst: bool, parallelism: usize) -> usize {
    if slow_src || slow_dst { 1 } else { parallelism.clamp(2, 4) }
}

/// A removable volume (SD card, USB stick): seek-penalty probing often fails on these and reported them as
/// SSDs, so they got the full parallel treatment. Treat them as slow regardless.
fn removable(p: &Path) -> bool {
    let Some(slot) = drive_slot(p) else { return false };
    let root: Vec<u16> = format!("{}:\\", (b'A' + slot as u8) as char).encode_utf16().chain([0]).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) == 2 } // DRIVE_REMOVABLE
}

fn slow_volume(p: &Path) -> bool {
    seek_penalty(p) || removable(p)
}

/// Copy workers run in background mode: low CPU, I/O and memory priority, so a big copy stops making the
/// whole system lag (#1109) while still using idle bandwidth at full speed.
fn background_priority(on: bool) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
    unsafe { SetThreadPriority(GetCurrentThread(), if on { THREAD_MODE_BACKGROUND_BEGIN } else { THREAD_MODE_BACKGROUND_END }); }
}

/// FAT32 cannot hold a file of 4 GiB or more: a move onto an SD card used to die halfway through the copy
/// (#1015). Checked before anything is written, so the error names the real cause and the source stays put.
fn fat32_too_big(fs_name: &str, size: u64) -> bool {
    fs_name.eq_ignore_ascii_case("FAT32") && size >= 4 * 1024 * 1024 * 1024
}

fn volume_fs_name(p: &Path) -> String {
    let Some(slot) = drive_slot(p) else { return String::new() };
    let root: Vec<u16> = format!("{}:\\", (b'A' + slot as u8) as char).encode_utf16().chain([0]).collect();
    let mut fs = [0u16; 32];
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), fs.len() as u32) } != 0;
    if ok { String::from_utf16_lossy(&fs).trim_end_matches('\0').to_string() } else { String::new() }
}

/// An unbuffered copy that failed for a reason other than cancel gets one buffered retry: some volumes and
/// removable media refuse COPY_FILE_NO_BUFFERING outright, and the move used to abort there (#1015).
fn retry_buffered(size: u64, cancelled: bool) -> bool {
    size >= BIG && !cancelled
}

/// CopyFileExW; big files without the cache (faster for them, and they do not push everything else out of memory).
fn copy_file(src: &Path, dst: &Path, size: u64, p: &Progress) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, CopyFileExW};
    unsafe extern "system" fn cb(_total: i64, done: i64, _st: i64, _sd: i64, _id: u32, _r: u32, _s: *mut core::ffi::c_void, _d: *mut core::ffi::c_void, data: *const core::ffi::c_void) -> u32 {
        let (prog, last) = unsafe { &mut *(data as *mut (&Progress, u64)) };
        prog.bytes.fetch_add(done as u64 - *last, Relaxed);
        *last = done as u64;
        // PROGRESS_CANCEL (1) or PROGRESS_CONTINUE (0); while paused the callback holds the copy in place
        if !prog.wait() { 1 } else { 0 }
    }
    let w = |p: &Path| -> Vec<u16> { std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect() };
    let mut state: (&Progress, u64) = (p, 0);
    let run = |state: &mut (&Progress, u64), unbuffered: bool| {
        let flags = COPY_FILE_FAIL_IF_EXISTS | if unbuffered { COPY_FILE_NO_BUFFERING } else { 0 };
        (unsafe { CopyFileExW(w(src).as_ptr(), w(dst).as_ptr(), Some(cb), state as *mut _ as _, std::ptr::null_mut(), flags) }) != 0
    };
    let mut ok = run(&mut state, size >= BIG);
    if !ok && retry_buffered(size, p.cancelled()) {
        // the partial destination would block the retry (FAIL_IF_EXISTS) and its bytes were already counted
        let _ = fs::remove_file(dst);
        p.bytes.fetch_sub(state.1, Relaxed);
        state.1 = 0;
        ok = run(&mut state, false);
    }
    p.bytes.fetch_add(size.saturating_sub(state.1), Relaxed); // empty files and anything the callback did not report
    if ok { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Copies `from` into `to` (names that exist there get " (2)"); `then_delete` = a move across drives: the sources go away
/// only when every file arrived.
pub fn copy(h: isize, from: Vec<PathBuf>, to: PathBuf, then_delete: bool) -> bool {
    let what = if then_delete { t!("Перемещение", "Moving", ja: "移動中", pt: "Movendo", zh: "正在移动", cs: "Přesouvání", es: "Moviendo", de: "Verschieben", fr: "Déplacement", tr: "Taşınıyor", tw: "正在移動", ko: "이동 중") } else { t!("Копирование", "Copying", ja: "コピー中", pt: "Copiando", zh: "正在复制", cs: "Kopírování", es: "Copiando", de: "Kopieren", fr: "Copie", tr: "Kopyalanıyor", tw: "正在複製", ko: "복사 중") }.to_string();
    spawn(h, if then_delete { JobKind::Move } else { JobKind::Copy }, what, move |p| {
        let pairs = match copy_now(&from, &to, then_delete, p).map_err(|(message, invalidate_undo)| JobError { message, invalidate_undo })? {
            Copied::Done(pairs) => pairs,
            Copied::Cancelled => return Ok(JobProduct::Invalidate), // the destination was rolled back, the list just refreshes
            Copied::PartiallyMoved(moved) => return Ok(JobProduct::Undo(UndoAction::Move(moved))), // the items already moved stay undoable
        };
        Ok(JobProduct::Undo(if then_delete { UndoAction::Move(pairs) } else { UndoAction::Copy(pairs) }))
    })
}

/// Outcome of a copy that did not fail: finished, cancelled and rolled back (the destination is as it was), or a
/// multi-item move cancelled during its final delete phase.
#[derive(Debug)]
enum Copied {
    Done(Vec<(PathBuf, PathBuf)>),
    Cancelled,
    /// A move cancelled after the copy finished: `moved` items were already removed from the source and stay at the
    /// destination; every other item is still at its source and its destination copy was removed again.
    PartiallyMoved(Vec<(PathBuf, PathBuf)>),
}

/// Removes whatever a cancelled copy already made at the destination tops.
fn rollback_tops(tops: &[(PathBuf, PathBuf)]) {
    for (_, dst) in tops {
        if let Ok(m) = fs::symlink_metadata(dst) {
            let _ = if m.is_dir() { fs::remove_dir_all(dst) } else { fs::remove_file(dst) };
        }
    }
}

/// Removes the sources of a cross-volume move whose copy phase finished, one top-level item at a time.
/// Cancel (and Pause) are checked before each top-level item, so a move with several items stops at the next item
/// boundary; a single item's `remove_dir_all` still runs to completion because Windows gives no portable way to stop
/// it halfway. On cancel the items already removed from the source stay moved at the destination (and are returned
/// as undoable), while the remaining items stay at their source and the copies made for them at the destination are
/// removed again, so nothing stays duplicated.
fn finish_move(tops: &[(PathBuf, PathBuf)], p: &Progress) -> Result<Copied, String> {
    finish_move_with(tops, p, || p.wait())
}

fn finish_move_with(tops: &[(PathBuf, PathBuf)], p: &Progress, mut wait: impl FnMut() -> bool) -> Result<Copied, String> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (i, (src, dst)) in tops.iter().enumerate() {
        if !wait() {
            rollback_tops(&tops[i..]);
            return Ok(if moved.is_empty() { Copied::Cancelled } else { Copied::PartiallyMoved(moved) });
        }
        p.set_current(src);
        let r = if fs::symlink_metadata(src).is_ok_and(|m| m.is_dir()) { fs::remove_dir_all(src) } else { fs::remove_file(src) };
        r.map_err(|e| tf!("Скопировано, но не удалось удалить {}: {}", "Copied, but {} could not be removed: {}", ja: "コピーしましたが、{} を削除できませんでした: {}", pt: "Copiado, mas não foi possível remover {}: {}", zh: "已复制，但无法删除 {}：{}", es: "Copiado, pero no se pudo eliminar {}: {}", de: "Kopiert, aber {} konnte nicht entfernt werden: {}", fr: "Copié, mais impossible de supprimer {} : {}", tr: "Kopyalandı, ancak {} kaldırılamadı: {}", tw: "已複製，但無法刪除 {}：{}", src.display(), e))?;
        moved.push((src.clone(), dst.clone()));
    }
    Ok(Copied::Done(moved))
}

fn copy_now(from: &[PathBuf], to: &Path, then_delete: bool, p: &Progress) -> Result<Copied, (String, bool)> {
    let mutated = AtomicBool::new(false);
    let result = (|| -> Result<Copied, String> {
    let mut entries = vec![];
    let mut tops = Vec::new();
    for src in from {
        if !p.wait() { return Ok(Copied::Cancelled); }
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy().into_owned();
        let top = free_name(to, &name, src.is_dir());
        tops.push((src.clone(), top.clone()));
        walk_in(src, PathBuf::from(top.file_name().unwrap()), &mut entries, Some(&p.cancel)).map_err(|e| format!("{}: {e}", src.display()))?;
        if !p.wait() { return Ok(Copied::Cancelled); }
    }
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    let dst_fs = volume_fs_name(to);
    if let Some(e) = entries.iter().find(|e| e.2.is_some_and(|size| fat32_too_big(&dst_fs, size))) {
        return Err(tf!("{} больше 4 ГБ: на FAT32 такой файл не помещается.", "{} is over 4 GB: it does not fit on a FAT32 volume.", ja: "{} は 4 GB を超えています。FAT32 ボリュームには入りません。", pt: "{} tem mais de 4 GB: não cabe em um volume FAT32.", zh: "{} 超过 4 GB，无法放入 FAT32 卷。", es: "{} supera los 4 GB: no cabe en un volumen FAT32.", de: "{} ist größer als 4 GB: passt nicht auf ein FAT32-Volume.", fr: "{} dépasse 4 Go : il ne tient pas sur un volume FAT32.", tr: "{} 4 GB\'tan büyük: FAT32 birimine sığmaz.", tw: "{} 超過 4 GB，無法放入 FAT32 磁碟區。", e.0.display()) + t!("\nИз источника ничего не удалено.", "\nNothing was deleted from the source.", ja: "\nコピー元からは何も削除されていません。", pt: "\nNada foi excluído da origem.", zh: "\n源位置未删除任何内容。", es: "\nNo se eliminó nada del origen.", de: "\nAus der Quelle wurde nichts gelöscht.", fr: "\nRien n’a été supprimé de la source.", tr: "\nKaynaktan hiçbir şey silinmedi.", tw: "\n來源未刪除任何項目。"));
    }
    for (_, rel, size) in &entries {
        if !p.wait() {
            rollback_tops(&tops);
            return Ok(Copied::Cancelled);
        }
        if size.is_none() {
            fs::create_dir_all(to.join(rel)).map_err(|e| format!("{}: {e}", to.join(rel).display()))?;
            mutated.store(true, Relaxed);
        }
    }
    let mut files: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some()).collect();
    files.sort_by_key(|e| std::cmp::Reverse(e.2)); // big ones first: the small ones fill the gaps at the end
    let threads = copy_threads(slow_volume(&from[0]), slow_volume(to), std::thread::available_parallelism().map_or(4, |n| n.get()));
    let next = AtomicU64::new(0);
    let errors: Mutex<Vec<String>> = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                background_priority(true);
                while p.wait() {
                    let Some(e) = files.get(next.fetch_add(1, Relaxed) as usize) else { break; };
                    if !p.wait() { break; }
                    p.set_current(&e.1);
                    let dst = to.join(&e.1);
                    match copy_file(&e.0, &dst, e.2.unwrap(), p) {
                        Ok(()) => {
                            mutated.store(true, Relaxed);
                            _ = p.files.fetch_add(1, Relaxed);
                        }
                        Err(_) if p.cancelled() => {
                            let _ = fs::remove_file(&dst); // CopyFileEx stopped in the middle: no half file left behind
                        }
                        Err(err) => {
                            if fs::symlink_metadata(&dst).is_ok() { mutated.store(true, Relaxed); } // a partial file may remain
                            errors.lock().unwrap().push(format!("{}: {err}", e.0.display()));
                        }
                    }
                }
                background_priority(false);
            });
        }
    });
    if p.cancelled() {
        rollback_tops(&tops);
        return Ok(Copied::Cancelled);
    }
    let errors = errors.into_inner().unwrap();
    if !errors.is_empty() {
        let more = if errors.len() > 5 { tf!("\n… и ещё {}", "\n… and {} more", ja: "\n… ほか {} 件", pt: "\n… e mais {}", zh: "\n… 还有 {} 个", es: "\n… y {} más", de: "\n… und {} weitere", fr: "\n… et {} de plus", tr: "\n… ve {} tane daha", tw: "\n… 還有 {} 個", errors.len() - 5) } else { String::new() };
        let kept = if then_delete { t!("\nИз источника ничего не удалено.", "\nNothing was deleted from the source.", ja: "\nコピー元からは何も削除されていません。", pt: "\nNada foi excluído da origem.", zh: "\n源位置未删除任何内容。", es: "\nNo se eliminó nada del origen.", de: "\nAus der Quelle wurde nichts gelöscht.", fr: "\nRien n’a été supprimé de la source.", tr: "\nKaynaktan hiçbir şey silinmedi.", tw: "\n來源未刪除任何項目。") } else { "" };
        return Err(tf!("Не скопировано файлов: {}\n{}{}{}", "{} file(s) were not copied:\n{}{}{}", ja: "{} 個のファイルをコピーできませんでした:\n{}{}{}", pt: "{} arquivo(s) não copiado(s):\n{}{}{}", zh: "{} 个文件未复制：\n{}{}{}", es: "{} archivo(s) sin copiar:\n{}{}{}", de: "{} Datei(en) nicht kopiert:\n{}{}{}", fr: "{} fichier(s) non copié(s) :\n{}{}{}", tr: "{} dosya kopyalanmadı:\n{}{}{}", tw: "{} 個檔案未複製：\n{}{}{}", errors.len(), errors[..errors.len().min(5)].join("\n"), more, kept));
    }
    if then_delete {
        if !p.wait() {
            rollback_tops(&tops);
            return Ok(Copied::Cancelled);
        }
        if let Some(l) = entries.iter().filter(|e| e.2.is_none()).find_map(|e| folder_link_in(&e.0)).or_else(|| from.iter().find(|s| is_folder_link(s)).cloned()) {
            return Err(tf!("Скопировано, но ссылки на папки не переносятся: {}", "Copied, but folder links are not moved: {}", ja: "コピーしましたが、フォルダー リンクは移動されません: {}", pt: "Copiado, mas links de pasta não são movidos: {}", zh: "已复制，但文件夹链接不会移动：{}", es: "Copiado, pero los vínculos a carpetas no se mueven: {}", de: "Kopiert, aber Ordnerverknüpfungen werden nicht verschoben: {}", fr: "Copié, mais les liens de dossier ne sont pas déplacés : {}", tr: "Kopyalandı, ancak klasör bağlantıları taşınmaz: {}", tw: "已複製，但資料夾連結不會移動：{}", l.display()) + t!("\nИз источника ничего не удалено.", "\nNothing was deleted from the source.", ja: "\nコピー元からは何も削除されていません。", pt: "\nNada foi excluído da origem.", zh: "\n源位置未删除任何内容。", es: "\nNo se eliminó nada del origen.", de: "\nAus der Quelle wurde nichts gelöscht.", fr: "\nRien n’a été supprimé de la source.", tr: "\nKaynaktan hiçbir şey silinmedi.", tw: "\n來源未刪除任何項目。"));
        }
        return finish_move(&tops, p);
    }
    Ok(Copied::Done(tops))
    })();
    result.map_err(|message| (message, mutated.load(Relaxed)))
}

/// Deletes files and folders on the background thread instead of blocking the UI on a huge tree. Files are removed
/// on several threads (big ones first), then the empty folders are removed deepest-first. Folder links are removed
/// as links, never followed. Used for permanent deletes of large trees.
pub fn delete(h: isize, from: Vec<PathBuf>) -> bool {
    let what = t!("Удаление", "Deleting", ja: "削除中", pt: "Excluindo", zh: "正在删除", cs: "Mazání", es: "Eliminando", de: "Löschen", fr: "Suppression", tr: "Siliniyor", tw: "正在刪除", ko: "삭제 중").to_string();
    spawn(h, JobKind::Delete, what, move |p| {
        let mut entries = vec![];
        for src in &from {
            if !p.wait() { return Ok(JobProduct::Invalidate); }
            walk_in(src, PathBuf::new(), &mut entries, Some(&p.cancel)).map_err(|e| JobError { message: format!("{}: {e}", src.display()), invalidate_undo: false })?;
            if p.cancelled() { return Ok(JobProduct::Invalidate); } // nothing was removed yet
        }
        let files: Vec<PathBuf> = entries.iter().filter(|e| e.2.is_some()).map(|e| e.0.clone()).collect();
        let folders: Vec<PathBuf> = entries.iter().filter(|e| e.2.is_none()).map(|e| e.0.clone()).collect();
        p.total_files.store(files.len() as u64, Relaxed);
        p.total_bytes.store(files.iter().filter_map(|p| fs::symlink_metadata(p).ok().map(|m| m.len())).sum(), Relaxed);
        let threads = if from.first().is_some_and(|p| seek_penalty(p)) { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8) };
        let next = AtomicU64::new(0);
        let errors: Mutex<Vec<String>> = Mutex::new(vec![]);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while p.wait() {
                        let Some(path) = files.get(next.fetch_add(1, Relaxed) as usize) else { break; };
                        if !p.wait() { break; }
                        p.set_current(path);
                        let len = fs::symlink_metadata(path).ok().map(|m| m.len()).unwrap_or(0);
                        match fs::remove_file(path) {
                            Ok(()) => {
                                p.bytes.fetch_add(len, Relaxed);
                                p.files.fetch_add(1, Relaxed);
                            }
                            Err(e) => errors.lock().unwrap().push(format!("{}: {e}", path.display())),
                        }
                    }
                });
            }
        });
        if p.cancelled() {
            return Ok(JobProduct::Invalidate); // stop: the list refreshes to show what is already gone
        }
        // deepest first so children are gone before their parent
        let mut folders = folders;
        folders.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for dir in &folders {
            if !p.wait() { return Ok(JobProduct::Invalidate); }
            p.set_current(dir);
            if let Err(e) = fs::remove_dir(dir) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    errors.lock().unwrap().push(format!("{}: {e}", dir.display()));
                }
            }
            p.files.fetch_add(1, Relaxed);
        }
        let errors = errors.into_inner().unwrap();
        if !errors.is_empty() {
            return Err(JobError { message: tf!("Не удалено: {}", "Could not delete: {}", ja: "削除できませんでした: {}", pt: "Não foi possível excluir: {}", zh: "无法删除：{}", es: "No se pudo eliminar: {}", de: "Konnte nicht löschen: {}", fr: "Impossible de supprimer : {}", tr: "Silinemedi: {}", tw: "無法刪除：{}", errors[..errors.len().min(5)].join("\n")), invalidate_undo: true });
        }
        Ok(JobProduct::Invalidate)
    })
}

/// Permanently deletes Recycle Bin items on the background thread (the bin window's Delete and
/// Empty): progress in the status line and the progress dialog, pause/cancel between files, and
/// WM_JOB to the bin window when done so it reloads. A cancelled item keeps its `$I` file, so what
/// is left stays listed and can be deleted again.
pub fn purge_bin(h: isize, items: Vec<super::recycle::Item>, emptying: bool) -> bool {
    let what = if emptying { t!("Очистка корзины", "Emptying the Recycle Bin", ja: "ごみ箱を空にしています", pt: "Esvaziando a Lixeira", zh: "正在清空回收站", cs: "Vysypávání koše", es: "Vaciando la Papelera de reciclaje", de: "Papierkorb wird geleert", fr: "Vidage de la Corbeille", tr: "Geri Dönüşüm Kutusu boşaltılıyor", tw: "正在清理資源回收筒", ko: "휴지통 비우는 중") } else { t!("Удаление", "Deleting", ja: "削除中", pt: "Excluindo", zh: "正在删除", cs: "Mazání", es: "Eliminando", de: "Löschen", fr: "Suppression", tr: "Siliniyor", tw: "正在刪除", ko: "삭제 중") }.to_string();
    spawn(h, JobKind::Delete, what, move |p| {
        p.total_files.store(items.len() as u64, Relaxed);
        p.total_bytes.store(items.iter().map(|i| i.size).sum(), Relaxed);
        let mut errors: Vec<String> = vec![];
        for item in &items {
            if !p.wait() {
                break;
            }
            p.set_current(&item.orig);
            match super::recycle::purge_with(item, &mut |path| {
                p.set_current(path);
                p.wait()
            }) {
                Ok(true) => {
                    p.files.fetch_add(1, Relaxed);
                    p.bytes.fetch_add(item.size, Relaxed);
                }
                Ok(false) => break, // cancelled inside this item: the rest stays in the bin
                Err(e) => errors.push(format!("{}: {e}", item.orig.display())),
            }
        }
        if errors.is_empty() {
            Ok(JobProduct::Invalidate)
        } else {
            Err(JobError {
                message: tf!("Не удалено: {}", "Could not delete: {}", ja: "削除できませんでした: {}", pt: "Não foi possível excluir: {}", zh: "无法删除：{}", es: "No se pudo eliminar: {}", de: "Konnte nicht löschen: {}", fr: "Impossible de supprimer : {}", tr: "Silinemedi: {}", tw: "無法刪除：{}", errors[..errors.len().min(5)].join("\n")),
                invalidate_undo: true,
            })
        }
    })
}

/// Delete to the Recycle Bin on a background thread, so a huge folder never freezes the file manager. The shell's
/// IFileOperation runs in its own apartment; the undo record is built from the items the shell reports.
pub fn recycle_delete(h: isize, from: Vec<PathBuf>) -> bool {
    let what = t!("Удаление в корзину", "Deleting to the Recycle Bin", ja: "ごみ箱へ削除中", pt: "Excluindo para a Lixeira", zh: "正在删除到回收站", cs: "Mazání do koše", es: "Eliminando a la Papelera de reciclaje", de: "In den Papierkorb löschen", fr: "Suppression vers la Corbeille", tr: "Geri Dönüşüm Kutusuna siliniyor", tw: "正在刪除至資源回收筒", ko: "휴지통으로 삭제 중").to_string();
    spawn(h, JobKind::Delete, what, move |p| {
        super::sh::init(); // the shell's file operation needs an STA of its own
        // the cancel / pause flags and item counters are shared with the shell's progress sink: Cancel returns E_ABORT
        // between items, Pause blocks the callback, and UpdateProgress feeds the dialog's item percentage
        p.total_files.store(from.len() as u64, Relaxed);
        let r = super::sh::delete_recycle(h as *mut _, &from, p.cancel.clone(), p.pause.clone(), p.files.clone(), p.total_files.clone());
        let cancelled = matches!(r.outcome, super::sh::Outcome::Cancelled) || p.cancelled();
        let mut fresh: Vec<super::recycle::Item> = r.new_paths.iter().filter_map(|p| super::recycle::item_for_data(p)).collect();
        if fresh.is_empty() && !r.deleted.is_empty() {
            fresh = super::recycle::list_for(&r.deleted);
        }
        p.files.fetch_max(r.deleted.len() as u64, Relaxed);
        if !fresh.is_empty() {
            Ok(JobProduct::Undo(UndoAction::Recycle(fresh))) // whatever reached the bin before the cancel can still be put back
        } else if cancelled {
            Ok(JobProduct::Invalidate)
        } else if !r.deleted.is_empty() || (matches!(r.outcome, super::sh::Outcome::Done) && from.iter().any(|p| fs::symlink_metadata(p).is_err())) {
            Ok(JobProduct::Invalidate) // went somewhere we cannot put back (a phone, a permanent delete)
        } else if let super::sh::Outcome::Failed(e) = &r.outcome {
            Err(JobError { message: e.clone(), invalidate_undo: true })
        } else {
            Ok(JobProduct::None)
        }
    })
}

// ---------- ZIP / 7z ----------

/// Files at most this big are compressed on worker threads in memory; bigger ones are streamed by the writer itself.
const PAR_MAX: u64 = 64 << 20;

pub fn zip(h: isize, from: Vec<PathBuf>, dest: PathBuf) -> bool {
    let what = tf!("Упаковка {}", "Packing {}", ja: "{} を圧縮中", pt: "Compactando {}", zh: "正在压缩 {}", cs: "Balení {}", es: "Comprimiendo {}", de: "{} wird gepackt", fr: "Création de l’archive {}", tr: "{} paketleniyor", tw: "正在壓縮 {}", ko: "{} 압축 중", dest.file_name().unwrap_or_default().to_string_lossy());
    spawn(h, JobKind::Pack, what, move |p| {
        let r = zip_now(&from, &dest, p).inspect_err(|_| _ = fs::remove_file(&dest));
        if p.cancelled() { return Ok(JobProduct::None); }
        r.map(|_| JobProduct::Invalidate).map_err(Into::into)
    })
}

/// Archive name of an entry: forward slashes, as ZIP wants.
fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn zip_now(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<(), String> {
    use crate::zipx::{self, Prepared, Writer};
    let mut entries = vec![];
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?;
        walk(src, PathBuf::from(name), &mut entries).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    entries.retain(|e| e.0 != dest); // packing the folder the archive is written into
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    let file = fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut w = Writer::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let err = |e: &dyn std::fmt::Display, path: &Path| format!("{}: {e}", path.display());
    for (src, rel, size) in &entries {
        if size.is_none() {
            w.add_dir(&zip_name(rel), zipx::dos_time(src)).map_err(|e| err(&e, src))?;
        }
    }
    let small: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some_and(|s| s <= PAR_MAX)).collect();
    let hdd = from.iter().any(|p| seek_penalty(p)) || seek_penalty(dest);
    let threads = if hdd { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let next = AtomicU64::new(0);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Prepared, String>>(threads * 2); // bounded: memory stays small
    let written: Result<(), String> = std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let (small, next) = (&small, &next);
            s.spawn(move || {
                while let Some(e) = small.get(next.fetch_add(1, Relaxed) as usize) {
                    if !p.wait() { break; }
                    let r = zipx::prepare(zip_name(&e.1), &e.0).map_err(|x| format!("{}: {x}", e.0.display()));
                    if tx.send(r).is_err() {
                        break; // the writer gave up
                    }
                }
            });
        }
        drop(tx);
        for r in rx {
            if !p.wait() {
                return Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string());
            }
            let f = r?;
            let n = f.uncompressed_size();
            w.add_prepared(f).map_err(|e| e.to_string())?;
            p.bytes.fetch_add(n, Relaxed);
            p.files.fetch_add(1, Relaxed);
        }
        Ok(())
    });
    written?;
    for (src, rel, _) in entries.iter().filter(|e| e.2.is_some_and(|s| s > PAR_MAX)) {
        if !p.wait() { return Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string()); }
        p.set_current(rel);
        w.add_stream(zip_name(rel), src, |n| { p.bytes.fetch_add(n, Relaxed); p.wait() }).map_err(|e| err(&e, src))?;
        p.files.fetch_add(1, Relaxed);
    }
    w.finish().map_err(|e| err(&e, dest))?;
    Ok(())
}

pub fn is_archive(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("7z"))
}

/// Unpacks each archive into a new folder named after it, next to it.
pub fn extract(h: isize, archives: Vec<PathBuf>, dir: PathBuf) -> bool {
    let what = tf!("Распаковка {}", "Extracting {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", cs: "Rozbalování {}", es: "Extrayendo {}", de: "{} wird entpackt", fr: "Extraction de {}", tr: "{} çıkarılıyor", tw: "正在解壓縮 {}", ko: "{} 압축 푸는 중", archives.iter().map(|a| a.file_name().unwrap_or_default().to_string_lossy()).collect::<Vec<_>>().join(", "));
    spawn(h, JobKind::Extract, what, move |p| {
        p.total_files.store(archives.len() as u64, Relaxed);
        for a in &archives {
            if !p.wait() { return Ok(JobProduct::None); }
            p.set_current(a);
            let stem = a.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let out = free_name(&dir, &stem, true);
            let r = extract_with(a, &out, p);
            if r.is_err() && p.cancelled() {
                let _ = fs::remove_dir_all(&out); // the folder is the one just made for this archive
                return Ok(JobProduct::None);
            }
            r.map_err(|e| format!("{}: {e}", a.display()))?;
            p.files.fetch_add(1, Relaxed);
        }
        Ok(JobProduct::Invalidate)
    })
}

/// Entry names that would land outside `out` are refused (zip-slip).
#[cfg(test)]
fn extract_one(archive: &Path, out: &Path) -> Result<(), String> {
    extract_with(archive, out, &Progress::new(0, JobKind::Copy, String::new()))
}

fn extract_with(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    if !p.wait() { return Err(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消").to_string()); }
    let is7z = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"));
    if is7z {
        return sevenz_rust2::decompress_file(archive, out).map_err(|e| e.to_string());
    }
    crate::zipx::extract(archive, out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); p.wait() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt; // creation_flags: the test exe has no console, so a console child would open a window

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rx-jobs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn tree(root: &Path) {
        fs::create_dir_all(root.join("src/a/b")).unwrap();
        fs::write(root.join("src/one.txt"), "hello").unwrap();
        fs::write(root.join("src/a/two.bin"), vec![7u8; 300_000]).unwrap();
        fs::write(root.join("src/a/b/empty"), "").unwrap();
    }

    #[test]
    fn island_line_names_the_work_and_its_percent() {
        // the work and the file it is on; separators leave the title
        assert_eq!(island_line(JobKind::Copy, "Copying", "big|iso", Some(42), false, 0, 2000), "copy|Copying \u{00B7} big iso|42|2000");
        // a percent not known yet is an empty field, and the archive already named is not repeated
        assert_eq!(island_line(JobKind::Extract, "Extracting a.zip", "a.zip", None, false, 0, 2000), "extract|Extracting a.zip||2000");
        // a pause and the queue behind it are said; the percent is clamped, not trusted
        let line = island_line(JobKind::Move, "Moving", "", Some(250), true, 2, 2000);
        assert!(line.starts_with("move|Moving \u{00B7} ") && line.ends_with("|100|2000") && line.contains('2'), "{line}");
        assert_eq!(island_line(JobKind::Pack, "Packing a.zip", "", Some(0), false, 0, 2000), "pack|Packing a.zip|0|2000");
        assert_eq!(island_line(JobKind::Delete, "Deleting", "old.log", Some(7), false, 0, 2000), "delete|Deleting \u{00B7} old.log|7|2000");
    }

    #[test]
    fn copy_thread_count_respects_slow_volumes() {
        assert_eq!(copy_threads(true, false, 16), 1, "spinning/removable source");
        assert_eq!(copy_threads(false, true, 16), 1, "spinning/removable destination");
        assert_eq!(copy_threads(false, false, 16), 4, "SSD both sides, capped");
        assert_eq!(copy_threads(false, false, 1), 2, "at least two on SSD");
    }

    #[test]
    fn fat32_limit_is_checked_before_copying() {
        assert!(fat32_too_big("FAT32", 4 * 1024 * 1024 * 1024));
        assert!(!fat32_too_big("FAT32", 4 * 1024 * 1024 * 1024 - 1));
        assert!(!fat32_too_big("exFAT", 8 * 1024 * 1024 * 1024));
        assert!(!fat32_too_big("NTFS", 8 * 1024 * 1024 * 1024));
    }

    #[test]
    fn unbuffered_failure_retries_buffered_unless_cancelled() {
        assert!(retry_buffered(BIG, false));
        assert!(!retry_buffered(BIG, true), "cancel is not a failure to retry");
        assert!(!retry_buffered(BIG - 1, false), "small files were buffered already");
    }

    #[test]
    fn free_names() {
        let d = tmp("names");
        fs::write(d.join("x.txt"), "").unwrap();
        fs::create_dir(d.join("dir.v2")).unwrap();
        assert_eq!(free_name(&d, "x.txt", false), d.join("x (2).txt"));
        assert_eq!(free_name(&d, "y.txt", false), d.join("y.txt"));
        assert_eq!(free_name(&d, "dir.v2", true), d.join("dir.v2 (2)"));
        assert_eq!(free_name(&d, ".gitignore", false), d.join(".gitignore"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_taken_name_is_a_clash() {
        let (src, dst) = (tmp("clash-src"), tmp("clash-dst"));
        fs::write(src.join("a.txt"), "src").unwrap();
        fs::write(src.join("b.txt"), "b").unwrap();
        fs::create_dir(src.join("sub")).unwrap();
        assert!(!clashes(&[src.join("a.txt"), src.join("b.txt"), src.join("sub")], &dst), "an empty destination");
        fs::write(dst.join("A.TXT"), "dst").unwrap(); // names are compared the way NTFS does: case aside
        assert!(clashes(&[src.join("b.txt"), src.join("a.txt")], &dst));
        assert!(!clashes(&[src.join("b.txt")], &dst));
        fs::create_dir(dst.join("sub")).unwrap();
        assert!(clashes(&[src.join("sub")], &dst), "a folder of the same name");
        assert!(!clashes(&[src.join("b.txt"), src.join("sub")], &src), "a paste into the folder it came from is not a clash");
        assert!(clashes(&[dst.join("A.TXT")], &src), "another folder's file of the same name is");
        let _ = (fs::remove_dir_all(&src), fs::remove_dir_all(&dst));
    }

    #[test]
    fn a_copy_in_its_own_folder_gets_a_free_name() {
        let d = tmp("in-place");
        fs::write(d.join("a.txt"), "x").unwrap();
        fs::write(d.join("b.txt"), "y").unwrap();
        let from = vec![d.join("a.txt"), d.join("b.txt")];
        assert!(!clashes(&from, &d));
        copy_now(&from, &d, false, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        assert_eq!((fs::read_to_string(d.join("a.txt")).unwrap(), fs::read_to_string(d.join("b.txt")).unwrap()), ("x".into(), "y".into()));
        assert_eq!((fs::read_to_string(d.join("a (2).txt")).unwrap(), fs::read_to_string(d.join("b (2).txt")).unwrap()), ("x".into(), "y".into()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copies_a_tree_and_moves_it() {
        let d = tmp("copy");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(0, JobKind::Copy, String::new());
        copy_now(&[d.join("src")], &d.join("dst"), false, &p).unwrap();
        assert_eq!(fs::read_to_string(d.join("dst/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("dst/src/a/two.bin")).unwrap().len(), 300_000);
        assert!(d.join("dst/src/a/b/empty").is_file());
        assert_eq!((p.files.load(Relaxed), p.total_files.load(Relaxed)), (3, 3));
        assert_eq!(p.bytes.load(Relaxed), p.total_bytes.load(Relaxed));
        // again: the existing name gets " (2)", and as a move the source goes away
        copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        assert!(d.join("dst/src (2)/a/two.bin").is_file() && !d.join("src").exists());
        assert!(!can_fast_copy(&[d.join("dst")], &d.join("dst/src")), "into itself");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_cancelled_during_source_cleanup_stops_at_the_item_boundary() {
        let d = tmp("movecancel");
        let (src1, src2, dst) = (d.join("src1"), d.join("src2"), d.join("dst"));
        fs::create_dir_all(&src1).unwrap();
        fs::create_dir_all(&src2).unwrap();
        fs::write(src1.join("a.txt"), "a").unwrap();
        fs::write(src2.join("b.txt"), "b").unwrap();
        // the copy phase is over: both items are at the destination and both sources still exist
        fs::create_dir_all(dst.join("src1")).unwrap();
        fs::create_dir_all(dst.join("src2")).unwrap();
        fs::write(dst.join("src1/a.txt"), "a").unwrap();
        fs::write(dst.join("src2/b.txt"), "b").unwrap();
        let tops = vec![(src1.clone(), dst.join("src1")), (src2.clone(), dst.join("src2"))];
        let p = Progress::new(0, JobKind::Copy, String::new());
        // let the first item finish, then cancel before the second
        let mut calls = 0;
        let outcome = finish_move_with(&tops, &p, || { calls += 1; calls == 1 }).unwrap();
        match outcome {
            Copied::PartiallyMoved(moved) => assert_eq!(moved, vec![(src1.clone(), dst.join("src1"))]),
            _ => panic!("expected a partial move"),
        }
        assert!(!src1.exists() && dst.join("src1/a.txt").is_file(), "the first item was moved");
        assert!(src2.join("b.txt").is_file() && !dst.join("src2").exists(), "the second item stayed at its source, its copy was removed");

        // cancelling before the first item rolls the whole destination back
        fs::create_dir_all(&src1).unwrap();
        fs::write(src1.join("a.txt"), "a").unwrap();
        fs::remove_dir_all(&dst).unwrap();
        fs::create_dir_all(dst.join("src1")).unwrap();
        fs::write(dst.join("src1/a.txt"), "a").unwrap();
        let tops = vec![(src1.clone(), dst.join("src1"))];
        match finish_move_with(&tops, &Progress::new(0, JobKind::Copy, String::new()), || false).unwrap() {
            Copied::Cancelled => {}
            _ => panic!("expected a cancelled move"),
        }
        assert!(src1.join("a.txt").is_file() && !dst.join("src1").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_with_a_folder_link_keeps_the_source() {
        let d = tmp("movelink");
        tree(&d);
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        let ok = std::process::Command::new("cmd").creation_flags(0x0800_0000).args(["/c", "mklink", "/J"]).arg(d.join("src").join("a").join("link")).arg(d.join("elsewhere")).output().unwrap().status.success();
        assert!(ok, "mklink /J");
        let failed = copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(0, JobKind::Copy, String::new())).unwrap_err();
        assert!(failed.1, "a partial copy must invalidate older undo entries");
        assert!(d.join("src/one.txt").is_file() && d.join("dst/src/one.txt").is_file());
        let _ = fs::remove_dir(d.join("src/a/link"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_round_trip() {
        let d = tmp("zip");
        tree(&d);
        let z = d.join("out.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        extract_one(&z, &d.join("back")).unwrap();
        assert_eq!(fs::read_to_string(d.join("back/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("back/src/a/two.bin")).unwrap(), vec![7u8; 300_000]);
        assert!(d.join("back/src/a/b/empty").is_file());
        assert!(extract_one(&d.join("src/one.txt"), &d.join("bad")).is_err(), "not an archive");
        let _ = fs::remove_dir_all(&d);
    }

    /// Our ZIP against an independent implementation, both ways, and against Windows' own tar.
    #[test]
    fn zip_agrees_with_other_implementations() {
        use std::io::{Read, Write};
        let d = tmp("xzip");
        tree(&d);
        let z = d.join("ours.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        let mut a = zip::ZipArchive::new(fs::File::open(&z).unwrap()).unwrap();
        let mut two = vec![];
        a.by_name("src/a/two.bin").unwrap().read_to_end(&mut two).unwrap(); // the crate checks the CRC itself
        assert_eq!(two, vec![7u8; 300_000]);
        assert!(a.by_name("src/a/b/").is_ok() && a.by_name("src/one.txt").is_ok());
        let t = std::process::Command::new("tar").creation_flags(0x0800_0000).arg("-xf").arg(&z).arg("-C").arg(&d).current_dir(&d).status();
        if let Ok(t) = t {
            assert!(t.success(), "tar could not read our zip");
            assert_eq!(fs::read(d.join("src/a/two.bin")).unwrap().len(), 300_000);
        }
        // theirs, with deflate and with stored entries
        let theirs = d.join("theirs.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&theirs).unwrap());
        let (def, sto) = (zip::write::SimpleFileOptions::default(), zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored));
        w.start_file("a/x.txt", def).unwrap();
        w.write_all(&b"hello hello hello ".repeat(5000)).unwrap();
        w.start_file("raw.bin", sto).unwrap();
        w.write_all(&[1, 2, 3]).unwrap();
        w.add_directory("empty/", def).unwrap();
        w.finish().unwrap();
        extract_one(&theirs, &d.join("theirs")).unwrap();
        assert_eq!(fs::read(d.join("theirs/a/x.txt")).unwrap().len(), 90_000);
        assert_eq!(fs::read(d.join("theirs/raw.bin")).unwrap(), [1, 2, 3]);
        assert!(d.join("theirs/empty").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unpacks_7z() {
        let d = tmp("7z");
        tree(&d);
        let a = d.join("t.7z");
        sevenz_rust2::compress_to_path(d.join("src"), &a).unwrap();
        extract_one(&a, &d.join("back")).unwrap();
        let found: Vec<PathBuf> = {
            let mut v = vec![];
            walk(&d.join("back"), PathBuf::new(), &mut v).unwrap();
            v.into_iter().filter(|e| e.2.is_some()).map(|e| e.1).collect()
        };
        assert_eq!(found.len(), 3, "{found:?}");
        let two = found.iter().find(|p| p.ends_with("two.bin")).unwrap();
        assert_eq!(fs::read(d.join("back").join(two)).unwrap(), vec![7u8; 300_000]);
        let _ = fs::remove_dir_all(&d);
    }

    /// By hand, on real data: `set RX_LIVE=<folder>` then `cargo test -p rust-explorer --release live_zip -- --ignored --nocapture`.
    /// Packs the folder with our engine, unpacks it with Windows' tar, PowerShell's Expand-Archive and our own, and compares every file.
    #[test]
    #[ignore]
    fn live_zip() {
        let Some(src) = std::env::var_os("RX_LIVE").map(PathBuf::from) else { return };
        let d = tmp("live");
        let z = d.join("live.zip");
        let t = Instant::now();
        zip_now(std::slice::from_ref(&src), &z, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        let mut files = vec![];
        walk(&src, PathBuf::new(), &mut files).unwrap();
        let raw: u64 = files.iter().filter_map(|e| e.2).sum();
        println!("LIVE packed {} files, {} -> {} bytes in {:?}", files.iter().filter(|e| e.2.is_some()).count(), raw, fs::metadata(&z).unwrap().len(), t.elapsed());
        let name = src.file_name().unwrap();
        let (a, b, c) = (d.join("tar"), d.join("ps"), d.join("ours"));
        for o in [&a, &b] {
            fs::create_dir_all(o).unwrap();
        }
        let t = Instant::now();
        assert!(std::process::Command::new("tar").creation_flags(0x0800_0000).arg("-xf").arg(&z).arg("-C").arg(&a).status().unwrap().success());
        println!("LIVE tar unpacked in {:?}", t.elapsed());
        let t = Instant::now();
        let ps = std::process::Command::new("powershell").creation_flags(0x0800_0000).args(["-NoProfile", "-Command", &format!("Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", z.display(), b.display())]).status().unwrap();
        println!("LIVE Expand-Archive {} in {:?}", ps.success(), t.elapsed());
        assert!(ps.success());
        let t = Instant::now();
        extract_one(&z, &c).unwrap();
        println!("LIVE ours unpacked in {:?}", t.elapsed());
        let mut bad = 0;
        for (path, rel, size) in &files {
            if size.is_none() {
                continue;
            }
            let want = fs::read(path).unwrap();
            for root in [&a, &b, &c] {
                let got = fs::read(root.join(name).join(rel.strip_prefix(name).unwrap_or(rel)));
                let got = got.or_else(|_| fs::read(root.join(rel)));
                if got.as_deref().ok() != Some(&want[..]) {
                    bad += 1;
                    println!("LIVE MISMATCH {} in {}", rel.display(), root.display());
                }
            }
        }
        println!("LIVE compared {} files x 3 unpackers, {bad} mismatches", files.iter().filter(|e| e.2.is_some()).count());
        let _ = fs::remove_dir_all(&d);
        assert_eq!(bad, 0);
    }

    /// Old path (IFileOperation, Explorer's engine) against ours on the same data. By hand:
    /// `set RX_BENCH=<empty dir on the disk to test>` and `cargo test -p rust-explorer --release bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        let Some(root) = std::env::var_os("RX_BENCH").map(PathBuf::from) else { return };
        let small = root.join("small");
        fs::create_dir_all(&small).unwrap();
        for i in 0..5000 {
            fs::write(small.join(format!("f{i}.bin")), vec![(i % 251) as u8; 4096 + (i * 37) % 60_000]).unwrap();
        }
        let big = root.join("big");
        fs::create_dir_all(&big).unwrap();
        let chunk: Vec<u8> = (0..1u32 << 20).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let mut f = fs::File::create(big.join("1gb.bin")).unwrap();
        for _ in 0..1024 {
            std::io::Write::write_all(&mut f, &chunk).unwrap();
        }
        drop(f);
        super::super::sh::init();
        for src in [&small, &big] {
            let dst_old = root.join("out-old");
            let dst_new = root.join("out-new");
            let _ = fs::remove_dir_all(&dst_old);
            let _ = fs::remove_dir_all(&dst_new);
            fs::create_dir_all(&dst_old).unwrap();
            fs::create_dir_all(&dst_new).unwrap();
            let t = Instant::now();
            assert!(matches!(super::super::sh::fileop(std::ptr::null_mut(), super::super::sh::Op::Copy, std::slice::from_ref(src), &dst_old), super::super::sh::Outcome::Done));
            let old = t.elapsed();
            let t = Instant::now();
            copy_now(std::slice::from_ref(src), &dst_new, false, &Progress::new(0, JobKind::Copy, String::new())).unwrap();
            let new = t.elapsed();
            println!("BENCH copy {}: IFileOperation {:.2} s, ours {:.2} s", src.file_name().unwrap().to_string_lossy(), old.as_secs_f64(), new.as_secs_f64());
        }
        let t = Instant::now();
        zip_now(std::slice::from_ref(&small), &root.join("ours.zip"), &Progress::new(0, JobKind::Copy, String::new())).unwrap();
        println!("BENCH zip small: ours {:.2} s", t.elapsed().as_secs_f64());
    }

    #[test]
    fn volumes_and_names() {
        assert!(same_volume(Path::new(r"C:\a"), Path::new(r"c:\b\c")));
        assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\a")));
        assert_eq!(zip_name(Path::new(r"a\b\c.txt")), "a/b/c.txt");
        assert!(is_archive(Path::new("x.ZIP")) && is_archive(Path::new("y.7z")) && !is_archive(Path::new("z.rar")));
    }

    #[test]
    fn drive_slot_and_seek_cache() {
        assert_eq!(drive_slot(Path::new(r"C:\Windows")), Some(2));
        assert_eq!(drive_slot(Path::new(r"d:\Games")), Some(3));
        assert_eq!(drive_slot(Path::new(r"\\?\E:\data")), Some(4));
        assert_eq!(drive_slot(Path::new(r"\\server\share\file")), None);
        assert_eq!(drive_slot(Path::new(r"relative\path")), None);
        SEEK_CACHE[3].store(2, Relaxed);
        assert!(seek_penalty(Path::new(r"D:\Games")));
        clear_seek_cache();
        assert_eq!(SEEK_CACHE[3].load(Relaxed), 0);
    }
}
