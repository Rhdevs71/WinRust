//! rust-explorer: going to folders, the address bar, tabs and drive names.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

const SEE_MASK_FLAG_NO_UI: u32 = 0x0000_0400;

/// Back / forward along the visited-folder trail.
pub(super) fn nav(h: HWND, back: bool) {
    let to = ST.with_borrow_mut(|st| if back { st.hist.back() } else { st.hist.forward() });
    if let Some(p) = to {
        NAV.store(true, Relaxed);
        load(h, p);
        NAV.store(false, Relaxed);
    }
}

pub(super) fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

/// Splits a bare command from the address bar into `(program, args)`.
/// Rejects paths, URLs, URI schemes, and shell addresses so only command names hit `ShellExecuteExW`.
fn split_address_cmd(raw: &str) -> Option<(&str, &str)> {
    let raw = raw.trim();
    if raw.is_empty() { return None; }
    let (exe, args) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
    (!exe.is_empty() && !exe.contains(['\\', '/', ':'])).then_some((exe, args.trim()))
}

fn run_address_cmd(h: HWND, raw: &str, dir: &Path) -> bool {
    let Some((exe, args)) = split_address_cmd(raw) else { return false };
    let cwd = if console_dir(dir) {
        Some(dir.to_path_buf())
    } else {
        env::var_os("USERPROFILE").map(PathBuf::from).filter(|p| p.is_dir())
    };
    if exe.eq_ignore_ascii_case("cmd") && args.is_empty() {
        if let Some(d) = cwd.as_deref() {
            open_cmd(d);
            return true;
        }
    }
    let (verb, file, params) = (w("open"), w(exe), w(args));
    let cwd_w = cwd.as_deref().map(|d| w(&d.to_string_lossy()));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_FLAG_NO_UI;
    sei.hwnd = h;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = if args.is_empty() { ptr::null() } else { params.as_ptr() };
    sei.lpDirectory = cwd_w.as_ref().map_or(ptr::null(), |c| c.as_ptr());
    sei.nShow = SW_SHOWNORMAL;
    unsafe { ShellExecuteExW(&mut sei) != 0 }
}

/// Opens `p` from the address bar or the left pane: network paths connect on a worker (the server and the login box
/// can wait), virtual/portable/archive folders load directly, bare commands like `cmd` or `code .` run in the current
/// folder, and everything else loads right away.
pub(super) fn open_path(h: HWND, p: PathBuf) {
    if crate::cloud::is_cloud(&p) {
        load(h, p); // a drive location (all files / trash / auto backup / account): the TeleDrive view covers the list
    } else if p.to_string_lossy().eq_ignore_ascii_case("teledrive") {
        load(h, PathBuf::from(ui::CLOUD));
    } else if let Some(server) = unc_server(&p) {
        let hw = h as usize; // HWND is not Send
        std::thread::spawn(move || {
            let ok = net_list_shares(hw as HWND, &server).is_some();
            unsafe { PostMessageW(hw as HWND, WM_NET, Box::into_raw(Box::new((p, ok))) as usize, 0) };
        });
    } else if unc_share(&p).is_some() && !p.is_dir() {
        let hw = h as usize; // HWND is not Send
        std::thread::spawn(move || {
            let ok = net_connect(hw as HWND, &p);
            unsafe { PostMessageW(hw as HWND, WM_NET, Box::into_raw(Box::new((p, ok))) as usize, 0) };
        });
    } else if this_pc(&p) || is_bin(&p) || sh::is_portable(&p) || zipx::split_zip(&p).is_some() || p.is_dir() || !run_address_cmd(h, &p.to_string_lossy(), &cur_dir()) {
        load(h, p);
    }
}

pub(super) fn put(h: HWND, msg: u32, wp: usize, lp: isize) -> isize { unsafe { SendMessageW(h, msg, wp, lp) } }

