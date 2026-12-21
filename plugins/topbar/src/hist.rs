//! Win+V without Explorer (#171): the bar listens to the clipboard and keeps the last texts, images and
//! copied/cut files; Win+V opens a Windows 11-style clipboard panel with multi-line text cards, image
//! previews, file cards, pin/unpin, individual remove, and clear all (preserving pinned entries).
//! In memory only: nothing is written to disk, and copies a password manager marks as private are not kept.
use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MAX: usize = 25;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;
const MAX_FILE_PATHS: usize = 1024;
const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 64 * 1024 * 1024;

// Panel layout in logical pixels (scaled by crate::sc).
const PANEL_W: i32 = 356;
const PANEL_MAX_H: i32 = 474;
const HEAD_H: i32 = 94; // title row plus the search field under it
const PAD_X: i32 = 14;
const CARD_GAP: i32 = 8;
const TEXT_CARD_H: i32 = 76;
const IMG_CARD_H: i32 = 108;
const BTN_SZ: i32 = 26;
const EMPTY_H: i32 = 168;

/// One copied/cut file or folder. `size` is None for a folder (never walked just for a card) and for a
/// path that was already gone when captured; `missing` is refreshed when the panel opens and on paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileItem {
    pub path: String,
    pub size: Option<u64>,
    pub dir: bool,
    pub missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image { dib: Vec<u8>, png: Option<Vec<u8>>, w: i32, h: i32 },
    Files { items: Vec<FileItem>, cut: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub content: Content,
    pub pinned: bool,
}

impl Entry {
    fn image_bytes(&self) -> usize {
        match &self.content {
            Content::Image { dib, png, .. } => dib.len() + png.as_ref().map_or(0, Vec::len),
            _ => 0,
        }
    }

    fn card_height(&self) -> i32 {
        match self.content {
            Content::Image { .. } => IMG_CARD_H,
            _ => TEXT_CARD_H,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Close,
    Clear,
    Card(usize),
    Remove(usize),
    Pin(usize),
}

struct PanelState {
    hwnd: HWND,
    bar: HWND,
    target: HWND,
    scroll: i32,
    sel: usize, // position in the visible (filtered) list, not an index into HIST
    query: String,
    hover: Option<Hit>,
    tracking: bool,
}

thread_local! {
    static HIST: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static PANEL: RefCell<Option<PanelState>> = const { RefCell::new(None) };
    static CLASS_READY: Cell<bool> = const { Cell::new(false) };
}

/// Starts listening (WM_CLIPBOARDUPDATE comes to `bar`).
pub unsafe fn init(bar: HWND) {
    AddClipboardFormatListener(bar);
}

pub unsafe fn invalidate() {
    PANEL.with_borrow(|p| {
        if let Some(s) = p.as_ref() {
            InvalidateRect(s.hwnd, null(), 0);
        }
    });
}

fn empty_hint(snip: winrust_common::shortcuts::Shortcut) -> String {
    if snip.is_none() {
        winrust_common::t!("Скопируйте текст, файлы или сделайте скриншот", "Copy text or files, or take a screenshot", ja: "テキストのコピーやスクリーンショットで画像を保存できます", pt: "Copie texto ou faça uma captura de tela para salvar uma imagem", zh: "复制文本或截图以保存图片", es: "Copia texto o haz una captura de pantalla para guardar una imagen", de: "Text kopieren oder einen Screenshot für ein Bild machen", fr: "Copiez du texte ou faites une capture d’écran pour une image", tr: "Metin kopyala veya görsel kaydetmek için ekran görüntüsü al", tw: "複製文字或擷取螢幕畫面以儲存圖片").into()
    } else {
        winrust_common::tf!("Скопируйте текст, файлы или сделайте скриншот ({})", "Copy text or files, or press {} for an image", ja: "テキストのコピーや {} で画像を保存できます", pt: "Copie texto ou use {} para salvar uma imagem", zh: "复制文本或按 {} 截取图片", es: "Copia texto o pulsa {} para guardar una imagen", de: "Text kopieren oder {} für ein Bild drücken", fr: "Copiez du texte ou utilisez {} pour une image", tr: "Metin kopyala veya {} ile görsel yakala", tw: "複製文字或按 {} 擷取圖片", snip.format())
    }
}

fn dib_dims(dib: &[u8]) -> Option<(i32, i32)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?);
    if header_size < 40 {
        return None;
    }
    let w = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let h = i32::from_le_bytes(dib[8..12].try_into().ok()?).saturating_abs();
    (w > 0 && h > 0).then_some((w, h))
}

fn dib_pixel_offset(dib: &[u8]) -> Option<usize> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let bpp = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
    let mut off = header_size;
    // BI_BITFIELDS (3) on a 40-byte BITMAPINFOHEADER stores 3 DWORD color masks right after the header.
    if header_size == 40 && compression == 3 {
        off += 12;
    }
    let palette = if clr_used != 0 {
        clr_used * 4
    } else if bpp <= 8 {
        (1usize << bpp) * 4
    } else {
        0
    };
    off = off.checked_add(palette)?;
    (off < dib.len()).then_some(off)
}

/// Microsoft's `CanIncludeInClipboardHistory` format carries a DWORD: 0 forbids saving, non-zero allows it.
fn allows_history(dword_bytes: Option<&[u8]>) -> bool {
    match dword_bytes {
        Some(b) if b.len() >= 4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0,
        _ => true,
    }
}

fn dword(bytes: Option<&[u8]>) -> Option<u32> {
    match bytes {
        Some(b) if b.len() >= 4 => Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        _ => None,
    }
}

/// "Preferred DropEffect": a cut only when the source clearly asked for a move and not also a copy
/// (Explorer writes exactly DROPEFFECT_MOVE for Ctrl+X, DROPEFFECT_COPY for Ctrl+C).
fn drop_effect_is_cut(effect: Option<u32>) -> bool {
    effect.is_some_and(|e| e & DROPEFFECT_MOVE != 0 && e & DROPEFFECT_COPY == 0)
}

/// The paths in a CF_HDROP block (DROPFILES header, then a double-nul-terminated list; wide or ANSI).
fn parse_hdrop(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < 20 {
        return vec![];
    }
    let off = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let wide = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) != 0;
    if off < 20 {
        return vec![];
    }
    let Some(list) = bytes.get(off..) else { return vec![] };
    let mut out = vec![];
    if wide {
        let units: Vec<u16> = list.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        for part in units.split(|&c| c == 0) {
            if part.is_empty() {
                break;
            }
            out.push(String::from_utf16_lossy(part));
            if out.len() >= MAX_FILE_PATHS {
                break;
            }
        }
    } else {
        for part in list.split(|&c| c == 0) {
            if part.is_empty() {
                break;
            }
            out.push(String::from_utf8_lossy(part).into_owned());
            if out.len() >= MAX_FILE_PATHS {
                break;
            }
        }
    }
    out
}

/// A wide CF_HDROP block for `paths`, as Explorer writes one.
fn build_hdrop(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + paths.iter().map(|p| (p.encode_utf16().count() + 1) * 2).sum::<usize>() + 2);
    out.extend_from_slice(&20u32.to_le_bytes()); // pFiles: the list starts right after the header
    out.extend_from_slice(&[0u8; 12]); // pt + fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        for c in path.encode_utf16().chain([0]) {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// A path's display name: the last component, or the whole path for a drive root.
fn file_name_of(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    match trimmed.rfind(['\\', '/']) {
        Some(i) if i + 1 < trimmed.len() => &trimmed[i + 1..],
        _ => path,
    }
}

/// Card title for a file entry: the first name, plus how many more follow.
fn files_title(items: &[FileItem]) -> String {
    match items.first() {
        None => String::new(),
        Some(first) if items.len() == 1 => file_name_of(&first.path).to_string(),
        Some(first) => format!("{} +{}", file_name_of(&first.path), items.len() - 1),
    }
}

/// Total known size and whether it is exact (a folder or a missing file makes it a lower bound).
fn files_total(items: &[FileItem]) -> (u64, bool) {
    (items.iter().filter_map(|i| i.size).sum(), items.iter().all(|i| i.size.is_some()))
}

/// Re-stats every item through `stat` (path -> (size, is_dir), None = gone) and marks the missing ones.
fn refresh_files(items: &mut [FileItem], stat: impl Fn(&str) -> Option<(Option<u64>, bool)>) {
    for item in items {
        if !is_local_path(&item.path) {
            continue;
        }
        match stat(&item.path) {
            Some((size, dir)) => {
                item.size = size;
                item.dir = dir;
                item.missing = false;
            }
            None => {
                item.size = None;
                item.missing = true;
            }
        }
    }
}

/// A plain drive path (`C:\...`). Network paths are never stat'ed: a dead share would stall the
/// bar's UI thread, so their cards show no size and no missing mark (the paste target reports it).
fn is_local_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn stat_path(path: &str) -> Option<(Option<u64>, bool)> {
    let m = std::fs::symlink_metadata(path).ok()?;
    Some(((!m.is_dir()).then_some(m.len()), m.is_dir()))
}

