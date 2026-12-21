//! rust-settings: the pictures of the Personalization page (the wallpaper preview, the
//! live-wallpaper frames), made away from the window. Paint only looks in the memory
//! cache (draw.rs); a miss is queued here, and one background thread answers it from
//! the disk cache or from a helper copy of this exe (`--thumb`). The shell thumbnail
//! handler and the picture decoder run in that helper, so a file that hangs or crashes
//! them costs one placeholder, never the Settings window: the file is marked failed on
//! disk and the helper is started again for the next one.

use super::*;
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
    time::{Duration, SystemTime},
};

/// One picture at one size: the file, when it was written (the wallpaper), the box.
pub(super) type Key = ((Option<PathBuf>, Option<SystemTime>), i32, i32);

/// What the background thread made of a key: top-down BGRA pixels of the box, or
/// None when there is no picture to show (missing, unreadable, marked failed).
pub(super) struct Done {
    pub key: Key,
    pub pixels: Option<Vec<u8>>,
}

const TIMEOUT: Duration = Duration::from_secs(8); // per file, in the helper
const FAIL_KEEP: Duration = Duration::from_secs(7 * 24 * 3600); // a failed file is retried after a week
const CACHE_KEEP: usize = 400; // files in the disk cache, newest first
const MAX_SIDE: i32 = 4096;
const MAX_PIXELS: i64 = 4_194_304; // a big preview at a high display scale, and no more
const QUEUE_MAX: usize = 96; // pictures waiting or being made; paint asks again as they land

pub(super) fn valid_box(w: i32, h: i32) -> bool {
    w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && w as i64 * h as i64 <= MAX_PIXELS
}

static QUEUE: Mutex<Option<mpsc::Sender<Key>>> = Mutex::new(None);
static INFLIGHT: Mutex<Option<HashSet<Key>>> = Mutex::new(None);

/// Asks for the picture of `key` (paint calls this on a cache miss). Cheap and never
/// blocking: duplicates already queued or being made are dropped here.
pub(super) fn request(key: Key) {
    if key.0 .0.is_none() || !valid_box(key.1, key.2) {
        return;
    }
    // a long scroll or a resize can ask for more pictures than are worth
    // making; the rest are asked for again when these land and paint returns
    let fresh = INFLIGHT.lock().is_ok_and(|mut set| {
        let set = set.get_or_insert_with(HashSet::new);
        set.len() < QUEUE_MAX && set.insert(key.clone())
    });
    if !fresh {
        return;
    }
    let sent = QUEUE.lock().ok().map(|mut q| {
        if q.is_none() {
            // Builder, not spawn: a thread the system refuses must cost a
            // placeholder, never the process (release panics abort)
            let (tx, rx) = mpsc::channel::<Key>();
            if std::thread::Builder::new().name("thumb-queue".into()).spawn(move || worker(rx)).is_ok() {
                *q = Some(tx);
            }
        }
        let ok = q.as_ref().is_some_and(|tx| tx.send(key.clone()).is_ok());
        if !ok {
            *q = None; // a dead worker is started again by the next request
        }
        ok
    });
    if sent != Some(true) {
        forget(&key);
        post(Done { key, pixels: None });
    }
}

/// Starts the background thread ahead of the first picture, so paint does not
/// pay for it. Called when the Personalization page is read.
pub(super) fn warm() {
    if let Ok(mut q) = QUEUE.lock() {
        if q.is_none() {
            let (tx, rx) = mpsc::channel::<Key>();
            if std::thread::Builder::new().name("thumb-queue".into()).spawn(move || worker(rx)).is_ok() {
                *q = Some(tx);
            }
        }
    }
}

fn forget(key: &Key) {
    if let Ok(mut set) = INFLIGHT.lock() {
        if let Some(set) = set.as_mut() {
            set.remove(key);
        }
    }
}

