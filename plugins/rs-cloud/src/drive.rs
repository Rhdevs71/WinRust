//! The drive index and its rules (Fase 7), independent of how Telegram is reached.
//!
//! Layout inside the user's private channel:
//! - one document message per part, named `<file>.partNN` and captioned in plain words
//!   (`<file> — part 1 of 10`);
//! - one text message per entry naming the file, its original size and part count.
//!   Trash/restore edits that message; purge deletes it plus the part messages no other
//!   entry references (deduped entries share parts, so purge is refcounted).
//!
//! The machine data the parser needs (ids, hash, part list) travels invisibly inside those
//! messages, encoded in zero-width characters after the readable text — nothing technical
//! is shown to the user. Records and captions written by older builds still parse.
//!
//! Browsing scans the channel and ingests every record message; the newest record for an id
//! wins, so a crash between sending a replacement record and deleting the old one still reads
//! correctly. Everything here is pure and unit-tested with an in-memory fake channel; the
//! helper's Telegram layer only moves bytes and messages.

use crate::meta::{self, Entry};
use std::collections::BTreeMap;

/// Title of the private channel the drive lives in. Created by the helper on first use,
/// never public (no username), and recognized again by title + creator + stored id.
pub const CHANNEL_TITLE: &str = "TeleDrive";
/// Title channels created before the TeleDrive rename carry; still recognized so an
/// existing signed-in drive keeps working untouched.
pub const LEGACY_CHANNEL_TITLE: &str = "WinRust Cloud";

pub fn is_channel_title(title: &str) -> bool {
    title == CHANNEL_TITLE || title == LEGACY_CHANNEL_TITLE
}
/// About text set at creation, so the user can see in Telegram what the channel is for.
pub const CHANNEL_ABOUT: &str = "TeleDrive: files stored by WinRust in your own Telegram account. Do not edit or delete messages here by hand.";
/// A record travels as one Telegram text message, capped well under Telegram's message
/// limit (counted in characters, as Telegram counts). At the default 512 MiB part size
/// this still covers files of well over 100 GiB.
pub const MAX_RECORD_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveError {
    NoSuchEntry,
    BadName,
    /// The entry record does not fit one message (absurd chunk count).
    RecordTooLarge,
    /// Purge was asked for a live entry; trash it first, so one click cannot destroy data.
    NotTrashed,
}

// ---------- invisible machine data ----------
//
// Payloads are binary, checksummed, and written in zero-width characters after the
// readable text. Telegram shows only the plain words; the parser reads the payload back.
// If a client ever strips the invisible characters, the readable text and the `.partNN`
// document names still identify the parts, and complete uploads are recovered by scan.

const HIDDEN_MARK: &str = "\u{2063}\u{2063}";
const HIDDEN_DIGITS: [char; 4] = ['\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}'];

fn hidden_encode(payload: &[u8]) -> String {
    let mut bytes = payload.to_vec();
    bytes.push(bytes.iter().fold(0x5au8, |acc, b| acc ^ b.rotate_left(1)));
    let mut out = String::from(HIDDEN_MARK);
    for byte in bytes {
        for shift in [6, 4, 2, 0] {
            out.push(HIDDEN_DIGITS[((byte >> shift) & 3) as usize]);
        }
    }
    out
}

fn hidden_decode(text: &str) -> Option<Vec<u8>> {
    let start = text.find(HIDDEN_MARK)? + HIDDEN_MARK.len();
    let mut bytes = Vec::new();
    let mut acc = 0u8;
    let mut digits = 0;
    for c in text[start..].chars() {
        let Some(d) = HIDDEN_DIGITS.iter().position(|&h| h == c) else { break };
        acc = (acc << 2) | d as u8;
        digits += 1;
        if digits == 4 {
            bytes.push(acc);
            acc = 0;
            digits = 0;
        }
    }
    let check = bytes.pop()?;
    if bytes.is_empty() || bytes.iter().fold(0x5au8, |a, b| a ^ b.rotate_left(1)) != check {
        return None;
    }
    Some(bytes)
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self.bytes.get(self.at)?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    fn byte(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(b)
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let out = self.bytes.get(self.at..self.at + n)?;
        self.at += n;
        Some(out)
    }
    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}