pub(super) fn wstr(p: *const u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 { n += 1; }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

pub fn cur_dir() -> PathBuf { ST.with_borrow(|st| st.dir.clone()) }

/// System image-list index. Extension-based (no disk access) except for files that carry their own icon.
pub(super) fn icon_of(p: &PathBuf, dir: bool) -> i32 {
    if is_bin(p) {
        use windows_sys::Win32::UI::Shell::{SHGSI_SYSICONINDEX, SHSTOCKICONINFO, SIID_RECYCLER, SIID_RECYCLERFULL, SHGetStockIconInfo};
        let mut si: SHSTOCKICONINFO = unsafe { std::mem::zeroed() };
        si.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        // the stock empty / full bin by what follow_bin last saw; not known yet: empty
        let id = if BIN_FULL.load(Relaxed) == 2 { SIID_RECYCLERFULL } else { SIID_RECYCLER };
        unsafe { SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut si) };
        return si.iSysImageIndex;
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // a folder customized by desktop.ini is marked read-only or system: only those need the disk (#629)
    let custom = dir && {
        let a = unsafe { windows_sys::Win32::Storage::FileSystem::GetFileAttributesW(w(&p.to_string_lossy()).as_ptr()) };
        a != u32::MAX && a & 0x5 != 0 // READONLY | SYSTEM
    };
    let own = custom || (!dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "scr"));
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let attr = if dir { 0x10 } else { 0x80 }; // DIRECTORY / NORMAL
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | if own { 0 } else { SHGFI_USEFILEATTRIBUTES };
    unsafe { SHGetFileInfoW(w(&p.to_string_lossy()).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, flags) };
    fi.iIcon
}

/// Files that carry their own icon: asking the shell reads the file itself (an exe's resources, a shortcut's
/// target), which on a slow or busy disk stalls whoever asks (#1005). Pure: the extension decides.
fn needs_own_icon(ext: &str, dir: bool) -> bool {
    !dir && matches!(ext, "exe" | "lnk" | "ico" | "url" | "scr")
}

thread_local! {
    /// Extension -> generic system icon index, so the placeholder (and every plain file type) is asked once.
    static GENERIC_ICONS: RefCell<std::collections::HashMap<String, i32>> = RefCell::new(std::collections::HashMap::new());
    /// Own-icons already asked of the workers: a repaint must not queue the same file twice.
    static ICON_PENDING: RefCell<std::collections::HashSet<PathBuf>> = RefCell::new(std::collections::HashSet::new());
}

/// The file type's generic icon (no disk access: SHGFI_USEFILEATTRIBUTES), cached per extension.
fn generic_icon(ext: &str, dir: bool) -> i32 {
    let key = if dir { String::new() } else { ext.to_string() };
    if let Some(i) = GENERIC_ICONS.with_borrow(|m| m.get(&key).copied()) { return i; }
    let name = if dir { "folder".to_string() } else { format!("file.{ext}") };
    let mut fi: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let attr = if dir { 0x10 } else { 0x80 };
    unsafe { SHGetFileInfoW(w(&name).as_ptr(), attr, &mut fi, size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES) };
    GENERIC_ICONS.with_borrow_mut(|m| { m.insert(key, fi.iIcon); });
    fi.iIcon
}

type IconJob = (isize, PathBuf, usize, String, bool); // root window, folder, row, name, is_dir
static ICON_TX: std::sync::OnceLock<std::sync::mpsc::Sender<IconJob>> = std::sync::OnceLock::new();

fn queue_own_icon(list: HWND, dir: &Path, i: usize, name: &str, is_dir: bool) {
    let path = dir.join(name);
    if !ICON_PENDING.with_borrow_mut(|s| s.insert(path)) { return; }
    let root = unsafe { GetAncestor(list, GA_ROOT) } as isize;
    let tx = ICON_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<IconJob>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..2 {
            let rx = rx.clone();
            std::thread::spawn(move || {
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                loop {
                    let next = rx.lock().map(|r| r.recv());
                    let Ok(Ok((root, dir, row, name, is_dir))) = next else { break };
                    let icon = icon_of(&dir.join(&name), is_dir);
                    let b = Box::new((dir, row, name, is_dir, icon));
                    if unsafe { PostMessageW(root as HWND, WM_ICON, Box::into_raw(b) as usize, 0) } == 0 {
                        break; // the window is gone
                    }
                }
            });
        }
        tx
    });
    let _ = tx.send((root, dir.to_path_buf(), i, name.to_string(), is_dir));
}

/// The worker delivered (or the window went away): the file may be queued again by a later listing.
pub(super) fn icon_arrived(path: &Path) {
    ICON_PENDING.with_borrow_mut(|s| { s.remove(path); });
}