/// Hands a finished picture to the window (WM_THUMB). False when the window is gone.
fn post(done: Done) -> bool {
    let hwnd = MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
    if hwnd.is_null() {
        return false; // PostMessageW(NULL) would post to this thread, not the window
    }
    let b = Box::into_raw(Box::new(done));
    if unsafe { PostMessageW(hwnd, WM_THUMB, 0, b as isize) } == 0 {
        drop(unsafe { Box::from_raw(b) });
        false
    } else {
        true
    }
}

fn worker(rx: mpsc::Receiver<Key>) {
    prune();
    let mut helper = Helper::default();
    while let Ok(key) = rx.recv() {
        // one bad file must not take the queue with it; release builds abort
        // on panic, so make() itself is kept panic-free and this only helps
        // in dev builds
        let pixels = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&mut helper, &key))).unwrap_or(None);
        let posted = post(Done { key: key.clone(), pixels });
        forget(&key);
        if !posted {
            return; // the window is gone; the helper ends with its pipe
        }
    }
}

/// The pixels of one key: the disk cache first, the helper when it has none.
fn make(helper: &mut Helper, key: &Key) -> Option<Vec<u8>> {
    let (path, w, h) = (key.0 .0.as_deref()?, key.1, key.2);
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let stem = cache_dir()?.join(stem(path, meta.len(), stamp, w, h));
    if let Some(pixels) = read_cache(&stem.with_extension("bgra"), w, h) {
        return Some(pixels);
    }
    let fail = stem.with_extension("fail");
    if fail_fresh(&fail) {
        return None;
    }
    match helper.ask(path, w, h) {
        Some(pixels) => {
            write_cache(&stem.with_extension("bgra"), w, h, &pixels);
            let _ = std::fs::remove_file(&fail);
            Some(pixels)
        }
        None => {
            // no picture, a hang or a crash in the helper: mark the file so the
            // next open shows the placeholder at once instead of trying again
            if let Some(dir) = fail.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&fail, b"");
            None
        }
    }
}

fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join(r"WinRust\thumb-cache")).or_else(|| Some(std::env::temp_dir().join("WinRust-thumb-cache")))
}

/// The cache name of one file at one size: two hashes of the path, its length and
/// write time, and the box, so a changed file never shows its old picture.
fn stem(path: &Path, len: u64, stamp: u128, w: i32, h: i32) -> String {
    let text = format!("{}|{len}|{stamp}|{w}x{h}", path.to_string_lossy().to_lowercase());
    format!("{:016x}{:016x}", hash(text.as_bytes(), 0xcbf2_9ce4_8422_2325), hash(text.as_bytes(), 0x8422_2325_cbf2_9ce4))
}

fn hash(bytes: &[u8], seed: u64) -> u64 {
    let mut h = seed;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^ h >> 29 // spread the low bits FNV leaves quiet
}

/// A cache file: "WRTH", the box, then the pixels. Anything else is not ours.
fn read_cache(file: &Path, w: i32, h: i32) -> Option<Vec<u8>> {
    // bounded: the cache folder is user-writable, and a giant planted file
    // must not be read whole before its header is even checked
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut data = Vec::with_capacity(12 + want);
    std::fs::File::open(file).ok()?.take((12 + want + 1) as u64).read_to_end(&mut data).ok()?;
    parse_cache(&data, w, h)
}

fn parse_cache(data: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if data.len() != 12 + want || &data[..4] != b"WRTH" {
        return None;
    }
    let side = |at: usize| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    (side(4) == w && side(8) == h).then(|| data[12..].to_vec())
}

fn write_cache(file: &Path, w: i32, h: i32, pixels: &[u8]) {
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let mut data = Vec::with_capacity(12 + pixels.len());
    data.extend_from_slice(b"WRTH");
    data.extend_from_slice(&w.to_le_bytes());
    data.extend_from_slice(&h.to_le_bytes());
    data.extend_from_slice(pixels);
    // written beside the cache and moved over it: a crash mid-write leaves no
    // half picture for the next open to trust
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, data).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// A failure mark still young enough to trust.
fn fail_fresh(file: &Path) -> bool {
    std::fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < FAIL_KEEP))
}