/// Dimensions from a PNG's IHDR, without decoding it.
fn png_dims(png: &[u8]) -> Option<(i32, i32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?) as i32;
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?) as i32;
    (w > 0 && h > 0).then_some((w, h))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// A PNG of a plain 24/32-bit BI_RGB DIB, so pasting an image also offers the registered "PNG" format
/// browsers and chat apps prefer. Stored (uncompressed) DEFLATE blocks: no codec dependency, and the
/// clipboard copy is transient. None for DIBs this does not understand (the paste then offers CF_DIB only).
fn encode_png_from_dib(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let w = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let h_raw = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    let bpp = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    if header < 40 || w <= 0 || h_raw == 0 || compression != 0 || !matches!(bpp, 24 | 32) {
        return None;
    }
    let h = h_raw.unsigned_abs() as usize;
    let w = w as usize;
    let stride = (w * bpp as usize).div_ceil(32) * 4;
    let px = dib.get(header..header.checked_add(stride.checked_mul(h)?)?)?;
    let bytes_per_px = (bpp / 8) as usize;
    // Screenshots carry a zero alpha channel; that means opaque, not invisible.
    let opaque = bpp == 24 || (0..h).all(|r| px[r * stride..r * stride + w * 4].chunks_exact(4).all(|p| p[3] == 0));
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for row in 0..h {
        let src_row = if h_raw > 0 { h - 1 - row } else { row }; // a positive height is bottom-up
        raw.push(0); // filter: none
        let line = &px[src_row * stride..src_row * stride + w * bytes_per_px];
        for p in line.chunks_exact(bytes_per_px) {
            raw.extend_from_slice(&[p[2], p[1], p[0], if opaque { 255 } else { p[3] }]);
        }
    }
    let mut idat = vec![0x78, 0x01]; // zlib: no/low compression
    let blocks = raw.len().div_ceil(65_535);
    for (i, chunk) in raw.chunks(65_535).enumerate() {
        idat.push(u8::from(i + 1 == blocks));
        idat.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
        idat.extend_from_slice(&(!(chunk.len() as u16)).to_le_bytes());
        idat.extend_from_slice(chunk);
    }
    idat.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_data = kind.to_vec();
        crc_data.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
    };
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// Decodes a PNG clipboard payload to a top-down 32-bit DIB through WIC, so a PNG-only copy (some
/// browsers) still previews and pastes as CF_DIB too.
fn png_to_dib(png: &[u8]) -> Option<Vec<u8>> {
    use windows::{
        Win32::{
            Graphics::Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
                WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
            },
            System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx},
            UI::Shell::SHCreateMemStream,
        },
        core::Interface,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(png))?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let src: IWICBitmapSource = conv.cast().ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h).ok()?;
        let bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if w == 0 || h == 0 || bytes > MAX_IMAGE_BYTES {
            return None;
        }
        let mut dib = Vec::with_capacity(40 + bytes);
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(w as i32).to_le_bytes());
        dib.extend_from_slice(&(-(h as i32)).to_le_bytes()); // top-down
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0u8; 24]); // compression..colors: BI_RGB, the rest zero
        let start = dib.len();
        dib.resize(start + bytes, 0);
        src.CopyPixels(std::ptr::null(), w * 4, &mut dib[start..]).ok()?;
        Some(dib)
    }
}

fn trim(v: &mut Vec<Entry>) {
    // Keep pinned entries intact while enforcing MAX on unpinned history.
    while v.len() > MAX {
        if let Some(pos) = v.iter().rposition(|e| !e.pinned) {
            v.remove(pos);
        } else {
            v.truncate(MAX);
            break;
        }
    }
    // Bound total in-memory image bytes by dropping oldest unpinned images first.
    let mut total: usize = v.iter().map(Entry::image_bytes).sum();
    while total > MAX_TOTAL_IMAGE_BYTES {
        if let Some(pos) = v.iter().rposition(|e| !e.pinned && matches!(e.content, Content::Image { .. })) {
            total -= v[pos].image_bytes();
            v.remove(pos);
        } else {
            break;
        }
    }
}

/// The same copy again: texts by value, images by their DIB (or PNG), files by paths + cut/copy —
/// a file's size or missing flag changing does not make it a new entry.
fn same_content(a: &Content, b: &Content) -> bool {
    match (a, b) {
        (Content::Image { dib: d1, png: p1, .. }, Content::Image { dib: d2, png: p2, .. }) => {
            (!d1.is_empty() && d1 == d2) || (p1.is_some() && p1 == p2)
        }
        (Content::Files { items: i1, cut: c1 }, Content::Files { items: i2, cut: c2 }) => {
            c1 == c2 && i1.len() == i2.len() && i1.iter().zip(i2).all(|(x, y)| x.path == y.path)
        }
        _ => a == b,
    }
}

/// The newest copy goes on top; a repeat moves up instead of appearing twice while keeping its pin state.
pub fn push(v: &mut Vec<Entry>, content: Content) {
    match &content {
        Content::Text(s) if s.trim().is_empty() => return,
        Content::Image { dib, png, w, h }
            if (dib.is_empty() && png.as_ref().is_none_or(Vec::is_empty))
                || dib.len() > MAX_IMAGE_BYTES
                || png.as_ref().is_some_and(|p| p.len() > MAX_IMAGE_BYTES)
                || *w <= 0
                || *h <= 0 =>
        {
            return
        }
        Content::Files { items, .. } if items.is_empty() || items.len() > MAX_FILE_PATHS => return,
        _ => {}
    }
    let was_pinned = if let Some(pos) = v.iter().position(|e| same_content(&e.content, &content)) {
        v.remove(pos).pinned
    } else {
        false
    };
    v.insert(0, Entry { content, pinned: was_pinned });
    trim(v);
}

/// Toggles pin on `idx` in place without reordering the list.
pub fn toggle_pin(v: &mut [Entry], idx: usize) {
    if let Some(entry) = v.get_mut(idx) {
        entry.pinned = !entry.pinned;
    }
}

/// Removes a single entry by index.
pub fn remove(v: &mut Vec<Entry>, idx: usize) {
    if idx < v.len() {
        v.remove(idx);
    }
}

/// Clears all unpinned entries, leaving pinned items untouched (matches Windows 11).
pub fn clear(v: &mut Vec<Entry>) {
    v.retain(|e| e.pinned);
}

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

/// One clipboard format's bytes, copied out while the clipboard is open; None when absent or over `cap`.
unsafe fn read_format(fmt: u32, cap: usize) -> Option<Vec<u8>> {
    if IsClipboardFormatAvailable(fmt) == 0 {
        return None;
    }
    let h = GetClipboardData(fmt);
    if h.is_null() {
        return None;
    }
    let len = GlobalSize(h as _);
    if len == 0 || len > cap {
        return None;
    }
    let p = GlobalLock(h as _) as *const u8;
    if p.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(p, len).to_vec();
    GlobalUnlock(h as _);
    Some(bytes)
}

/// The Clipboard page of rust-settings shares its switch through a file (common::clipboard):
/// history off keeps nothing, a newer clear stamp empties the unpinned entries. Returns whether
/// history is on. Read on a copy and on Win+V — user-paced, never per frame.
fn sync_settings() -> bool {
    thread_local! { static SEEN_CLEAR: Cell<u64> = const { Cell::new(0) } }
    let clip = winrust_common::clipboard::Clip::load();
    if clip.clear > SEEN_CLEAR.get() {
        SEEN_CLEAR.set(clip.clear);
        HIST.with_borrow_mut(clear);
    }
    clip.history
}

/// WM_CLIPBOARDUPDATE: keeps the new files, text or image, unless the copying app asked clipboard
/// history not to keep it (ExcludeClipboardContentFromMonitorProcessing / CanIncludeInClipboardHistory).
pub unsafe fn on_update(bar: HWND) {
    if !sync_settings() {
        return;
    }
    let excluded = ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"].iter().any(|f| IsClipboardFormatAvailable(format(f)) != 0);
    let has_files = IsClipboardFormatAvailable(CF_HDROP) != 0;
    let has_text = IsClipboardFormatAvailable(CF_UNICODETEXT) != 0;
    let has_dib = IsClipboardFormatAvailable(CF_DIB) != 0;
    let png_fmt = format("PNG");
    let has_png = IsClipboardFormatAvailable(png_fmt) != 0;
    if excluded || (!has_files && !has_text && !has_dib && !has_png) || OpenClipboard(bar) == 0 {
        return;
    }
    let allowed = allows_history(read_format(format("CanIncludeInClipboardHistory"), 4096).as_deref());
    let mut captured = None;
    if allowed && has_files {
        if let Some(bytes) = read_format(CF_HDROP, 4 * 1024 * 1024) {
            let paths = parse_hdrop(&bytes);
            if !paths.is_empty() {
                let cut = drop_effect_is_cut(dword(read_format(format("Preferred DropEffect"), 4096).as_deref()));
                let items = paths
                    .into_iter()
                    .map(|path| {
                        let (size, dir, missing) = if !is_local_path(&path) {
                            (None, false, false)
                        } else {
                            match stat_path(&path) {
                                Some((size, dir)) => (size, dir, false),
                                None => (None, false, true),
                            }
                        };
                        FileItem { path, size, dir, missing }
                    })
                    .collect();
                captured = Some(Content::Files { items, cut });
            }
        }
    }
    if allowed && captured.is_none() && has_text {
        if let Some(bytes) = read_format(CF_UNICODETEXT, 64 * 1024 * 1024) {
            let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            let text = String::from_utf16_lossy(&units);
            if !text.trim().is_empty() {
                captured = Some(Content::Text(text));
            }
        }
    }
    if allowed && captured.is_none() && (has_dib || has_png) {
        let dib = if has_dib { read_format(CF_DIB, MAX_IMAGE_BYTES).unwrap_or_default() } else { vec![] };
        let png = if has_png { read_format(png_fmt, MAX_IMAGE_BYTES) } else { None };
        // A PNG-only copy gets its DIB decoded after the clipboard is closed (below), so the
        // decode never holds other apps' clipboard access hostage.
        let dims = dib_dims(&dib).or_else(|| png.as_deref().and_then(png_dims)).unwrap_or((0, 0));
        if !dib.is_empty() || png.is_some() {
            captured = Some(Content::Image { dib, png, w: dims.0, h: dims.1 });
        }
    }
    CloseClipboard();
    if let Some(Content::Image { dib, png, w, h }) = &mut captured {
        if dib.is_empty() {
            if let Some(p) = png {
                *dib = png_to_dib(p).unwrap_or_default();
            }
        }
        if *w <= 0 || *h <= 0 {
            if let Some((dw, dh)) = dib_dims(dib) {
                *w = dw;
                *h = dh;
            }
        }
    }
    if let Some(c) = captured {
        HIST.with_borrow_mut(|v| push(v, c));
        if let Some(hw) = PANEL.with_borrow(|p| p.as_ref().map(|s| s.hwnd)) {
            resize_and_repaint(hw);
        }
    }
}