// ---------- Fase 6: the user's own icons in the listing ----------
// Priority: a user PNG in %ProgramData%\WinRust\icons\<name>.png, then the drawn variant
// inside a WinRust program's exe, then the shell's icon. Decoding never blocks paint: a
// worker makes a size x size bitmap and posts WM_CUSTOM_ICON; until it lands the shell
// icon shows. The cache key carries the PNG's mtime, so replacing the file invalidates it.

thread_local! {
    /// cache key -> (source stamp, HBITMAP); a null bitmap remembers a failed decode for that stamp.
    static CUSTOM_BMP: RefCell<std::collections::HashMap<String, (Option<std::time::SystemTime>, isize)>> = RefCell::new(std::collections::HashMap::new());
    static CUSTOM_PENDING: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
    /// cache key -> index in the thumbnail image list (cleared whenever that list is emptied).
    static CUSTOM_THUMB_IDX: RefCell<std::collections::HashMap<String, i32>> = RefCell::new(std::collections::HashMap::new());
}

enum CustomSrc {
    Png(PathBuf),
    Variant(PathBuf, u16), // a WinRust exe and the variant resource id inside it
}

type CustomJob = (isize, String, Option<std::time::SystemTime>, i32, CustomSrc);
static CUSTOM_TX: std::sync::OnceLock<std::sync::mpsc::Sender<CustomJob>> = std::sync::OnceLock::new();

fn custom_key_of(path: &Path, size: i32, variant: bool) -> String {
    format!("{}:{}:{size}", if variant { "v" } else { "u" }, winrust_common::icons::custom_key(path))
}

/// The custom bitmap for `path` at `size`, when one exists and has been decoded. None means
/// "paint the shell icon for now" (no custom icon, or the worker has not landed yet).
pub(super) fn custom_bitmap(list: HWND, path: &Path, is_dir: bool, size: i32) -> Option<isize> {
    if size <= 0 || desk() {
        return None;
    }
    let user = winrust_common::icons::custom_icon_for_stamped(path);
    let variant_id = if user.is_none() && !is_dir && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        path.file_stem().and_then(|s| fase6::variant_resource_id(&s.to_string_lossy()))
    } else {
        None
    };
    let source = fase6::icon_source(user.is_some(), variant_id.is_some());
    let (key, stamp, src) = match source {
        fase6::IconSource::UserCustom => {
            let (png, stamp) = user.unwrap();
            (custom_key_of(path, size, false), stamp, CustomSrc::Png(png))
        }
        fase6::IconSource::Variant => (custom_key_of(path, size, true), None, CustomSrc::Variant(path.to_path_buf(), variant_id.unwrap())),
        fase6::IconSource::App => return None,
    };
    if let Some(bmp) = CUSTOM_BMP.with_borrow(|m| m.get(&key).filter(|(s, _)| *s == stamp).map(|(_, b)| *b)) {
        return (bmp != 0).then_some(bmp);
    }
    if CUSTOM_PENDING.with_borrow_mut(|s| s.insert(key.clone())) {
        let root = unsafe { GetAncestor(list, GA_ROOT) } as isize;
        let tx = CUSTOM_TX.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<CustomJob>();
            let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
            for _ in 0..2 {
                let rx = rx.clone();
                std::thread::spawn(move || loop {
                    let next = rx.lock().map(|r| r.recv());
                    let Ok(Ok((root, key, stamp, size, src))) = next else { break };
                    let bmp = decode_custom(&src, size);
                    let b = Box::new((key, stamp, bmp));
                    if unsafe { PostMessageW(root as HWND, WM_CUSTOM_ICON, Box::into_raw(b) as usize, 0) } == 0 {
                        break;
                    }
                });
            }
            tx
        });
        let _ = tx.send((root, key, stamp, size, src));
    }
    None
}

/// A decoded custom bitmap landed: cache it (freeing the one it replaces) for the next paint.
pub(super) fn custom_icon_arrived(key: String, stamp: Option<std::time::SystemTime>, bmp: isize) {
    CUSTOM_PENDING.with_borrow_mut(|s| { s.remove(&key); });
    let old = CUSTOM_BMP.with_borrow_mut(|m| m.insert(key, (stamp, bmp)));
    if let Some((_, old_bmp)) = old {
        if old_bmp != 0 && old_bmp != bmp {
            unsafe { windows_sys::Win32::Graphics::Gdi::DeleteObject(old_bmp as _) };
        }
    }
}

