//! The drive index and its rules (Fase 7), independent of how Telegram is reached.
//!
//! Layout inside the user's private channel:
//! - one document message per chunk, caption `winrust-cloud chunk v1 entry=<id> index=<n>`;
//! - one text message per entry holding its [`meta`] record (name, size, hash, chunk message
//!   ids, trash flag). Trash/restore edits that message; purge deletes it plus the chunk
//!   messages no other entry references (deduped entries share chunks, so purge is refcounted).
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
/// A record travels as one Telegram text message, capped well under Telegram's message limit.
/// At the default 512 MiB chunk size this still covers files of well over 100 GiB.
pub const MAX_RECORD_BYTES: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveError {
    NoSuchEntry,
    BadName,
    /// The entry record does not fit one message (absurd chunk count).
    RecordTooLarge,
    /// Purge was asked for a live entry; trash it first, so one click cannot destroy data.
    NotTrashed,
}

/// The record text for one entry, as stored in its channel message.
pub fn record_text(entry: &Entry) -> Result<String, DriveError> {
    if !meta::valid_name(&entry.name) {
        return Err(DriveError::BadName);
    }
    let text = meta::serialize(std::slice::from_ref(entry)).map_err(|_| DriveError::BadName)?;
    if text.len() > MAX_RECORD_BYTES {
        return Err(DriveError::RecordTooLarge);
    }
    Ok(text)
}

/// Parse a channel message back into an entry; `None` for any message that is not exactly
/// one of our records (chunk captions, the user's own messages, future formats).
pub fn parse_record(text: &str) -> Option<Entry> {
    let mut entries = meta::parse(text).ok()?;
    if entries.len() == 1 {
        entries.pop()
    } else {
        None
    }
}

pub fn chunk_caption(entry_id: u64, index: u32) -> String {
    format!("winrust-cloud chunk v1 entry={entry_id} index={index}")
}

pub fn parse_chunk_caption(text: &str) -> Option<(u64, u32)> {
    let rest = text.strip_prefix("winrust-cloud chunk v1 entry=")?;
    let (id, index) = rest.split_once(" index=")?;
    Some((id.parse().ok()?, index.parse().ok()?))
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
        for foreign in ["", "hello", &chunk_caption(7, 0), "# WinRust Cloud drive v1\n", "# WinRust Cloud drive v9\nentry\t1\ta\t0\t00\t0\t0\t\n"] {
            assert_eq!(parse_record(foreign), None, "{foreign:?}");
        }
    }

    #[test]
    fn captions_roundtrip() {
        assert_eq!(parse_chunk_caption(&chunk_caption(123, 4)), Some((123, 4)));
        assert_eq!(parse_chunk_caption("winrust-cloud chunk v1 entry=x index=0"), None);
        assert_eq!(parse_chunk_caption("photo from holiday"), None);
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
        let scanned = [(10, chunk_caption(1, 0)), (11, chunk_caption(9, 0)), (12, "holiday photo".into())];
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
            let msg = send(&mut channel, chunk_caption(entry_id, chunk.index), bytes);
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
