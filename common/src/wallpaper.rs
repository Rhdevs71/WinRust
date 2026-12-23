//! The wallpaper as the BMP the rust-explorer desktop paints (%LOCALAPPDATA%\rs-shell\wallpaper.bmp). rs-shell makes it at
//! sign-in; the desktop makes it again when the wallpaper changes while it runs (#188).
use std::{path::{Path, PathBuf}, ptr, time::SystemTime};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// GDI+ decodes any format it knows and saves a BMP (what the desktop paints without explorer's transcoder).
fn to_bmp(src: &str, dst: &Path) {
    use windows_sys::{core::GUID, Win32::Graphics::GdiPlus::*};
    const BMP: GUID = GUID { data1: 0x557C_F400, data2: 0x1A04, data3: 0x11D3, data4: [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E] }; // image/bmp encoder
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
            return;
        }
        let mut img = ptr::null_mut();
        if GdipLoadImageFromFile(wide(src).as_ptr(), &mut img) == 0 {
            GdipSaveImageToFile(img, wide(&dst.to_string_lossy()).as_ptr(), &BMP, ptr::null());
            GdipDisposeImage(img);
        }
        GdiplusShutdown(token);
    }
}

fn value() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(r"Control Panel\Desktop").as_ptr(), wide("WallPaper").as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    if r != 0 { return None; }
    buf.truncate((len as usize / 2).saturating_sub(1));
    Some(String::from_utf16_lossy(&buf)).filter(|s| !s.trim().is_empty())
}

/// The picture to show: the WallPaper value, else Explorer's own decoded copy (Spotlight, slideshow and a moved or deleted
/// source still leave it). None = a solid colour.
fn source() -> Option<PathBuf> {
    let transcoded = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
    value().map(PathBuf::from).into_iter().chain(transcoded).find(|p| p.is_file())
}

fn copy_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("rs-shell").join("wallpaper.bmp"))
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The wallpaper picture Windows has now, as the registry names it
/// (None = a solid colour or no picture).
pub fn current_path() -> Option<PathBuf> {
    value().map(PathBuf::from)
}

/// No picture: back to the solid background colour.
pub fn clear_system() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, wide("").as_ptr() as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) != 0 }
}

/// Changes when another picture is chosen or the current one is rewritten.
pub fn stamp() -> (Option<PathBuf>, Option<SystemTime>) {
    let src = source();
    let time = src.as_deref().and_then(modified);
    (src, time)
}

/// Makes the BMP and returns the file to show. A failed conversion leaves no stale or missing path behind: the old code
/// then pointed Windows at a file that did not exist, and the desktop went black until the next reboot (#108, #111).
/// `changed`: the wallpaper was just switched, so the copy is stale even if the new picture is an older file.
pub fn bmp(changed: bool) -> Option<PathBuf> {
    let src = source()?;
    let dst = copy_path()?;
    // the system wallpaper may be our own copy (rs-shell sets it): removing it here would delete the source
    if src.to_string_lossy().eq_ignore_ascii_case(&dst.to_string_lossy()) {
        return Some(src);
    }
    std::fs::create_dir_all(dst.parent()?).ok()?;
    if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("bmp")) {
        let _ = std::fs::remove_file(&dst); // the desktop must not keep painting an old conversion
        let _ = std::fs::copy(&src, &dst);
        return Some(src);
    }
    if changed || !dst.is_file() || modified(&dst) < modified(&src) {
        let _ = std::fs::remove_file(&dst);
        to_bmp(&src.to_string_lossy(), &dst);
    }
    dst.is_file().then_some(dst)
}

#[cfg(test)]
mod tests {
    #[test]
    fn converts_a_jpeg_to_bmp() {
        let src = r"C:\Windows\Web\Wallpaper\Windows\img0.jpg";
        if !std::path::Path::new(src).is_file() {
            return;
        }
        let dst = std::env::temp_dir().join("winrust-wallpaper-test.bmp");
        let _ = std::fs::remove_file(&dst);
        super::to_bmp(src, &dst);
        assert_eq!(&std::fs::read(&dst).unwrap()[..2], b"BM");
        let _ = std::fs::remove_file(dst);
    }
}

/// How the picture sits on the screen (Windows' own modes; the registry pair and IDesktopWallpaper agree).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Center,
    Tile,
    Stretch,
    Fit,
    Fill,
    Span,
}