/// The thumbnail image lists were emptied: their custom-icon indexes are gone with them.
pub(super) fn forget_custom_thumb_idx() {
    CUSTOM_THUMB_IDX.with_borrow_mut(|m| m.clear());
}

/// The custom icon as an index in the thumbnail list `himl` (added once per key), for the
/// thumbnail/grouped views. `grouped` pads it into the taller grouped cell.
pub(super) fn custom_thumb_index(list: HWND, himl: isize, path: &Path, is_dir: bool, grouped: bool) -> Option<i32> {
    let bmp = custom_bitmap(list, path, is_dir, thumb())?;
    let key = format!("{}:{}", if grouped { "g" } else { "t" }, path.to_string_lossy().to_lowercase());
    if let Some(i) = CUSTOM_THUMB_IDX.with_borrow(|m| m.get(&key).copied()) {
        return Some(i);
    }
    let idx = unsafe {
        if grouped {
            let gb = sh::pad_group(bmp as _);
            let i = if gb.is_null() { -1 } else { ImageList_Add(himl as _, gb as _, ptr::null_mut()) };
            if !gb.is_null() { windows_sys::Win32::Graphics::Gdi::DeleteObject(gb as _); }
            i
        } else {
            ImageList_Add(himl as _, bmp as _, ptr::null_mut())
        }
    };
    (idx >= 0).then(|| {
        CUSTOM_THUMB_IDX.with_borrow_mut(|m| { m.insert(key, idx); });
        idx
    })
}

/// Draws a custom bitmap (32-bit, premultiplied alpha from the icon/PNG) at x,y.
pub(super) unsafe fn draw_custom_bitmap(dc: windows_sys::Win32::Graphics::Gdi::HDC, bmp: isize, x: i32, y: i32, size: i32, alpha: u8) {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let m = CreateCompatibleDC(dc);
        let old = SelectObject(m, bmp as _);
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        AlphaBlend(dc, x, y, size, size, m, 0, 0, size, size, blend);
        SelectObject(m, old);
        DeleteDC(m);
    }
}