fn human_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The record text for one entry, as stored in its channel message: plain words for the
/// user, invisible payload for the parser.
pub fn record_text(entry: &Entry) -> Result<String, DriveError> {
    if !meta::valid_name(&entry.name) {
        return Err(DriveError::BadName);
    }
    let mut payload = vec![b'R'];
    put_varint(&mut payload, entry.id);
    put_varint(&mut payload, entry.size);
    put_varint(&mut payload, entry.modified as u64);
    payload.push(u8::from(entry.trashed));
    payload.extend_from_slice(&entry.sha256);
    put_varint(&mut payload, entry.chunks.len() as u64);
    for chunk in &entry.chunks {
        put_varint(&mut payload, chunk.message_id as u64);
        put_varint(&mut payload, chunk.len);
    }
    put_varint(&mut payload, entry.name.len() as u64);
    payload.extend_from_slice(entry.name.as_bytes());
    let parts = entry.chunks.len();
    let part_word = if parts == 1 { "part" } else { "parts" };
    let trash = if entry.trashed { " · In the trash" } else { "" };
    let text = format!(
        "{}\n{} · {} {}{}\nStored in TeleDrive. Please do not edit this message.\n{}",
        entry.name,
        human_size(entry.size),
        parts,
        part_word,
        trash,
        hidden_encode(&payload)
    );
    if text.chars().count() > MAX_RECORD_CHARS {
        return Err(DriveError::RecordTooLarge);
    }
    Ok(text)
}

/// Parse a channel message back into an entry; `None` for any message that is not one of
/// our records. New records read their invisible payload; older records (tab-separated or
/// space-separated) still parse, so files uploaded by earlier builds stay listed.
pub fn parse_record(text: &str) -> Option<Entry> {
    if let Some(payload) = hidden_decode(text) {
        if let Some(entry) = parse_record_payload(&payload) {
            return Some(entry);
        }
    }
    let mut entries = meta::parse(text).ok().unwrap_or_default();
    if entries.len() == 1 {
        return entries.pop();
    }
    meta::parse_tolerant(text)
}

fn parse_record_payload(payload: &[u8]) -> Option<Entry> {
    let mut r = Reader { bytes: payload, at: 0 };
    if r.byte()? != b'R' {
        return None;
    }
    let id = r.varint()?;
    let size = r.varint()?;
    let modified = r.varint()? as i64;
    let trashed = match r.byte()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let sha256: [u8; 32] = r.take(32)?.try_into().ok()?;
    let count = r.varint()?;
    if count > 100_000 {
        return None;
    }
    let mut chunks = Vec::new();
    for _ in 0..count {
        let message_id = r.varint()? as i64;
        let len = r.varint()?;
        if message_id <= 0 || message_id > i64::from(i32::MAX) || len == 0 {
            return None;
        }
        chunks.push(meta::ChunkRef { message_id, len });
    }
    let name_len = r.varint()? as usize;
    let name = String::from_utf8(r.take(name_len)?.to_vec()).ok()?;
    if !r.done() || id == 0 || id > (1 << 62) || !meta::valid_name(&name) {
        return None;
    }
    let entry = Entry { id, name, size, sha256, modified, trashed, chunks };
    entry.complete().then_some(entry)
}

/// What one part message carries, for listing recovery when its record is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkInfo {
    pub entry_id: u64,
    pub index: u32,
    pub total: u32,
    pub size: u64,
    pub sha256: [u8; 32],
    pub modified: i64,
}

/// Document name for one part: the original name plus its part number, the way other
/// Telegram drives name split files (`SwiftBackup.zip.part01`).
pub fn chunk_doc_name(name: &str, index: u32, total: u32) -> String {
    let width = total.to_string().len().max(2);
    format!("{name}.part{:0width$}", index + 1)
}

/// Split a part document name back into the original name and zero-based part index.
pub fn parse_part_doc_name(doc_name: &str) -> Option<(&str, u32)> {
    let (base, number) = doc_name.rsplit_once(".part")?;
    if base.is_empty() || number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = number.parse().ok()?;
    (n >= 1).then_some((base, n - 1))
}

