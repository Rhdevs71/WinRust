//! WinRust Cloud: the user's own Telegram account used as a file drive (Fase 5 + 7).
//!
//! Shape of the feature, and why:
//! - The drive is off by default. Nothing here runs, polls or opens a socket until the user turns
//!   the Cloud node on in rust-explorer and signs in with their own api_id/api_hash.
//! - The Telegram (MTProto) client lives in the separate `rs-cloud` helper process, started
//!   only while the Cloud node is open, so the file manager stays light and a network stack crash
//!   cannot take the shell down. This crate is the shared, dependency-free logic both sides use:
//!   the sign-in state machine (`auth`), drive index rules (`drive`), chunk planning, the
//!   transfer queue, drive metadata, content hashing for dedup, the line protocol between
//!   explorer and helper, and the DPAPI credential store. The grammers client itself is behind
//!   the helper's `telegram` feature (off by default) and connects lazily on explicit requests.
//! - Credentials (api_id/api_hash, the Telegram session, the drive channel id) are stored
//!   DPAPI-encrypted for the current Windows user, are never logged, and are never sent anywhere
//!   except Telegram. They also never travel over the explorer<->helper protocol: the helper
//!   reads the store itself. Only the phone/code/2FA password cross that local pipe, once,
//!   from the panel that collected them.
//!
//! Automatic backup folders live in `backup` (config + change detection only; the explorer
//! watches, schedules and uploads, and only while TeleDrive is enabled and signed in).
//! Not in this stage: per-drive AES-256-GCM file encryption.

pub mod auth;
pub mod backup;
pub mod creds;
pub mod drive;
pub mod hash;
pub mod ipc;
pub mod meta;
pub mod plan;
pub mod queue;
pub mod settings;

/// Where Cloud keeps its files: `%APPDATA%\WinRust\cloud\` on Windows. `None` when APPDATA is unset.
pub fn data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\cloud"))
}

/// Escape one field of the tab-separated line formats (metadata, IPC): `\`, tab, CR and LF.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

/// Inverse of [`escape`]; `None` on a dangling or unknown escape.
pub(crate) fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next()? {
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'n' => out.push('\n'),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{escape, unescape};

    #[test]
    fn escape_roundtrip_and_rejects_bad_escapes() {
        for s in ["", "plain", "a\tb\nc\rd\\e", "файл ☁.txt", "\\t not a tab"] {
            assert_eq!(unescape(&escape(s)).as_deref(), Some(s));
        }
        assert_eq!(unescape("dangling\\"), None);
        assert_eq!(unescape("bad\\x"), None);
    }
}
