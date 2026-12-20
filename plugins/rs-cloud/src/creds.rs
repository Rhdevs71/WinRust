//! Telegram credentials, encrypted with DPAPI for the current Windows user.
//!
//! Rules this module exists to keep:
//! - api_id/api_hash (and the Telegram session, once sign-in lands) are only ever stored as a
//!   DPAPI blob under `%APPDATA%\WinRust\cloud\creds.bin` — another Windows user, or the same
//!   files copied to another PC, cannot read them.
//! - They are never logged, never put in an error message, and `Debug` prints only that they
//!   exist. They leave this machine only to Telegram itself, from the helper process.
//! - The user can delete them from the Cloud panel (`delete`), which is also how sign-out works
//!   locally; revoking the session itself is done in Telegram's own settings.

use std::path::PathBuf;

/// The user's own Telegram API credentials from my.telegram.org, plus the session once signed in.
#[derive(Clone, PartialEq, Eq)]
pub struct Creds {
    pub api_id: i32,
    pub api_hash: String,
    /// Opaque Telegram session bytes as hex (the MTProto auth keys live in here, which is
    /// why this whole record is DPAPI-encrypted and the session is never a plaintext file).
    /// Empty until sign-in.
    pub session_hex: String,
    /// The private drive channel, once found or created; 0 = not yet. Stored here, inside
    /// the DPAPI blob, because the access hash is a capability: whoever holds it can address
    /// the channel. It is not a password, but it does not belong in a plain settings file.
    pub channel_id: i64,
    pub channel_access_hash: i64,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately no values: a stray {:?} in a log must not leak credentials.
        write!(f, "Creds {{ api_id: <set>, api_hash: <set>, session: {} }}", if self.session_hex.is_empty() { "<none>" } else { "<set>" })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredError {
    /// api_id must be a positive number, api_hash 32 hex characters (the my.telegram.org form).
    Invalid,
    /// Stored data exists but does not decode (corrupt, or DPAPI refused: another user/PC).
    Unreadable,
    /// DPAPI is Windows-only; this build cannot store credentials.
    Unsupported,
    Io,
}

impl Creds {
    pub fn new(api_id: i32, api_hash: &str) -> Result<Creds, CredError> {
        let creds = Creds { api_id, api_hash: api_hash.trim().to_lowercase(), session_hex: String::new(), channel_id: 0, channel_access_hash: 0 };
        creds.validate()?;
        Ok(creds)
    }

    pub fn validate(&self) -> Result<(), CredError> {
        let hash_ok = self.api_hash.len() == 32 && self.api_hash.bytes().all(|b| b.is_ascii_hexdigit());
        let session_ok = self.session_hex.len() <= 1_000_000 && self.session_hex.len() & 1 == 0 && self.session_hex.bytes().all(|b| b.is_ascii_hexdigit());
        if self.api_id <= 0 || !hash_ok || !session_ok || self.channel_id < 0 {
            return Err(CredError::Invalid);
        }
        Ok(())
    }

    /// The plaintext form that DPAPI encrypts. Never written to disk as-is.
    fn encode(&self) -> Vec<u8> {
        format!(
            "v2\n{}\n{}\n{}\n{}\n{}\n",
            self.api_id, self.api_hash, self.session_hex, self.channel_id, self.channel_access_hash
        )
        .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Creds, CredError> {
        let text = std::str::from_utf8(bytes).map_err(|_| CredError::Unreadable)?;
        let mut lines = text.lines();
        // v1 (Fase 5) has no channel fields; it still decodes, channel unknown.
        let version = lines.next();
        if version != Some("v1") && version != Some("v2") {
            return Err(CredError::Unreadable);
        }
        let creds = Creds {
            api_id: lines.next().and_then(|s| s.parse().ok()).ok_or(CredError::Unreadable)?,
            api_hash: lines.next().ok_or(CredError::Unreadable)?.to_string(),
            session_hex: lines.next().unwrap_or("").to_string(),
            channel_id: if version == Some("v2") {
                lines.next().and_then(|s| s.parse().ok()).ok_or(CredError::Unreadable)?
            } else {
                0
            },
            channel_access_hash: if version == Some("v2") {
                lines.next().and_then(|s| s.parse().ok()).ok_or(CredError::Unreadable)?
            } else {
                0
            },
        };
        creds.validate().map_err(|_| CredError::Unreadable)?;
        Ok(creds)
    }
}

impl Creds {
    /// Whether a Telegram session is stored. Says nothing about whether Telegram still
    /// accepts it; only a connection can prove that.
    pub fn has_session(&self) -> bool {
        !self.session_hex.is_empty()
    }

    pub fn session_bytes(&self) -> Option<Vec<u8>> {
        let hex = self.session_hex.as_bytes();
        if hex.len() & 1 != 0 {
            return None;
        }
        let mut out = Vec::with_capacity(hex.len() / 2);
        for pair in hex.chunks(2) {
            let hi = char::from(pair[0]).to_digit(16)?;
            let lo = char::from(pair[1]).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        }
        Some(out)
    }

    pub fn set_session_bytes(&mut self, bytes: &[u8]) {
        self.session_hex = bytes.iter().map(|b| format!("{b:02x}")).collect();
    }