/// Caption for one part message: plain words, invisible payload.
#[allow(clippy::too_many_arguments)]
pub fn chunk_caption(name: &str, entry_id: u64, index: u32, total: u32, size: u64, sha256: &[u8; 32], modified: i64) -> String {
    let mut payload = vec![b'C'];
    put_varint(&mut payload, entry_id);
    put_varint(&mut payload, u64::from(index));
    put_varint(&mut payload, u64::from(total));
    put_varint(&mut payload, size);
    put_varint(&mut payload, modified as u64);
    payload.extend_from_slice(sha256);
    format!("{name} — part {} of {}\n{}", index + 1, total, hidden_encode(&payload))
}

pub fn parse_chunk_info(text: &str) -> Option<ChunkInfo> {
    let payload = hidden_decode(text)?;
    let mut r = Reader { bytes: &payload, at: 0 };
    if r.byte()? != b'C' {
        return None;
    }
    let info = ChunkInfo {
        entry_id: r.varint()?,
        index: u32::try_from(r.varint()?).ok()?,
        total: u32::try_from(r.varint()?).ok()?,
        size: r.varint()?,
        modified: r.varint()? as i64,
        sha256: r.take(32)?.try_into().ok()?,
    };
    if !r.done() || info.entry_id == 0 || info.total == 0 || info.index >= info.total {
        return None;
    }
    Some(info)
}

/// Entry id + part index from a part caption, new or older format.
pub fn parse_chunk_caption(text: &str) -> Option<(u64, u32)> {
    if let Some(info) = parse_chunk_info(text) {
        return Some((info.entry_id, info.index));
    }
    let rest = text.strip_prefix("winrust-cloud chunk v1 entry=")?;
    let (id, index) = rest.split_once(" index=")?;
    Some((id.parse().ok()?, index.parse().ok()?))
}

/// One part message seen while scanning the channel.
#[derive(Clone, Debug)]
pub struct ChunkSeen {
    pub message_id: i64,
    pub caption: String,
    pub doc_name: String,
    pub doc_len: u64,
}

/// Entries whose parts are all in the channel but whose record message is missing or
/// unreadable: a completed upload must never stay invisible. The record is rebuilt from
/// the parts themselves; the caller writes it back so the file is listed for good.
pub fn recover_entries(index: &DriveIndex, seen: &[ChunkSeen], uploading: &std::collections::HashSet<u64>) -> Vec<Entry> {
    let mut groups: BTreeMap<u64, Vec<(&ChunkInfo, &ChunkSeen)>> = BTreeMap::new();
    let mut infos: Vec<(ChunkInfo, &ChunkSeen)> = Vec::new();
    for part in seen {
        if let Some(info) = parse_chunk_info(&part.caption) {
            infos.push((info, part));
        }
    }
    for (info, part) in &infos {
        groups.entry(info.entry_id).or_default().push((info, part));
    }
    let mut recovered = Vec::new();
    for (entry_id, parts) in groups {
        if index.get(entry_id).is_some() || uploading.contains(&entry_id) {
            continue;
        }
        let first = parts[0].0;
        if parts.len() as u32 != first.total
            || parts.iter().any(|(i, _)| i.total != first.total || i.size != first.size || i.sha256 != first.sha256)
        {
            continue;
        }
        let mut ordered: Vec<Option<&ChunkSeen>> = vec![None; first.total as usize];
        let mut ok = true;
        for (info, part) in &parts {
            let slot = &mut ordered[info.index as usize];
            if slot.is_some() || part.doc_len == 0 {
                ok = false;
                break;
            }
            *slot = Some(part);
        }
        if !ok || ordered.iter().any(|s| s.is_none()) {
            continue;
        }
        let chunks: Vec<meta::ChunkRef> = ordered
            .iter()
            .map(|s| {
                let s = s.unwrap();
                meta::ChunkRef { message_id: s.message_id, len: s.doc_len }
            })
            .collect();
        let name = ordered[0]
            .and_then(|s| parse_part_doc_name(&s.doc_name).map(|(base, _)| base.to_string()))
            .filter(|n| meta::valid_name(n));
        let Some(name) = name else { continue };
        let entry = Entry { id: entry_id, name, size: first.size, sha256: first.sha256, modified: first.modified, trashed: false, chunks };
        if entry.complete() {
            recovered.push(entry);
        }
    }
    recovered
}

