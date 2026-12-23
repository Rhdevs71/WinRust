//! topbar: the built-in screen recorder (island Tools tab).
//!
//! Capture is the path screenshots already use — GDI BitBlt of the primary
//! screen with CAPTUREBLT, so layered windows are in the picture — scaled
//! down in the same blit, with the cursor drawn on top. Each frame is a
//! JPEG from GDI+ (the screenshot encoder) written straight into an MJPEG
//! AVI by `winrust_common::record::AviWriter`. No new crate, no external
//! encoder, no audio track: the limits are stated in the Tools row itself
//! (frame rate, width cap, "no audio"), not buried here. One thread, only
//! while recording; off means no thread, no timer, no file.
//!
//! The island indicator is the live activity the pill shows while
//! `status().recording`; stopping finalises the AVI (index + patched
//! header) on the capture thread, so the file is playable even when the
//! recording ended on the size/duration limit instead of the Stop button.

use super::*;
use std::sync::{Condvar, Mutex};
use winrust_common::record::{due_frames, scaled_dims, AviWriter, RecordConfig};
use windows_sys::Win32::Graphics::GdiPlus::{
    EncoderParameter, EncoderParameters, GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToStream, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpBitmap, GpImage,
};
use windows_sys::Win32::UI::Shell::SHCreateMemStream;

/// A recording stops itself here rather than growing without bound; the
/// file is finalised and the Tools row says why.
const MAX_MS: u64 = 2 * 60 * 60 * 1000;

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum RecordError {
    /// The AVI size limit or the two-hour cap ended the recording cleanly.
    Limit,
    /// Capture/encode/write failed; the text is the OS error, shown as-is.
    Failed(String),
}

/// What the island shows about the recorder. `path` is the file being
/// written (or last written); `error` is why the last recording ended
/// early, if it did.
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub recording: bool,
    pub stopping: bool,
    pub started_tick: u64,
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub path: String,
    pub error: Option<RecordError>,
}

impl Snapshot {
    fn idle() -> Snapshot {
        Snapshot { recording: false, stopping: false, started_tick: 0, frames: 0, width: 0, height: 0, fps: 0, path: String::new(), error: None }
    }
}

static STATE: Mutex<Option<Snapshot>> = Mutex::new(None);
static STOP: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub(crate) fn status() -> Snapshot {
    STATE.lock().ok().and_then(|s| s.clone()).unwrap_or_else(Snapshot::idle)
}

fn set_state(f: impl FnOnce(&mut Snapshot)) {
    if let Ok(mut s) = STATE.lock() {
        f(s.get_or_insert_with(Snapshot::idle));
    }
}

