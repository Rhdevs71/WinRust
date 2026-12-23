//! Compress a photo or PDF to an upload limit: 200 KB, 500 KB, 1 MB or
//! 2 MB (decimal, as upload portals count), with an honest result when
//! the limit cannot be reached.
//!
//! Photo: the workspace has no image crate in `winrust-common` (the
//! `image` crate lives in chrome-rs/oxid-settings only), but Windows
//! itself is the encoder here: GDI+ decodes JPEG/PNG/BMP/GIF/TIFF/WebP
//! and encodes JPEG with a quality parameter, the same path screenshots
//! and the recorder already use. The search is adaptive and bounded
//! (at most [`MAX_ATTEMPTS`] encodes): quality first at full size, then
//! a resize step sized from the measured ratio, then quality again, so
//! resolution is only spent when quality alone cannot reach the target.
//! EXIF orientation is applied before encoding (the output carries no
//! EXIF, so an unrotated phone photo would come out sideways), and
//! transparency is flattened on white, not black. The outcome carries
//! the exact bytes, dimensions and quality chosen, so the UI can show a
//! real preview thumbnail and send those same bytes.
//!
//! PDF: there is no PDF library in the workspace, so this does the
//! lossless work that is safe without one and says so: unreachable
//! objects (leftovers of incremental saves) are dropped, FlateDecode
//! streams are recompressed harder, uncompressed streams gain
//! FlateDecode when that shrinks them, and the file is rebuilt with a
//! fresh cross-reference table. Embedded JPEG images are never
//! re-encoded (that would be a lossy decode/re-encode of every picture
//! in the document); when they dominate, the target may be unreachable
//! and the outcome reports the smallest size achieved plus how much of
//! it is image data, instead of pretending. Encrypted PDFs and PDFs
//! with cross-reference/object streams are returned untouched with the
//! reason, never half-rewritten.
//!
//! The done banner is one card with direct actions
//! ([`BannerAction::Open`], [`BannerAction::ShowInFolder`],
//! [`BannerAction::OtherFormat`]); [`CompressBanner::from_photo`] and
//! [`CompressBanner::from_pdf`] shape it, the island owner renders it.

use std::path::{Path, PathBuf};

pub const MAX_ATTEMPTS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompressTarget {
    Kb200,
    Kb500,
    Mb1,
    Mb2,
    Custom(u64),
}

impl CompressTarget {
    pub const ALL: [CompressTarget; 4] =
        [CompressTarget::Kb200, CompressTarget::Kb500, CompressTarget::Mb1, CompressTarget::Mb2];
    /// Decimal bytes: a "200 KB" upload limit means 200,000 bytes.
    pub fn bytes(self) -> u64 {
        match self {
            CompressTarget::Kb200 => 200_000,
            CompressTarget::Kb500 => 500_000,
            CompressTarget::Mb1 => 1_000_000,
            CompressTarget::Mb2 => 2_000_000,
            CompressTarget::Custom(n) => n.clamp(10_000, 100_000_000),
        }
    }
    pub fn label(self) -> String {
        match self {
            CompressTarget::Kb200 => "200 KB".to_string(),
            CompressTarget::Kb500 => "500 KB".to_string(),
            CompressTarget::Mb1 => "1 MB".to_string(),
            CompressTarget::Mb2 => "2 MB".to_string(),
            CompressTarget::Custom(n) => fmt_bytes(n),
        }
    }
    fn slug(self) -> String {
        self.label().replace(' ', "").to_lowercase()
    }
}

/// "377 KB", "2,1 MB", "48,4 MB": Indonesian decimal comma, one decimal
/// past 10 units, none for whole KB.
pub fn fmt_bytes(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let (value, unit) = if n < 1_000_000 {
        (n as f64 / 1000.0, "KB")
    } else if n < 1_000_000_000 {
        (n as f64 / 1_000_000.0, "MB")
    } else {
        (n as f64 / 1_000_000_000.0, "GB")
    };
    if value >= 100.0 || (unit == "KB" && value.fract() < 0.05) {
        format!("{value:.0} {unit}")
    } else {
        format!("{:.1} {unit}", value).replace('.', ",")
    }
}