/// What an upload of these bytes should do, given the current index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadDecision {
    /// Same size and hash already live in the drive: record a second entry pointing at the
    /// same chunks, upload nothing.
    Duplicate(u64),
    New,
}

pub fn upload_decision(entries: &[Entry], size: u64, sha256: &[u8; 32]) -> UploadDecision {
    match meta::find_duplicate(entries, size, sha256) {
        Some(e) => UploadDecision::Duplicate(e.id),
        None => UploadDecision::New,
    }
}

/// The in-memory index: entries plus the channel message holding each record.
#[derive(Clone, Debug, Default)]
pub struct DriveIndex {
    entries: BTreeMap<u64, Entry>,
    record_msg: BTreeMap<u64, i64>,
}

impl DriveIndex {
    pub fn new() -> Self {
        DriveIndex::default()
    }

    /// Ingest one record found while scanning the channel. The highest message id wins, so
    /// scan order does not matter and a stale duplicate record cannot resurrect old state.
    pub fn ingest(&mut self, message_id: i64, entry: Entry) {
        let wins = self.record_msg.get(&entry.id).is_none_or(|&old| message_id >= old);
        if wins {
            self.record_msg.insert(entry.id, message_id);
            self.entries.insert(entry.id, entry);
        }
    }

    /// Record a change we just made ourselves (sent or edited the record message).
    pub fn upsert(&mut self, message_id: i64, entry: Entry) {
        self.record_msg.insert(entry.id, message_id);
        self.entries.insert(entry.id, entry);
    }

    /// List a recovered entry whose record message has not been written back yet.
    pub fn insert_recovered(&mut self, entry: Entry) {
        self.entries.insert(entry.id, entry);
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.remove(&id);
        self.record_msg.remove(&id);
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.get(&id)
    }

    pub fn record_message(&self, id: u64) -> Option<i64> {
        self.record_msg.get(&id).copied()
    }

    pub fn all(&self) -> Vec<&Entry> {
        self.entries.values().collect()
    }

    /// Live entries in display order, or the trash when `trashed` is set.
    pub fn listing(&self, trashed: bool) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.values().filter(|e| e.trashed == trashed).collect();
        v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
        v
    }

    pub fn next_id(&self) -> u64 {
        self.entries.keys().max().copied().unwrap_or(0) + 1
    }

    /// The entry as it should be stored after trashing/restoring; the caller edits the
    /// record message, then `upsert`s. Nothing changes locally until Telegram accepted it.
    pub fn with_trashed(&self, id: u64, trashed: bool) -> Result<Entry, DriveError> {
        let mut entry = self.get(id).cloned().ok_or(DriveError::NoSuchEntry)?;
        entry.trashed = trashed;
        Ok(entry)
    }

    /// Messages to delete to purge a trashed entry for good: its record message plus every
    /// chunk message no other entry (live or trashed) still references. A deduped twin keeps
    /// its chunks; purging one copy can never break the other.
    pub fn purge_plan(&self, id: u64) -> Result<Vec<i64>, DriveError> {
        let entry = self.get(id).ok_or(DriveError::NoSuchEntry)?;
        if !entry.trashed {
            return Err(DriveError::NotTrashed);
        }
        let mut messages = Vec::new();
        if let Some(record) = self.record_message(id) {
            messages.push(record);
        }
        for chunk in &entry.chunks {
            let shared = self
                .entries
                .values()
                .filter(|e| e.id != id)
                .any(|e| e.chunks.iter().any(|c| c.message_id == chunk.message_id));
            if !shared && !messages.contains(&chunk.message_id) {
                messages.push(chunk.message_id);
            }
        }
        Ok(messages)
    }

    /// Chunk messages found in the channel that no entry references: leftovers of an upload
    /// that died before its record was written. Reported, never auto-deleted — the user (or a
    /// future cleanup command) decides.
    pub fn orphans<'a>(&self, scanned: impl Iterator<Item = (i64, &'a str)>) -> Vec<i64> {
        let referenced: Vec<i64> = self.entries.values().flat_map(|e| e.chunks.iter().map(|c| c.message_id)).collect();
        scanned
            .filter(|(msg, caption)| parse_chunk_caption(caption).is_some() && !referenced.contains(msg))
            .map(|(msg, _)| msg)
            .collect()
    }
}