/// Writes several formats in one clipboard session (files + drop effect, DIB + PNG).
unsafe fn set_formats(bar: HWND, formats: &[(u32, &[u8])]) -> bool {
    let mut blocks: Vec<(u32, HGLOBAL)> = vec![];
    for &(fmt, bytes) in formats {
        if bytes.is_empty() {
            continue;
        }
        let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if g.is_null() {
            for (_, b) in blocks {
                GlobalFree(b);
            }
            return false;
        }
        let p = GlobalLock(g) as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(g);
        blocks.push((fmt, g));
    }
    if blocks.is_empty() || OpenClipboard(bar) == 0 {
        for (_, b) in blocks {
            GlobalFree(b);
        }
        return false;
    }
    EmptyClipboard();
    let mut ok = true;
    for (fmt, g) in blocks {
        if SetClipboardData(fmt, g as _).is_null() {
            GlobalFree(g); // the clipboard owns the memory only on success
            ok = false;
        }
    }
    CloseClipboard();
    ok
}

unsafe fn set_bytes(bar: HWND, fmt: u32, bytes: &[u8]) -> bool {
    set_formats(bar, &[(fmt, bytes)])
}

/// Reads up to `max_chars` characters of Unicode clipboard text without allocating unbounded buffers.
pub(crate) unsafe fn get_text_capped(hw: HWND, max_chars: usize) -> Option<String> {
    if max_chars == 0 || IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || OpenClipboard(hw) == 0 {
        return None;
    }
    let h = GetClipboardData(CF_UNICODETEXT);
    let mut s = None;
    if !h.is_null() {
        let p = GlobalLock(h as _) as *const u16;
        if !p.is_null() {
            // Allow up to 2 UTF-16 code units per requested char for surrogate pairs.
            let cap = (GlobalSize(h as _) / 2).min(max_chars.saturating_mul(2));
            let n = (0..cap).take_while(|&i| *p.add(i) != 0).count();
            s = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)).chars().take(max_chars).collect());
            GlobalUnlock(h as _);
        }
    }
    CloseClipboard();
    s
}

pub(crate) unsafe fn set_text(bar: HWND, s: &str) -> bool {
    let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
    let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
    set_bytes(bar, CF_UNICODETEXT, bytes)
}

unsafe fn set_entry(bar: HWND, entry: &Entry) -> bool {
    match &entry.content {
        Content::Text(s) => set_text(bar, s),
        Content::Image { dib, png, .. } => {
            // The original PNG when the source gave one, else one encoded from the DIB.
            let encoded;
            let png_bytes: &[u8] = match png {
                Some(p) => p,
                None => {
                    encoded = encode_png_from_dib(dib).unwrap_or_default();
                    &encoded
                }
            };
            set_formats(bar, &[(CF_DIB, dib), (format("PNG"), png_bytes)])
        }
        Content::Files { items, cut } => {
            let paths: Vec<String> = items.iter().map(|i| i.path.clone()).collect();
            let hdrop = build_hdrop(&paths);
            let effect = if *cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY }.to_le_bytes();
            set_formats(bar, &[(CF_HDROP, &hdrop), (format("Preferred DropEffect"), &effect)])
        }
    }
}

/// Text preview formatted cleanly for multi-line card display (collapses excessive blank lines/tabs).
fn preview_text(s: &str) -> String {
    let mut lines = Vec::new();
    for line in s.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(trimmed.split_whitespace().collect::<Vec<_>>().join(" "));
            if lines.len() == 4 {
                break;
            }
        }
    }
    let joined = if lines.is_empty() {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        lines.join("\n")
    };
    if joined.chars().count() > 240 {
        format!("{}…", joined.chars().take(240).collect::<String>())
    } else {
        joined
    }
}

/// Scales `(w, h)` proportionally to fit inside `(max_w, max_h)`.
fn fit_image(w: i32, h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    if w <= 0 || h <= 0 || max_w <= 0 || max_h <= 0 {
        return (max_w.max(1), max_h.max(1));
    }
    let s = (max_w as f32 / w as f32).min(max_h as f32 / h as f32).min(1.0);
    (((w as f32 * s).round() as i32).max(1), ((h as f32 * s).round() as i32).max(1))
}

/// Clamps a `(w, h)` popup into the monitor's work area `work` with an 8px margin.
fn clamp_to_work(x: i32, y: i32, w: i32, h: i32, work: RECT) -> (i32, i32) {
    let min_x = work.left + 8;
    let max_x = (work.right - w - 8).max(min_x);
    let min_y = work.top + 8;
    let max_y = (work.bottom - h - 8).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// Original HIST indices matching `query`, in HIST order. The matching itself is
/// control::ClipHistory::search over a history rebuilt from HIST (text itself, file paths,
/// an image label); entries are pushed in HIST order, so a search hit's id - 1 is the
/// original index, a unique hash keeps duplicate copies, and `at` counts down so the
/// search's newest-first sort keeps the panel's order. An empty query is every entry.
fn visible_indices(v: &[Entry], query: &str) -> Vec<usize> {
    use winrust_common::control::{ClipHistory, ClipKind};
    if query.trim().is_empty() {
        return (0..v.len()).collect();
    }
    let mut hist = ClipHistory::new(v.len().max(1), u64::MAX);
    for (i, e) in v.iter().enumerate() {
        let (kind, preview, paths) = match &e.content {
            Content::Text(t) => (ClipKind::Text, t.clone(), Vec::new()),
            Content::Image { w, h, .. } => (ClipKind::Image, format!("Image {w}×{h}"), Vec::new()),
            Content::Files { items, .. } => (ClipKind::File, files_title(items), items.iter().map(|f| f.path.clone()).collect()),
        };
        hist.push("", kind, &preview, paths, 0, (v.len() - i) as u64, Some(i as u64));
    }
    hist.search(None, query).into_iter().map(|e| (e.id - 1) as usize).filter(|&i| i < v.len()).collect()
}

/// The panel's current query ("" when closed).
fn panel_query() -> String {
    PANEL.with_borrow(|p| p.as_ref().map_or_else(String::new, |st| st.query.clone()))
}

/// Logical height of all cards stacked, and panel logical height.
fn content_and_panel_h(v: &[Entry], vis: &[usize]) -> (i32, i32) {
    if vis.is_empty() {
        return (0, HEAD_H + EMPTY_H);
    }
    let cards: i32 = vis.iter().map(|&i| v[i].card_height() + CARD_GAP).sum::<i32>() + 6;
    let total = (HEAD_H + cards).clamp(HEAD_H + TEXT_CARD_H + 18, PANEL_MAX_H);
    (cards, total)
}

fn max_scroll(v: &[Entry], vis: &[usize], panel_h: i32) -> i32 {
    let (content_h, _) = content_and_panel_h(v, vis);
    let view_h = (panel_h - HEAD_H).max(0);
    (content_h - view_h).max(0)
}

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT { left: crate::sc(l), top: crate::sc(t), right: crate::sc(r), bottom: crate::sc(b) }
}

