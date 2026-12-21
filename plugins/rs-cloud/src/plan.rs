//! Splitting a file into the pieces Telegram will carry.
//!
//! A Telegram document is capped per account (2 GiB free, 4 GiB Premium at the time of writing),
//! so a big file is uploaded as several chunk documents plus one metadata record (see `meta`).
//! Chunks are deliberately smaller than the cap: a failed chunk retries alone, and pause/resume
//! only ever re-sends the chunk in flight.

/// Default chunk size: large enough that chunk overhead stays negligible, small enough that
/// re-sending one after a drop is tolerable on a slow uplink.
pub const DEFAULT_CHUNK: u64 = 512 * 1024 * 1024;
/// Smallest chunk we will plan (below this the metadata would dwarf the data).
pub const MIN_CHUNK: u64 = 1024 * 1024;
/// Largest chunk we will plan: safely under Telegram's 2 GiB free-account document cap, so the
/// same plan works on free and Premium accounts.
pub const MAX_CHUNK: u64 = 1900 * 1024 * 1024;
/// Most chunks one file may have; keeps a hostile or corrupt size from planning forever.
pub const MAX_CHUNKS: u64 = 100_000;

/// One piece of a file: bytes `offset..offset + len`, uploaded as its own Telegram document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub index: u32,
    pub offset: u64,
    pub len: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// The file would need more than [`MAX_CHUNKS`] chunks at the requested size.
    TooManyChunks,
}

/// Clamp a requested chunk size into the supported range (0 means "the default").
pub fn chunk_size(requested: u64) -> u64 {
    if requested == 0 { DEFAULT_CHUNK } else { requested.clamp(MIN_CHUNK, MAX_CHUNK) }
}

/// Plan `size` bytes into consecutive chunks of at most `requested` bytes each.
/// An empty file plans to zero chunks: its metadata record alone represents it.
pub fn plan(size: u64, requested: u64) -> Result<Vec<Chunk>, PlanError> {
    let step = chunk_size(requested);
    let count = size.div_ceil(step);
    if count > MAX_CHUNKS {
        return Err(PlanError::TooManyChunks);
    }
    let mut out = Vec::with_capacity(count as usize);
    let mut offset = 0u64;
    while offset < size {
        let len = step.min(size - offset);
        out.push(Chunk { index: out.len() as u32, offset, len });
        offset += len;
    }
    Ok(out)
}

/// Whether the chunks already present (by index) complete a plan of `count` chunks, and which
/// indexes are still missing — the resume question after an interrupted upload.
pub fn missing(count: u32, present: &[u32]) -> Vec<u32> {
    (0..count).filter(|i| !present.contains(i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_small_files() {
        assert_eq!(plan(0, 0).unwrap(), vec![]);
        assert_eq!(plan(1, 0).unwrap(), vec![Chunk { index: 0, offset: 0, len: 1 }]);
        assert_eq!(plan(DEFAULT_CHUNK, 0).unwrap().len(), 1);
    }

    #[test]
    fn splits_cover_the_file_exactly() {
        let size = DEFAULT_CHUNK * 2 + 12345;
        let chunks = plan(size, 0).unwrap();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[2], Chunk { index: 2, offset: DEFAULT_CHUNK * 2, len: 12345 });
        assert_eq!(chunks.iter().map(|c| c.len).sum::<u64>(), size);
        for pair in chunks.windows(2) {
            assert_eq!(pair[0].offset + pair[0].len, pair[1].offset);
        }
    }

    #[test]
    fn five_gib_file_chunks_without_total_cap() {
        // TeleDrive behaviour: no per-file cap; a 5 GiB file is ten 512 MiB documents,
        // each safely under Telegram's per-document limit, covering the original size.
        let size = 5 * 1024 * 1024 * 1024u64;
        let chunks = plan(size, 0).unwrap();
        assert_eq!(chunks.len(), 10);
        assert!(chunks.iter().all(|c| c.len <= DEFAULT_CHUNK));
        assert_eq!(chunks.iter().map(|c| c.len).sum::<u64>(), size);
        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.index as usize, i);
            assert_eq!(c.offset, i as u64 * DEFAULT_CHUNK);
        }
        // Past 4 GiB Premium document cap too: still just more chunks.
        assert_eq!(plan(9 * 1024 * 1024 * 1024, 0).unwrap().len(), 18);
    }

    #[test]
    fn requested_size_is_clamped() {
        assert_eq!(chunk_size(0), DEFAULT_CHUNK);
        assert_eq!(chunk_size(10), MIN_CHUNK);
        assert_eq!(chunk_size(u64::MAX), MAX_CHUNK);
        assert_eq!(plan(MIN_CHUNK * 3, 10).unwrap().len(), 3);
    }

    #[test]
    fn absurd_files_are_refused_not_planned_forever() {
        assert_eq!(plan(u64::MAX, MIN_CHUNK), Err(PlanError::TooManyChunks));
        // Exactly at the cap still plans.
        assert_eq!(plan(MIN_CHUNK * MAX_CHUNKS, MIN_CHUNK).unwrap().len() as u64, MAX_CHUNKS);
    }

    #[test]
    fn missing_lists_only_the_gaps() {
        assert_eq!(missing(5, &[0, 2, 4]), vec![1, 3]);
        assert_eq!(missing(3, &[2, 1, 0, 0]), Vec::<u32>::new());
        assert_eq!(missing(0, &[]), Vec::<u32>::new());
        assert_eq!(missing(2, &[9]), vec![0, 1]); // stray indexes do not complete a plan
    }
}
