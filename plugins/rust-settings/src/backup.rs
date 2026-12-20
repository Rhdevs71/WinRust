//! The old value of every system setting this window changes, written down before the first
//! change (`%APPDATA%\WinRust\settings-backup.txt`, the installer's journal format): uninstalling
//! rust-settings puts them back (only the values in `journal::settings_restorable`, so a planted
//! file cannot make the elevated uninstaller write anything else). The first record of a value
//! wins: it holds what was there before WinRust touched it.
use std::io::Write;
use winrust_common::{journal::Entry, reg};

fn file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\settings-backup.txt"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The journal entry for the current state of a value; None when its type cannot be stored
/// faithfully (then nothing is recorded and uninstall leaves the value alone).
fn entry_of(key: &str, name: &str, cur: Option<(u32, &[u8])>) -> Option<Entry> {
    let old = match cur {
        None => None,
        Some((4, b)) if b.len() >= 4 => Some(("REG_DWORD".into(), u32::from_le_bytes(b[..4].try_into().ok()?).to_string())),
        Some((ty @ (1 | 2), b)) => Some(((if ty == 1 { "REG_SZ" } else { "REG_EXPAND_SZ" }).into(), reg::text(ty, b)?)),
        Some((3, b)) if !b.is_empty() => Some(("REG_BINARY".into(), hex(b))),
        Some(_) => return None,
    };
    Some(Entry::Reg { key: key.into(), name: name.into(), old })
}

/// Writes the current value of `HKCU\<key>\<name>` to the backup file, unless it is already
/// there. Call before changing it. Best effort: a backup that cannot be written does not block
/// the user's own change, it only means uninstall will not restore that one value.
pub(super) fn record_old(key: &str, name: &str) {
    record_old_full(&format!(r"HKCU\{key}"), name);
}

/// Same, for a key that already carries its hive (the StartupApproved words, HKCU or HKLM).
pub(super) fn record_old_full(full: &str, name: &str) {
    let full = full.to_string();
    let cur = reg::values(&full).into_iter().find(|(n, ..)| n.eq_ignore_ascii_case(name));
    let Some(entry) = entry_of(&full, name, cur.as_ref().map(|(_, ty, b)| (*ty, b.as_slice()))) else { return };
    let Some(path) = file() else { return };
    if let Ok(text) = std::fs::read_to_string(&path) {
        match winrust_common::journal::parse_all(&text) {
            Ok(entries) if entries.iter().any(|e| e.same(&entry)) => return, // the original is already saved
            Ok(_) => {}
            Err(_) => return, // a damaged backup is not appended to; uninstall reports it
        }
    }
    let Some(line) = entry.line() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&path) {
        let _ = writeln!(f, "{line}").and_then(|_| f.sync_all());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_values_become_journal_entries() {
        let e = entry_of(r"HKCU\Software\X", "On", Some((4, &1u32.to_le_bytes()))).unwrap();
        assert_eq!(e.line().as_deref(), Some(r"reg|HKCU\Software\X|On|REG_DWORD|1"));
        let text: Vec<u8> = "dd/MM/yyyy\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let e = entry_of(r"HKCU\Control Panel\International", "sShortDate", Some((1, &text))).unwrap();
        assert_eq!(e.line().as_deref(), Some(r"reg|HKCU\Control Panel\International|sShortDate|REG_SZ|dd/MM/yyyy"));
        let e = entry_of(r"HKCU\Control Panel\Desktop", "UserPreferencesMask", Some((3, &[0x9e, 0x3e]))).unwrap();
        assert_eq!(e.line().as_deref(), Some(r"reg|HKCU\Control Panel\Desktop|UserPreferencesMask|REG_BINARY|9e3e"));
        assert_eq!(entry_of(r"HKCU\Software\X", "Missing", None).unwrap().line().as_deref(), Some(r"reg|HKCU\Software\X|Missing|-"));
        assert!(entry_of(r"HKCU\Software\X", "Multi", Some((7, &[0, 0]))).is_none()); // REG_MULTI_SZ: not stored faithfully
    }
}
