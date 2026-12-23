//! Pure logic for the island's built-in screen recorder: its personal.txt
//! keys, the output size rule, and the MJPEG AVI writer.
//!
//! Why MJPEG AVI and not MP4/H.264: the workspace carries no video encoder
//! crate, and adding one (or shelling out to ffmpeg, which may not exist on
//! the user's PC) is a heavy dependency for a Tools-tab button. What the
//! workspace already has is a JPEG encoder — GDI+, the same one screenshots
//! use (`shot::encode`) — and GDI screen capture (`shot::copy_screen`).
//! MJPEG in an AVI container is exactly those two pieces joined: every frame
//! is a self-contained JPEG, so the writer below is a header, a stream of
//! `00dc` chunks and an index. The honest limits follow from that choice and
//! are shown in the UI: no audio track, a capped frame rate and width
//! (JPEG-per-frame at full resolution would eat a disk and a core), and a
//! file that grows far faster than an H.264 recording of the same scene.
//! Media Foundation could encode H.264 with no new crate, but it needs a
//! COM sink-writer pipeline, a hardware-encoder probe and its own failure
//! modes; that is a separate slice, not a silent swap inside this one.
//!
//! Nothing here touches Windows: the caller captures and JPEG-encodes frames
//! and hands the bytes in, so the container rules are testable on any host.

use std::io::{self, Seek, SeekFrom, Write};

/// Recorder settings from personal.txt. Recording itself is always off
/// until the user presses Start in the Tools tab; these keys only shape the
/// file that press produces. Defaults are deliberately modest (15 fps,
/// at most 1280 px wide) so a first recording is light on CPU and disk;
/// every value is clamped, so a hand-edited file cannot ask for 240 fps
/// at 8K and melt the machine.
#[derive(Clone, PartialEq, Debug)]
pub struct RecordConfig {
    pub fps: u32,
    pub max_width: u32,
    pub quality: u32,
    /// Output folder; empty means the caller's default (Videos\WinRust).
    pub dir: String,
}

impl Default for RecordConfig {
    fn default() -> RecordConfig {
        RecordConfig { fps: 15, max_width: 1280, quality: 80, dir: String::new() }
    }
}

/// Reads `island-record-fps` / `-width` / `-quality` / `-dir` out of a
/// personal.txt body. Tolerant like the rest of personal.txt: unknown keys
/// and bad values are ignored, the last value of a key wins. Pure.
pub fn parse_record_config(text: &str) -> RecordConfig {
    let mut c = RecordConfig::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "island-record-fps" => {
                if let Ok(x) = v.parse::<u32>() {
                    c.fps = x.clamp(1, 30);
                }
            }
            "island-record-width" => {
                if let Ok(x) = v.parse::<u32>() {
                    c.max_width = x.clamp(320, 3840);
                }
            }
            "island-record-quality" => {
                if let Ok(x) = v.parse::<u32>() {
                    c.quality = x.clamp(40, 95);
                }
            }
            "island-record-dir" => c.dir = v.chars().take(512).collect(),
            _ => {}
        }
    }
    c
}

/// The recorded size for a `sw`x`sh` screen under a width cap: never
/// upscaled, aspect kept, both sides even (JPEG and AVI players both prefer
/// it, and a later H.264 path would require it). A degenerate screen gives
/// (0, 0) so the caller can refuse instead of writing a broken file. Pure.
pub fn scaled_dims(sw: u32, sh: u32, max_width: u32) -> (u32, u32) {
    if sw == 0 || sh == 0 || max_width == 0 {
        return (0, 0);
    }
    let w = sw.min(max_width);
    let h = ((sh as u64 * w as u64 + sw as u64 / 2) / sw as u64) as u32;
    let even = |x: u32| (x & !1).max(2);
    (even(w), even(h.max(2)))
}

/// How many frames a recording of `elapsed_ms` at `fps` should hold by now.
/// The capture loop compares this with what it has written and duplicates
/// the last frame to fill a gap, so a slow encode stretches neither the
/// timeline nor the playback speed. Pure.
pub fn due_frames(elapsed_ms: u64, fps: u32) -> u64 {
    elapsed_ms.saturating_mul(fps.max(1) as u64) / 1000
}