fn pt_in(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn close_btn_rect() -> RECT {
    rc(PANEL_W - 34, 6, PANEL_W - 10, 26)
}

/// Right edge aligns flush with the clipboard cards (`PANEL_W - PAD_X`).
fn clear_btn_rect() -> RECT {
    rc(PANEL_W - PAD_X - 88, 30, PANEL_W - PAD_X, 56)
}

/// Logical `(top, bottom)` of each card inside the scroll container (before scroll offset).
fn card_spans(v: &[Entry], vis: &[usize]) -> Vec<(i32, i32)> {
    let mut y = 2;
    vis.iter()
        .map(|&i| {
            let h = v[i].card_height();
            let span = (y, y + h);
            y += h + CARD_GAP;
            span
        })
        .collect()
}

fn card_rects(top: i32, bottom: i32, scroll: i32) -> (RECT, RECT, RECT) {
    let t = HEAD_H + top - scroll;
    let b = HEAD_H + bottom - scroll;
    let card = rc(PAD_X, t, PANEL_W - PAD_X, b);
    let rx = PANEL_W - PAD_X - 8 - BTN_SZ;
    let rem = rc(rx, t + 8, rx + BTN_SZ, t + 8 + BTN_SZ);
    let pin = rc(rx, b - 8 - BTN_SZ, rx + BTN_SZ, b - 8);
    (card, rem, pin)
}

fn hit_test(v: &[Entry], vis: &[usize], scroll: i32, panel_h: i32, x: i32, y: i32) -> Option<Hit> {
    if pt_in(close_btn_rect(), x, y) {
        return Some(Hit::Close);
    }
    if v.iter().any(|e| !e.pinned) && pt_in(clear_btn_rect(), x, y) {
        return Some(Hit::Clear);
    }
    let view_top = crate::sc(HEAD_H);
    let view_bot = crate::sc(panel_h);
    if y < view_top || y >= view_bot {
        return None;
    }
    for (pos, (top, bottom)) in card_spans(v, vis).into_iter().enumerate() {
        let i = vis[pos]; // hits carry the original HIST index, filtered or not
        let (card, rem, pin) = card_rects(top, bottom, scroll);
        if card.bottom <= view_top || card.top >= view_bot {
            continue;
        }
        if pt_in(rem, x, y) {
            return Some(Hit::Remove(i));
        }
        if pt_in(pin, x, y) {
            return Some(Hit::Pin(i));
        }
        if pt_in(card, x, y) {
            return Some(Hit::Card(i));
        }
    }
    None
}

unsafe fn mk_font(px: i32, weight: i32, face: &str) -> HFONT {
    let mut lf: LOGFONTW = zeroed();
    lf.lfHeight = -crate::sc(px);
    lf.lfWeight = weight;
    lf.lfQuality = CLEARTYPE_QUALITY;
    for (dst, src) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
        *dst = src;
    }
    CreateFontIndirectW(&lf)
}

/// Spawns near the mouse cursor, clamped to that cursor's monitor work area (multi-monitor safe).
unsafe fn cursor_origin(pw: i32, ph: i32) -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let want_x = pt.x - pw / 2;
    let want_y = pt.y + crate::sc(14);
    if GetMonitorInfoW(mon, &mut mi) != 0 {
        clamp_to_work(want_x, want_y, pw, ph, mi.rcWork)
    } else {
        (want_x.max(8), want_y.max(8))
    }
}

unsafe fn close_panel() {
    if let Some(st) = PANEL.take() {
        if !st.hwnd.is_null() {
            DestroyWindow(st.hwnd);
        }
    }
}

unsafe fn apply_window_style(hw: HWND, pw_px: i32, ph_px: i32) {
    let st = crate::style();
    let dark: i32 = (!st.light()) as i32;
    let _ = DwmSetWindowAttribute(hw, 20, &dark as *const i32 as _, 4);
    let corner: i32 = if st.square() { 1 } else { 2 }; // DWMWCP_DONOTROUND / DWMWCP_ROUND
    let dwm = DwmSetWindowAttribute(hw, 33, &corner as *const i32 as _, 4) == 0;
    if st.square() || dwm {
        SetWindowRgn(hw, null_mut(), 1);
    } else {
        SetWindowRgn(hw, CreateRoundRectRgn(0, 0, pw_px + 1, ph_px + 1, crate::sc(14), crate::sc(14)), 1);
    }
    let border = crate::pal().line;
    let _ = DwmSetWindowAttribute(hw, 34, &border as *const u32 as _, 4);
}

/// Resizes the panel in place, preserving any position the user dragged it to (only clamping if growth overflows).
unsafe fn resize_and_repaint(hw: HWND) {
    let query = panel_query();
    let ph = HIST.with_borrow(|v| {
        let vis = visible_indices(v, &query);
        let (_, ph) = content_and_panel_h(v, &vis);
        PANEL.with_borrow_mut(|p| {
            let Some(st) = p.as_mut() else { return };
            let ms = max_scroll(v, &vis, ph);
            st.scroll = st.scroll.clamp(0, ms);
            st.sel = if vis.is_empty() { 0 } else { st.sel.min(vis.len() - 1) };
        });
        ph
    });
    let (pw_px, ph_px) = (crate::sc(PANEL_W), crate::sc(ph));
    let mut wr: RECT = zeroed();
    if GetWindowRect(hw, &mut wr) != 0 {
        let pt = POINT { x: (wr.left + wr.right) / 2, y: (wr.top + wr.bottom) / 2 };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let (cx, cy) = clamp_to_work(wr.left, wr.top, pw_px, ph_px, mi.rcWork);
            if cx != wr.left || cy != wr.top {
                SetWindowPos(hw, HWND_TOPMOST, cx, cy, pw_px, ph_px, SWP_NOACTIVATE);
            } else {
                SetWindowPos(hw, HWND_TOPMOST, 0, 0, pw_px, ph_px, SWP_NOMOVE | SWP_NOACTIVATE);
            }
        } else {
            SetWindowPos(hw, HWND_TOPMOST, 0, 0, pw_px, ph_px, SWP_NOMOVE | SWP_NOACTIVATE);
        }
    } else {
        SetWindowPos(hw, HWND_TOPMOST, 0, 0, pw_px, ph_px, SWP_NOMOVE | SWP_NOACTIVATE);
    }
    apply_window_style(hw, pw_px, ph_px);
    InvalidateRect(hw, null(), 0);
}

unsafe fn ensure_visible(sel: usize) {
    let query = panel_query();
    HIST.with_borrow(|v| {
        let vis = visible_indices(v, &query);
        let spans = card_spans(v, &vis);
        let Some(&(top, bottom)) = spans.get(sel) else { return };
        let (_, ph) = content_and_panel_h(v, &vis);
        let view_h = ph - HEAD_H;
        let ms = max_scroll(v, &vis, ph);
        PANEL.with_borrow_mut(|p| {
            let Some(st) = p.as_mut() else { return };
            if top < st.scroll {
                st.scroll = top.max(0);
            } else if bottom > st.scroll + view_h {
                st.scroll = (bottom - view_h).clamp(0, ms);
            }
        });
    });
}

unsafe fn paste_index(idx: usize) {
    // A file entry is re-stated at paste time: pasting a path that is gone would fail silently in the target.
    let picked = HIST.with_borrow_mut(|v| {
        let entry = v.get_mut(idx)?;
        if let Content::Files { items, .. } = &mut entry.content {
            refresh_files(items, stat_path);
        }
        Some(entry.clone())
    });
    let ctx = PANEL.with_borrow(|p| p.as_ref().map(|s| (s.bar, s.target)));
    close_panel();
    let Some(entry) = picked else { return };
    if let Content::Files { items, .. } = &entry.content {
        let missing: Vec<&str> = items.iter().filter(|i| i.missing).map(|i| i.path.as_str()).collect();
        if !missing.is_empty() {
            let shown = missing[..missing.len().min(5)].join("\n");
            let more = if missing.len() > 5 {
                winrust_common::tf!("\n…и ещё {}", "\n…and {} more", ja: "\n…ほか {} 件", pt: "\n…e mais {}", zh: "\n…还有 {} 个", es: "\n…y {} más", de: "\n…und {} weitere", fr: "\n…et {} de plus", tr: "\n…ve {} tane daha", tw: "\n…還有 {} 個", missing.len() - 5)
            } else {
                String::new()
            };
            let text = winrust_common::tf!("Не вставлено: файл уже удалён или перемещён:\n{}{}", "Not pasted: the file was already deleted or moved:\n{}{}", ja: "貼り付けできませんでした。ファイルは削除または移動されています:\n{}{}", pt: "Não colado: o arquivo já foi excluído ou movido:\n{}{}", zh: "未粘贴：文件已被删除或移动：\n{}{}", es: "No se pegó: el archivo ya se eliminó o se movió:\n{}{}", de: "Nicht eingefügt: Die Datei wurde bereits gelöscht oder verschoben:\n{}{}", fr: "Non collé : le fichier a déjà été supprimé ou déplacé :\n{}{}", tr: "Yapıştırılmadı: dosya zaten silinmiş veya taşınmış:\n{}{}", tw: "未貼上：檔案已被刪除或移動：\n{}{}", shown, more);
            let title = winrust_common::t!("Буфер обмена", "Clipboard", ja: "クリップボード", pt: "Área de transferência", zh: "剪贴板", es: "Portapapeles", de: "Zwischenablage", fr: "Presse-papiers", tr: "Pano", tw: "剪貼簿");
            MessageBoxW(null_mut(), crate::wide(&text).as_ptr(), crate::wide(title).as_ptr(), MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND);
            return;
        }
    }
    if let Some((bar, target)) = ctx {
        if set_entry(bar, &entry) && !target.is_null() {
            crate::force_fg(target);
            crate::keys(&[VK_CONTROL, b'V' as u16]);
        }
    }
}