/// Worker side: the source as a size x size 32-bit bitmap (0 = could not decode).
fn decode_custom(src: &CustomSrc, size: i32) -> isize {
    use windows_sys::Win32::{Graphics::Gdi::*, System::LibraryLoader::{LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW}, UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW}};
    unsafe {
        let icon = match src {
            CustomSrc::Png(png) => winrust_common::icons::custom_hicon(png),
            CustomSrc::Variant(exe, id) => {
                let module = LoadLibraryExW(w(&exe.to_string_lossy()).as_ptr(), ptr::null_mut(), LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE);
                if module.is_null() {
                    return 0;
                }
                let res = winrust_common::icons::resource(*id);
                let icon = LoadImageW(module, res as usize as *const u16, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) as windows_sys::Win32::UI::WindowsAndMessaging::HICON;
                windows_sys::Win32::Foundation::FreeLibrary(module);
                icon
            }
        };
        if icon.is_null() {
            return 0;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut bits = ptr::null_mut();
        let dst = CreateDIBSection(ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if dst.is_null() {
            DestroyIcon(icon);
            return 0;
        }
        let dc = CreateCompatibleDC(ptr::null_mut());
        let old = SelectObject(dc, dst);
        DrawIconEx(dc, 0, 0, icon, size, size, 0, ptr::null_mut(), DI_NORMAL);
        SelectObject(dc, old);
        DeleteDC(dc);
        DestroyIcon(icon);
        dst as isize
    }
}

/// The icon to paint for a row right now, without waiting on the disk (#1005): plain types resolve at once from
/// the extension cache; a file with its own icon paints the generic one first and the real one is fetched on a
/// worker, stored on the row and repainted when it lands (WM_ICON). The placeholder is never stored on the row.
pub(super) fn paint_icon(list: HWND, dir: &Path, i: usize, name: &str, is_dir: bool) -> (i32, bool) {
    let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if needs_own_icon(&ext, is_dir) {
        // only the active pane queues own-icons: an inactive split pane would re-queue forever
        if ST.with(|c| c.try_borrow().is_ok_and(|st| st.dir == dir)) {
            queue_own_icon(list, dir, i, name, is_dir);
        }
        return (generic_icon(&ext, is_dir), false);
    }
    let icon = icon_of(&dir.join(name), is_dir);
    store_row_icon(dir, i, name, is_dir, icon);
    (icon, true)
}

fn apply_row_icon(st: &mut State, dir: &std::path::Path, i: usize, name: &str, is_dir: bool, icon: i32) {
    if st.dir != dir { return; }
    if let Some(r) = st.rows.get_mut(i).filter(|r| r.name == name && r.dir == is_dir && r.icon < 0) {
        r.icon = icon;
    }
}

/// Writes a resolved icon index back to row `i` only if the folder and row identity still match (#722).
pub(super) fn store_row_icon(dir: &std::path::Path, i: usize, name: &str, is_dir: bool, icon: i32) {
    ST.with(|c| if let Ok(mut st) = c.try_borrow_mut() {
        apply_row_icon(&mut st, dir, i, name, is_dir, icon);
    });
}

fn row_icon_with(cell: &RefCell<State>, i: usize, resolve: impl FnOnce(&PathBuf, bool) -> (i32, bool)) -> i32 {
    let snap = cell.try_borrow().ok().and_then(|st| {
        let r = st.rows.get(i)?;
        if r.hdr { return Some(Err(I_IMAGENONE)); }
        if r.icon >= 0 { return Some(Err(r.icon)); }
        Some(Ok((st.dir.clone(), r.name.clone(), r.dir)))
    });
    let (dir, name, is_dir) = match snap {
        Some(Ok(v)) => v,
        Some(Err(idx)) => return idx,
        None => return -1,
    };
    let (idx, real) = resolve(&dir.join(&name), is_dir);
    if real {
        if let Ok(mut st) = cell.try_borrow_mut() {
            apply_row_icon(&mut st, &dir, i, &name, is_dir, idx);
        }
    }
    idx
}

/// Returns the cached system icon index for row `i`, resolving it outside `ST`'s borrow so Shell COM re-entrancy cannot panic (#722).
pub(super) fn row_icon(i: usize) -> i32 {
    let list = ST.with_borrow(|st| st.list);
    ST.with(|c| row_icon_with(c, i, |p, is_dir| {
        let (dir, name) = (p.parent().map_or_else(PathBuf::new, Path::to_path_buf), p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()));
        paint_icon(list, &dir, i, &name, is_dir)
    }))
}

/// The tabs are painted by the chrome window from State.tabs: "setting a tab's text" is just a repaint.
pub(super) fn tab_text(tab: HWND, _i: usize, _text: &str, _insert: bool) {
    if !tab.is_null() { unsafe { InvalidateRect(tab, ptr::null(), 0) }; }
}

/// The text of a desktop row. Rows from the public desktop carry absolute paths: only the file name is shown, and shortcuts
/// lose their ".lnk" / ".url" like in Explorer. Other windows show the row as it is.
pub(super) fn shown_name(name: &str, desktop: bool) -> String {
    if !desktop { return name.to_string(); }
    if name == BIN { return t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站", es: "Papelera de reciclaje", de: "Papierkorb", fr: "Corbeille", tr: "Geri Dönüşüm Kutusu", tw: "資源回收筒", ko: "휴지통").to_string(); }
    let file = std::path::Path::new(name).file_name().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned());
    let lower = file.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") { file[..file.len() - 4].to_string() } else { file }
}

/// Type-ahead of the virtual list (LVN_ODFINDITEM): the first row at or after `start` whose name begins with `typed`, wrapping
/// round to the top. Case is ignored; `name_at(i)` is None for the date-group heading rows, which are never a match. A list
/// with LVS_OWNERDATA asks us because it has no items of its own to search: unanswered, it always lands on the first row.
pub(super) fn find_row(len: usize, start: usize, typed: &str, name_at: impl Fn(usize) -> Option<String>) -> Option<usize> {
    let typed = typed.to_lowercase();
    if typed.is_empty() || len == 0 { return None; }
    (0..len).map(|k| (start.min(len) + k) % len).find(|&i| name_at(i).is_some_and(|n| n.to_lowercase().starts_with(&typed)))
}