    /// Forget the session and channel (sign-out locally); api_id/api_hash stay so signing
    /// back in does not mean re-typing them. Deleting everything is `delete()`.
    pub fn clear_session(&mut self) {
        self.session_hex.clear();
        self.channel_id = 0;
        self.channel_access_hash = 0;
    }
}

fn file() -> Option<PathBuf> {
    crate::data_dir().map(|d| d.join("creds.bin"))
}

pub fn exists() -> bool {
    file().is_some_and(|f| f.is_file())
}

/// Encrypt and store, replacing any previous credentials.
pub fn save(creds: &Creds) -> Result<(), CredError> {
    creds.validate()?;
    let path = file().ok_or(CredError::Io)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| CredError::Io)?;
    }
    let blob = protect(&creds.encode())?;
    // Write beside, then rename over: a crash mid-write must not destroy working credentials.
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, &blob).map_err(|_| CredError::Io)?;
    std::fs::rename(&tmp, &path).map_err(|_| CredError::Io)
}

/// Load and decrypt; `Ok(None)` when nothing is stored.
pub fn load() -> Result<Option<Creds>, CredError> {
    let Some(path) = file() else { return Ok(None) };
    let blob = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(CredError::Io),
    };
    Creds::decode(&unprotect(&blob)?).map(Some)
}

/// Remove the stored credentials (the panel's "delete / sign out" action).
pub fn delete() -> Result<(), CredError> {
    let Some(path) = file() else { return Ok(()) };
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(CredError::Io),
    }
}

#[cfg(windows)]
/// Extra entropy binding the blob to this feature; not a secret, DPAPI holds the key.
const ENTROPY: &[u8] = b"WinRust Cloud credentials v1";

#[cfg(windows)]
fn protect(plain: &[u8]) -> Result<Vec<u8>, CredError> {
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData};
    use windows_sys::Win32::Foundation::LocalFree;
    let input = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(CredError::Unreadable);
    }
    let blob = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData as _) };
    Ok(blob)
}

#[cfg(windows)]
fn unprotect(blob: &[u8]) -> Result<Vec<u8>, CredError> {
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData};
    use windows_sys::Win32::Foundation::LocalFree;
    let input = CRYPT_INTEGER_BLOB { cbData: blob.len() as u32, pbData: blob.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(CredError::Unreadable);
    }
    let plain = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData as _) };
    Ok(plain)
}

#[cfg(not(windows))]
fn protect(_plain: &[u8]) -> Result<Vec<u8>, CredError> {
    Err(CredError::Unsupported)
}

#[cfg(not(windows))]
fn unprotect(_blob: &[u8]) -> Result<Vec<u8>, CredError> {
    Err(CredError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn validation_matches_the_my_telegram_org_form() {
        assert!(Creds::new(1234567, HASH).is_ok());
        assert!(Creds::new(1234567, &HASH.to_uppercase()).is_ok()); // stored lowercase
        assert_eq!(Creds::new(0, HASH), Err(CredError::Invalid));
        assert_eq!(Creds::new(-1, HASH), Err(CredError::Invalid));
        assert_eq!(Creds::new(1, "short"), Err(CredError::Invalid));
        assert_eq!(Creds::new(1, &"z".repeat(32)), Err(CredError::Invalid));
    }

    #[test]
    fn encode_decode_roundtrip_and_garbage_refused() {
        let mut c = Creds::new(42, HASH).unwrap();
        assert_eq!(Creds::decode(&c.encode()).unwrap(), c);
        c.session_hex = "deadbeef".into();
        assert_eq!(Creds::decode(&c.encode()).unwrap(), c);
        assert_eq!(Creds::decode(b""), Err(CredError::Unreadable));
        assert_eq!(Creds::decode(b"v3\n42\n"), Err(CredError::Unreadable));
        assert_eq!(Creds::decode(b"v2\n42\n"), Err(CredError::Unreadable));
        assert_eq!(Creds::decode(&[0xff, 0xfe]), Err(CredError::Unreadable));
    }

    #[test]
    fn v1_records_still_decode_and_session_bytes_roundtrip() {
        let old = format!("v1\n42\n{HASH}\ndeadbeef\n");
        let c = Creds::decode(old.as_bytes()).unwrap();
        assert_eq!(c.channel_id, 0);
        assert_eq!(c.session_bytes().unwrap(), vec![0xde, 0xad, 0xbe, 0xef]);
        let mut c = Creds::new(42, HASH).unwrap();
        assert!(!c.has_session());
        c.set_session_bytes(&[0, 1, 254, 255]);
        c.channel_id = 123;
        c.channel_access_hash = -456;
        assert_eq!(Creds::decode(&c.encode()).unwrap(), c);
        c.clear_session();
        assert!(!c.has_session() && c.channel_id == 0 && c.api_id == 42);
    }

    #[test]
    fn debug_never_shows_values() {
        let c = Creds::new(424242, HASH).unwrap();
        let shown = format!("{c:?}");
        assert!(!shown.contains("424242") && !shown.contains(HASH), "{shown}");
    }
}