pub const FITS: [Fit; 6] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Tile, Fit::Center, Fit::Span];

impl Fit {
    pub fn name(self) -> &'static str {
        match self {
            Fit::Center => "center",
            Fit::Tile => "tile",
            Fit::Stretch => "stretch",
            Fit::Fit => "fit",
            Fit::Fill => "fill",
            Fit::Span => "span",
        }
    }
    pub fn parse(s: &str) -> Fit {
        FITS.into_iter().find(|f| f.name().eq_ignore_ascii_case(s.trim())).unwrap_or(Fit::Fill)
    }
    /// (WallpaperStyle, TileWallpaper) under HKCU\Control Panel\Desktop.
    pub fn registry(self) -> (&'static str, &'static str) {
        match self {
            Fit::Center => ("0", "0"),
            Fit::Tile => ("0", "1"),
            Fit::Stretch => ("2", "0"),
            Fit::Fit => ("6", "0"),
            Fit::Fill => ("10", "0"),
            Fit::Span => ("22", "0"),
        }
    }
    pub fn from_registry(style: &str, tile: &str) -> Fit {
        match (style.trim(), tile.trim()) {
            ("0", "1") => Fit::Tile,
            ("2", _) => Fit::Stretch,
            ("6", _) => Fit::Fit,
            ("10", _) => Fit::Fill,
            ("22", _) => Fit::Span,
            _ => Fit::Center,
        }
    }
    /// DESKTOP_WALLPAPER_POSITION for IDesktopWallpaper::SetPosition.
    fn position(self) -> i32 {
        match self {
            Fit::Center => 0,
            Fit::Tile => 1,
            Fit::Stretch => 2,
            Fit::Fit => 3,
            Fit::Fill => 4,
            Fit::Span => 5,
        }
    }
}

fn reg_text(name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let mut buf = vec![0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(r"Control Panel\Desktop").as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    if r != 0 { return None; }
    buf.truncate((len as usize / 2).saturating_sub(1));
    Some(String::from_utf16_lossy(&buf))
}

/// The current mode, as Windows has it.
pub fn fit() -> Fit {
    Fit::from_registry(&reg_text("WallpaperStyle").unwrap_or_default(), &reg_text("TileWallpaper").unwrap_or_default())
}

/// Sets the mode for every display (registry + IDesktopWallpaper, so both the shell-less desktop and
/// Explorer agree); the picture itself is untouched.
pub fn set_fit(f: Fit) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    let (style, tile) = f.registry();
    let set = |name: &str, v: &str| {
        let w = wide(v);
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(r"Control Panel\Desktop").as_ptr(), wide(name).as_ptr(), REG_SZ, w.as_ptr() as _, (w.len() * 2) as u32) == 0 }
    };
    let ok = set("WallpaperStyle", style) && set("TileWallpaper", tile);
    if let Some(dw) = DesktopWallpaper::new() {
        unsafe { (dw.vtbl().set_position)(dw.ptr, f.position()) };
    }
    ok
}

// IDesktopWallpaper (Win8+), called through its vtable so no extra dependency is needed: per-monitor
// pictures and the position. CLSID_DesktopWallpaper / IID_IDesktopWallpaper.
#[repr(C)]
#[allow(dead_code)] // the whole vtable, so the offsets of the used entries are right
struct DesktopWallpaperVtbl {
    query_interface: unsafe extern "system" fn(*mut core::ffi::c_void, *const windows_sys::core::GUID, *mut *mut core::ffi::c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    set_wallpaper: unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, *const u16) -> i32,
    get_wallpaper: unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, *mut *mut u16) -> i32,
    get_monitor_device_path_at: unsafe extern "system" fn(*mut core::ffi::c_void, u32, *mut *mut u16) -> i32,
    get_monitor_device_path_count: unsafe extern "system" fn(*mut core::ffi::c_void, *mut u32) -> i32,
    get_monitor_rect: unsafe extern "system" fn(*mut core::ffi::c_void, *const u16, *mut windows_sys::Win32::Foundation::RECT) -> i32,
    set_background_color: unsafe extern "system" fn(*mut core::ffi::c_void, u32) -> i32,
    get_background_color: unsafe extern "system" fn(*mut core::ffi::c_void, *mut u32) -> i32,
    set_position: unsafe extern "system" fn(*mut core::ffi::c_void, i32) -> i32,
    get_position: unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32) -> i32,
}