/// Keeps the disk cache from growing for good: the newest files stay.
fn prune() {
    let Some(dir) = cache_dir() else { return };
    // bounded scan: a cache folder stuffed with files is pruned over a few
    // opens instead of being collected whole into memory at once
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .take(8192)
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= CACHE_KEEP {
        return;
    }
    files.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (_, old) in files.into_iter().skip(CACHE_KEEP) {
        let _ = std::fs::remove_file(old);
    }
}

/// One length-prefixed frame over the helper pipe.
fn write_frame(out: &mut impl Write, payload: &[u8]) -> std::io::Result<()> {
    out.write_all(&(payload.len() as u32).to_le_bytes())?;
    out.write_all(payload)?;
    out.flush()
}

fn read_frame(inp: &mut impl Read, cap: usize) -> Option<Vec<u8>> {
    let mut head = [0u8; 4];
    inp.read_exact(&mut head).ok()?;
    let len = u32::from_le_bytes(head) as usize;
    if len > cap {
        return None;
    }
    let mut payload = vec![0u8; len];
    inp.read_exact(&mut payload).ok()?;
    Some(payload)
}

/// The helper copy of this exe, started on first use and again after a hang or a
/// crash. Only the worker thread touches it.
#[derive(Default)]
struct Helper {
    child: Option<std::process::Child>,
    answers: Option<mpsc::Receiver<Option<Vec<u8>>>>,
}

