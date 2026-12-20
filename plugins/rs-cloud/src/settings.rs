//! The on/off switch. Off is the default and means off: no helper process, no polling, no
//! network. The file only exists once the user has touched the toggle.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
}

pub fn parse(text: &str) -> Settings {
    let mut s = Settings::default();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == "enabled" {
                s.enabled = value.trim() == "1";
            }
        }
    }
    s
}

pub fn serialize(s: &Settings) -> String {
    format!("# WinRust Cloud settings v1\nenabled={}\n", u8::from(s.enabled))
}

fn file() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("settings.txt"))
}

/// Current settings; a missing or unreadable file is the default (off), never an error the
/// file manager has to surface just for drawing its navigation pane.
pub fn load() -> Settings {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> std::io::Result<()> {
    let path = file().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA is not available"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serialize(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_roundtrip() {
        assert!(!parse("").enabled);
        assert!(!parse("enabled=0\n").enabled);
        assert!(!parse("enabled=yes\n").enabled); // only the exact form we write counts
        assert!(parse("enabled=1\n").enabled);
        assert!(parse(&serialize(&Settings { enabled: true })).enabled);
        assert_eq!(parse(&serialize(&Settings::default())), Settings::default());
    }
}
