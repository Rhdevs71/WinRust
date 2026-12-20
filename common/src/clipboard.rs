//! The Win+V clipboard history switch, shared by rust-settings (which writes it) and the topbar
//! (whose `hist.rs` keeps the history in memory): `%APPDATA%\WinRust\clipboard.txt`.
//! `history=0` stops the bar keeping new copies; `clear=<unix seconds>` asks it to drop the
//! unpinned entries it holds (pinned ones stay, as in Windows). The bar reads the file when the
//! clipboard changes and when Win+V opens, so a change lands without a restart.
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Clip {
    pub history: bool,
    /// When the history was last asked to clear (unix seconds, 0 = never).
    pub clear: u64,
}

impl Default for Clip {
    fn default() -> Self {
        Clip { history: true, clear: 0 }
    }
}

impl Clip {
    pub fn parse(s: &str) -> Clip {
        let mut c = Clip::default();
        for (k, v) in s.lines().filter_map(|line| line.split_once('=')) {
            match k.trim() {
                "history" => c.history = v.trim() != "0",
                "clear" => c.clear = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
        c
    }

    pub fn text(&self) -> String {
        format!("history={}\nclear={}\n", self.history as u8, self.clear)
    }

    pub fn load() -> Clip {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Clip::parse(&s)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = file().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        // the bar may read it at any clipboard change: never a half-written one
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(tmp, f)
    }
}

pub fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\clipboard.txt"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The next clear stamp: always newer than the last one, even within the same second.
pub fn next_clear(old: u64, now: u64) -> u64 {
    now.max(old.saturating_add(1))
}

/// Turns the history on or off. Turning it off also clears what is kept, as Windows' own switch does.
pub fn set_history(on: bool) -> bool {
    let mut c = Clip::load();
    c.history = on;
    if !on {
        c.clear = next_clear(c.clear, now());
    }
    c.save().is_ok()
}

/// Asks the bar to drop its unpinned entries at the next clipboard change or Win+V.
pub fn request_clear() -> bool {
    let mut c = Clip::load();
    c.clear = next_clear(c.clear, now());
    c.save().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_file_round_trips_and_defaults_to_on() {
        assert_eq!(Clip::parse(""), Clip::default());
        assert_eq!(Clip::parse("history=0\nclear=42\n"), Clip { history: false, clear: 42 });
        assert_eq!(Clip::parse(&Clip { history: false, clear: 7 }.text()), Clip { history: false, clear: 7 });
        assert_eq!(Clip::parse("junk\nhistory=1\nclear=nope\n"), Clip::default());
        assert_eq!(next_clear(100, 50), 101);
        assert_eq!(next_clear(100, 200), 200);
    }
}