pub(super) fn this_pc(path: &Path) -> bool { path.as_os_str() == THIS_PC }

pub(super) fn pc_label() -> &'static str { t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑", es: "Este equipo", de: "Dieser PC", fr: "Ce PC", tr: "Bu Bilgisayar", tw: "本機", ko: "내 PC") }

pub(super) fn address_text(path: &Path) -> String {
    if crate::cloud::is_trash(path) {
        format!("TeleDrive \\ {}", t!("Корзина", "Trash", ja: "ゴミ箱", pt: "Lixeira", zh: "回收站", cs: "Koš", es: "Papelera", de: "Papierkorb", fr: "Corbeille", tr: "Çöp kutusu", tw: "回收筒", ko: "휴지통"))
    } else if path.as_os_str() == ui::CLOUD_BACKUP {
        format!("TeleDrive \\ {}", crate::cloud::auto_backup_text())
    } else if path.as_os_str() == ui::CLOUD_ACCOUNT {
        format!("TeleDrive \\ {}", crate::cloud::account_text())
    } else if crate::cloud::is_cloud(path) {
        "TeleDrive".into()
    } else if this_pc(path) {
        pc_label().into()
    } else {
        path.to_string_lossy().into_owned()
    }
}

pub(super) fn window_target() -> (PathBuf, Option<String>) {
    if namespace_target().as_deref().is_some_and(is_this_pc_address) { (THIS_PC.into(), None) } else { start_target() }
}

pub(super) fn up_target(path: &Path) -> Option<PathBuf> {
    if crate::cloud::is_trash(path) || crate::cloud::is_panel_place(path) { return Some(PathBuf::from(ui::CLOUD)); }
    if crate::cloud::is_cloud(path) { return Some(THIS_PC.into()); }
    if unc_server(path).is_some() { return Some(THIS_PC.into()); } // \\server: up to This PC
    if let Some(server) = unc_root_server(path) { return Some(PathBuf::from(format!(r"\\{server}"))); } // \\server\share: up to the server's shares
    path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
        .or_else(|| path.has_root().then(|| THIS_PC.into()))
}

pub(super) fn showing_drives() -> bool { !ui::searching() && this_pc(&cur_dir()) }

pub(super) fn drive_at(i: isize) -> Option<PathBuf> {
    ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).map(|r| PathBuf::from(&r.name)))
}