/// A download may only ever write one plain file name inside the chosen folder: the name in
/// the record is data from the network, not a path.
pub fn safe_download_name(name: &str) -> Option<&str> {
    if !meta::valid_name(name) || name.ends_with('.') || name.ends_with(' ') {
        return None;
    }
    // Windows-invalid characters and device names: a record is network data, and `CON`
    // must never become a device open or a rename that fails after the download.
    if name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
        return None;
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9") {
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{sha256, Sha256};
    use crate::meta::ChunkRef;
    use crate::plan;
    use std::collections::HashMap;

    fn entry(id: u64, name: &str, size: u64, chunks: Vec<ChunkRef>) -> Entry {
        Entry { id, name: name.into(), size, sha256: sha256(name.as_bytes()), modified: 1_700_000_000, trashed: false, chunks }
    }

    #[test]
    fn record_roundtrip_and_foreign_messages_ignored() {
        let e = entry(7, "файл ☁.bin", 10, vec![ChunkRef { message_id: 42, len: 10 }]);
        let text = record_text(&e).unwrap();
        assert_eq!(parse_record(&text), Some(e));
        for foreign in ["", "hello", &chunk_caption("a.bin", 7, 0, 1, 10, &sha256(b"a"), 0), "# WinRust Cloud drive v1\n", "# WinRust Cloud drive v9\nentry\t1\ta\t0\t00\t0\t0\t\n"] {
            assert_eq!(parse_record(foreign), None, "{foreign:?}");
        }
    }

    #[test]
    fn captions_roundtrip() {
        let hash = sha256(b"SwiftBackup.zip");
        let caption = chunk_caption("SwiftBackup.zip", 123, 4, 10, 4_600_000_000, &hash, 1_700_000_000);
        assert_eq!(parse_chunk_caption(&caption), Some((123, 4)));
        let info = parse_chunk_info(&caption).unwrap();
        assert_eq!((info.total, info.size, info.sha256), (10, 4_600_000_000, hash));
        // What the user sees is plain words: no version tags, no field names, no codes.
        let visible: String = caption.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{2063}')).collect();
        assert_eq!(visible.trim(), "SwiftBackup.zip — part 5 of 10");
        // Captions written by older builds still parse.
        assert_eq!(parse_chunk_caption("winrust-cloud chunk v1 entry=9 index=2"), Some((9, 2)));
        assert_eq!(parse_chunk_caption("winrust-cloud chunk v1 entry=x index=0"), None);
        assert_eq!(parse_chunk_caption("photo from holiday"), None);
    }

    #[test]
    fn part_names_and_record_text_are_plain() {
        assert_eq!(chunk_doc_name("SwiftBackup.zip", 0, 10), "SwiftBackup.zip.part01");
        assert_eq!(chunk_doc_name("SwiftBackup.zip", 9, 10), "SwiftBackup.zip.part10");
        assert_eq!(parse_part_doc_name("SwiftBackup.zip.part10"), Some(("SwiftBackup.zip", 9)));
        assert_eq!(parse_part_doc_name("SwiftBackup.zip"), None);
        let e = entry(1, "SwiftBackup.zip", 4_600_000_000, (0..10).map(|i| ChunkRef { message_id: 10 + i, len: 460_000_000 }).collect());
        let text = record_text(&e).unwrap();
        let visible: String = text.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{2063}')).collect();
        assert!(visible.starts_with("SwiftBackup.zip\n4.6 GB · 10 parts\n"), "{visible}");
        for banned in ["v1", "entry=", "index=", "winrust-cloud", "chunk"] {
            assert!(!visible.to_lowercase().contains(banned), "{banned} in {visible}");
        }
        assert_eq!(parse_record(&text), Some(e));
    }

    #[test]
    fn old_records_still_parse_tabs_or_spaces() {
        let e = entry(1, "SwiftBackup.zip", 10, vec![ChunkRef { message_id: 42, len: 10 }]);
        let legacy = meta::serialize(std::slice::from_ref(&e)).unwrap();
        assert_eq!(parse_record(&legacy), Some(e.clone()));
        // The same record with tabs flattened to spaces, as another client might store it.
        assert_eq!(parse_record(&legacy.replace('\t', " ")), Some(e));
    }

    #[test]
    fn complete_upload_without_record_is_recovered() {
        let hash = sha256(b"big");
        let seen: Vec<ChunkSeen> = (0..3)
            .map(|i| ChunkSeen {
                message_id: 10 + i64::from(i),
                caption: chunk_caption("big.zip", 5, i, 3, 25, &hash, 7),
                doc_name: chunk_doc_name("big.zip", i, 3),
                doc_len: if i == 2 { 5 } else { 10 },
            })
            .collect();
        let index = DriveIndex::new();
        let recovered = recover_entries(&index, &seen, &Default::default());
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].name, "big.zip");
        assert_eq!(recovered[0].chunks.len(), 3);
        // An incomplete set and an in-flight upload are not recovered.
        assert!(recover_entries(&index, &seen[..2], &Default::default()).is_empty());
        assert!(recover_entries(&index, &seen, &[5].into_iter().collect()).is_empty());
    }

    #[test]
    fn newest_record_wins_regardless_of_scan_order() {
        let live = entry(1, "a.txt", 3, vec![ChunkRef { message_id: 10, len: 3 }]);
        let mut trashed = live.clone();
        trashed.trashed = true;
        for order in [[(50, trashed.clone()), (40, live.clone())], [(40, live), (50, trashed)]] {
            let mut index = DriveIndex::new();
            for (msg, e) in order {
                index.ingest(msg, e);
            }
            assert!(index.get(1).unwrap().trashed);
            assert_eq!(index.record_message(1), Some(50));
            assert!(index.listing(false).is_empty());
            assert_eq!(index.listing(true).len(), 1);
        }
    }

    #[test]
    fn purge_is_refcounted_across_deduped_twins() {
        let chunks = vec![ChunkRef { message_id: 10, len: 3 }, ChunkRef { message_id: 11, len: 2 }];
        let mut a = entry(1, "a.bin", 5, chunks.clone());
        let b = entry(2, "b.bin", 5, chunks);
        a.trashed = true;
        let mut index = DriveIndex::new();
        index.ingest(100, a);
        index.ingest(101, b);
        // Only the record goes; the twin still needs both chunks.
        assert_eq!(index.purge_plan(1).unwrap(), vec![100]);
        // A live entry cannot be purged directly.
        assert_eq!(index.purge_plan(2), Err(DriveError::NotTrashed));
        assert_eq!(index.purge_plan(99), Err(DriveError::NoSuchEntry));
        // Once the twin is gone too, chunks are freed.
        index.remove(2);
        assert_eq!(index.purge_plan(1).unwrap(), vec![100, 10, 11]);
    }

    #[test]
    fn dedup_decision_and_orphans() {
        let e = entry(1, "a.bin", 5, vec![ChunkRef { message_id: 10, len: 5 }]);
        let entries = vec![e.clone()];
        assert_eq!(upload_decision(&entries, 5, &e.sha256), UploadDecision::Duplicate(1));
        assert_eq!(upload_decision(&entries, 5, &sha256(b"other")), UploadDecision::New);
        let mut index = DriveIndex::new();
        index.ingest(100, e);
        let scanned = [(10, chunk_caption("a.bin", 1, 0, 1, 5, &sha256(b"a"), 0)), (11, chunk_caption("b.bin", 9, 0, 1, 5, &sha256(b"b"), 0)), (12, "holiday photo".into())];
        let orphans = index.orphans(scanned.iter().map(|(m, c)| (*m, c.as_str())));
        assert_eq!(orphans, vec![11]);
    }

    #[test]
    fn download_names_cannot_escape_the_folder() {
        assert_eq!(safe_download_name("report.pdf"), Some("report.pdf"));
        for bad in ["../evil", "a/b", "a\\b", "..", ".", "name.", "name ", "", "CON", "con.txt", "NUL", "com1.bin", "a:b", "a?b", "a|b"] {
            assert_eq!(safe_download_name(bad), None, "{bad:?}");
        }
    }

    /// The whole drive loop against an in-memory fake channel: split a file into chunk
    /// messages, write the record, scan it back, dedup a second copy, trash, restore,
    /// download and verify the hash, then purge. This is the contract the Telegram layer
    /// has to satisfy, proven without an account.
    #[test]
    fn full_drive_loop_on_a_fake_channel() {
        // Fake channel: message id -> (caption or record text, document bytes).
        let mut channel: HashMap<i64, (String, Vec<u8>)> = HashMap::new();
        let mut next_msg = 1i64;
        let mut send = |channel: &mut HashMap<i64, (String, Vec<u8>)>, text: String, bytes: Vec<u8>| {
            let id = next_msg;
            next_msg += 1;
            channel.insert(id, (text, bytes));
            id
        };
        // 2.5 MiB at the 1 MiB minimum chunk size plans to three chunks.
        let data: Vec<u8> = (0..(2 * 1024 * 1024 + 512 * 1024)).map(|i| (i * 31 % 251) as u8).collect();
        let hash = sha256(&data);

        let mut index = DriveIndex::new();
        let entry_id = index.next_id();
        let mut refs = Vec::new();
        for chunk in plan::plan(data.len() as u64, plan::MIN_CHUNK).unwrap() {
            let bytes = data[chunk.offset as usize..(chunk.offset + chunk.len) as usize].to_vec();
            let msg = send(&mut channel, chunk_caption("big.bin", entry_id, chunk.index, 3, data.len() as u64, &hash, 1_700_000_000), bytes);
            refs.push(ChunkRef { message_id: msg, len: chunk.len });
        }
        assert_eq!(refs.len(), 3);
        let mut e = entry(entry_id, "big.bin", data.len() as u64, refs);
        e.sha256 = hash;
        let record_msg = send(&mut channel, record_text(&e).unwrap(), Vec::new());
        index.upsert(record_msg, e.clone());

        // Browse: a fresh index rebuilt only from scanning the channel finds the file.
        let mut scanned = DriveIndex::new();
        for (msg, (text, _)) in &channel {
            if let Some(found) = parse_record(text) {
                scanned.ingest(*msg, found);
            }
        }
        assert_eq!(scanned.listing(false).len(), 1);
        assert_eq!(scanned.get(entry_id), Some(&e));

        // Dedup: the same bytes under a new name upload nothing, share the chunks.
        assert_eq!(upload_decision(&scanned.all().into_iter().cloned().collect::<Vec<_>>(), data.len() as u64, &hash), UploadDecision::Duplicate(entry_id));
        let mut twin = e.clone();
        twin.id = scanned.next_id();
        twin.name = "copy of big.bin".into();
        let twin_msg = send(&mut channel, record_text(&twin).unwrap(), Vec::new());
        scanned.upsert(twin_msg, twin);

        // Download the twin: chunks in record order reassemble to the original bytes.
        let mut back = Vec::new();
        let mut hasher = Sha256::new();
        for chunk in &scanned.get(2).unwrap().chunks {
            let bytes = &channel[&chunk.message_id].1;
            assert_eq!(bytes.len() as u64, chunk.len);
            hasher.update(bytes);
            back.extend_from_slice(bytes);
        }
        assert_eq!(back, data);
        assert_eq!(hasher.finish(), hash);

        // Trash edits the record; a rescan sees it in the trash, not the listing.
        let trashed = scanned.with_trashed(entry_id, true).unwrap();
        channel.get_mut(&record_msg).unwrap().0 = record_text(&trashed).unwrap();
        scanned.upsert(record_msg, trashed);
        assert_eq!(scanned.listing(false).len(), 1); // the twin
        assert_eq!(scanned.listing(true).len(), 1);

        // Purge the trashed original: record only, twin keeps the chunks alive.
        let plan_msgs = scanned.purge_plan(entry_id).unwrap();
        assert_eq!(plan_msgs, vec![record_msg]);
        for msg in plan_msgs {
            channel.remove(&msg);
        }
        scanned.remove(entry_id);
        assert!(channel.contains_key(&scanned.get(2).unwrap().chunks[0].message_id));

        // Trash + purge the twin: now the chunks go too, channel ends empty.
        let trashed = scanned.with_trashed(2, true).unwrap();
        scanned.upsert(twin_msg, trashed);
        for msg in scanned.purge_plan(2).unwrap() {
            channel.remove(&msg);
        }
        assert!(channel.is_empty());
    }
}