impl Helper {
    /// The pixels of `path` in the box, or None: no picture, a timeout, or the
    /// helper died on this file (it is stopped and the next file starts a new one).
    fn ask(&mut self, path: &Path, w: i32, h: i32) -> Option<Vec<u8>> {
        // the path as UTF-16: a lossy UTF-8 copy would ask the helper for a
        // different file than the one paint meant
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let mut payload = Vec::with_capacity(8 + wide.len() * 2);
        payload.extend_from_slice(&w.to_le_bytes());
        payload.extend_from_slice(&h.to_le_bytes());
        for unit in wide {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        // a helper that died on the file before this one must not fail this file
        // with it: a dead pipe is tried once more on a fresh helper, a timeout
        // (this file hangs the handler) is not
        for attempt in 0..2 {
            if self.child.as_mut().is_some_and(|c| c.try_wait().is_ok_and(|done| done.is_some())) {
                self.stop();
            }
            if self.child.is_none() && !self.start() {
                return None;
            }
            let sent = self.child.as_mut().and_then(|c| c.stdin.as_mut()).is_some_and(|stdin| write_frame(stdin, &payload).is_ok());
            let answer = if sent { self.answers.as_ref().map(|rx| rx.recv_timeout(TIMEOUT)) } else { None };
            match answer {
                Some(Ok(Some(frame))) => return parse_answer(&frame, w, h),
                Some(Err(mpsc::RecvTimeoutError::Timeout)) => {
                    self.stop();
                    return None;
                }
                _ if attempt == 0 => self.stop(), // dead pipe: a fresh helper, once
                _ => {
                    self.stop();
                    return None;
                }
            }
        }
        None
    }

    fn start(&mut self) -> bool {
        use std::os::windows::process::CommandExt;
        let Ok(exe) = std::env::current_exe() else { return false };
        let child = std::process::Command::new(exe)
            .arg("--thumb")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
        let Ok(mut child) = child else { return false };
        let Some(mut out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        };
        let (tx, rx) = mpsc::channel();
        // the reader owns the pipe: the worker waits with a timeout on the channel,
        // so a helper that never answers cannot hold the queue
        let reader = std::thread::Builder::new().name("thumb-reader".into()).spawn(move || loop {
            let frame = read_frame(&mut out, MAX_PIXELS as usize * 4 + 1);
            let last = frame.is_none();
            if tx.send(frame).is_err() || last {
                return;
            }
        });
        if reader.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        self.answers = Some(rx);
        self.child = Some(child);
        true
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.answers = None;
    }
}

/// A helper answer: one status byte, then exactly the box of pixels.
fn parse_answer(frame: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    match frame.split_first() {
        Some((0, pixels)) if pixels.len() == want => Some(pixels.to_vec()),
        _ => None,
    }
}

/// The helper itself (`rust-settings.exe --thumb`): reads "box + path" frames from
/// stdin and answers each with the pixels or a failure byte. The shell thumbnail
/// handler and GDI+ run here, in this process, and nowhere near the window.
pub(super) fn run_helper() {
    let gdiplus = unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let (mut token, mut input): (usize, windows_sys::Win32::Graphics::GdiPlus::GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        // no GDI+ call is allowed before a successful startup: when it fails,
        // pictures answer "none" and only shell video frames are tried
        windows_sys::Win32::Graphics::GdiPlus::GdiplusStartup(&mut token, &input, null_mut()) == 0
    };
    let (mut inp, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    while let Some(frame) = read_frame(&mut inp, 64 * 1024) {
        let answer = decode(&frame, gdiplus).map_or_else(|| vec![1], |mut pixels| {
            let mut framed = vec![0];
            framed.append(&mut pixels);
            framed
        });
        if write_frame(&mut out, &answer).is_err() {
            return;
        }
    }
}

/// One request frame to pixels: a video through the shell's own frame for it, a
/// picture through GDI+, both cropped to fill the box over the desktop colour.
fn decode(frame: &[u8], gdiplus: bool) -> Option<Vec<u8>> {
    if frame.len() < 9 {
        return None;
    }
    let side = |at: usize| i32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
    let (w, h) = (side(0), side(4));
    if !valid_box(w, h) {
        return None;
    }
    if frame.len() & 1 == 1 {
        return None;
    }
    use std::os::windows::ffi::OsStringExt;
    let wide: Vec<u16> = frame[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let path = PathBuf::from(std::ffi::OsString::from_wide(&wide));
    unsafe {
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            if !screen.is_null() {
                ReleaseDC(null_mut(), screen);
            }
            return None;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h; // top-down, the order the window copies
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), screen);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(mem);
            return None;
        }
        let old = SelectObject(mem, bmp);
        if old.is_null() || old as isize == -1 {
            DeleteObject(bmp as _);
            DeleteDC(mem);
            return None;
        }
        FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, GetSysColorBrush(COLOR_DESKTOP));
        let drawn = if live::is_video(&path) {
            shell_frame(mem, &path, w, h)
        } else if gdiplus {
            picture_frame(mem, &path, w, h)
        } else {
            false
        };
        let pixels = drawn.then(|| {
            let mut pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
            pixels
        });
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        pixels
    }
}

/// The frame Windows shows for a video in a folder, cropped into the box. This is
/// the call that used to run in paint; a handler that crashes now takes the helper.
unsafe fn shell_frame(mem: HDC, path: &Path, w: i32, h: i32) -> bool {
    use windows::Win32::{Foundation::SIZE, UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY}};
    use windows::core::HSTRING;
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(&HSTRING::from(path), None) else { return false };
        let Ok(frame) = item.GetImage(SIZE { cx: w, cy: h }, SIIGBF_THUMBNAILONLY) else { return false };
        let frame = frame.0 as HBITMAP;
        let mut info: BITMAP = std::mem::zeroed();
        if GetObjectW(frame as _, size_of::<BITMAP>() as i32, &mut info as *mut _ as _) == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 {
            DeleteObject(frame as _);
            return false;
        }
        let src = CreateCompatibleDC(mem);
        if src.is_null() {
            DeleteObject(frame as _);
            return false;
        }
        let was = SelectObject(src, frame as _);
        let (x, y, cw, ch) = winrust_common::live_wallpaper::fill_crop(info.bmWidth, info.bmHeight, w, h);
        let (cw, ch) = (cw.clamp(1, info.bmWidth - x), ch.clamp(1, info.bmHeight - y));
        SetStretchBltMode(mem, HALFTONE);
        let ok = StretchBlt(mem, 0, 0, w, h, src, x, y, cw, ch, SRCCOPY) != 0;
        SelectObject(src, was);
        DeleteDC(src);
        DeleteObject(frame as _);
        ok
    }
}

