//! Auto backup folders: which local folders TeleDrive keeps copied, how often, and which
//! files are already copied. Pure config + change detection; the explorer owns the folder
//! watcher, the schedule timer and the uploads themselves, and only runs any of it while
//! TeleDrive is enabled and signed in. Nothing here touches the network or credentials.
//!
//! Two small tab-separated files next to the other Cloud data, both readable by hand:
//! `backup.txt` (the folders) and `backup-state.txt` (one line per copied file: path, size,
//! modified time). A file counts as changed when its size or modified time differs from the
//! state line, so an unchanged folder uploads nothing. Deleting a local file never deletes
//! the TeleDrive copy: backup only adds.

use crate::{escape, unescape};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How a backup folder decides when to copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Copy soon after a file in the folder changes (folder watcher).
    #[default]
    OnChange,
    /// Copy once a day at `hour:minute` local time (catches up when the PC was off then).
    Daily,
    /// Copy only when the user asks.
    Manual,
}

impl Mode {
    pub fn next(self) -> Mode {
        match self {
            Mode::OnChange => Mode::Daily,
            Mode::Daily => Mode::Manual,
            Mode::Manual => Mode::OnChange,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Mode::OnChange => "change",
            Mode::Daily => "daily",
            Mode::Manual => "manual",
        }
    }

    fn parse(s: &str) -> Option<Mode> {
        match s {
            "change" => Some(Mode::OnChange),
            "daily" => Some(Mode::Daily),
            "manual" => Some(Mode::Manual),
            _ => None,
        }
    }
}

/// One folder the user asked TeleDrive to keep copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub enabled: bool,
    pub mode: Mode,
    /// Daily time, local clock.
    pub hour: u8,
    pub minute: u8,
    /// Unix seconds of the last finished copy run; 0 = never.
    pub last_run: i64,
}

impl Folder {
    pub fn new(path: PathBuf) -> Folder {
        Folder { path, enabled: true, mode: Mode::OnChange, hour: 21, minute: 0, last_run: 0 }
    }

    /// Short name for lists: the folder's own name, else the whole path.
    pub fn label(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
}

/// The name a backed-up file gets in TeleDrive: the folder name and the path inside it,
/// joined with a separator a file name may carry, so two `notes.txt` in different
/// subfolders stay two files in the flat drive list. `None` when the result is not a name
/// the drive can store (too long, or a part the drive refuses).
pub fn drive_name(folder: &Folder, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(&folder.path).ok()?;
    let mut parts = vec![folder.label()];
    for part in rel.components() {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    let name = parts.join(" › ");
    crate::drive::safe_download_name(&name).map(str::to_string)
}

pub fn parse_folders(text: &str) -> Vec<Folder> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 7 || f[0] != "folder" {
            continue;
        }
        let Some(path) = unescape(f[1]).filter(|p| !p.is_empty()) else { continue };
        let Some(mode) = Mode::parse(f[3]) else { continue };
        let (Ok(hour), Ok(minute), Ok(last_run)) = (f[4].parse::<u8>(), f[5].parse::<u8>(), f[6].parse::<i64>()) else {
            continue;
        };
        if hour > 23 || minute > 59 {
            continue;
        }
        let folder = Folder { path: PathBuf::from(path), enabled: f[2] == "1", mode, hour, minute, last_run };
        if !out.iter().any(|o: &Folder| o.path == folder.path) {
            out.push(folder);
        }
    }
    out
}

pub fn serialize_folders(folders: &[Folder]) -> String {
    let mut out = String::from("# WinRust TeleDrive auto backup v1\n");
    for f in folders {
        out.push_str(&format!(
            "folder\t{}\t{}\t{}\t{}\t{}\t{}\n",
            escape(&f.path.to_string_lossy()),
            u8::from(f.enabled),
            f.mode.as_str(),
            f.hour,
            f.minute,
            f.last_run
        ));
    }
    out
}

/// What was copied last time, per file: size and modified time (unix seconds).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    files: BTreeMap<String, (u64, i64)>,
}

impl State {
    pub fn parse(text: &str) -> State {
        let mut files = BTreeMap::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 4 || f[0] != "file" {
                continue;
            }
            if let (Some(path), Ok(size), Ok(modified)) = (unescape(f[1]), f[2].parse::<u64>(), f[3].parse::<i64>()) {
                files.insert(path, (size, modified));
            }
        }
        State { files }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::from("# WinRust TeleDrive backup state v1\n");
        for (path, (size, modified)) in &self.files {
            out.push_str(&format!("file\t{}\t{size}\t{modified}\n", escape(path)));
        }
        out
    }

    /// Whether this file still needs copying.
    pub fn changed(&self, path: &Path, size: u64, modified: i64) -> bool {
        self.files.get(&path.to_string_lossy().into_owned()) != Some(&(size, modified))
    }

    /// Remember a file as copied. Called only after its upload finished, so a failed or
    /// cancelled copy is tried again on the next run instead of being forgotten.
    pub fn mark(&mut self, path: &Path, size: u64, modified: i64) {
        self.files.insert(path.to_string_lossy().into_owned(), (size, modified));
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Whether a daily folder is due: enabled, daily, the local clock has reached its time
/// today, and it has not run since local midnight. `now` is unix seconds; `local_day` and
/// `local_minute` are the caller's local calendar reading of `now` (days since the epoch
/// in local time, minute of the local day), and `last_run_day` the same reading for
/// `last_run` (negative when never). Pure, so the schedule is testable without a clock.
pub fn daily_due(folder: &Folder, local_day: i64, local_minute: u32, last_run_day: i64) -> bool {
    folder.enabled
        && folder.mode == Mode::Daily
        && local_minute >= u32::from(folder.hour) * 60 + u32::from(folder.minute)
        && last_run_day < local_day
}

fn folders_file() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("backup.txt"))
}

