//! A small local note of where this window last was: the page and the stage it
//! was in, in `%APPDATA%\WinRust\settings-last.txt`. When the window dies, the
//! note says what it was doing instead of leaving the next report to guess.
//! Local only: nothing is sent anywhere, and it holds no account or file data
//! beyond a page name and a stage word.

use std::sync::Mutex;

static LAST: Mutex<String> = Mutex::new(String::new());

fn dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|b| std::path::PathBuf::from(b).join("WinRust"))
}

/// Records `page`/`stage` (short internal words, never shown in the window).
/// The same note twice writes nothing; a failed write costs nothing.
pub(super) fn note(page: &str, stage: &str) {
    let text = format!("page={page}\nstage={stage}\n");
    if let Ok(mut last) = LAST.lock() {
        if *last == text {
            return;
        }
        *last = text.clone();
    } else {
        return;
    }
    // off the window thread: a slow disk must not stall a page open
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        let Some(dir) = dir() else { return };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        // beside the note, then over it: a death mid-write leaves the old note whole;
        // a name of its own per note, so two stages racing cannot rename each other's
        let tmp = dir.join(format!("settings-last.tmp{}-{seq}", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, dir.join("settings-last.txt")).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    });
}

/// The paint-frame numbers of this run (see draw.rs), written the same way so
/// scroll speed is a measured file, not a claim. Called rarely (a timer and
/// the window closing), never from paint.
pub(super) fn paint_stats(text: &str) {
    let Some(dir) = dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let tmp = dir.join(format!("settings-paint.tmp{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, dir.join("settings-paint.txt")).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}