/// Where a compressed copy belongs: next to the source, named with its
/// target ("foto-200kb.jpg"), never over the original.
pub fn output_path(src: &Path, target: CompressTarget, ext: &str) -> PathBuf {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "berkas".into());
    let name = format!("{}-{}.{}", stem, target.slug(), ext.trim_start_matches('.'));
    match src.parent() {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BannerAction {
    Open,
    ShowInFolder,
    /// Compress again to another target/format.
    OtherFormat,
}

/// The done card: what happened, honestly, plus its direct actions.
#[derive(Clone, PartialEq, Debug)]
pub struct CompressBanner {
    pub original_bytes: u64,
    pub result_bytes: u64,
    pub target_bytes: u64,
    pub met_target: bool,
    /// Set when the target was not reached: why, in plain words.
    pub note: Option<String>,
    pub actions: [BannerAction; 3],
}

impl CompressBanner {
    fn new(original: u64, result: u64, target: u64, note: Option<String>) -> CompressBanner {
        CompressBanner {
            original_bytes: original,
            result_bytes: result,
            target_bytes: target,
            met_target: result <= target,
            note,
            actions: [BannerAction::Open, BannerAction::ShowInFolder, BannerAction::OtherFormat],
        }
    }
    pub fn from_photo(outcome: &PhotoOutcome) -> CompressBanner {
        let note = if outcome.met_target {
            None
        } else {
            Some(format!(
                "Paling kecil yang bisa dicapai: {} (target {}). Foto ini sangat detail; coba target lebih besar.",
                fmt_bytes(outcome.bytes.len() as u64),
                fmt_bytes(outcome.target_bytes)
            ))
        };
        CompressBanner::new(outcome.original_bytes, outcome.bytes.len() as u64, outcome.target_bytes, note)
    }
    pub fn from_pdf(outcome: &PdfOutcome) -> CompressBanner {
        let note = match &outcome.unsupported {
            Some(reason) => Some(reason.message().to_string()),
            None if outcome.met_target => None,
            None => Some(format!(
                "Paling kecil tanpa merusak isi: {} (target {}). Sebagian besar isinya gambar ({}), yang tidak diubah.",
                fmt_bytes(outcome.bytes.len() as u64),
                fmt_bytes(outcome.target_bytes),
                fmt_bytes(outcome.image_stream_bytes)
            )),
        };
        CompressBanner::new(outcome.original_bytes, outcome.bytes.len() as u64, outcome.target_bytes, note)
    }
    /// "4,8 MB menjadi 196 KB" for the card body.
    pub fn summary(&self) -> String {
        format!("{} menjadi {}", fmt_bytes(self.original_bytes), fmt_bytes(self.result_bytes))
    }
}

// ---------------------------------------------------------------- photo

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Attempt {
    pub quality: u32,
    pub scale_pct: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct PhotoOutcome {
    pub bytes: Vec<u8>,
    pub original_bytes: u64,
    pub target_bytes: u64,
    pub met_target: bool,
    /// True when the source already fit and is returned untouched.
    pub unchanged: bool,
    pub width: u32,
    pub height: u32,
    pub quality: u32,
    pub scale_pct: u32,
    pub attempts: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompressError {
    Io,
    Empty,
    /// GDI+ could not decode it as a picture.
    UnsupportedImage,
    NotPdf,
}

/// The adaptive search, encoder injected so it is testable anywhere:
/// `encode(quality, width, height)` returns one JPEG. Picks the largest
/// result that fits the target; if nothing fits, the smallest achieved,
/// with `met_target` false. Stops early once a fit reaches 93% of the
/// target: closer than that is not worth more full-size encodes.
pub fn compress_photo_with<F>(
    original: &[u8],
    width: u32,
    height: u32,
    target: CompressTarget,
    mut encode: F,
) -> Result<PhotoOutcome, CompressError>
where
    F: FnMut(u32, u32, u32) -> Option<Vec<u8>>,
{
    if original.is_empty() || width == 0 || height == 0 {
        return Err(CompressError::Empty);
    }
    let target_bytes = target.bytes();
    if (original.len() as u64) <= target_bytes {
        return Ok(PhotoOutcome {
            bytes: original.to_vec(),
            original_bytes: original.len() as u64,
            target_bytes,
            met_target: true,
            unchanged: true,
            width,
            height,
            quality: 0,
            scale_pct: 100,
            attempts: 0,
        });
    }

    let mut search = Search { target: target_bytes, best_fit: None, smallest: None, tried: Vec::new(), attempts: 0 };
    let first = search.probe(&mut encode, width, height, 88, 100);
    if let Some(size) = first {
        if size as u64 <= target_bytes {
            // Room to spare: spend it on quality, not on more probes.
            if (size as u64) * 100 < target_bytes * 93 {
                search.probe(&mut encode, width, height, 94, 100);
            }
        } else {
            let ratio = target_bytes as f64 / size as f64;
            if ratio >= 0.35 {
                search.quality_binary(&mut encode, width, height, 100, 32, 87);
            }
            if search.best_fit.is_none() {
                // Quality alone cannot get there: resize by the measured
                // ratio (bytes scale with area), then refine quality.
                let smallest = search.smallest.as_ref().map(|(_, b)| b.len()).unwrap_or(size);
                let ratio = target_bytes as f64 / smallest as f64;
                let scale = ((ratio.sqrt() * 92.0) as u32).clamp(12, 90);
                let sized = search.probe(&mut encode, width, height, 82, scale);
                match sized {
                    Some(s) if (s as u64) <= target_bytes => {
                        if (s as u64) * 100 < target_bytes * 80 {
                            let bigger = (scale * 115 / 100).clamp(scale + 1, 100);
                            search.probe(&mut encode, width, height, 85, bigger);
                        }
                        if !search.close_enough() {
                            search.probe(&mut encode, width, height, 90, scale);
                        }
                    }
                    Some(s) => {
                        let again = ((scale as f64 * (target_bytes as f64 / s as f64).sqrt() * 0.95) as u32)
                            .clamp(10, scale.saturating_sub(1).max(10));
                        search.probe(&mut encode, width, height, 78, again);
                        if !search.close_enough() {
                            search.quality_binary(&mut encode, width, height, again, 25, 77);
                        }
                    }
                    None => {}
                }
            }
        }
    }

    let (attempt, bytes) = match (search.best_fit, search.smallest) {
        (Some(fit), _) => fit,
        (None, Some(smallest)) => smallest,
        (None, None) => return Err(CompressError::UnsupportedImage),
    };
    Ok(PhotoOutcome {
        met_target: (bytes.len() as u64) <= target_bytes,
        bytes,
        original_bytes: original.len() as u64,
        target_bytes,
        unchanged: false,
        width: attempt.width,
        height: attempt.height,
        quality: attempt.quality,
        scale_pct: attempt.scale_pct,
        attempts: search.attempts,
    })
}

struct Search {
    target: u64,
    best_fit: Option<(Attempt, Vec<u8>)>,
    smallest: Option<(Attempt, Vec<u8>)>,
    tried: Vec<(u32, u32)>,
    attempts: usize,
}

impl Search {
    fn close_enough(&self) -> bool {
        match &self.best_fit {
            Some((_, bytes)) => (bytes.len() as u64) * 100 >= self.target * 93,
            None => false,
        }
    }

    fn probe<F>(&mut self, encode: &mut F, width: u32, height: u32, quality: u32, scale_pct: u32) -> Option<usize>
    where
        F: FnMut(u32, u32, u32) -> Option<Vec<u8>>,
    {
        let quality = quality.clamp(20, 96);
        let scale_pct = scale_pct.clamp(8, 100);
        if self.attempts >= MAX_ATTEMPTS || self.tried.contains(&(quality, scale_pct)) {
            return None;
        }
        self.tried.push((quality, scale_pct));
        self.attempts += 1;
        let w = (width as u64 * scale_pct as u64 / 100).max(1) as u32;
        let h = (height as u64 * scale_pct as u64 / 100).max(1) as u32;
        let bytes = encode(quality, w, h)?;
        let size = bytes.len();
        let attempt = Attempt { quality, scale_pct, width: w, height: h };
        if (size as u64) <= self.target {
            let better = match &self.best_fit {
                None => true,
                Some((a, b)) => size > b.len() || (size == b.len() && scale_pct > a.scale_pct),
            };
            if better {
                self.best_fit = Some((attempt, bytes.clone()));
            }
        }
        let smaller = match &self.smallest {
            None => true,
            Some((_, b)) => size < b.len(),
        };
        if smaller {
            self.smallest = Some((attempt, bytes));
        }
        Some(size)
    }

    fn quality_binary<F>(&mut self, encode: &mut F, width: u32, height: u32, scale: u32, lo: u32, hi: u32)
    where
        F: FnMut(u32, u32, u32) -> Option<Vec<u8>>,
    {
        let (mut lo, mut hi) = (lo, hi);
        while lo <= hi && !self.close_enough() && self.attempts < MAX_ATTEMPTS {
            let mid = (lo + hi) / 2;
            match self.probe(encode, width, height, mid, scale) {
                Some(size) if (size as u64) <= self.target => lo = mid + 1,
                Some(_) => {
                    if mid == 0 {
                        break;
                    }
                    hi = mid - 1;
                }
                None => break,
            }
        }
    }
}

/// Compress a photo file to the target as JPEG bytes. The caller writes
/// them (see [`output_path`]) and shows the preview from the same bytes.
#[cfg(windows)]
pub fn compress_photo_file(src: &Path, target: CompressTarget) -> Result<PhotoOutcome, CompressError> {
    let original = std::fs::read(src).map_err(|_| CompressError::Io)?;
    if original.is_empty() {
        return Err(CompressError::Empty);
    }
    if (original.len() as u64) <= target.bytes() {
        // Still need dimensions for the preview card; decode header only.
        let (w, h) = gdiplus::dimensions(src).unwrap_or((0, 0));
        return Ok(PhotoOutcome {
            bytes: original.clone(),
            original_bytes: original.len() as u64,
            target_bytes: target.bytes(),
            met_target: true,
            unchanged: true,
            width: w,
            height: h,
            quality: 0,
            scale_pct: 100,
            attempts: 0,
        });
    }
    let mut session = gdiplus::Session::open(src).ok_or(CompressError::UnsupportedImage)?;
    let (w, h) = (session.width, session.height);
    compress_photo_with(&original, w, h, target, |quality, ew, eh| session.encode_jpeg(quality, ew, eh))
}

#[cfg(not(windows))]
pub fn compress_photo_file(_src: &Path, _target: CompressTarget) -> Result<PhotoOutcome, CompressError> {
    Err(CompressError::UnsupportedImage)
}

#[cfg(windows)]
mod gdiplus {
    use std::{path::Path, ptr};
    use windows_sys::Win32::Graphics::GdiPlus::*;

    const JPEG: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x557c_f401,
        data2: 0x1a04,
        data3: 0x11d3,
        data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e],
    };
    const QUALITY: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x1d5b_e4b5,
        data2: 0xfa4a,
        data3: 0x452d,
        data4: [0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb],
    };
    const PX_PARGB: i32 = 0x000E_200B;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    pub struct Session {
        token: usize,
        image: *mut GpImage,
        pub width: u32,
        pub height: u32,
    }

    pub fn dimensions(src: &Path) -> Option<(u32, u32)> {
        let session = Session::open(src)?;
        Some((session.width, session.height))
    }

    impl Session {
        pub fn open(src: &Path) -> Option<Session> {
            unsafe {
                let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
                input.GdiplusVersion = 1;
                if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
                    return None;
                }
                let mut image = ptr::null_mut();
                if GdipLoadImageFromFile(wide(&src.to_string_lossy()).as_ptr(), &mut image) != 0 || image.is_null() {
                    GdiplusShutdown(token);
                    return None;
                }
                apply_exif_orientation(image);
                let (mut w, mut h) = (0u32, 0u32);
                GdipGetImageWidth(image, &mut w);
                GdipGetImageHeight(image, &mut h);
                if w == 0 || h == 0 {
                    GdipDisposeImage(image);
                    GdiplusShutdown(token);
                    return None;
                }
                Some(Session { token, image, width: w, height: h })
            }
        }

        /// One JPEG encode at `quality`, drawn at `w`x`h` on white (so
        /// transparency flattens to white). Via a temp file, the same
        /// save path wallpaper conversion uses; no new dependency.
        pub fn encode_jpeg(&mut self, quality: u32, w: u32, h: u32) -> Option<Vec<u8>> {
            unsafe {
                let mut bmp: *mut GpBitmap = ptr::null_mut();
                if GdipCreateBitmapFromScan0(w as i32, h as i32, 0, PX_PARGB, ptr::null(), &mut bmp) != 0
                    || bmp.is_null()
                {
                    return None;
                }
                let mut graphics: *mut GpGraphics = ptr::null_mut();
                let drawn = GdipGetImageGraphicsContext(bmp as *mut GpImage, &mut graphics) == 0
                    && !graphics.is_null()
                    && {
                        GdipGraphicsClear(graphics, 0xFFFF_FFFF);
                        GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
                        GdipDrawImageRectI(graphics, self.image, 0, 0, w as i32, h as i32) == 0
                    };
                if !graphics.is_null() {
                    GdipDeleteGraphics(graphics);
                }
                if !drawn {
                    GdipDisposeImage(bmp as *mut GpImage);
                    return None;
                }
                let tmp = std::env::temp_dir().join(format!(
                    "winrust-compress-{}-{}.jpg",
                    std::process::id(),
                    quality
                ));
                let mut quality = quality;
                let params = EncoderParameters {
                    Count: 1,
                    Parameter: [EncoderParameter {
                        Guid: QUALITY,
                        NumberOfValues: 1,
                        Type: 4, // a long
                        Value: &mut quality as *mut u32 as _,
                    }],
                };
                let saved =
                    GdipSaveImageToFile(bmp as *mut GpImage, wide(&tmp.to_string_lossy()).as_ptr(), &JPEG, &params)
                        == 0;
                GdipDisposeImage(bmp as *mut GpImage);
                if !saved {
                    return None;
                }
                let bytes = std::fs::read(&tmp).ok();
                let _ = std::fs::remove_file(&tmp);
                bytes.filter(|b| !b.is_empty())
            }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            unsafe {
                GdipDisposeImage(self.image);
                GdiplusShutdown(self.token);
            }
        }
    }

    /// EXIF orientation (0x0112) baked into the pixels: the JPEG we write
    /// carries no EXIF, so without this a portrait phone photo would be
    /// delivered sideways.
    unsafe fn apply_exif_orientation(image: *mut GpImage) {
        unsafe {
            let mut size = 0u32;
            if GdipGetPropertyItemSize(image, 0x0112, &mut size) != 0 || size == 0 || size > 4096 {
                return;
            }
            let mut buf = vec![0u8; size as usize];
            if GdipGetPropertyItem(image, 0x0112, size, buf.as_mut_ptr() as *mut PropertyItem) != 0 {
                return;
            }
            let item = &*(buf.as_ptr() as *const PropertyItem);
            if item.length < 2 || item.value.is_null() {
                return;
            }
            let orientation = *(item.value as *const u16);
            let flip = match orientation {
                2 => 4, // flip horizontal
                3 => 2, // rotate 180
                4 => 6, // flip vertical
                5 => 7, // transpose
                6 => 1, // rotate 90 CW
                7 => 5, // transverse
                8 => 3, // rotate 270 CW
                _ => return,
            };
            GdipImageRotateFlip(image, flip);
        }
    }
}