/// A picture file through GDI+, cropped into the box.
unsafe fn picture_frame(mem: HDC, path: &Path, w: i32, h: i32) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let (mut img, mut g) = (null_mut(), null_mut());
        if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) != Ok {
            return false;
        }
        let (mut iw, mut ih) = (0, 0);
        GdipGetImageWidth(img, &mut iw);
        GdipGetImageHeight(img, &mut ih);
        let mut ok = false;
        // a decompression bomb is refused by its header size, before GDI+
        // is asked to draw (and so decode) all of it
        let sane = iw > 0 && ih > 0 && iw <= 32768 && ih <= 32768 && (iw as u64) * (ih as u64) <= 67_108_864;
        if sane && GdipCreateFromHDC(mem, &mut g) == Ok {
            let (x, y, cw, ch) = winrust_common::live_wallpaper::fill_crop(iw as i32, ih as i32, w, h);
            let (cw, ch) = (cw.clamp(1, iw as i32 - x), ch.clamp(1, ih as i32 - y));
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            ok = GdipDrawImageRectRectI(g, img, 0, 0, w, h, x, y, cw, ch, UnitPixel, null(), 0, null_mut()) == Ok;
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(img); // releases the file
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_stop_at_the_cap() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"hello").unwrap();
        write_frame(&mut wire, b"").unwrap();
        let mut read = &wire[..];
        assert_eq!(read_frame(&mut read, 16).unwrap(), b"hello");
        assert_eq!(read_frame(&mut read, 16).unwrap(), b"");
        assert!(read_frame(&mut &wire[..], 4).is_none()); // over the cap: not read
        assert!(read_frame(&mut &wire[..3], 16).is_none()); // cut short
    }

    #[test]
    fn a_cache_name_follows_the_file_and_the_box() {
        let a = stem(Path::new(r"C:\Videos\Rain.mp4"), 10, 5, 64, 36);
        assert_eq!(a, stem(Path::new(r"c:\videos\rain.mp4"), 10, 5, 64, 36)); // the same file, another case
        assert_ne!(a, stem(Path::new(r"C:\Videos\Rain.mp4"), 11, 5, 64, 36)); // rewritten
        assert_ne!(a, stem(Path::new(r"C:\Videos\Rain.mp4"), 10, 6, 64, 36)); // touched
        assert_ne!(a, stem(Path::new(r"C:\Videos\Rain.mp4"), 10, 5, 128, 72)); // another box
    }

    #[test]
    fn only_a_whole_cache_file_is_trusted() {
        let mut data = b"WRTH".to_vec();
        data.extend_from_slice(&2i32.to_le_bytes());
        data.extend_from_slice(&1i32.to_le_bytes());
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(parse_cache(&data, 2, 1).unwrap(), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(parse_cache(&data, 1, 2).is_none()); // another box
        assert!(parse_cache(&data[..data.len() - 1], 2, 1).is_none()); // cut short
        assert!(parse_cache(b"nope", 2, 1).is_none());
    }

    #[test]
    fn a_box_is_bounded_by_side_and_area() {
        assert!(valid_box(64, 36));
        assert!(valid_box(2280, 624)); // the big preview at a 300% display scale
        assert!(!valid_box(0, 36));
        assert!(!valid_box(4097, 36));
        assert!(!valid_box(4096, 4096));
    }

    #[test]
    fn only_a_whole_answer_is_trusted() {
        assert_eq!(parse_answer(&[0, 9, 8, 7, 6], 1, 1).unwrap(), [9, 8, 7, 6]);
        assert!(parse_answer(&[1], 1, 1).is_none()); // the helper said no
        assert!(parse_answer(&[0, 9, 8], 1, 1).is_none()); // cut short
        assert!(parse_answer(&[], 1, 1).is_none());
    }
}