/// Start when idle, stop when recording. `Ok(true)`: now recording;
/// `Ok(false)`: stopping (the file finalises on the capture thread);
/// `Err`: could not start, with the OS reason. The folder/file are created
/// here, synchronously, so a bad `island-record-dir` fails at the press,
/// not silently inside the thread.
pub(crate) fn toggle(cfg: &RecordConfig) -> Result<bool, String> {
    if status().recording {
        if let Ok(mut stop) = STOP.0.lock() {
            *stop = true;
        }
        STOP.1.notify_all();
        set_state(|s| s.stopping = true);
        return Ok(false);
    }
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (w, h) = scaled_dims(sw.max(0) as u32, sh.max(0) as u32, cfg.max_width);
    if w == 0 || h == 0 {
        return Err("no primary screen".to_string());
    }
    let dir = if cfg.dir.is_empty() {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r"Videos\WinRust")
    } else {
        PathBuf::from(&cfg.dir)
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let stem = format!("WinRust-{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    // a restart within one second must not overwrite the previous take
    let path = (1..).map(|n| dir.join(if n == 1 { format!("{stem}.avi") } else { format!("{stem} ({n}).avi") })).find(|p| !p.exists()).unwrap_or_default();
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let writer = AviWriter::new(std::io::BufWriter::new(file), w, h, cfg.fps).map_err(|e| e.to_string())?;
    if let Ok(mut stop) = STOP.0.lock() {
        *stop = false;
    }
    set_state(|s| {
        *s = Snapshot {
            recording: true,
            stopping: false,
            started_tick: unsafe { GetTickCount64() },
            frames: 0,
            width: w,
            height: h,
            fps: cfg.fps,
            path: path.to_string_lossy().into_owned(),
            error: None,
        }
    });
    let (fps, quality) = (cfg.fps, cfg.quality);
    std::thread::spawn(move || run(writer, sw, sh, w, h, fps, quality));
    Ok(true)
}

fn stopped() -> bool {
    STOP.0.lock().map(|s| *s).unwrap_or(true)
}

/// Waits `ms` or until Stop is pressed, whichever comes first. A condvar,
/// not a sleep: stopping must finalise the file at once, not after the
/// current frame interval.
fn wait_stop(ms: u64) {
    if ms == 0 {
        return;
    }
    if let Ok(guard) = STOP.0.lock() {
        let _ = STOP.1.wait_timeout_while(guard, std::time::Duration::from_millis(ms), |stop| !*stop);
    }
}

/// The capture loop. Owns the GDI objects and the writer; every exit path
/// finalises the AVI and clears `recording`, so the island can never show
/// a recording that is not running (or hide one that is).
fn run(mut writer: AviWriter<std::io::BufWriter<std::fs::File>>, sw: i32, sh: i32, w: u32, h: u32, fps: u32, quality: u32) {
    let started = std::time::Instant::now();
    let mut error: Option<RecordError> = None;
    unsafe {
        let prev_dpi = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _); // real pixels, like screenshots
        let (mut gtok, mut gin): (usize, GdiplusStartupInput) = (0, zeroed());
        gin.GdiplusVersion = 1;
        let gdiplus = GdiplusStartup(&mut gtok, &gin, null_mut()) == 0;
        let screen = GetDC(null_mut());
        let mem = if screen.is_null() { null_mut() } else { CreateCompatibleDC(screen) };
        let bmp = if mem.is_null() { null_mut() } else { CreateCompatibleBitmap(screen, w as i32, h as i32) };
        if !gdiplus || screen.is_null() || mem.is_null() || bmp.is_null() {
            error = Some(RecordError::Failed("screen capture unavailable".to_string()));
        } else {
            let old = SelectObject(mem, bmp);
            SetStretchBltMode(mem, 4); // HALFTONE: the downscale must not shimmer
            let interval = 1000 / fps.max(1) as u64;
            'frames: loop {
                if stopped() {
                    break;
                }
                let elapsed = started.elapsed().as_millis() as u64;
                if elapsed >= MAX_MS {
                    error = Some(RecordError::Limit);
                    break;
                }
                let frame_at = std::time::Instant::now();
                // CAPTUREBLT: layered windows (the island itself, overlays) are in the recording
                StretchBlt(mem, 0, 0, w as i32, h as i32, screen, 0, 0, sw, sh, SRCCOPY | 0x4000_0000);
                draw_cursor(mem, sw, sh, w, h);
                let Some(jpeg) = encode_jpeg(bmp, quality) else {
                    error = Some(RecordError::Failed("JPEG encode failed".to_string()));
                    break;
                };
                // this frame, plus duplicates of it for any slot a slow
                // encode already missed, so playback keeps real time
                let due = due_frames(elapsed, fps) + 1;
                let mut dup = 0;
                while writer.frames() < due && dup <= fps as u64 * 2 {
                    if let Err(e) = writer.write_frame(&jpeg) {
                        error = Some(if e.kind() == std::io::ErrorKind::StorageFull { RecordError::Limit } else { RecordError::Failed(e.to_string()) });
                        break 'frames;
                    }
                    dup += 1;
                }
                let frames = writer.frames();
                set_state(|s| s.frames = frames);
                let spent = frame_at.elapsed().as_millis() as u64;
                wait_stop(interval.saturating_sub(spent));
            }
            SelectObject(mem, old);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        if !mem.is_null() {
            DeleteDC(mem);
        }
        if !screen.is_null() {
            ReleaseDC(null_mut(), screen);
        }
        if gdiplus {
            GdiplusShutdown(gtok);
        }
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(prev_dpi);
    }
    let frames = writer.frames();
    if let Err(e) = writer.finish() {
        if error.is_none() {
            error = Some(RecordError::Failed(e.to_string()));
        }
    }
    set_state(|s| {
        s.recording = false;
        s.stopping = false;
        s.frames = frames;
        s.error = error;
    });
}