// ------------------------------------------------------------------ PDF

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PdfUnsupported {
    Encrypted,
    /// Cross-reference stream / object streams: a full parser's job.
    ModernStructure,
    NoRoot,
}

impl PdfUnsupported {
    pub fn message(self) -> &'static str {
        match self {
            PdfUnsupported::Encrypted => "PDF ini terkunci kata sandi, jadi tidak diubah.",
            PdfUnsupported::ModernStructure => {
                "Struktur PDF ini belum bisa dikecilkan dengan aman, jadi berkasnya tidak diubah."
            }
            PdfUnsupported::NoRoot => "PDF ini tidak terbaca strukturnya, jadi tidak diubah.",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct PdfOutcome {
    pub bytes: Vec<u8>,
    pub original_bytes: u64,
    pub target_bytes: u64,
    pub met_target: bool,
    /// Unreachable objects dropped (incremental-save leftovers).
    pub dropped_objects: usize,
    pub recompressed_streams: usize,
    /// Bytes held by image XObject streams, which are never re-encoded:
    /// the honest floor when the target is missed.
    pub image_stream_bytes: u64,
    pub unsupported: Option<PdfUnsupported>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PdfAnalysis {
    pub objects: usize,
    pub streams: usize,
    pub flate_streams: usize,
    pub image_stream_bytes: u64,
    pub unsupported: Option<PdfUnsupported>,
}

struct PdfObject {
    num: u32,
    generation: u32,
    /// Dictionary / body text before any stream.
    head: Vec<u8>,
    stream: Option<Vec<u8>>,
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= haystack.len() || needle.is_empty() {
        return None;
    }
    haystack[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

/// `N G R` references in a dictionary/body text. A false hit inside a
/// string only keeps an extra object, which is the safe direction.
fn references(text: &[u8]) -> Vec<u32> {
    let s = String::from_utf8_lossy(text);
    let parts: Vec<&str> = s.split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '<' | '>' | '(' | ')')).collect();
    let mut out = Vec::new();
    for w in parts.windows(3) {
        if w[2] == "R" {
            if let (Ok(num), Ok(_gen)) = (w[0].parse::<u32>(), w[1].parse::<u32>()) {
                out.push(num);
            }
        }
    }
    out
}

fn dict_int(head: &[u8], key: &str) -> Option<i64> {
    let s = String::from_utf8_lossy(head);
    let at = s.find(key)? + key.len();
    let rest = s[at..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    digits.parse().ok()
}

fn parse_pdf(bytes: &[u8]) -> Result<(Vec<PdfObject>, Vec<u8>), PdfUnsupported> {
    // Trailer of a classic-xref PDF; its absence means an xref stream.
    let trailer_at = rfind(bytes, b"trailer").ok_or(PdfUnsupported::ModernStructure)?;
    let trailer = bytes[trailer_at..].to_vec();
    if find(&trailer, b"/Encrypt", 0).is_some() {
        return Err(PdfUnsupported::Encrypted);
    }
    if references(&trailer).is_empty() {
        return Err(PdfUnsupported::NoRoot);
    }
    let mut objects = Vec::new();
    let mut at = 0;
    while let Some(obj_at) = find(bytes, b" obj", at) {
        // Walk back over "G " and "N" to the object header start.
        let mut start = obj_at;
        let mut fields = 0;
        while start > 0 && fields < 2 {
            start -= 1;
            if bytes[start] == b' ' || bytes[start] == b'\n' || bytes[start] == b'\r' {
                fields += 1;
            }
        }
        let header = String::from_utf8_lossy(&bytes[start..obj_at]).into_owned();
        let nums: Vec<&str> = header.split_whitespace().collect();
        let (num, generation) = match nums.as_slice() {
            [n, g] => match (n.parse::<u32>(), g.parse::<u32>()) {
                (Ok(n), Ok(g)) => (n, g),
                _ => {
                    at = obj_at + 4;
                    continue;
                }
            },
            _ => {
                at = obj_at + 4;
                continue;
            }
        };
        let body_start = obj_at + 4;
        let end = match find(bytes, b"endobj", body_start) {
            Some(e) => e,
            None => break,
        };
        let body = &bytes[body_start..end];
        let (head, stream) = match find(body, b"stream", 0) {
            Some(s_at) if !body[..s_at].ends_with(b"end") => {
                let mut data_start = s_at + 6;
                if body[data_start..].starts_with(b"\r\n") {
                    data_start += 2;
                } else if body[data_start..].starts_with(b"\n") || body[data_start..].starts_with(b"\r") {
                    data_start += 1;
                }
                let head = body[..s_at].to_vec();
                let data = match dict_int(&head, "/Length") {
                    Some(len) if len >= 0 && data_start + len as usize <= body.len() => {
                        body[data_start..data_start + len as usize].to_vec()
                    }
                    _ => {
                        let stop = rfind(body, b"endstream").unwrap_or(body.len());
                        let mut slice = &body[data_start..stop.max(data_start)];
                        while matches!(slice.last(), Some(b'\n') | Some(b'\r')) {
                            slice = &slice[..slice.len() - 1];
                        }
                        slice.to_vec()
                    }
                };
                (head, Some(data))
            }
            _ => (body.to_vec(), None),
        };
        if find(&head, b"/ObjStm", 0).is_some() || find(&head, b"/XRef", 0).is_some() {
            return Err(PdfUnsupported::ModernStructure);
        }
        objects.push(PdfObject { num, generation, head, stream });
        at = end + 6;
    }
    if objects.is_empty() {
        return Err(PdfUnsupported::NoRoot);
    }
    Ok((objects, trailer))
}

pub fn analyze_pdf(bytes: &[u8]) -> PdfAnalysis {
    match parse_pdf(bytes) {
        Err(reason) => PdfAnalysis { unsupported: Some(reason), ..PdfAnalysis::default() },
        Ok((objects, _)) => {
            let mut a = PdfAnalysis { objects: objects.len(), ..PdfAnalysis::default() };
            for o in &objects {
                if let Some(stream) = &o.stream {
                    a.streams += 1;
                    if find(&o.head, b"/FlateDecode", 0).is_some() {
                        a.flate_streams += 1;
                    }
                    if find(&o.head, b"/Subtype", 0).is_some() && find(&o.head, b"/Image", 0).is_some() {
                        a.image_stream_bytes += stream.len() as u64;
                    }
                }
            }
            a
        }
    }
}

/// Lossless PDF shrink toward the target (see the module docs for what
/// is and is not done). The returned bytes are never larger than the
/// input: when the rebuild does not win, the original comes back.
pub fn compress_pdf(bytes: &[u8], target: CompressTarget) -> Result<PdfOutcome, CompressError> {
    if bytes.is_empty() {
        return Err(CompressError::Empty);
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(CompressError::NotPdf);
    }
    let target_bytes = target.bytes();
    let original_bytes = bytes.len() as u64;
    let unchanged = |unsupported, image_stream_bytes| PdfOutcome {
        bytes: bytes.to_vec(),
        original_bytes,
        target_bytes,
        met_target: original_bytes <= target_bytes,
        dropped_objects: 0,
        recompressed_streams: 0,
        image_stream_bytes,
        unsupported,
    };
    if original_bytes <= target_bytes {
        return Ok(unchanged(None, analyze_pdf(bytes).image_stream_bytes));
    }
    let (objects, trailer) = match parse_pdf(bytes) {
        Ok(parsed) => parsed,
        Err(reason) => return Ok(unchanged(Some(reason), 0)),
    };

    // Reachable objects from the trailer roots (Root, Info, ID aside).
    let mut keep: std::collections::HashSet<u32> = references(&trailer).into_iter().collect();
    let mut grew = true;
    while grew {
        grew = false;
        for o in &objects {
            if keep.contains(&o.num) {
                for r in references(&o.head) {
                    grew |= keep.insert(r);
                }
            }
        }
    }

    let mut image_stream_bytes = 0u64;
    let mut recompressed = 0usize;
    let mut dropped = 0usize;
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let header_end = find(bytes, b"\n", 0).map(|p| p + 1).unwrap_or(9);
    out.extend_from_slice(&bytes[..header_end]);
    out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");
    let mut offsets: std::collections::HashMap<u32, (usize, u32)> = Default::default();
    let mut max_num = 0u32;
    for o in &objects {
        if !keep.contains(&o.num) {
            dropped += 1;
            continue;
        }
        max_num = max_num.max(o.num);
        offsets.insert(o.num, (out.len(), o.generation));
        out.extend_from_slice(format!("{} {} obj", o.num, o.generation).as_bytes());
        match &o.stream {
            None => {
                out.extend_from_slice(&o.head);
            }
            Some(stream) => {
                if find(&o.head, b"/Subtype", 0).is_some() && find(&o.head, b"/Image", 0).is_some() {
                    image_stream_bytes += stream.len() as u64;
                }
                let (head, data, did) = shrink_stream(&o.head, stream);
                if did {
                    recompressed += 1;
                }
                out.extend_from_slice(&head);
                out.extend_from_slice(b"stream\n");
                out.extend_from_slice(&data);
                out.extend_from_slice(b"\nendstream\n");
            }
        }
        out.extend_from_slice(b"endobj\n");
    }
    // Cross-reference table + trailer with the original roots.
    let xref_at = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", max_num + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for num in 1..=max_num {
        match offsets.get(&num) {
            Some((offset, generation)) => {
                out.extend_from_slice(format!("{offset:010} {generation:05} n \n").as_bytes());
            }
            None => out.extend_from_slice(b"0000000000 65535 f \n"),
        }
    }
    let root = trailer_ref(&trailer, "/Root");
    let info = trailer_ref(&trailer, "/Info");
    out.extend_from_slice(format!("trailer\n<< /Size {}", max_num + 1).as_bytes());
    if let Some(root) = root {
        out.extend_from_slice(format!(" /Root {root}").as_bytes());
    }
    if let Some(info) = info {
        out.extend_from_slice(format!(" /Info {info}").as_bytes());
    }
    if let Some(id) = trailer_id(&trailer) {
        out.extend_from_slice(format!(" /ID {id}").as_bytes());
    }
    out.extend_from_slice(format!(" >>\nstartxref\n{xref_at}\n%%EOF\n").as_bytes());

    if out.len() >= bytes.len() {
        let mut outcome = unchanged(None, image_stream_bytes);
        outcome.dropped_objects = dropped;
        return Ok(outcome);
    }
    Ok(PdfOutcome {
        met_target: (out.len() as u64) <= target_bytes,
        bytes: out,
        original_bytes,
        target_bytes,
        dropped_objects: dropped,
        recompressed_streams: recompressed,
        image_stream_bytes,
        unsupported: None,
    })
}

fn trailer_ref(trailer: &[u8], key: &str) -> Option<String> {
    let s = String::from_utf8_lossy(trailer);
    let at = s.find(key)? + key.len();
    let parts: Vec<&str> = s[at..].split_whitespace().take(3).collect();
    match parts.as_slice() {
        [n, g, r] if *r == "R" && n.parse::<u32>().is_ok() && g.parse::<u32>().is_ok() => {
            Some(format!("{n} {g} R"))
        }
        _ => None,
    }
}

fn trailer_id(trailer: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(trailer);
    let at = s.find("/ID")? + 3;
    let rest = s[at..].trim_start();
    if !rest.starts_with('[') {
        return None;
    }
    let end = rest.find(']')?;
    Some(rest[..=end].to_string())
}

/// Recompress one stream losslessly when that is safe and smaller.
/// Returns (head, data, changed). Only a lone FlateDecode filter, or no
/// filter at all, is touched; DCT/JPX/CCITT/JBIG2 image data and
/// multi-filter chains pass through byte-identical.
fn shrink_stream(head: &[u8], stream: &[u8]) -> (Vec<u8>, Vec<u8>, bool) {
    let has_filter = find(head, b"/Filter", 0).is_some();
    let flate = find(head, b"/FlateDecode", 0).is_some();
    let other_filter = ["/DCTDecode", "/JPXDecode", "/CCITTFaxDecode", "/JBIG2Decode", "/ASCII85Decode", "/LZWDecode", "/RunLengthDecode"]
        .iter()
        .any(|f| find(head, f.as_bytes(), 0).is_some());
    if other_filter || stream.len() < 64 {
        return (head.to_vec(), stream.to_vec(), false);
    }
    let plain = if flate {
        match miniz_oxide::inflate::decompress_to_vec_zlib(stream) {
            Ok(p) => p,
            Err(_) => return (head.to_vec(), stream.to_vec(), false),
        }
    } else if has_filter {
        return (head.to_vec(), stream.to_vec(), false);
    } else {
        stream.to_vec()
    };
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&plain, 9);
    if packed.len() >= stream.len() {
        return (head.to_vec(), stream.to_vec(), false);
    }
    // Patch /Length, and add the filter when the stream had none. The
    // dictionary is edited as text; anything unexpected keeps the
    // original stream rather than risking a corrupt dictionary.
    let mut text = String::from_utf8_lossy(head).into_owned();
    let Some(len_at) = text.find("/Length") else {
        return (head.to_vec(), stream.to_vec(), false);
    };
    let after = len_at + "/Length".len();
    let rest = &text[after..];
    let skip = rest.len() - rest.trim_start().len();
    let digits = rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return (head.to_vec(), stream.to_vec(), false);
    }
    text.replace_range(after + skip..after + skip + digits, &packed.len().to_string());
    if !flate {
        let Some(close) = text.rfind(">>") else {
            return (head.to_vec(), stream.to_vec(), false);
        };
        text.insert_str(close, " /Filter /FlateDecode ");
    }
    (text.into_bytes(), packed, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake JPEG encoder: bytes grow with area and quality squared.
    fn fake_encode(quality: u32, w: u32, h: u32) -> Option<Vec<u8>> {
        let size = (w as u64 * h as u64 * (quality as u64) * (quality as u64) / 20000) as usize;
        Some(vec![0xFF; size.max(64)])
    }

    #[test]
    fn targets_and_labels() {
        assert_eq!(CompressTarget::Kb200.bytes(), 200_000);
        assert_eq!(CompressTarget::Mb2.label(), "2 MB");
        assert_eq!(fmt_bytes(377_000), "377 KB");
        assert_eq!(fmt_bytes(2_100_000), "2,1 MB");
        assert_eq!(fmt_bytes(48_400_000), "48,4 MB");
        let out = output_path(Path::new(r"C:\Foto\wisuda.png"), CompressTarget::Kb200, "jpg");
        assert!(out.to_string_lossy().ends_with("wisuda-200kb.jpg"));
    }

    #[test]
    fn photo_quality_first_then_resize() {
        // 4000x3000 at q88 fake-encodes to about 10 MB.
        let original = vec![0u8; 6_000_000];
        let out = compress_photo_with(&original, 4000, 3000, CompressTarget::Mb2, fake_encode).unwrap();
        assert!(out.met_target, "{} bytes", out.bytes.len());
        assert_eq!(out.scale_pct, 100, "2 MB must be reached by quality alone");
        assert!(out.attempts <= MAX_ATTEMPTS);
        let small = compress_photo_with(&original, 4000, 3000, CompressTarget::Kb200, fake_encode).unwrap();
        assert!(small.met_target, "{} bytes", small.bytes.len());
        assert!(small.scale_pct < 100, "200 KB needs a resize step");
        assert!(small.width < 4000 && small.height < 3000);
    }

    #[test]
    fn photo_already_fits_and_honest_miss() {
        let original = vec![0u8; 150_000];
        let out = compress_photo_with(&original, 800, 600, CompressTarget::Kb200, fake_encode).unwrap();
        assert!(out.unchanged && out.attempts == 0);
        // An encoder that can never get small: smallest wins, honestly.
        let stubborn = |_: u32, _: u32, _: u32| Some(vec![0u8; 900_000]);
        let out = compress_photo_with(&vec![0u8; 5_000_000], 4000, 3000, CompressTarget::Kb200, stubborn).unwrap();
        assert!(!out.met_target);
        assert_eq!(out.bytes.len(), 900_000);
        let banner = CompressBanner::from_photo(&out);
        assert!(banner.note.is_some());
        assert_eq!(banner.actions[0], BannerAction::Open);
        assert_eq!(banner.actions[2], BannerAction::OtherFormat);
    }

    fn sample_pdf() -> Vec<u8> {
        let content = "BT /F1 24 Tf 100 700 Td (Halo dunia) Tj ET\n".repeat(200);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(content.as_bytes(), 1);
        let junk = "x".repeat(50_000);
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        offsets.push(pdf.len());
        pdf.extend_from_slice(
            format!("4 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n", packed.len()).as_bytes(),
        );
        pdf.extend_from_slice(&packed);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        // Unreachable leftover from an incremental save.
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("5 0 obj\n<< /Length {} >>\nstream\n{junk}\nendstream\nendobj\n", junk.len()).as_bytes());
        let xref = pdf.len();
        pdf.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
        for offset in &offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        pdf
    }

    #[test]
    fn pdf_drops_dead_objects_and_recompresses() {
        let pdf = sample_pdf();
        let analysis = analyze_pdf(&pdf);
        assert_eq!(analysis.objects, 5);
        assert_eq!(analysis.flate_streams, 1);
        let out = compress_pdf(&pdf, CompressTarget::Custom(10_000)).unwrap();
        assert!(out.bytes.len() < pdf.len() / 4, "{} vs {}", out.bytes.len(), pdf.len());
        assert_eq!(out.dropped_objects, 1);
        assert!(out.met_target);
        assert!(out.bytes.starts_with(b"%PDF-"));
        // The rebuilt file parses again and keeps the page tree.
        let again = analyze_pdf(&out.bytes);
        assert_eq!(again.objects, 4);
        assert!(again.unsupported.is_none());
    }

    #[test]
    fn pdf_honest_paths() {
        assert!(matches!(compress_pdf(b"not a pdf", CompressTarget::Kb200), Err(CompressError::NotPdf)));
        let encrypted = b"%PDF-1.4\n1 0 obj\n<< >>\nendobj\ntrailer\n<< /Root 1 0 R /Encrypt 2 0 R >>\n%%EOF\n".to_vec();
        let mut big = encrypted.clone();
        big.resize(300_000, b' ');
        let out = compress_pdf(&big, CompressTarget::Kb200).unwrap();
        assert_eq!(out.unsupported, Some(PdfUnsupported::Encrypted));
        assert_eq!(out.bytes.len(), big.len(), "encrypted input is untouched");
        let banner = CompressBanner::from_pdf(&out);
        assert!(banner.note.unwrap().contains("terkunci"));
    }
}