/// Win+V: opens (or toggles closed) the Windows 11-style clipboard history panel near the mouse cursor.
pub unsafe fn show(bar: HWND, _cx: i32) {
    sync_settings(); // a clear / switch-off in Settings shows here at once
    if PANEL.with_borrow(|p| p.is_some()) {
        close_panel();
        return;
    }
    HIST.with_borrow_mut(|v| {
        for entry in v.iter_mut() {
            if let Content::Files { items, .. } = &mut entry.content {
                refresh_files(items, stat_path);
            }
        }
    });
    let target = GetForegroundWindow();
    let hi = GetModuleHandleW(null());
    let cls = crate::wide("WinRustClipboard");
    if !CLASS_READY.replace(true) {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: hi,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cls.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
    let (_, ph) = HIST.with_borrow(|v| content_and_panel_h(v, &visible_indices(v, "")));
    let (pw_px, ph_px) = (crate::sc(PANEL_W), crate::sc(ph));
    let (x, y) = cursor_origin(pw_px, ph_px);
    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cls.as_ptr(),
        null(),
        WS_POPUP | WS_CLIPCHILDREN,
        x,
        y,
        pw_px,
        ph_px,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    if hw.is_null() {
        return;
    }
    apply_window_style(hw, pw_px, ph_px);

    PANEL.set(Some(PanelState { hwnd: hw, bar, target, scroll: 0, sel: 0, query: String::new(), hover: None, tracking: false }));
    ShowWindow(hw, SW_SHOW);
    crate::force_fg(hw);
    InvalidateRect(hw, null(), 0);
}

unsafe fn draw_card_border(dc: HDC, r: RECT, fill_c: u32, border_c: u32, border_px: i32, rad: i32) {
    if crate::style().light() && !crate::style().square() {
        crate::fill(dc, RECT { top: r.top + crate::sc(1), bottom: r.bottom + crate::sc(2), ..r }, crate::mix(crate::pal().bg, crate::pal().dim, 0.16), rad);
    }
    crate::fill(dc, r, border_c, rad);
    let inner = RECT {
        left: r.left + border_px,
        top: r.top + border_px,
        right: r.right - border_px,
        bottom: r.bottom - border_px,
    };
    if inner.right > inner.left && inner.bottom > inner.top {
        crate::fill(dc, inner, fill_c, (rad - border_px).max(0));
    }
}

unsafe fn draw_dib_preview(dc: HDC, dib: &[u8], w: i32, h: i32, dst: RECT) {
    let Some(px_off) = dib_pixel_offset(dib) else { return };
    let (dw, dh) = fit_image(w, h, dst.right - dst.left, dst.bottom - dst.top);
    let left = dst.left;
    let top = dst.top + ((dst.bottom - dst.top) - dh) / 2;
    let img_rc = RECT { left, top, right: left + dw, bottom: top + dh };

    let saved = SaveDC(dc);
    if !crate::style().square() {
        let rgn = CreateRoundRectRgn(img_rc.left, img_rc.top, img_rc.right + 1, img_rc.bottom + 1, crate::sc(8), crate::sc(8));
        if !rgn.is_null() {
            ExtSelectClipRgn(dc, rgn, RGN_AND);
            DeleteObject(rgn);
        }
    }
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, null_mut());
    StretchDIBits(
        dc,
        img_rc.left,
        img_rc.top,
        dw,
        dh,
        0,
        0,
        w,
        h,
        dib.as_ptr().add(px_off) as *const _,
        dib.as_ptr() as *const BITMAPINFO,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    RestoreDC(dc, saved);
}

unsafe fn paint(hw: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hw, &mut cr);
    let (w, h) = (cr.right.max(1), cr.bottom.max(1));

    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, w, h);
    let old_bmp = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);

    let p = crate::pal();
    let light = crate::style().light();
    let bg = p.bg;
    let card_bg = winrust_common::style::card();
    let card_hover = if light { crate::mix(card_bg, p.accent, 0.06) } else { crate::mix(card_bg, p.text, 0.05) };
    let card_edge = if light { crate::mix(bg, p.line, 0.9) } else { crate::mix(card_bg, p.text, 0.08) };

    let outer_edge = if light { crate::mix(bg, p.dim, 0.3) } else { crate::mix(bg, p.text, 0.12) };
    crate::fill(dc, cr, outer_edge, 0);
    let inner_cr = RECT { left: 1, top: 1, right: (w - 1).max(1), bottom: (h - 1).max(1) };
    crate::fill(dc, inner_cr, bg, 0);
    winrust_common::style::backdrop(dc, inner_cr, crate::sc(100) as f32 / 100.0);

    let ui = winrust_common::style::ui_face();
    let ico = winrust_common::style::icon_face();
    let f_title = mk_font(15, FW_SEMIBOLD as i32, ui);
    let f_body = mk_font(13, FW_NORMAL as i32, ui);
    let f_small = mk_font(11, FW_NORMAL as i32, ui);
    let f_btn = mk_font(12, FW_MEDIUM as i32, ui);
    let f_glyph = mk_font(13, FW_NORMAL as i32, ico);
    let f_glyph_lg = mk_font(16, FW_NORMAL as i32, ico);

    let (scroll, sel, hover, query) = PANEL.with_borrow(|st| st.as_ref().map_or((0, 0, None, String::new()), |s| (s.scroll, s.sel, s.hover, s.query.clone())));

    // Top drag pill handle (matches Windows 11 clipboard flyout).
    crate::fill(dc, rc(PANEL_W / 2 - 18, 10, PANEL_W / 2 + 18, 13), crate::mix(bg, p.dim, 0.45), crate::sc(3));

    // Close × button at top-right.
    let close_rc = close_btn_rect();
    if hover == Some(Hit::Close) {
        crate::fill(dc, close_rc, crate::mix(bg, p.text, 0.10), crate::sc(6));
    }
    SelectObject(dc, f_glyph);
    crate::text(dc, "\u{E711}", close_rc, if hover == Some(Hit::Close) { p.text } else { p.dim }, DT_CENTER);

    // Header row: Clipboard icon + title on left, "Clear all" flush with card right edge.
    SelectObject(dc, f_glyph_lg);
    crate::text(dc, "\u{E77F}", rc(PAD_X, 30, PAD_X + 22, 56), p.accent, DT_CENTER);
    SelectObject(dc, f_title);
    let title = winrust_common::t!("Буфер обмена", "Clipboard", ja: "クリップボード", pt: "Área de transferência", zh: "剪贴板", es: "Portapapeles", de: "Zwischenablage", fr: "Presse-papiers", tr: "Pano", tw: "剪貼簿");
    crate::text(dc, title, rc(PAD_X + 26, 30, PANEL_W - PAD_X - 96, 56), p.text, DT_LEFT);

    // Search field: type to filter the cards (Esc clears the query first, then closes).
    let field_rc = rc(PAD_X, 60, PANEL_W - PAD_X, 88);
    draw_card_border(dc, field_rc, card_bg, if query.is_empty() { card_edge } else { p.accent }, 1, crate::sc(8));
    SelectObject(dc, f_glyph);
    crate::text(dc, "\u{E721}", rc(PAD_X + 6, 60, PAD_X + 30, 88), p.dim, DT_CENTER);
    SelectObject(dc, f_body);
    if query.is_empty() {
        let hint = winrust_common::t!("Поиск по истории…", "Search history…", ja: "履歴を検索…", pt: "Pesquisar no histórico…", zh: "搜索历史记录…", es: "Buscar en el historial…", de: "Verlauf durchsuchen…", fr: "Rechercher dans l’historique…", tr: "Geçmişte ara…", tw: "搜尋歷程記錄…");
        crate::text(dc, hint, rc(PAD_X + 32, 60, PANEL_W - PAD_X - 8, 88), p.dim, DT_LEFT);
    } else {
        crate::text(dc, &format!("{query}|"), rc(PAD_X + 32, 60, PANEL_W - PAD_X - 8, 88), p.text, DT_LEFT);
    }

    HIST.with_borrow(|v| {
        if !v.is_empty() {
            let clr_rc = clear_btn_rect();
            let has_unpinned = v.iter().any(|e| !e.pinned);
            let clr_label = winrust_common::t!("Очистить всё", "Clear all", ja: "すべてクリア", pt: "Limpar tudo", zh: "全部清除", es: "Borrar todo", de: "Alle löschen", fr: "Tout effacer", tr: "Hepsini temizle", tw: "全部清除");
            let hot = has_unpinned && hover == Some(Hit::Clear);
            let cfill = if hot { crate::mix(card_bg, p.text, 0.08) } else { card_bg };
            draw_card_border(dc, clr_rc, cfill, card_edge, 1, crate::sc(6));
            SelectObject(dc, f_btn);
            crate::text(dc, clr_label, clr_rc, if has_unpinned { p.text } else { p.dim }, DT_CENTER);
        }

        let vis = visible_indices(v, &query);
        let (_, panel_h) = content_and_panel_h(v, &vis);
        if v.is_empty() {
            SelectObject(dc, f_glyph_lg);
            crate::text(dc, "\u{E77F}", rc(0, HEAD_H + 30, PANEL_W, HEAD_H + 62), p.dim, DT_CENTER);
            SelectObject(dc, f_title);
            let empty_t = winrust_common::t!("Буфер обмена пуст", "Nothing here yet", ja: "履歴は空です", pt: "Nada aqui ainda", zh: "剪贴板为空", es: "El portapapeles está vacío", de: "Zwischenablage ist leer", fr: "Presse-papiers vide", tr: "Pano geçmişi boş", tw: "剪貼簿是空的");
            crate::text(dc, empty_t, rc(PAD_X, HEAD_H + 66, PANEL_W - PAD_X, HEAD_H + 92), p.text, DT_CENTER);
            SelectObject(dc, f_small);
            let empty_s = empty_hint(winrust_common::shortcuts::get(winrust_common::shortcuts::Action::BarSnip));
            let sr = rc(PAD_X + 12, HEAD_H + 96, PANEL_W - PAD_X - 12, HEAD_H + 146);
            winrust_common::dwrite::draw_text(dc, &empty_s, sr, p.dim, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
            return;
        }
        if vis.is_empty() {
            SelectObject(dc, f_glyph_lg);
            crate::text(dc, "\u{E721}", rc(0, HEAD_H + 30, PANEL_W, HEAD_H + 62), p.dim, DT_CENTER);
            SelectObject(dc, f_title);
            let none_t = winrust_common::t!("Ничего не нашлось", "No matches", ja: "見つかりません", pt: "Sem resultados", zh: "没有匹配项", es: "Sin resultados", de: "Keine Treffer", fr: "Aucun résultat", tr: "Sonuç yok", tw: "沒有相符項目");
            crate::text(dc, none_t, rc(PAD_X, HEAD_H + 66, PANEL_W - PAD_X, HEAD_H + 92), p.text, DT_CENTER);
            SelectObject(dc, f_small);
            let none_s = winrust_common::t!("Esc очищает поиск", "Esc clears the search", ja: "Esc で検索をクリア", pt: "Esc limpa a pesquisa", zh: "按 Esc 清除搜索", es: "Esc borra la búsqueda", de: "Esc löscht die Suche", fr: "Échap efface la recherche", tr: "Esc aramayı temizler", tw: "Esc 清除搜尋");
            crate::text(dc, none_s, rc(PAD_X, HEAD_H + 96, PANEL_W - PAD_X, HEAD_H + 122), p.dim, DT_CENTER);
            return;
        }

        // Clip card list strictly below the header so scrolling never bleeds over the title.
        let view_top = crate::sc(HEAD_H);
        let view_bot = h - crate::sc(6);
        let saved = SaveDC(dc);
        IntersectClipRect(dc, 0, view_top, w, view_bot);

        for (pos, (top, bottom)) in card_spans(v, &vis).into_iter().enumerate() {
            let i = vis[pos]; // the original HIST index; sel/pos are positions in the filtered list
            let (card, rem_rc, pin_rc) = card_rects(top, bottom, scroll);
            if card.bottom <= view_top || card.top >= view_bot {
                continue;
            }
            let entry = &v[i];
            let is_sel = pos == sel;
            let is_hot = matches!(hover, Some(Hit::Card(j) | Hit::Remove(j) | Hit::Pin(j)) if j == i);
            let bg_c = if is_hot { card_hover } else { card_bg };
            let (b_col, b_px) = if is_sel { (p.accent, crate::sc(2).max(2)) } else { (card_edge, 1) };
            draw_card_border(dc, card, bg_c, b_col, b_px, crate::sc(10));

            let content_r = RECT {
                left: card.left + crate::sc(12),
                top: card.top + crate::sc(9),
                right: rem_rc.left - crate::sc(8),
                bottom: card.bottom - crate::sc(9),
            };
            match &entry.content {
                Content::Text(s) => {
                    SelectObject(dc, f_body);
                    winrust_common::dwrite::draw_text(dc, &preview_text(s), content_r, p.text, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
                Content::Files { items, cut } => {
                    let missing = items.iter().filter(|i| i.missing).count();
                    let all_missing = missing == items.len();
                    SelectObject(dc, f_glyph_lg);
                    let glyph = if *cut { "\u{E8C6}" } else if items.first().is_some_and(|i| i.dir) { "\u{E8B7}" } else { "\u{E8A5}" };
                    crate::text(dc, glyph, RECT { right: content_r.left + crate::sc(30), ..content_r }, if all_missing { crate::BAD } else { p.accent }, DT_LEFT);
                    let text_r = RECT { left: content_r.left + crate::sc(34), ..content_r };
                    SelectObject(dc, f_body);
                    let title_r = RECT { bottom: text_r.top + crate::sc(24), ..text_r };
                    winrust_common::dwrite::draw_text(dc, &files_title(items), title_r, if all_missing { p.dim } else { p.text }, DT_LEFT | DT_TOP | DT_END_ELLIPSIS | DT_NOPREFIX);
                    let (total, exact) = files_total(items);
                    let count = winrust_common::tf!("объектов: {}", "{} item(s)", ja: "{} 個の項目", pt: "{} item(ns)", zh: "{} 个项目", es: "{} elemento(s)", de: "{} Elemente", fr: "{} élément(s)", tr: "{} öğe", tw: "{} 個項目", items.len());
                    let size = if exact || total > 0 {
                        format!("  ·  {}{}", if exact { "" } else { "≥ " }, if total < 1024 { format!("{total} B") } else { winrust_common::mft::human(total) })
                    } else {
                        String::new()
                    };
                    let mode = if *cut {
                        winrust_common::t!("вырезано", "cut", ja: "切り取り", pt: "recortado", zh: "剪切", es: "cortado", de: "ausgeschnitten", fr: "coupé", tr: "kesildi", tw: "已剪下")
                    } else {
                        winrust_common::t!("скопировано", "copied", ja: "コピー", pt: "copiado", zh: "已复制", es: "copiado", de: "kopiert", fr: "copié", tr: "kopyalandı", tw: "已複製")
                    };
                    let gone = if missing > 0 {
                        format!("  ·  {}", winrust_common::tf!("нет на месте: {}", "{} missing", ja: "{} 件が見つかりません", pt: "{} ausente(s)", zh: "{} 个已不存在", es: "{} ya no existe(n)", de: "{} nicht mehr vorhanden", fr: "{} introuvable(s)", tr: "{} tanesi yok", tw: "{} 個已不存在", missing))
                    } else {
                        String::new()
                    };
                    SelectObject(dc, f_small);
                    let sub_r = RECT { top: text_r.bottom - crate::sc(18), ..text_r };
                    crate::text(dc, &format!("{count}{size}  ·  {mode}{gone}"), sub_r, if missing > 0 { crate::BAD } else { p.dim }, DT_LEFT);
                }
                Content::Image { dib, w: iw, h: ih, .. } => {
                    let img_area = RECT { bottom: content_r.bottom - crate::sc(16), ..content_r };
                    draw_dib_preview(dc, dib, *iw, *ih, img_area);
                    SelectObject(dc, f_small);
                    let dim_rc = RECT { top: content_r.bottom - crate::sc(15), ..content_r };
                    let tag = winrust_common::t!("Изображение", "Image", ja: "画像", pt: "Imagem", zh: "图片", es: "Imagen", de: "Bild", fr: "Image", tr: "Görsel", tw: "圖片");
                    crate::text(dc, &format!("{tag} · {iw}×{ih}"), dim_rc, p.dim, DT_LEFT);
                }
            }

            // Right-column action buttons: Remove (×) on top, Pin on bottom (matching Win11 layout).
            let rem_hot = hover == Some(Hit::Remove(i));
            if rem_hot {
                crate::fill(dc, rem_rc, crate::mix(bg_c, crate::BAD, 0.22), crate::sc(6));
            }
            SelectObject(dc, f_glyph);
            crate::text(dc, "\u{E711}", rem_rc, if rem_hot { crate::BAD } else { p.dim }, DT_CENTER);

            let pin_hot = hover == Some(Hit::Pin(i));
            if entry.pinned {
                crate::fill(dc, pin_rc, crate::mix(bg_c, p.accent, if pin_hot { 0.28 } else { 0.16 }), crate::sc(6));
            } else if pin_hot {
                crate::fill(dc, pin_rc, crate::mix(bg_c, p.text, 0.10), crate::sc(6));
            }
            // \u{E718} = Pin (angled), \u{E840} = Pinned (solid/upright) in Segoe MDL2 / Fluent Icons.
            crate::text(dc, if entry.pinned { "\u{E840}" } else { "\u{E718}" }, pin_rc, if entry.pinned { p.accent } else if pin_hot { p.text } else { p.dim }, DT_CENTER);
        }

        // Subtle scrollbar thumb when content exceeds viewport.
        let ms = max_scroll(v, &vis, panel_h);
        if ms > 0 {
            let (content_h, _) = content_and_panel_h(v, &vis);
            let track_t = view_top + crate::sc(4);
            let track_h = (view_bot - track_t - crate::sc(4)).max(1);
            let thumb_h = ((track_h as f32 * (panel_h - HEAD_H) as f32 / content_h.max(1) as f32) as i32).clamp(crate::sc(24), track_h);
            let thumb_y = track_t + ((track_h - thumb_h) as f32 * (scroll as f32 / ms as f32)) as i32;
            let bar_rc = RECT { left: w - crate::sc(6), top: thumb_y, right: w - crate::sc(3), bottom: thumb_y + thumb_h };
            crate::fill(dc, bar_rc, crate::mix(bg, p.dim, 0.55), crate::sc(3));
        }

        RestoreDC(dc, saved);
    });

    BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    for f in [f_title, f_body, f_small, f_btn, f_glyph, f_glyph_lg] {
        DeleteObject(f as _);
    }
    SelectObject(dc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hw, &ps);
}

unsafe fn current_hit(x: i32, y: i32) -> Option<Hit> {
    let query = panel_query();
    HIST.with_borrow(|v| {
        let vis = visible_indices(v, &query);
        let (_, ph) = content_and_panel_h(v, &vis);
        let scroll = PANEL.with_borrow(|p| p.as_ref().map_or(0, |s| s.scroll));
        hit_test(v, &vis, scroll, ph, x, y)
    })
}

unsafe fn on_key(hw: HWND, vk: u16) {
    let query = panel_query();
    let vis = HIST.with_borrow(|v| visible_indices(v, &query));
    let len = vis.len();
    match vk {
        // Esc clears a query first; only an empty query closes the panel
        VK_ESCAPE if !query.is_empty() => {
            PANEL.with_borrow_mut(|p| {
                if let Some(st) = p.as_mut() {
                    st.query.clear();
                    st.sel = 0;
                    st.scroll = 0;
                }
            });
            resize_and_repaint(hw);
        }
        VK_ESCAPE => close_panel(),
        VK_UP if len > 0 => {
            let next = PANEL.with_borrow_mut(|p| {
                let st = p.as_mut()?;
                st.sel = st.sel.saturating_sub(1);
                Some(st.sel)
            });
            if let Some(s) = next {
                ensure_visible(s);
                InvalidateRect(hw, null(), 0);
            }
        }
        VK_DOWN if len > 0 => {
            let next = PANEL.with_borrow_mut(|p| {
                let st = p.as_mut()?;
                st.sel = (st.sel + 1).min(len - 1);
                Some(st.sel)
            });
            if let Some(s) = next {
                ensure_visible(s);
                InvalidateRect(hw, null(), 0);
            }
        }
        VK_RETURN if len > 0 => {
            if let Some(s) = PANEL.with_borrow(|p| p.as_ref().map(|st| st.sel)) {
                if let Some(&i) = vis.get(s) {
                    paste_index(i); // the original HIST index, filtered or not
                }
            }
        }
        VK_DELETE if len > 0 => {
            if let Some(s) = PANEL.with_borrow(|p| p.as_ref().map(|st| st.sel)) {
                if let Some(&i) = vis.get(s) {
                    HIST.with_borrow_mut(|v| remove(v, i));
                    resize_and_repaint(hw);
                }
            }
        }
        _ => {}
    }
}

/// Typing filters the cards: printable characters extend the query, Backspace shortens it.
/// Control characters (Ctrl+letter, Enter, Tab, Esc) never reach the query.
unsafe fn on_char(hw: HWND, ch: u32) {
    let changed = PANEL.with_borrow_mut(|p| {
        let Some(st) = p.as_mut() else { return false };
        if ch == 0x08 {
            st.query.pop().is_some()
        } else if let Some(c) = char::from_u32(ch).filter(|c| !c.is_control()) {
            if st.query.chars().count() < 128 {
                st.query.push(c);
                true
            } else {
                false
            }
        } else {
            false
        }
    });
    if changed {
        PANEL.with_borrow_mut(|p| {
            if let Some(st) = p.as_mut() {
                st.sel = 0;
                st.scroll = 0;
            }
        });
        resize_and_repaint(hw);
    }
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xffff) as i16 as i32;
    let y = ((lp >> 16) & 0xffff) as i16 as i32;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xffff) == WA_INACTIVE as usize {
                close_panel();
            }
            0
        }
        WM_MOUSEMOVE => {
            let hit = current_hit(x, y);
            let mut need_paint = false;
            PANEL.with_borrow_mut(|p| {
                if let Some(st) = p.as_mut() {
                    if !st.tracking {
                        let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hw, dwHoverTime: 0 };
                        TrackMouseEvent(&mut tme);
                        st.tracking = true;
                    }
                    if st.hover != hit {
                        st.hover = hit;
                        need_paint = true;
                    }
                }
            });
            if need_paint {
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        crate::WM_MOUSELEAVE => {
            PANEL.with_borrow_mut(|p| {
                if let Some(st) = p.as_mut() {
                    st.tracking = false;
                    st.hover = None;
                }
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            // Clicking empty space in the header lets the user drag the panel smoothly.
            if current_hit(x, y).is_none() && y < crate::sc(HEAD_H) {
                ReleaseCapture();
                SendMessageW(hw, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
            }
            0
        }
        WM_LBUTTONUP => {
            match current_hit(x, y) {
                Some(Hit::Close) => close_panel(),
                Some(Hit::Clear) => {
                    HIST.with_borrow_mut(clear);
                    resize_and_repaint(hw);
                }
                Some(Hit::Remove(i)) => {
                    HIST.with_borrow_mut(|v| remove(v, i));
                    resize_and_repaint(hw);
                }
                Some(Hit::Pin(i)) => {
                    HIST.with_borrow_mut(|v| toggle_pin(v, i));
                    resize_and_repaint(hw);
                }
                Some(Hit::Card(i)) => paste_index(i),
                None => {}
            }
            0
        }
        WM_RBUTTONUP => {
            if let Some(Hit::Card(i) | Hit::Pin(i) | Hit::Remove(i)) = current_hit(x, y) {
                HIST.with_borrow_mut(|v| toggle_pin(v, i));
                resize_and_repaint(hw);
            }
            0
        }
        WM_MBUTTONUP => {
            if let Some(Hit::Card(i) | Hit::Pin(i) | Hit::Remove(i)) = current_hit(x, y) {
                HIST.with_borrow_mut(|v| remove(v, i));
                resize_and_repaint(hw);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16 as i32;
            let query = panel_query();
            HIST.with_borrow(|v| {
                let vis = visible_indices(v, &query);
                let (_, ph) = content_and_panel_h(v, &vis);
                let ms = max_scroll(v, &vis, ph);
                PANEL.with_borrow_mut(|p| {
                    if let Some(st) = p.as_mut() {
                        st.scroll = (st.scroll - delta / 3).clamp(0, ms);
                    }
                });
            });
            InvalidateRect(hw, null(), 0);
            0
        }
        WM_KEYDOWN => {
            on_key(hw, wp as u16);
            0
        }
        WM_CHAR => {
            on_char(hw, wp as u32);
            0
        }
        WM_DESTROY => {
            PANEL.with_borrow_mut(|p| {
                if p.as_ref().is_some_and(|s| s.hwnd == hw) {
                    *p = None;
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_dib(w: i32, h: i32, fill: u8) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[0..4].copy_from_slice(&40u32.to_le_bytes());
        b[4..8].copy_from_slice(&w.to_le_bytes());
        b[8..12].copy_from_slice(&h.to_le_bytes());
        b[14..16].copy_from_slice(&32u16.to_le_bytes());
        b[40..].fill(fill);
        b
    }

    #[test]
    fn history_keeps_newest_first_without_repeats() {
        let mut v = vec![];
        for s in ["a", "b", "a", " ", "c"] {
            push(&mut v, Content::Text(s.to_string()));
        }
        let texts: Vec<&str> = v.iter().map(|e| match &e.content { Content::Text(s) => s.as_str(), _ => "" }).collect();
        assert_eq!(texts, ["c", "a", "b"]);
        for i in 0..40 {
            push(&mut v, Content::Text(i.to_string()));
        }
        assert_eq!(v.len(), 25);
        assert_eq!(v[0].content, Content::Text("39".into()));
        assert_eq!(preview_text("x\n  y\tz"), "x\ny z");
        assert!(preview_text(&"й".repeat(300)).ends_with('…'));
    }

    #[test]
    fn images_are_stored_deduplicated_and_parsed() {
        let mut v = vec![];
        let d1 = fake_dib(1920, -1080, 1);
        let d2 = fake_dib(800, 600, 2);
        assert_eq!(dib_dims(&d1), Some((1920, 1080)));
        assert_eq!(dib_dims(&d2), Some((800, 600)));
        assert_eq!(dib_dims(&[0u8; 10]), None);
        assert_eq!(dib_pixel_offset(&d1), Some(40));
        assert_eq!(fit_image(1920, 1080, 200, 100), (178, 100));

        push(&mut v, Content::Image { dib: d1.clone(), png: None, w: 1920, h: 1080 });
        push(&mut v, Content::Text("hello".into()));
        push(&mut v, Content::Image { dib: d1.clone(), png: None, w: 1920, h: 1080 });
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].content, Content::Image { dib: d1, png: None, w: 1920, h: 1080 });
    }

    #[test]
    fn pin_stays_in_place_and_clear_never_wipes_pinned_items() {
        let mut v = vec![];
        push(&mut v, Content::Text("one".into()));
        push(&mut v, Content::Text("two".into()));
        push(&mut v, Content::Text("three".into()));
        // Order: three (0), two (1), one (2) -> pin "one" stays at index 2
        toggle_pin(&mut v, 2);
        assert!(v[2].pinned);
        assert_eq!(v[0].content, Content::Text("three".into()));
        assert_eq!(v[2].content, Content::Text("one".into()));

        // New copy goes to index 0; pinned "one" shifts down naturally and stays pinned
        push(&mut v, Content::Text("four".into()));
        assert_eq!(v[0].content, Content::Text("four".into()));
        assert_eq!(v[3].content, Content::Text("one".into()));
        assert!(v[3].pinned);

        // Remove "four"
        remove(&mut v, 0);
        assert_eq!(v[0].content, Content::Text("three".into()));

        // Clear removes unpinned items and NEVER wipes pinned items even if clicked again
        clear(&mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].content, Content::Text("one".into()));
        clear(&mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].content, Content::Text("one".into()));
    }


    fn file_item(path: &str, size: Option<u64>) -> FileItem {
        FileItem { path: path.into(), size, dir: size.is_none(), missing: false }
    }

    #[test]
    fn hdrop_round_trips_and_reads_ansi() {
        let paths = vec![r"C:\Users\a\Отчёт.txt".to_string(), r"D:\папка".to_string()];
        assert_eq!(parse_hdrop(&build_hdrop(&paths)), paths);
        assert!(parse_hdrop(&[0u8; 10]).is_empty());
        assert!(parse_hdrop(&build_hdrop(&[])).is_empty());
        // ANSI list (fWide = 0), as old apps write it
        let mut ansi = vec![];
        ansi.extend_from_slice(&20u32.to_le_bytes());
        ansi.extend_from_slice(&[0u8; 16]);
        ansi.extend_from_slice(b"C:\\a.txt\0D:\\b\0\0");
        assert_eq!(parse_hdrop(&ansi), [r"C:\a.txt", r"D:\b"]);
        // a truncated header offset must not panic or invent paths
        let mut bad = build_hdrop(&paths);
        bad[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_hdrop(&bad).is_empty());
    }

    #[test]
    fn only_a_clear_move_is_a_cut() {
        assert!(drop_effect_is_cut(Some(DROPEFFECT_MOVE)));
        assert!(!drop_effect_is_cut(Some(DROPEFFECT_COPY)));
        assert!(!drop_effect_is_cut(Some(DROPEFFECT_COPY | DROPEFFECT_MOVE)));
        assert!(!drop_effect_is_cut(None));
        assert!(!drop_effect_is_cut(Some(0)));
    }

    #[test]
    fn file_cards_title_total_and_missing() {
        let mut items = vec![file_item(r"C:\a\one.txt", Some(100)), file_item(r"C:\a\sub", None), file_item(r"D:\two.bin", Some(23))];
        assert_eq!(files_title(&items), "one.txt +2");
        assert_eq!(files_title(&items[..1]), "one.txt");
        assert_eq!(file_name_of(r"C:\"), r"C:\");
        assert_eq!(files_total(&items), (123, false)); // the folder's size is unknown: a lower bound
        refresh_files(&mut items, |p| if p.ends_with("two.bin") { None } else { Some((Some(5), false)) });
        assert!(!items[0].missing && items[2].missing && items[2].size.is_none());
        let mut net = vec![file_item(r"\\server\share\a.txt", None)];
        refresh_files(&mut net, |_| None);
        assert!(!net[0].missing, "a network path is never stat'ed, so never marked missing");
        assert!(is_local_path(r"C:\a") && !is_local_path(r"\\server\share"));
    }

    #[test]
    fn file_entries_dedupe_by_paths_and_keep_their_pin() {
        let mut v = vec![];
        let files = |size: u64, cut: bool| Content::Files { items: vec![file_item(r"C:\a.txt", Some(size))], cut };
        push(&mut v, files(10, false));
        toggle_pin(&mut v, 0);
        push(&mut v, Content::Text("x".into()));
        push(&mut v, files(99, false)); // same paths + copy: moves up, pin kept, fresh size taken
        assert_eq!(v.len(), 2);
        assert!(v[0].pinned);
        assert_eq!(files_total(match &v[0].content { Content::Files { items, .. } => items, _ => unreachable!() }), (99, true));
        push(&mut v, files(99, true)); // a cut of the same file is a different entry
        assert_eq!(v.len(), 3);
        clear(&mut v);
        assert_eq!(v.len(), 1); // only the pinned copy survives
        assert!(matches!(v[0].content, Content::Files { cut: false, .. }));
    }

    #[test]
    fn png_is_encoded_from_a_dib_and_dims_are_read() {
        // 2x1 top-down 32-bit DIB: red, then half-transparent blue (BGRA)
        let mut dib = vec![];
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&(-1i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0u8; 24]);
        dib.extend_from_slice(&[0, 0, 255, 255, 255, 0, 0, 128]);
        let png = encode_png_from_dib(&dib).unwrap();
        assert_eq!(png_dims(&png), Some((2, 1)));
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // walk the chunks: each CRC must check out, and IDAT must hold the two RGBA pixels
        let (mut at, mut idat) = (8usize, vec![]);
        while at + 12 <= png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let kind = &png[at + 4..at + 8];
            let data = &png[at + 8..at + 8 + len];
            let crc = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            let mut crc_data = kind.to_vec();
            crc_data.extend_from_slice(data);
            assert_eq!(crc32(&crc_data), crc, "chunk {:?}", String::from_utf8_lossy(kind));
            if kind == b"IDAT" {
                idat = data.to_vec();
            }
            at += 12 + len;
        }
        assert_eq!(at, png.len());
        // zlib header, one stored block, filter byte + RGBA rows, adler32
        assert_eq!(&idat[..2], &[0x78, 0x01]);
        assert_eq!(idat[2], 1);
        assert_eq!(&idat[7..16], &[0, 255, 0, 0, 255, 0, 0, 255, 128]);
        assert_eq!(u32::from_be_bytes(idat[idat.len() - 4..].try_into().unwrap()), adler32(&idat[7..idat.len() - 4]));
        // a zero alpha channel means opaque, and an unknown DIB shape is refused
        let mut shot = dib.clone();
        shot[43] = 0;
        shot[47] = 0;
        assert!(encode_png_from_dib(&shot).is_some());
        assert!(encode_png_from_dib(&fake_dib(4, 4, 0)).is_none()); // no pixel rows behind the header
        assert_eq!(png_dims(b"not a png at all........"), None);
    }

    #[test]
    fn can_include_in_clipboard_history_respects_dword_value() {
        assert!(!allows_history(Some(&0u32.to_le_bytes())));
        assert!(allows_history(Some(&1u32.to_le_bytes())));
        assert!(allows_history(None));
        assert!(allows_history(Some(&[0, 0])));
    }

    #[test]
    fn clamp_to_work_keeps_panel_on_cursor_monitor() {
        // Secondary monitor to the right: x = 1920..3840, y = 0..1040
        let work = RECT { left: 1920, top: 0, right: 3840, bottom: 1040 };
        assert_eq!(clamp_to_work(2500, 400, 356, 300, work), (2500, 400));
        assert_eq!(clamp_to_work(3700, 900, 356, 300, work), (3476, 732));
        assert_eq!(clamp_to_work(1900, -20, 356, 300, work), (1928, 8));
    }

    #[test]
    fn search_filters_to_original_indices_in_panel_order() {
        let v = vec![
            Entry { content: Content::Text("Hello world".into()), pinned: false },
            Entry { content: Content::Files { items: vec![file_item(r"C:\docs\Hello.txt", Some(3))], cut: false }, pinned: true },
            Entry { content: Content::Image { dib: vec![], png: None, w: 800, h: 600 }, pinned: false },
            Entry { content: Content::Text("hello world".into()), pinned: false },
            Entry { content: Content::Text("something else".into()), pinned: false },
        ];
        assert_eq!(visible_indices(&v, ""), [0, 1, 2, 3, 4], "empty query: the panel as it always was");
        assert_eq!(visible_indices(&v, "  "), [0, 1, 2, 3, 4]);
        // text and the file path match, duplicates both stay, HIST order is kept (pinned does not jump)
        assert_eq!(visible_indices(&v, "HELLO"), [0, 1, 3]);
        assert_eq!(visible_indices(&v, "docs"), [1], "file paths are searched, not just the card title");
        assert_eq!(visible_indices(&v, "image 800"), [2], "the image label is searched");
        assert_eq!(visible_indices(&v, "nope"), Vec::<usize>::new());
        assert!(visible_indices(&[], "x").is_empty());
    }

    #[test]
    fn empty_hint_follows_snip_shortcut() {
        use winrust_common::shortcuts::{Action, MOD_ALT, MOD_SHIFT, NONE, Shortcut};
        assert!(empty_hint(Action::BarSnip.default()).contains("Win+Shift+S"));
        assert!(empty_hint(Shortcut::new(MOD_ALT | MOD_SHIFT, b'A' as u32)).contains("Alt+Shift+A"));
        let off = empty_hint(NONE);
        assert!(!off.contains("Win+Shift+S") && !off.contains("none"), "{off}");
    }
}
