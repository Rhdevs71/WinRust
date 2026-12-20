//! Window icons that follow the style and the chosen variant (%ProgramData%\WinRust\icons.txt): flat (a, drawn
//! shapes with a soft gradient), glass (b, the same drawing on a frosted plate) and bevel (c, faceted). Each
//! program carries them as resources `id * 100 + variant * 10 + look`, drawn by scripts/make-icons.mjs; `id` is
//! its plain icon's. A user's own PNG in %ProgramData%\WinRust\icons\<app or folder name>.png wins over the
//! drawn one; resolution is cached and refreshed off the UI thread, and a changed file invalidates the cache.
use crate::style::{Style, style};
use std::path::PathBuf;
use windows_sys::Win32::{
    Foundation::HWND,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_GETICON, WM_SETICON},
};

pub fn file() -> Option<PathBuf> {
    crate::style::data_file("icons.txt")
}

fn parse(s: &str) -> u8 {
    crate::theme_file::parse_icon_variant(s).unwrap_or(2)
}

/// 0 = flat, 1 = glass, 2 = bevel (the default, as the exe icons are).
pub fn variant() -> u8 {
    parse(&crate::style::read_file("icons.txt").unwrap_or_default())
}

/// The caller announces it with `style::broadcast()`.
pub fn try_set_variant(v: u8) -> std::io::Result<()> {
    crate::style::write_file("icons.txt", crate::theme_file::icon_variant_name(v))
}

pub fn set_variant(v: u8) {
    let _ = try_set_variant(v);
}

// the order of LOOKS in scripts/make-icons.mjs
fn look(s: Style, light: bool) -> u16 {
    match s {
        Style::Normal | Style::Dock | Style::Mac | Style::Win11Light | Style::Win11Dark => light as u16,
        Style::Terminal => 2,
        Style::Tiling => 3,
        Style::Road => 4,
        Style::Ruby => 5,
        Style::Win98 => 6,
        Style::Win7 => 7,
    }
}

/// The icon resource of program `id` for the current style and variant.
pub fn resource(id: u16) -> u16 {
    let s = style();
    id * 100 + variant() as u16 * 10 + look(s, s.light())
}

/// %ProgramData%\WinRust\icons, where a user's own icon PNGs live (`<app or folder name>.png`).
pub fn custom_dir() -> Option<PathBuf> {
    crate::style::data_dir().map(|d| d.join("icons"))
}

/// The cache key of a path's custom icon: an exe's stem, a folder's name, lower case ("folder" for a drive root).
pub fn custom_key(path: &std::path::Path) -> String {
    let stem = path.file_stem().or_else(|| path.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let key: String = stem.trim().to_ascii_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    if key.trim_matches('-').is_empty() { "folder".into() } else { key }
}

type Stamp = Option<std::time::SystemTime>;
static CUSTOM: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (u64, Stamp, Option<PathBuf>)>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn probe(key: &str) -> (Stamp, Option<PathBuf>) {
    let Some(path) = custom_dir().map(|d| d.join(format!("{key}.png"))) else { return (None, None) };
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => (m.modified().ok(), Some(path)),
        _ => (None, None),
    }
}

/// The user's PNG for `key`, if any. Never blocks the UI on disk: a fresh cache entry answers at once, a stale
/// or missing one answers with what is known and refreshes in the background (the next repaint, at most a
/// second later, sees a file that appeared, changed or went away - its mtime is part of the entry).
pub fn custom_icon(key: &str) -> Option<PathBuf> {
    custom_icon_stamped(key).map(|(p, _)| p)
}