struct DesktopWallpaper {
    ptr: *mut core::ffi::c_void,
    /// This call initialized COM on its thread and must balance it: a
    /// background thread that exits with an unbalanced STA (the shell's
    /// wallpaper object was created in it) leaves COM to tear the apartment
    /// down under whatever the thread touched last.
    com_init: bool,
}

impl DesktopWallpaper {
    fn new() -> Option<DesktopWallpaper> {
        use windows_sys::{core::GUID, Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize}};
        const CLSID: GUID = GUID { data1: 0xC2CF_3110, data2: 0x460E, data3: 0x4FC1, data4: [0xB9, 0xD0, 0x8A, 0x1C, 0x0C, 0x9C, 0xC4, 0xBD] };
        const IID: GUID = GUID { data1: 0xB92B_56A9, data2: 0x8B55, data3: 0x4E14, data4: [0x9A, 0x89, 0x01, 0x99, 0xBB, 0xB6, 0xF9, 0x3B] };
        unsafe {
            // S_OK and S_FALSE both count as an initialization to balance;
            // RPC_E_CHANGED_MODE (the thread is MTA) does not, and creating
            // the object there is still fine
            let com_init = CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
            let mut ptr = ptr::null_mut();
            if CoCreateInstance(&CLSID, ptr::null_mut(), CLSCTX_ALL, &IID, &mut ptr) >= 0 && !ptr.is_null() {
                Some(DesktopWallpaper { ptr, com_init })
            } else {
                if com_init {
                    CoUninitialize();
                }
                None
            }
        }
    }
    fn vtbl(&self) -> &DesktopWallpaperVtbl {
        unsafe { &**(self.ptr as *const *const DesktopWallpaperVtbl) }
    }
}

impl Drop for DesktopWallpaper {
    fn drop(&mut self) {
        unsafe {
            (self.vtbl().release)(self.ptr);
            if self.com_init {
                windows_sys::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// The monitor ids IDesktopWallpaper knows (device paths), in its order; empty when it is unavailable.
pub fn monitor_ids() -> Vec<String> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    let Some(dw) = DesktopWallpaper::new() else { return vec![] };
    let mut count = 0u32;
    if unsafe { (dw.vtbl().get_monitor_device_path_count)(dw.ptr, &mut count) } < 0 {
        return vec![];
    }
    (0..count)
        .filter_map(|i| {
            let mut p: *mut u16 = ptr::null_mut();
            if unsafe { (dw.vtbl().get_monitor_device_path_at)(dw.ptr, i, &mut p) } < 0 || p.is_null() {
                return None;
            }
            let len = (0..).take_while(|&k| unsafe { *p.add(k) } != 0).count();
            let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) });
            unsafe { CoTaskMemFree(p as _) };
            Some(s)
        })
        .collect()
}

/// Sets `path` on one display (`monitor` from `monitor_ids`) or on every display (None).
/// False when IDesktopWallpaper is unavailable or refuses - the caller falls back to SPI_SETDESKWALLPAPER.
pub fn set_for_monitor(monitor: Option<&str>, path: &Path) -> bool {
    let Some(dw) = DesktopWallpaper::new() else { return false };
    let id = monitor.map(wide);
    unsafe {
        (dw.vtbl().set_wallpaper)(dw.ptr, id.as_ref().map_or(ptr::null(), |v| v.as_ptr()), wide(&path.to_string_lossy()).as_ptr()) >= 0
    }
}

/// Sets `path` as the wallpaper through SPI_SETDESKWALLPAPER, the fallback
/// when IDesktopWallpaper is unavailable: every display, persisted, and the
/// change broadcast so the shell-less desktop repaints.
pub fn set_system(path: &Path) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, wide(&path.to_string_lossy()).as_ptr() as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) != 0 }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn fits_round_trip_through_names_and_registry() {
        for f in FITS {
            assert_eq!(Fit::parse(f.name()), f);
            let (s, t) = f.registry();
            assert_eq!(Fit::from_registry(s, t), f);
        }
        assert_eq!(Fit::parse("junk"), Fit::Fill);
        assert_eq!(Fit::from_registry("", ""), Fit::Center);
    }
}
