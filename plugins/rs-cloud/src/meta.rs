//! Drive metadata: one record per file, naming its chunk documents on Telegram.
//!
//! The record is what makes a pile of Telegram documents a drive: original name, size, content
//! hash (dedup + integrity), the chunk message ids in order, and the trash flag. It is stored as
//! a small text document in the user's own Telegram account (and cached locally), so the format
//! is a versioned, tab-separated line format a person can read and repair by hand:
//!
//! ```text
//! # WinRust Cloud drive v1
//! entry<TAB>id<TAB>name<TAB>size<TAB>sha256hex<TAB>modified-unix<TAB>trashed 0/1<TAB>chunk,chunk,...
//! ```
//! A chunk is `message_id:length`. Names are escaped (see `escape` in the crate root).

use crate::{escape, hash, unescape};

pub const HEADER: &str = "# WinRust Cloud drive v1";

/// One chunk document on Telegram: the message that carries it and its byte length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkRef {
    pub message_id: i64,
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// Unix seconds of the file's last change when it was uploaded.
    pub modified: i64,
    pub trashed: bool,
    /// Chunk documents in file order; empty only for a zero-byte file.
    pub chunks: Vec<ChunkRef>,
}

impl Entry {
    /// Sum of chunk lengths; must equal `size` for a complete entry.
    pub fn chunked_bytes(&self) -> u64 {
        // Saturating: a hostile record must not overflow-panic the helper.
        self.chunks.iter().fold(0u64, |acc, c| acc.saturating_add(c.len))
    }

    pub fn complete(&self) -> bool {
        self.chunked_bytes() == self.size
    }
}

/// A name the drive accepts: one path component, no separators or control characters,
/// not `.`/`..`, not empty. (Windows-invalid characters are the uploader's problem to report;
/// the drive itself only needs names it can store and hand back safely.)
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 255
        && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetaError {
    BadHeader,
    BadLine(usize),
    BadName,
    /// Chunk lengths do not add up to the entry size.
    SizeMismatch,
}

fn entry_line(e: &Entry) -> String {
    let chunks: Vec<String> = e.chunks.iter().map(|c| format!("{}:{}", c.message_id, c.len)).collect();
    format!(
        "entry\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        e.id,
        escape(&e.name),
        e.size,
        hash::hex(&e.sha256),
        e.modified,
        u8::from(e.trashed),
        chunks.join(",")
    )
}

/// Serialize the whole drive index. Entries are written in id order.
pub fn serialize(entries: &[Entry]) -> Result<String, MetaError> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by_key(|e| e.id);
    let mut out = String::from(HEADER);
    out.push('\n');
    for e in sorted {
        if !valid_name(&e.name) {
            return Err(MetaError::BadName);
        }
        if !e.complete() {
            return Err(MetaError::SizeMismatch);
        }
        out.push_str(&entry_line(e));
        out.push('\n');
    }
    Ok(out)
}

fn parse_entry(line: &str, at: usize) -> Result<Entry, MetaError> {
    let bad = || MetaError::BadLine(at);
    let f: Vec<&str> = line.split('\t').collect();
    if f.len() != 8 || f[0] != "entry" {
        return Err(bad());
    }
    let name = unescape(f[2]).ok_or_else(bad)?;
    if !valid_name(&name) {
        return Err(MetaError::BadName);
    }
    let mut chunks = Vec::new();
    if !f[7].is_empty() {
        for part in f[7].split(',') {
            let (id, len) = part.split_once(':').ok_or_else(bad)?;
            let chunk = ChunkRef {
                message_id: id.parse().map_err(|_| bad())?,
                len: len.parse().map_err(|_| bad())?,
            };
            // Telegram message ids are positive i32 and a planned chunk is never empty;
            // anything else is a corrupt or hostile record, refused here rather than
            // truncated into acting on a different message later.
            if chunk.message_id <= 0 || chunk.message_id > i64::from(i32::MAX) || chunk.len == 0 {
                return Err(bad());
            }
            chunks.push(chunk);
        }
    }
    let entry = Entry {
        id: f[1].parse().map_err(|_| bad())?,
        name,
        size: f[3].parse().map_err(|_| bad())?,
        sha256: hash::unhex(f[4]).ok_or_else(bad)?,
        modified: f[5].parse().map_err(|_| bad())?,
        trashed: match f[6] {
            "0" => false,
            "1" => true,
            _ => return Err(bad()),
        },
        chunks,
    };
    if entry.id == 0 || entry.id > (1 << 62) || !entry.complete() {
        return Err(MetaError::SizeMismatch);
    }
    Ok(entry)
}

/// Tolerant single-record parse for records already in a channel: Telegram clients may
/// show the tab separators as spaces, and a record copied through another client can lose
/// them entirely. Fields are taken from both ends, so a name with spaces still parses.
/// Only used to read existing records back; new records use the clean format in `drive`.
pub fn parse_tolerant(text: &str) -> Option<Entry> {
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 8 || f[0] != "entry" {
            continue;
        }
        let n = f.len();
        let name = unescape(&f[2..n - 5].join(" "))?;
        if !valid_name(&name) {
            return None;
        }
        let mut chunks = Vec::new();
        if f[n - 1] != "-" {
            for part in f[n - 1].split(',') {
                let (id, len) = part.split_once(':')?;
                let chunk = ChunkRef { message_id: id.parse().ok()?, len: len.parse().ok()? };
                if chunk.message_id <= 0 || chunk.message_id > i64::from(i32::MAX) || chunk.len == 0 {
                    return None;
                }
                chunks.push(chunk);
            }
        }
        let entry = Entry {
            id: f[1].parse().ok()?,
            name,
            size: f[n - 5].parse().ok()?,
            sha256: hash::unhex(f[n - 4])?,
            modified: f[n - 3].parse().ok()?,
            trashed: match f[n - 2] {
                "0" => false,
                "1" => true,
                _ => return None,
            },
            chunks,
        };
        if entry.id == 0 || entry.id > (1 << 62) || !entry.complete() {
            return None;
        }
        return Some(entry);
    }
    None
}