/// `mm:ss`, or `h:mm:ss` past an hour: the recording clock the island shows.
pub fn fmt_elapsed(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// The classic AVI container stops being addressable well before 4 GB (the
/// RIFF size and every chunk offset are 32-bit, and many players give up
/// around 2 GB). The writer refuses a frame that would cross this line and
/// the caller finalises what it has instead of corrupting the file.
pub const MAX_AVI_BYTES: u64 = 1_900_000_000;

/// A streaming MJPEG AVI writer: header first (sizes patched at the end),
/// one `00dc` chunk per JPEG frame, an `idx1` index on finish. Frames are
/// written as they arrive — a recording never holds more than one frame and
/// the index in memory.
pub struct AviWriter<W: Write + Seek> {
    w: W,
    pos: u64,
    frames: u64,
    index: Vec<(u32, u32)>, // (chunk offset from the 'movi' fourcc, frame size)
    movi_fourcc: u64,
    movi_size_pos: u64,
    total_frames_pos: u64,
    stream_len_pos: u64,
    finished: bool,
}

impl<W: Write + Seek> AviWriter<W> {
    pub fn new(mut w: W, width: u32, height: u32, fps: u32) -> io::Result<AviWriter<W>> {
        let fps = fps.max(1);
        let mut pos = 0u64;
        let mut put = |w: &mut W, bytes: &[u8]| -> io::Result<u64> {
            let at = pos;
            w.write_all(bytes)?;
            pos += bytes.len() as u64;
            Ok(at)
        };
        let u32s = |vals: &[u32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
        put(&mut w, b"RIFF")?;
        put(&mut w, &0u32.to_le_bytes())?; // RIFF size, patched in finish
        put(&mut w, b"AVI ")?;
        put(&mut w, b"LIST")?;
        // hdrl payload: 'hdrl' + avih chunk (64) + LIST strl chunk (124)
        put(&mut w, &192u32.to_le_bytes())?;
        put(&mut w, b"hdrl")?;
        put(&mut w, b"avih")?;
        put(&mut w, &56u32.to_le_bytes())?;
        put(&mut w, &u32s(&[1_000_000 / fps, 0, 0, 0x10]))?; // µs/frame, max rate, padding, AVIF_HASINDEX
        let total_frames_pos = put(&mut w, &u32s(&[0, 0, 1, 0, width, height, 0, 0, 0, 0]))?; // frames(patch), initial, streams, buffer, w, h, reserved
        put(&mut w, b"LIST")?;
        put(&mut w, &116u32.to_le_bytes())?; // strl payload: 'strl' + strh chunk (64) + strf chunk (48)
        put(&mut w, b"strl")?;
        put(&mut w, b"strh")?;
        put(&mut w, &56u32.to_le_bytes())?;
        put(&mut w, b"vids")?;
        put(&mut w, b"MJPG")?;
        put(&mut w, &u32s(&[0, 0, 0, 1, fps, 0]))?; // flags, priority/language, initial, scale, rate, start
        let stream_len_pos = put(&mut w, &u32s(&[0, 0, 0xFFFF_FFFF, 0]))?; // length(patch), buffer, quality (-1 = default), sample size
        let frame_rect: Vec<u8> = [0i16, 0, width as i16, height as i16].iter().flat_map(|v| v.to_le_bytes()).collect();
        put(&mut w, &frame_rect)?;
        put(&mut w, b"strf")?;
        put(&mut w, &40u32.to_le_bytes())?;
        // BITMAPINFOHEADER: size, w, h, planes|bitcount, compression, image size, pels/m x2, colours x2
        put(&mut w, &u32s(&[40, width, height, 1 | (24 << 16)]))?;
        put(&mut w, b"MJPG")?;
        put(&mut w, &u32s(&[width.saturating_mul(height).saturating_mul(3), 0, 0, 0, 0]))?;
        put(&mut w, b"LIST")?;
        let movi_size_pos = put(&mut w, &0u32.to_le_bytes())?; // movi size, patched in finish
        let movi_fourcc = put(&mut w, b"movi")?;
        drop(put);
        Ok(AviWriter { w, pos, frames: 0, index: Vec::new(), movi_fourcc, movi_size_pos, total_frames_pos, stream_len_pos, finished: false })
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn bytes(&self) -> u64 {
        self.pos
    }

    /// Appends one JPEG frame. Refuses (without writing) a frame that would
    /// cross `MAX_AVI_BYTES`, so the caller can stop and finalise cleanly.
    pub fn write_frame(&mut self, jpeg: &[u8]) -> io::Result<()> {
        if self.finished || jpeg.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame after finish or empty"));
        }
        let chunk = 8 + jpeg.len() as u64 + (jpeg.len() as u64 & 1);
        if self.pos + chunk > MAX_AVI_BYTES {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "recording reached the AVI size limit"));
        }
        let offset = (self.pos - self.movi_fourcc) as u32;
        self.w.write_all(b"00dc")?;
        self.w.write_all(&(jpeg.len() as u32).to_le_bytes())?;
        self.w.write_all(jpeg)?;
        if jpeg.len() % 2 == 1 {
            self.w.write_all(&[0])?;
        }
        self.pos += chunk;
        self.frames += 1;
        self.index.push((offset, jpeg.len() as u32));
        Ok(())
    }

    /// Writes the index and patches every size/frame count. Returns the
    /// frame count. A second call is a no-op returning the same count, so a
    /// stop racing the size limit cannot corrupt the file.
    pub fn finish(&mut self) -> io::Result<u64> {
        if self.finished {
            return Ok(self.frames);
        }
        self.finished = true;
        let movi_end = self.pos;
        self.w.write_all(b"idx1")?;
        self.w.write_all(&((self.index.len() * 16) as u32).to_le_bytes())?;
        for (offset, size) in &self.index {
            self.w.write_all(b"00dc")?;
            self.w.write_all(&0x10u32.to_le_bytes())?; // AVIIF_KEYFRAME: every MJPEG frame is one
            self.w.write_all(&offset.to_le_bytes())?;
            self.w.write_all(&size.to_le_bytes())?;
        }
        let end = movi_end + 8 + self.index.len() as u64 * 16;
        let patch = |w: &mut W, at: u64, v: u32| -> io::Result<()> {
            w.seek(SeekFrom::Start(at))?;
            w.write_all(&v.to_le_bytes())
        };
        patch(&mut self.w, 4, (end - 8) as u32)?; // RIFF size
        patch(&mut self.w, self.movi_size_pos, (movi_end - self.movi_fourcc + 4) as u32)?;
        patch(&mut self.w, self.total_frames_pos, self.frames as u32)?;
        patch(&mut self.w, self.stream_len_pos, self.frames as u32)?;
        self.w.seek(SeekFrom::Start(end))?;
        self.w.flush()?;
        self.pos = end;
        Ok(self.frames)
    }

    pub fn into_inner(self) -> W {
        self.w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn config_defaults_and_clamps() {
        assert_eq!(parse_record_config(""), RecordConfig::default());
        let c = parse_record_config("island-record-fps=999\nisland-record-width=10\nisland-record-quality=100\nisland-record-dir=D:\\Rec\njunk=1\nisland-record-fps=24\n");
        assert_eq!((c.fps, c.max_width, c.quality), (24, 320, 95));
        assert_eq!(c.dir, "D:\\Rec");
        assert_eq!(parse_record_config("island-record-fps=abc").fps, 15);
    }

    #[test]
    fn scaled_dims_never_upscale_and_stay_even() {
        assert_eq!(scaled_dims(1920, 1080, 1280), (1280, 720));
        assert_eq!(scaled_dims(1366, 768, 1280), (1280, 720));
        assert_eq!(scaled_dims(800, 600, 1280), (800, 600));
        assert_eq!(scaled_dims(0, 1080, 1280), (0, 0));
        assert_eq!(scaled_dims(1919, 1079, 3840), (1918, 1078));
    }

    #[test]
    fn due_and_elapsed() {
        assert_eq!(due_frames(1000, 15), 15);
        assert_eq!(due_frames(66, 15), 0);
        assert_eq!(due_frames(67, 15), 1);
        assert_eq!(fmt_elapsed(0), "00:00");
        assert_eq!(fmt_elapsed(65_000), "01:05");
        assert_eq!(fmt_elapsed(3_661_000), "1:01:01");
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn avi_structure_round_trips() {
        let mut avi = AviWriter::new(Cursor::new(Vec::new()), 1280, 720, 15).unwrap();
        avi.write_frame(&[0xFF, 0xD8, 1, 2, 3]).unwrap(); // odd size: padded
        avi.write_frame(&[0xFF, 0xD8, 4, 5]).unwrap();
        assert_eq!(avi.finish().unwrap(), 2);
        assert_eq!(avi.finish().unwrap(), 2); // idempotent
        let b = avi.into_inner().into_inner();
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(u32_at(&b, 4) as usize, b.len() - 8);
        assert_eq!(&b[8..12], b"AVI ");
        assert_eq!(u32_at(&b, 16), 192); // hdrl LIST size
        let strl = b.windows(4).position(|w| w == b"strl").unwrap();
        assert_eq!(u32_at(&b, strl - 4), 116); // strl LIST size
        assert!(b.windows(4).any(|w| w == b"MJPG"));
        // avih total frames and strh length agree with what was written
        let avih = b.windows(4).position(|w| w == b"avih").unwrap();
        assert_eq!(u32_at(&b, avih + 8 + 16), 2);
        // both chunks and the index are present, index offsets land on chunks
        let movi = b.windows(4).position(|w| w == b"movi").unwrap();
        let idx = b.windows(4).position(|w| w == b"idx1").unwrap();
        assert_eq!(u32_at(&b, idx + 4), 32);
        for i in 0..2 {
            let off = u32_at(&b, idx + 8 + i * 16 + 8) as usize;
            assert_eq!(&b[movi + off..movi + off + 4], b"00dc");
        }
        assert_eq!(u32_at(&b, idx + 8 + 12), 5);
        assert_eq!(u32_at(&b, idx + 8 + 16 + 12), 4);
    }

    #[test]
    fn empty_frame_is_refused() {
        let mut avi = AviWriter::new(Cursor::new(Vec::new()), 320, 240, 15).unwrap();
        assert!(avi.write_frame(&[]).is_err());
        assert_eq!(avi.frames(), 0);
    }
}