fn state_file() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("backup-state.txt"))
}

/// The saved folders; a missing or unreadable file is simply none yet.
pub fn load_folders() -> Vec<Folder> {
    folders_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse_folders(&t))
        .unwrap_or_default()
}

pub fn save_folders(folders: &[Folder]) -> std::io::Result<()> {
    let path = folders_file().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA is not available"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serialize_folders(folders))
}

pub fn load_state() -> State {
    state_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| State::parse(&t))
        .unwrap_or_default()
}

pub fn save_state(state: &State) -> std::io::Result<()> {
    let path = state_file().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA is not available"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, state.serialize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_roundtrip_and_bad_lines_are_skipped() {
        let folders = vec![
            Folder { path: PathBuf::from(r"C:\Users\me\Documents"), enabled: true, mode: Mode::OnChange, hour: 21, minute: 0, last_run: 0 },
            Folder { path: PathBuf::from("D:\\фото\tтабы"), enabled: false, mode: Mode::Daily, hour: 9, minute: 30, last_run: 1_700_000_000 },
            Folder { path: PathBuf::from(r"E:\proj"), enabled: true, mode: Mode::Manual, hour: 0, minute: 5, last_run: 42 },
        ];
        assert_eq!(parse_folders(&serialize_folders(&folders)), folders);
        let junk = "folder\t\t1\tchange\t21\t0\t0\nfolder\tC:\\x\t1\tweekly\t21\t0\t0\nfolder\tC:\\y\t1\tdaily\t24\t0\t0\nfolder\tC:\\z\t1\tdaily\t21\t60\t0\nnonsense\n";
        assert!(parse_folders(junk).is_empty());
        // The same folder twice keeps the first line, so a hand edit cannot double-copy.
        let dup = format!("{0}{0}", serialize_folders(&folders[..1]));
        assert_eq!(parse_folders(&dup).len(), 1);
    }

    #[test]
    fn state_roundtrip_and_change_detection() {
        let mut state = State::default();
        let file = Path::new(r"C:\Docs\a b.txt");
        assert!(state.changed(file, 10, 100));
        state.mark(file, 10, 100);
        assert!(!state.changed(file, 10, 100));
        assert!(state.changed(file, 11, 100), "size moved");
        assert!(state.changed(file, 10, 101), "modified moved");
        let back = State::parse(&state.serialize());
        assert_eq!(back, state);
        assert_eq!(back.len(), 1);
        assert!(State::parse("file\tbad\\x\t1\t2\njunk\n").is_empty());
    }

    #[test]
    fn drive_name_keeps_subfolders_apart() {
        // Built from parts so the test reads the same on any path separator.
        let root: PathBuf = ["Users", "me", "Documents"].iter().collect();
        let folder = Folder::new(root.clone());
        assert_eq!(drive_name(&folder, &root.join("notes.txt")).as_deref(), Some("Documents › notes.txt"));
        assert_eq!(
            drive_name(&folder, &root.join("2026").join("notes.txt")).as_deref(),
            Some("Documents › 2026 › notes.txt")
        );
        let elsewhere: PathBuf = ["Elsewhere", "notes.txt"].iter().collect();
        assert_eq!(drive_name(&folder, &elsewhere), None);
        // A name the drive cannot store is refused here, not halfway through an upload.
        assert_eq!(drive_name(&folder, &root.join(format!("{}.txt", "x".repeat(300)))), None);
    }

    #[test]
    fn daily_schedule() {
        let mut folder = Folder::new(PathBuf::from(r"C:\Docs"));
        folder.mode = Mode::Daily; // 21:00
        assert!(!daily_due(&folder, 100, 20 * 60 + 59, -1), "before the time");
        assert!(daily_due(&folder, 100, 21 * 60, -1), "at the time, never ran");
        assert!(daily_due(&folder, 100, 23 * 60, 99), "later the same day still catches up");
        assert!(!daily_due(&folder, 100, 23 * 60, 100), "already ran today");
        folder.enabled = false;
        assert!(!daily_due(&folder, 100, 23 * 60, -1), "switched off");
        folder.enabled = true;
        folder.mode = Mode::OnChange;
        assert!(!daily_due(&folder, 100, 23 * 60, -1), "not a daily folder");
    }

    #[test]
    fn mode_cycles() {
        assert_eq!(Mode::OnChange.next(), Mode::Daily);
        assert_eq!(Mode::Daily.next(), Mode::Manual);
        assert_eq!(Mode::Manual.next(), Mode::OnChange);
    }
}