/// As `custom_icon`, with the PNG's modification time: a listing cache keyed by it
/// invalidates itself when the user replaces the file.
pub fn custom_icon_stamped(key: &str) -> Option<(PathBuf, Option<std::time::SystemTime>)> {
    let key = custom_key(std::path::Path::new(key));
    let mut cache = CUSTOM.lock().unwrap();
    let fresh = cache.get(&key).is_some_and(|(at, _, _)| now_ms().saturating_sub(*at) <= 1000);
    if !fresh {
        let k = key.clone();
        std::thread::spawn(move || {
            let (stamp, path) = probe(&k);
            CUSTOM.lock().unwrap().insert(k, (now_ms(), stamp, path));
        });
        // first sight of this key: one probe now would block paint, so answer "none yet" and let the thread fill it
        cache.entry(key.clone()).or_insert((now_ms(), None, None));
    }
    cache.get(&key).and_then(|(_, stamp, p)| p.clone().map(|p| (p, *stamp)))
}

/// As `custom_icon`, for a file or folder path (an app exe, a system folder, any folder).
pub fn custom_icon_for(path: &std::path::Path) -> Option<PathBuf> {
    custom_icon(&custom_key(path))
}

/// As `custom_icon_stamped`, for a file or folder path.
pub fn custom_icon_for_stamped(path: &std::path::Path) -> Option<(PathBuf, Option<std::time::SystemTime>)> {
    custom_icon_stamped(&custom_key(path))
}

/// Drops every cached custom-icon answer (the next look probes again).
pub fn forget_custom() {
    CUSTOM.lock().unwrap().clear();
}

/// The user's PNG as an HICON (the caller destroys it), null when it cannot be read. GDI+ decodes the PNG.
///
/// # Safety
/// No pointer arguments; the caller owns the returned icon and destroys it with DestroyIcon.
pub unsafe fn custom_hicon(path: &std::path::Path) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        if GdiplusStartup(&mut token, &input, std::ptr::null_mut()) != 0 {
            return std::ptr::null_mut();
        }
        let wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain([0]).collect();
        let mut bmp: *mut GpBitmap = std::ptr::null_mut();
        let mut icon = std::ptr::null_mut();
        if GdipCreateBitmapFromFile(wide.as_ptr(), &mut bmp) == 0 && !bmp.is_null() {
            GdipCreateHICONFromBitmap(bmp, &mut icon);
            GdipDisposeImage(bmp as *mut GpImage);
        }
        GdiplusShutdown(token);
        icon
    }
}

/// Gives `hwnd` the icon of program `id` for the current style and variant - or the user's own PNG for this
/// exe (%ProgramData%\WinRust\icons\<exe stem>.png), which wins. Call it once the window exists and on every
/// `style::msg()`; a program without these resources keeps the icon it has.
pub fn apply(hwnd: HWND, id: u16) {
    if let Some(png) = std::env::current_exe().ok().and_then(|e| custom_icon_for(&e)) {
        let icon = unsafe { custom_hicon(&png) };
        if !icon.is_null() {
            unsafe {
                for which in [ICON_BIG, ICON_SMALL] {
                    SendMessageW(hwnd, WM_SETICON, which as usize, icon as isize);
                }
            }
            return;
        }
    }
    let res = resource(id);
    unsafe {
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let size = GetSystemMetrics(metric);
            let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), res as usize as *const u16, IMAGE_ICON, size, size, LR_SHARED);
            if !icon.is_null() && SendMessageW(hwnd, WM_GETICON, which as usize, 0) != icon as isize {
                SendMessageW(hwnd, WM_SETICON, which as usize, icon as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::ALL;

    #[test]
    fn every_style_has_a_drawn_look() {
        assert_eq!((parse("a\r\n"), parse("b"), parse(""), parse("x")), (0, 1, 2, 2));
        assert_eq!((parse("flat"), parse("glass"), parse("bevel")), (0, 1, 2));
        assert_eq!(custom_key(std::path::Path::new(r"C:\Apps\My App.exe")), "my-app");
        assert_eq!(custom_key(std::path::Path::new(r"C:\Users\x\Documents")), "documents");
        assert_eq!(custom_key(std::path::Path::new(r"C:\")), "folder");
        for s in ALL {
            assert!(look(s, false) < 8 && look(s, true) < 8);
        }
    }
}