/// Parse a drive index. Strict on purpose: a corrupt index must fail loudly here, not turn into
/// silently missing files later. Unknown future versions are refused, not guessed at.
pub fn parse(text: &str) -> Result<Vec<Entry>, MetaError> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next() != Some(HEADER) {
        return Err(MetaError::BadHeader);
    }
    let mut out = Vec::new();
    for (i, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let entry = parse_entry(line, i + 2)?;
        if out.iter().any(|e: &Entry| e.id == entry.id) {
            return Err(MetaError::BadLine(i + 2)); // duplicate id: the index is corrupt
        }
        out.push(entry);
    }
    Ok(out)
}

/// The live (not trashed) entries, in name order for display.
pub fn visible(entries: &[Entry]) -> Vec<&Entry> {
    let mut v: Vec<&Entry> = entries.iter().filter(|e| !e.trashed).collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

/// Dedup: an existing live entry with the same size and content hash, if any. Uploading the
/// same bytes twice then costs one metadata record, not another copy on Telegram.
pub fn find_duplicate<'a>(entries: &'a [Entry], size: u64, sha256: &[u8; 32]) -> Option<&'a Entry> {
    entries.iter().find(|e| !e.trashed && e.size == size && &e.sha256 == sha256)
}

/// Next free entry id (ids are never reused, so a stale reference cannot hit a new file).
pub fn next_id(entries: &[Entry]) -> u64 {
    entries.iter().map(|e| e.id).max().unwrap_or(0) + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::sha256;

    fn entry(id: u64, name: &str, size: u64) -> Entry {
        Entry {
            id,
            name: name.into(),
            size,
            sha256: sha256(name.as_bytes()),
            modified: 1_700_000_000,
            trashed: false,
            chunks: if size == 0 { vec![] } else { vec![ChunkRef { message_id: 42, len: size }] },
        }
    }

    #[test]
    fn roundtrip_including_awkward_names_and_trash() {
        let mut trashed = entry(3, "old name (copy).txt", 10);
        trashed.trashed = true;
        trashed.chunks = vec![ChunkRef { message_id: 100123, len: 4 }, ChunkRef { message_id: 7, len: 6 }];
        let entries = vec![trashed, entry(1, "файл ☁.txt", 5), entry(2, "empty", 0)];
        let text = serialize(&entries).unwrap();
        let back = parse(&text).unwrap();
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].id, 1); // written in id order
        assert_eq!(back[2].name, "old name (copy).txt");
        assert!(back[2].trashed);
        assert_eq!(back[2].chunks[0].message_id, 100123);
        assert_eq!(serialize(&back).unwrap(), text); // stable
    }

    #[test]
    fn corrupt_indexes_are_refused() {
        assert_eq!(parse(""), Err(MetaError::BadHeader));
        assert_eq!(parse("# WinRust Cloud drive v2\n"), Err(MetaError::BadHeader));
        assert_eq!(parse(&format!("{HEADER}\ngarbage\n")), Err(MetaError::BadLine(2)));
        // Chunk lengths that do not add up to the size.
        let mut e = entry(1, "a", 10);
        e.chunks[0].len = 9;
        assert_eq!(serialize(&[e]), Err(MetaError::SizeMismatch));
        let line = format!("{HEADER}\nentry\t1\ta\t10\t{}\t0\t0\t42:9\n", hash::hex(&sha256(b"a")));
        assert_eq!(parse(&line), Err(MetaError::SizeMismatch));
        // Impossible chunk references are refused, not truncated into other messages.
        for chunks in ["-100123:10", "0:10", "4294967296:10", "42:0"] {
            let line = format!("{HEADER}\nentry\t1\ta\t10\t{}\t0\t0\t{chunks}\n", hash::hex(&sha256(b"a")));
            assert!(parse(&line).is_err(), "{chunks}");
        }
        // Duplicate ids.
        let one = serialize(&[entry(1, "a", 1)]).unwrap();
        let dup = format!("{one}{}", one.lines().nth(1).unwrap());
        assert!(matches!(parse(&dup), Err(MetaError::BadLine(_))));
    }

    #[test]
    fn names_are_single_components() {
        for ok in ["a.txt", "файл", ".hidden", "a b"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "a\nb", &"x".repeat(256)] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn dedup_and_visibility_skip_the_trash() {
        let mut gone = entry(1, "gone", 5);
        gone.trashed = true;
        let live = entry(2, "live", 5);
        let entries = vec![gone, live.clone()];
        // Same size, different hash: no dedup. Same hash but trashed: no dedup either.
        assert_eq!(find_duplicate(&entries, 5, &sha256(b"other")), None);
        assert_eq!(find_duplicate(&entries, 5, &sha256(b"gone")), None);
        assert_eq!(find_duplicate(&entries, 5, &live.sha256).map(|e| e.id), Some(2));
        assert_eq!(visible(&entries).len(), 1);
        assert_eq!(next_id(&entries), 3);
        assert_eq!(next_id(&[]), 1);
    }
}