pub(super) fn label(dir: &PathBuf) -> String {
    if crate::cloud::is_cloud(dir) { return "TeleDrive".into(); }
    if this_pc(dir) { return pc_label().into(); }
    dir.file_name().map_or_else(|| dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

pub(super) fn col(list: HWND, i: i32, text: &str, width: i32) {
    let mut t = w(text);
    let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT; c.pszText = t.as_mut_ptr(); c.cx = width;
    c.fmt = LVCFMT_LEFT; // every column, Size included, is drawn left-aligned by `list_draw`
    put(list, LVM_INSERTCOLUMNW, i as usize, &c as *const _ as isize);
}

/// Opens a new tab on the current folder.
pub(super) fn tab_new() {
    let tab = ST.with_borrow_mut(|st| { st.tabs.push(st.dir.clone()); st.active = st.tabs.len() - 1; st.tab });
    tab_text(tab, 0, "", true);
}

/// Opens `dir` in a new tab, staying on the current one (middle click on a folder row).
pub(super) fn tab_open(dir: PathBuf) {
    let tab = ST.with_borrow_mut(|st| { st.tabs.push(dir); st.tab });
    tab_text(tab, 0, "", true); // insert: the bar repaints with the new tab, the listing stays
}

pub(super) fn tab_select(h: HWND, i: usize) {
    let dir = ST.with_borrow_mut(|st| { st.active = i; st.tabs[i].clone() });
    load(h, dir);
}

pub(super) fn tab_close(h: HWND) {
    let (count, active) = ST.with_borrow(|st| (st.tabs.len(), st.active));
    if count == 1 {
        unsafe { SendMessageW(h, WM_CLOSE, 0, 0) };
    } else {
        tab_close_at(h, active);
    }
}

/// Closes tab `i` (the last one stays). The listing changes only when the active tab was the one closed.
pub(super) fn tab_close_at(h: HWND, i: usize) {
    let (tab, was_active) = ST.with_borrow_mut(|st| {
        if st.tabs.len() < 2 || i >= st.tabs.len() { return (st.tab, None); }
        st.tabs.remove(i);
        let before = st.active;
        st.active = if i < before { before - 1 } else { before.min(st.tabs.len() - 1) };
        (st.tab, Some(i == before))
    });
    match was_active {
        Some(true) => { let a = ST.with_borrow(|st| st.active); tab_select(h, a); }
        Some(false) => tab_text(tab, 0, "", false),
        None => {}
    }
}

pub(super) fn toggle_view(h: HWND) {
    if this_pc(&cur_dir()) && !ui::searching() { return; }
    let on = ST.with_borrow_mut(|st| { st.thumbs = !st.thumbs; st.thumbs });
    THUMBS.store(on, Relaxed);
    remember_folder_view(&cur_dir());
    let f = thumbs_marker();
    if on {
        if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(&f, "");
    } else {
        let _ = fs::remove_file(&f);
    }
    reload(h); // picks the view's list (details, plain icons or the date-grouped icon list) and lays it out
}

/// Thumbnails (true) or details, whichever is not showing yet.
pub(super) fn set_thumbs(h: HWND, on: bool) { if ST.with_borrow(|st| st.thumbs) != on { toggle_view(h); } }

/// The thumbnail view at `size` logical pixels (one of THUMB_SIZES), remembered for the next windows.
pub(super) fn set_thumb_size(h: HWND, size: i32) {
    let f = thumb_size_file();
    if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
    let _ = fs::write(&f, size.to_string());
    let (px, on, himl, ghiml, main_list, glist) = ST.with_borrow(|st| (ui::sc(size), st.thumbs, st.himl, st.ghiml, st.main_list, st.glist));
    if px != thumb() {
        THUMB_PX.store(px, Relaxed);
        unsafe {
            // resizing empties both lists: the details view's and the date-grouped one's (taller, see pad_group)
            ImageList_SetIconSize(himl as _, px, px);
            if !main_list.is_null() { put(main_list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, himl); }
            if ghiml != 0 {
                ImageList_SetIconSize(ghiml as _, px, px + ui::sc(GROUP_HEAD_PAD));
                if !glist.is_null() { put(glist, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, ghiml); }
            }
        }
        THUMB_ICONS.with_borrow_mut(|m| m.clear()); // the waiting icons went with the pictures, and were the old size
        if on { reload(h); } // the pictures again, at the new size, spaced anew
    }
    if !on { toggle_view(h); }
}

/// Wheel `delta` on top of the `rest` of earlier ones -> (whole notches of 120, new rest). Fine wheels and touchpads send
/// parts of a notch; turning the other way starts again from zero.
pub(super) fn wheel_steps(rest: i32, delta: i32) -> (i32, i32) {
    let sum = if rest.signum() == delta.signum() { rest + delta } else { delta };
    (sum / 120, sum % 120)
}

/// Ctrl+wheel over the icons, as in Explorer: away from you is bigger. The desktop steps through its sizes; a folder goes
/// from details to the smallest thumbnails and then through their sizes, and back.
pub(super) fn zoom(h: HWND, delta: i32) {
    static REST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
    let (steps, rest) = wheel_steps(REST.load(Relaxed), delta);
    REST.store(rest, Relaxed);
    if steps == 0 { return; }
    if !desk() {
        if this_pc(&cur_dir()) && !ui::searching() { return; } // This PC has no thumbnail view, as with Ctrl+M
        let on = ST.with_borrow(|st| st.thumbs);
        let last = THUMB_SIZES.len() as i32 - 1;
        // -1 = details; otherwise the nearest size step to what is shown now
        let level = if on { THUMB_SIZES.iter().position(|&s| ui::sc(s) >= thumb()).map_or(last, |i| i as i32) } else { -1 };
        let next = (level + steps).clamp(-1, last);
        if next == level { return; }
        if next < 0 { return set_thumbs(h, false); }
        return set_thumb_size(h, THUMB_SIZES[next as usize]);
    }
    let size = (0..steps.unsigned_abs()).fold(desktop_scale(), |s, _| desktop_size_step(s, steps > 0));
    if size != desktop_scale() { set_desktop_scale(size); reload(h); }
}

#[cfg(test)]
mod address_cmd_tests {
    use super::*;

    #[test]
    fn splits_bare_commands_and_rejects_paths_and_urls() {
        assert_eq!(split_address_cmd("cmd"), Some(("cmd", "")));
        assert_eq!(split_address_cmd("  code .  "), Some(("code", ".")));
        assert_eq!(split_address_cmd("wt -d ."), Some(("wt", "-d .")));
        assert_eq!(split_address_cmd(""), None);
        assert_eq!(split_address_cmd("https://example.com"), None);
        assert_eq!(split_address_cmd("ms-settings:display"), None);
        assert_eq!(split_address_cmd("shell:ControlPanelFolder"), None);
        assert_eq!(split_address_cmd(r"C:\missing\folder"), None);
        assert_eq!(split_address_cmd(r"\\server\share"), None);
    }
}

#[cfg(test)]
mod own_icon_tests {
    use super::*;

    #[test]
    fn only_own_icon_files_are_deferred() {
        for ext in ["exe", "lnk", "ico", "url", "scr"] { assert!(needs_own_icon(ext, false), "{ext}"); }
        for ext in ["txt", "png", "mp4", "zip", ""] { assert!(!needs_own_icon(ext, false), "{ext}"); }
        assert!(!needs_own_icon("exe", true), "a folder named x.exe is a folder");
    }
}

#[cfg(test)]
mod icon_reentrancy_tests {
    use super::*;

    fn sample_state(dir: &str, names: &[&str]) -> RefCell<State> {
        RefCell::new(State {
            list: ptr::null_mut(), main_list: ptr::null_mut(), glist: ptr::null_mut(), grouped_icons: false, collapsed: 0, hidden: Default::default(), ghiml: 0, tab: ptr::null_mut(), edit: ptr::null_mut(),
            dir: PathBuf::from(dir), labels: vec![],
            rows: names.iter().map(|&n| Row { name: n.into(), dir: false, size: 0, time: 0, icon: -1, thumb: -2, hdr: false, grp: -1 }).collect(),
            thumbs: false, himl: 0, tabs: vec![], active: 0, hist: Hist::default(),
        })
    }

    #[test]
    fn row_icon_drops_borrow_before_resolving() {
        let cell = sample_state(r"C:\Desktop", &["app.lnk"]);
        let idx = row_icon_with(&cell, 0, |_, _| {
            // Simulates a Shell COM message pump re-entering the window proc and borrowing ST mutably.
            assert_eq!(cell.borrow_mut().rows.len(), 1);
            (42, true)
        });
        assert_eq!(idx, 42);
        assert_eq!(cell.borrow().rows[0].icon, 42);
        // Subsequent lookup hits cache without invoking resolve again.
        assert_eq!(row_icon_with(&cell, 0, |_, _| panic!("must use cached icon")), 42);
    }

    #[test]
    fn a_placeholder_icon_is_not_stored_on_the_row() {
        let cell = sample_state(r"C:\Desktop", &["app.exe"]);
        assert_eq!(row_icon_with(&cell, 0, |_, _| (5, false)), 5);
        assert_eq!(cell.borrow().rows[0].icon, -1, "the real icon must still be able to land via WM_ICON");
    }

    #[test]
    fn row_icon_ignores_stale_write_after_reentrant_reload() {
        let cell = sample_state(r"C:\Desktop", &["old.lnk"]);
        let idx = row_icon_with(&cell, 0, |_, _| {
            cell.borrow_mut().rows[0].name = "new.lnk".into();
            (7, true)
        });
        assert_eq!(idx, 7);
        assert_eq!(cell.borrow().rows[0].icon, -1, "renamed/replaced row must not get stale icon");

        let moved = sample_state(r"C:\Desktop", &["app.lnk"]);
        row_icon_with(&moved, 0, |_, _| {
            moved.borrow_mut().dir = PathBuf::from(r"C:\Other");
            (9, true)
        });
        assert_eq!(moved.borrow().rows[0].icon, -1, "different folder must not get stale icon");
    }
}