/// The pointer, scaled into the recorded frame at its hotspot. Best effort:
/// a hidden cursor (a game, a video) simply is not drawn.
unsafe fn draw_cursor(mem: HDC, sw: i32, sh: i32, w: u32, h: u32) {
    let mut ci: CURSORINFO = zeroed();
    ci.cbSize = size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut ci) == 0 || ci.flags & 1 == 0 || ci.hCursor.is_null() {
        return; // not showing
    }
    let mut icon: ICONINFO = zeroed();
    let (hx, hy) = if GetIconInfo(ci.hCursor, &mut icon) != 0 {
        if !icon.hbmColor.is_null() {
            DeleteObject(icon.hbmColor);
        }
        if !icon.hbmMask.is_null() {
            DeleteObject(icon.hbmMask);
        }
        (icon.xHotspot as i32, icon.yHotspot as i32)
    } else {
        (0, 0)
    };
    let x = (ci.ptScreenPos.x - hx) * w as i32 / sw.max(1);
    let y = (ci.ptScreenPos.y - hy) * h as i32 / sh.max(1);
    // DI_NORMAL at the frame's scale, so the pointer keeps its screen size
    let cw = (GetSystemMetrics(13) * w as i32 / sw.max(1)).max(8); // SM_CXCURSOR
    let ch = (GetSystemMetrics(14) * h as i32 / sh.max(1)).max(8); // SM_CYCURSOR
    DrawIconEx(mem, x, y, ci.hCursor, cw, ch, 0, null_mut(), 3);
}

/// One frame as JPEG bytes: GDI+ into a memory stream, the same encoder and
/// quality parameter screenshots use (`shot::encode`), without a temp file.
unsafe fn encode_jpeg(bmp: HBITMAP, quality: u32) -> Option<Vec<u8>> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{IStream, STATFLAG, STATSTG, STREAM_SEEK};
    let mut gb: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb) != 0 || gb.is_null() {
        return None;
    }
    let raw = SHCreateMemStream(null(), 0);
    if raw.is_null() {
        GdipDisposeImage(gb as *mut GpImage);
        return None;
    }
    let stream = IStream::from_raw(raw);
    let codec = windows_sys::core::GUID { data1: 0x557c_f401, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] }; // JPEG
    let mut quality = quality;
    let params = EncoderParameters {
        Count: 1,
        Parameter: [EncoderParameter {
            Guid: windows_sys::core::GUID { data1: 0x1d5b_e4b5, data2: 0xfa4a, data3: 0x452d, data4: [0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb] }, // quality
            NumberOfValues: 1,
            Type: 4, // a long
            Value: &mut quality as *mut u32 as _,
        }],
    };
    let saved = GdipSaveImageToStream(gb as *mut GpImage, stream.as_raw(), &codec, &params) == 0;
    GdipDisposeImage(gb as *mut GpImage);
    if !saved {
        return None;
    }
    let mut stat: STATSTG = zeroed();
    stream.Stat(&mut stat, STATFLAG(1)).ok()?; // STATFLAG_NONAME
    let size = stat.cbSize as usize;
    if size == 0 || size > 64 * 1024 * 1024 {
        return None;
    }
    stream.Seek(0, STREAM_SEEK(0), None).ok()?; // STREAM_SEEK_SET
    let mut out = vec![0u8; size];
    let mut read = 0u32;
    let hr = stream.Read(out.as_mut_ptr().cast(), size as u32, Some(&mut read));
    (hr.is_ok() && read as usize == size).then_some(out)
}
