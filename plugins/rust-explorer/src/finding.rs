//! rust-explorer: search, folder sizes and network drives.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;
use std::sync::{Arc, atomic::{AtomicU64, AtomicUsize, Ordering::{AcqRel, Acquire}}};

/// Server of a bare `\\server` (or `\\server\`) UNC path: no share part. Such a path lists the server's shares.
pub(super) fn unc_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let rest = rest.trim_end_matches('\\');
    if rest.is_empty() || rest.contains(['\\', '/']) { return None; }
    Some(rest.to_string())
}

/// Server of a `\\server\share` root (not a folder inside the share): the parent of such a root is `\\server`.
pub(super) fn unc_root_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.trim_end_matches('\\').strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let (server, share) = rest.split_once('\\')?;
    if server.is_empty() || share.is_empty() || share.contains(['\\', '/']) { return None; }
    Some(server.to_string())
}

/// Shares of `server` as rows of `\\server` (hidden and admin shares left out). None = the server did not answer.
pub(super) fn shares_of(server: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL};
    let name = w(&format!(r"\\{server}"));
    let mut out = Vec::new();
    let mut resume = 0u32;
    loop {
        let mut buf: *mut u8 = ptr::null_mut();
        let (mut read, mut total) = (0u32, 0u32);
        let rc = unsafe { NetShareEnum(name.as_ptr(), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if !buf.is_null() {
            if rc == 0 || rc == ERROR_MORE_DATA {
                let items = unsafe { std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize) };
                for it in items {
                    let ty = it.shi1_type;
                    if ty & STYPE_MASK != STYPE_DISKTREE || ty & STYPE_SPECIAL != 0 || it.shi1_netname.is_null() { continue; }
                    let n = wstr(it.shi1_netname);
                    if !n.is_empty() && !n.ends_with('$') { out.push(n); }
                }
            }
            unsafe { NetApiBufferFree(buf as _); }
        }
        if rc == 0 { break; }
        if rc != ERROR_MORE_DATA { return None; }
    }
    out.sort_by_key(|a| a.to_lowercase());
    Some(out)
}

/// Last share list seen for a server: `\\server` is listed again on reload and when going up from a share root.
static SHARES: std::sync::Mutex<Option<(String, Vec<String>)>> = std::sync::Mutex::new(None);

pub(super) fn clear_shares() {
    if let Ok(mut g) = SHARES.lock() { *g = None; }
}

/// Cached `shares_of`: the worker has just enumerated the server when the folder is loaded.
pub(super) fn shares_of_cached(server: &str) -> Option<Vec<String>> {
    if let Ok(g) = SHARES.lock() {
        if let Some((s, v)) = g.as_ref() {
            if s.eq_ignore_ascii_case(server) { return Some(v.clone()); }
        }
    }
    let v = shares_of(server)?;
    if let Ok(mut g) = SHARES.lock() { *g = Some((server.to_string(), v.clone())); }
    Some(v)
}

/// Connects to `\\server` (IPC$, which asks for a login when the server wants one) and lists its shares.
/// Blocks while the server answers and the login box is open: call it on a thread of its own.
pub(super) fn net_list_shares(h: HWND, server: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection3W};
    let mut name = w(&format!(r"\\{server}\IPC$"));
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    rn.dwType = RESOURCETYPE_ANY;
    rn.lpRemoteName = name.as_mut_ptr();
    let rc = unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY) };
    if rc != 0 && rc != 1219 { return None; } // 1219 ERROR_SESSION_CREDENTIAL_CONFLICT: an older login may still work
    let v = shares_of(server)?;
    if let Ok(mut g) = SHARES.lock() { *g = Some((server.to_string(), v.clone())); }
    Some(v)
}

/// `\\server\share` of a UNC path (no `\\?\` or `\\.\` forms): the part Windows connects to.
pub(super) fn unc_share(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match p.components().next()? {
        Component::Prefix(pf) => match pf.kind() {
            Prefix::UNC(server, share) => {
                let share = share.to_string_lossy();
                let share = share.trim_end_matches('\\');
                if share.is_empty() { None } else { Some(PathBuf::from(format!(r"\\{}\{}", server.to_string_lossy(), share))) }
            }
            _ => None,
        },
        _ => None,
    }
}

/// Opens the share of `unc` (`\\server\share`), asking for a login when needed. Blocks while the server answers and
/// the login box is open: call it on a thread of its own. True when `unc` is a folder afterwards.
pub(super) fn net_connect(h: HWND, unc: &Path) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection3W};
    let Some(share) = unc_share(unc) else { return false };
    let mut name = w(&share.to_string_lossy());
    let mut rn: NETRESOURCEW = unsafe { std::mem::zeroed() };
    rn.dwType = RESOURCETYPE_DISK;
    rn.lpRemoteName = name.as_mut_ptr();
    // deviceless connection (no drive letter): the folder opens by its UNC path
    unsafe { WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY); }
    unc.is_dir()
}

/// The system "Map network drive" dialog, owned by `h`. Blocks until it is closed: call it on a thread of its own.
/// The dialog is the shell's wizard, so this thread needs COM; true when a drive was connected.
pub(super) fn map_drive_dialog(h: HWND) -> bool {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::NetworkManagement::WNet::{RESOURCETYPE_DISK, WNetConnectionDialog};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let ok = WNetConnectionDialog(h as _, RESOURCETYPE_DISK) == 0;
        if com { CoUninitialize(); }
        ok
    }
}

/// Asks the rust-search service of drive `d` (see plugins/rust-search): terms in, one path per line out.
/// None = no service for that drive or no access (its pipe is admin-only unless started with --allow).
pub(super) fn ask(d: char, q: &str) -> Option<String> {
    use std::{fs::OpenOptions, io::{Read, Write}};
    let mut p = OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\rs-search-{d}")).ok()?;
    p.write_all(q.as_bytes()).ok()?;
    let (mut out, mut chunk) = (Vec::new(), [0u8; 1 << 16]);
    // the server ends its reply by hanging up, which surfaces as a read error: treat any error as EOF
    while let Ok(n @ 1..) = p.read(&mut chunk) { out.extend_from_slice(&chunk[..n]); }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// One batch of hits from the search worker (WM_SEARCH). Rows hold absolute paths, so joining
/// them onto the current dir still yields the right file; opening and "open location" work as-is.
pub(super) struct SearchBatch {
    pub era: u64,
    pub rows: Vec<Row>,
    pub done: bool,
    pub cut: bool,     // stopped early: the hit/scan cap, or cancelled
    pub flipped: bool, // the hits are for the query typed in the other keyboard layout
    pub indexed: bool, // a rust-search service answered (the whole drive, not just this folder)
    pub more: String,  // the service's own ", and N more" tail
    pub query: String,
}

static SEARCH_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SEARCH_CANCEL: std::sync::Mutex<Option<Arc<std::sync::atomic::AtomicBool>>> = std::sync::Mutex::new(None);
static SEARCH_RUNNING: AtomicBool = AtomicBool::new(false);

pub(super) fn search_running() -> bool {
    SEARCH_RUNNING.load(Relaxed)
}

/// Stops the running search (a new one, a navigation, Esc): the worker notices between entries
/// and its late batches are dropped by generation.
pub(super) fn cancel_search() {
    SEARCH_GEN.fetch_add(1, Relaxed);
    if let Some(c) = SEARCH_CANCEL.lock().unwrap().take() {
        c.store(true, Relaxed);
    }
    SEARCH_RUNNING.store(false, Relaxed);
}

fn post_batch(h: isize, batch: SearchBatch) {
    let raw = Box::into_raw(Box::new(batch));
    if unsafe { PostMessageW(h as HWND, WM_SEARCH, raw as usize, 0) } == 0 {
        unsafe { drop(Box::from_raw(raw)) };
    }
}

/// Starts a search without blocking the UI (Fase 6). A plain query asks every drive's
/// rust-search service and falls back to walking this folder; `isi:`/`content:` searches file
/// contents here, `nama:`/`name:` names here, `semua:`/`both:` both. Hits stream in as
/// WM_SEARCH batches; Esc or navigating away cancels.
pub(super) fn search(h: HWND, q: &str) {
    cancel_search();
    let era = SEARCH_GEN.fetch_add(1, Relaxed) + 1;
    let cancel = Arc::new(AtomicBool::new(false));
    *SEARCH_CANCEL.lock().unwrap() = Some(cancel.clone());
    SEARCH_RUNNING.store(true, Relaxed);
    let (mode, query) = fase6::parse_query(q);
    if query.is_empty() {
        return;
    }
    let (query, dir) = (query.to_string(), cur_dir());
    ui::set_search(Some(q.to_string()));
    let title = tf!("поиск: {}…", "searching: {}…", ja: "検索中: {}…", pt: "pesquisando: {}…", zh: "正在搜索：{}…", es: "buscando: {}…", de: "Suche: {}…", fr: "recherche : {}…", tr: "aranıyor: {}…", tw: "正在搜尋：{}…", query);
    unsafe { SetWindowTextW(h, w(&title).as_ptr()) };
    // search hits are a flat list on the virtual list, also when the folder behind them is grouped in the icon view
    if ST.with_borrow(|st| st.grouped_icons) {
        sync_group_state();
        let (main_list, glist) = ST.with_borrow(|st| (st.main_list, st.glist));
        unsafe {
            ShowWindow(glist, SW_HIDE);
            ShowWindow(main_list, SW_SHOW);
            if GetFocus() == glist { SetFocus(main_list); }
        }
    }
    reset_thumbs(); // before the rows change, as in load()
    let list = ST.with_borrow_mut(|st| {
        if st.grouped_icons { st.list = st.main_list; st.grouped_icons = false; st.hidden = std::array::from_fn(|_| Vec::new()); }
        st.rows = vec![]; st.list
    });
    list_view(list, false);
    unsafe { ui::measure_columns(list, false) };
    put(list, LVM_DELETEALLITEMS, 0, 0);
    put(list, LVM_SETITEMCOUNT, 0, 0);
    let hw = h as isize;
    std::thread::spawn(move || {
        let mut batch = SearchBatch { era, rows: vec![], done: false, cut: false, flipped: false, indexed: false, more: String::new(), query: query.clone() };
        if mode.is_none() {
            // the indexed drives first, as before, but on this worker instead of the UI thread
            for d in 'A'..='Z' {
                if cancel.load(Relaxed) { break; }
                let Some(reply) = ask(d, &query) else { continue };
                batch.indexed = true;
                for line in reply.lines() {
                    if let Some(rest) = line.strip_prefix("... ") {
                        batch.more = format!(", {rest}");
                        continue;
                    }
                    let m = fs::metadata(line).ok();
                    batch.rows.push(row(line.to_string(), m.as_ref()));
                    if batch.rows.len() >= 100 {
                        post_batch(hw, SearchBatch { rows: std::mem::take(&mut batch.rows), ..SearchBatch { era, rows: vec![], done: false, cut: false, flipped: false, indexed: true, more: String::new(), query: query.clone() } });
                    }
                }
            }
        }
        if !batch.indexed && !cancel.load(Relaxed) {
            walk_search(hw, &dir, &query, mode.unwrap_or(fase6::SearchMode::Name), era, &cancel, &mut batch);
        }
        batch.done = true;
        batch.cut = batch.cut || cancel.load(Relaxed);
        post_batch(hw, batch);
    });
}

/// Breadth-first walk of `dir` for the local search: name and/or content hits, streamed in
/// batches of 50. Caps keep a search from C:\ honest instead of endless: at most MAX_HITS
/// rows and MAX_SCANNED entries, then `cut` says it stopped early. Junctions are not followed.
fn walk_search(hw: isize, dir: &Path, q: &str, mode: fase6::SearchMode, era: u64, cancel: &AtomicBool, batch: &mut SearchBatch) {
    const MAX_HITS: usize = 1000;
    const MAX_SCANNED: usize = 300_000;
    let q_lower = q.to_lowercase();
    let alt = flip_layout(&q_lower);
    let mut other: Vec<Row> = vec![]; // hits for the other keyboard layout, used only when q itself finds nothing
    let mut hits = 0usize;
    let mut scanned = 0usize;
    let mut queue = std::collections::VecDeque::from([dir.to_path_buf()]);
    'walk: while let Some(d) = queue.pop_front() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            if cancel.load(Relaxed) {
                batch.cut = true;
                break 'walk;
            }
            scanned += 1;
            if scanned > MAX_SCANNED || hits >= MAX_HITS {
                batch.cut = true;
                break 'walk;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() && !ft.is_symlink() {
                queue.push_back(path.clone()); // no junction loops
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let mut hit = mode != fase6::SearchMode::Content && fase6::name_matches(&name, &q_lower, "");
            if !hit && mode != fase6::SearchMode::Name && ft.is_file() {
                let ext = path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let size = e.metadata().map_or(0, |m| m.len());
                if fase6::content_worth(&ext, size) {
                    if let Ok(bytes) = fs::read(&path) {
                        hit = fase6::content_matches(&bytes, q);
                    }
                }
            }
            if hit {
                hits += 1;
                batch.rows.push(row(path.to_string_lossy().into_owned(), e.metadata().ok().as_ref()));
                if batch.rows.len() >= 50 {
                    post_batch(hw, SearchBatch { era, rows: std::mem::take(&mut batch.rows), done: false, cut: false, flipped: false, indexed: false, more: String::new(), query: q.to_string() });
                }
            } else if mode != fase6::SearchMode::Content && alt != q_lower && other.len() < MAX_HITS && fase6::name_matches(&name, &alt, "") {
                other.push(row(path.to_string_lossy().into_owned(), e.metadata().ok().as_ref()));
            }
        }
    }
    if hits == 0 && !other.is_empty() && !cancel.load(Relaxed) {
        batch.flipped = true;
        batch.rows = other;
    }
}

/// Synchronous local name search, for tests: the same walk the worker runs.
#[cfg(test)]
pub(super) fn local_search(dir: &Path, q: &str) -> (Vec<Row>, bool, bool) {
    let cancel = AtomicBool::new(false);
    let mut batch = SearchBatch { era: 0, rows: vec![], done: false, cut: false, flipped: false, indexed: false, more: String::new(), query: q.to_string() };
    walk_search(0, dir, q, fase6::SearchMode::Name, 0, &cancel, &mut batch);
    (batch.rows, batch.cut, batch.flipped)
}

/// The window title for a search state: running with the hits so far, or the final count.
pub(super) fn search_title(query: &str, n: usize, done: bool, indexed: bool, cut: bool, flipped: bool, more: &str) -> String {
    if !done {
        return tf!("поиск: {} — совпадений: {}…", "search: {} — {} hits so far…", ja: "検索: {} — 現在 {} 件…", pt: "pesquisa: {} — {} resultados até agora…", zh: "搜索：{} — 已找到 {} 个…", es: "búsqueda: {} — {} resultados…", de: "Suche: {} — bisher {} Treffer…", fr: "recherche : {} — {} résultats…", tr: "arama: {} — şimdiye kadar {} sonuç…", tw: "搜尋：{} — 已找到 {} 個…", query, n);
    }
    let mut tail = more.to_string();
    if flipped {
        tail += &tf!(" для «{}»", " for \u{201C}{}\u{201D}", ja: "「{}」として", pt: " para \u{201C}{}\u{201D}", zh: "（按「{}」）", es: " para «{}»", de: " für „{}“", fr: " pour « {} »", tr: " “{}” için", tw: "（按「{}」）", flip_layout(query));
    }
    if cut {
        tail += t!(", остановлено: уточните запрос", ", stopped early: narrow the search", ja: "、中断: 検索範囲を狭めてください", pt: ", interrompido: refine a pesquisa", zh: "，已提前停止：请缩小搜索范围", es: ", se detuvo antes: afina la búsqueda", de: ", vorzeitig beendet: Suche eingrenzen", fr: ", arrêtée prématurément : affinez la recherche", tr: ", erken durduruldu: aramayı daralt", tw: "，已提前停止：請縮小搜尋範圍");
    }
    let where_ = if indexed { "" } else { t!(" в этой папке", " in this folder", ja: "（このフォルダー内）", pt: " nesta pasta", zh: "（仅此文件夹）", es: " en esta carpeta", de: " in diesem Ordner", fr: " dans ce dossier", tr: " bu klasörde", tw: "（僅此資料夾）") };
    if n == 0 {
        tf!("поиск: {} - ничего не найдено{}{}", "search: {} - nothing{}{}", ja: "検索: {} - 見つかりません{}{}", pt: "pesquisa: {} - nada encontrado{}{}", zh: "搜索：{} - 无结果{}{}", es: "búsqueda: {} - nada{}{}", de: "Suche: {} - nichts gefunden{}{}", fr: "recherche : {} — aucun résultat{}{}", tr: "arama: {} - sonuç yok{}{}", tw: "搜尋：{} - 無結果{}{}", query, where_, tail)
    } else {
        tf!("поиск: {} - совпадений: {}{}{}", "search: {} - {} hits{}{}", ja: "検索: {} - {} 件{}{}", pt: "pesquisa: {} - {} resultados{}{}", zh: "搜索：{} - {} 个结果{}{}", es: "búsqueda: {} - {} resultados{}{}", de: "Suche: {} - {} Treffer{}{}", fr: "recherche : {} — {} résultats{}{}", tr: "arama: {} - {} sonuç{}{}", tw: "搜尋：{} - {} 個結果{}{}", query, n, where_, tail)
    }
}

/// A batch landed: append its hits and retitle. Stale batches (a newer search, a navigation)
/// are dropped by generation.
pub(super) fn search_batch(h: HWND, batch: SearchBatch) {
    if batch.era != SEARCH_GEN.load(Relaxed) {
        return;
    }
    let (list, n) = ST.with_borrow_mut(|st| {
        st.rows.extend(batch.rows);
        (st.list, st.rows.len())
    });
    put(list, LVM_SETITEMCOUNT, n, 2); // LVSICF_NOSCROLL: the hits grow under the reader, not over them
    if batch.done {
        SEARCH_RUNNING.store(false, Relaxed);
    }
    let title = search_title(&batch.query, n, batch.done, batch.indexed, batch.cut, batch.flipped, &batch.more);
    unsafe { SetWindowTextW(h, w(&title).as_ptr()) };
    unsafe { ui::status_dirty(h) };
}

/// The same keys typed in the other layout (QWERTY <-> ЙЦУКЕН): "сфкпщ" -> "cargo", "ljrevtyns" -> "документы".
pub(super) fn flip_layout(q: &str) -> String {
    let en: Vec<char> = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOP{}ASDFGHJKL:\"ZXCVBNM<>~".chars().collect();
    let ru: Vec<char> = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭЯЧСМИТЬБЮЁ".chars().collect();
    q.chars().map(|c| en.iter().position(|&x| x == c).map(|i| ru[i]).or_else(|| ru.iter().position(|&x| x == c).map(|i| en[i])).unwrap_or(c)).collect()
}

/// Drops all thumbnails and invalidates in-flight ones; call whenever the rows are replaced.
pub(super) fn reset_thumbs() {
    GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (himl, ghiml) = ST.with_borrow(|st| (st.himl, st.ghiml));
    unsafe {
        ImageList_Remove(himl as _, -1);
        if ghiml != 0 { ImageList_Remove(ghiml as _, -1); }
    }
    THUMB_ICONS.with_borrow_mut(|m| m.clear());
    forget_custom_thumb_idx();
}

/// Wide `\\?\\` path for the file APIs (local drives): deep subfolders pass the MAX_PATH limit. Forward slashes
/// become backslashes.
fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut out = Vec::new();
    if matches!(p.components().next(), Some(std::path::Component::Prefix(k)) if matches!(k.kind(), std::path::Prefix::Disk(_))) {
        out.extend(r"\\?\".encode_utf16());
    }
    out.extend(p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }));
    out
}

/// A folder a walk can enter: it exists and is not a reparse point (a junction, a cloud placeholder, a symlink).
fn walkable(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT == 0)
}

/// What reading one directory gave: the bytes of its own files and the wide paths of its subfolders.
enum Listed { Ok(u64, Vec<Vec<u16>>), Unreadable, Cancelled }

/// Reads one directory (`dir`: wide path, no trailing separator). `budget` lets a walker yield to the other threads
/// every 32 directories. `FIND_FIRST_EX_LARGE_FETCH` asks for a big read buffer: far fewer system calls on folders
/// with many entries. None of the subfolders is a reparse point: those are skipped.
fn scan_dir(dir: &[u16], budget: &mut usize, stale: &impl Fn() -> bool) -> Listed {
    use windows_sys::Win32::{Foundation::{HANDLE, INVALID_HANDLE_VALUE}, Storage::FileSystem::*};
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) { unsafe { FindClose(self.0) }; }
    }
    const SEP: u16 = b'\\' as u16;
    const DOT: u16 = b'.' as u16;
    if *budget == 0 {
        std::thread::yield_now();
        *budget = 32;
    }
    *budget -= 1;
    if stale() { return Listed::Cancelled; }
    let mut pattern = Vec::with_capacity(dir.len() + 3);
    pattern.extend_from_slice(dir);
    pattern.extend([SEP, b'*' as u16, 0]);
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let h = unsafe { FindFirstFileExW(pattern.as_ptr(), FindExInfoBasic, &mut data as *mut _ as _, FindExSearchNameMatch, std::ptr::null(), FIND_FIRST_EX_LARGE_FETCH) };
    if h == INVALID_HANDLE_VALUE { return if stale() { Listed::Cancelled } else { Listed::Unreadable }; }
    let search = Search(h); // drop the search handle even on cancellation
    let (mut bytes, mut subs) = (0u64, Vec::new());
    loop {
        if stale() { return Listed::Cancelled; }
        let a = data.dwFileAttributes;
        if a & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            if a & FILE_ATTRIBUTE_DIRECTORY == 0 {
                bytes = bytes.saturating_add((u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow));
            } else if let Some(name) = data.cFileName.split(|&c| c == 0).next() {
                if name != [DOT] && name != [DOT, DOT] {
                    let mut child = Vec::with_capacity(dir.len() + 1 + name.len());
                    child.extend_from_slice(dir);
                    child.push(SEP);
                    child.extend_from_slice(name);
                    subs.push(child);
                }
            }
        }
        if unsafe { FindNextFileW(search.0, &mut data) } == 0 { break; }
    }
    Listed::Ok(bytes, subs)
}

/// One folder row being counted: bytes found so far and how many walkers are still busy with a part of it.
struct Agg { era: u32, hw: usize, name: String, total: AtomicU64, remaining: AtomicUsize }

/// The jobs of the folder-size walkers: one folder row to start, or a bundle of directories a busy walker handed over.
enum Job { Root { era: u32, hw: usize, dir: Arc<PathBuf>, name: String }, Chunk { agg: Arc<Agg>, dirs: Vec<Vec<u16>> } }

/// A walker with this many directories in hand hands half of them to a free walker: one huge folder (Windows, WinSxS,
/// Program Files) is shared by all four, while a small folder finishes in one go.
const SPILL: usize = 24;

/// Folder sizes found this session, by folder path: (the folder's write time ticks when it was walked, its bytes).
/// A tab or folder opened again shows the size at once; a folder whose write time moved is walked again.
static SIZES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, u64)>>> = std::sync::OnceLock::new();

fn sizes() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, u64)>> {
    SIZES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Fills in the folder sizes found earlier this session for the folder rows of `dir` (before they are sorted).
pub(super) fn fill_known_sizes(dir: &Path, rows: &mut [Row]) {
    let Ok(sizes) = sizes().lock() else { return };
    if sizes.is_empty() { return; }
    for r in rows.iter_mut().filter(|r| r.dir && !r.hdr && r.size == SIZE_UNKNOWN) {
        if let Some(&(then, bytes)) = sizes.get(&dir.join(&r.name)) {
            if then == r.time { r.size = bytes; }
        }
    }
}

/// Remembers a folder size that arrived from a walker, with the write time ticks the row was read with.
pub(super) fn remember_size(path: &Path, time: u64, bytes: u64) {
    if time == 0 { return; } // no time on the row: nothing to check a later listing against
    if let Ok(mut sizes) = sizes().lock() { sizes.insert(path.to_path_buf(), (time, bytes)); }
}

/// Fills the Size column of the folders in `dir` in the background with four walkers; a new listing stops them.
/// Shortcut: walks with FindFirstFileEx (no MFT, no cache); a spinning HDD is skipped so navigating folders does
/// not saturate mechanical disks with recursive seeks. Drive roots (C:\, D:\) are walked like any other folder.
pub(super) fn folder_sizes(h: HWND, dir: PathBuf, names: Vec<String>) {
    if desk() || names.is_empty() || this_pc(&dir) || sh::is_portable(&dir)
        || dir.to_string_lossy().starts_with(r"\\") { return; }
    type Tx = std::sync::mpsc::Sender<Job>;
    static DIRSIZE_TX: std::sync::OnceLock<Tx> = std::sync::OnceLock::new();
    let tx = DIRSIZE_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let rx = Arc::new(std::sync::Mutex::new(rx)); // the walkers take jobs from the one queue
        for _ in 0..4 {
            let (rx, tx) = (rx.clone(), tx.clone());
            std::thread::spawn(move || {
                use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
                loop {
                    let next = match rx.lock() { Ok(g) => g.recv(), Err(_) => break };
                    let Ok(job) = next else { break };
                    let mut budget = 32;
                    match job {
                        Job::Root { era, hw, dir, name } => {
                            if GEN.load(Relaxed) != era { continue; }
                            // Probing the volume can block. Keep it off the UI thread.
                            if jobs::seek_penalty(&dir) { continue; }
                            let folder = dir.join(&name);
                            if !walkable(&folder) { continue; } // gone, or a junction / cloud placeholder: no size
                            // the folder's own files, then its subfolders go to `walk`
                            let (bytes, subs) = match scan_dir(&wide_path(&folder), &mut budget, &|| GEN.load(Relaxed) != era) {
                                Listed::Ok(bytes, subs) => (bytes, subs),
                                _ => continue, // the folder itself cannot be opened, or the listing changed: no size
                            };
                            let agg = Arc::new(Agg { era, hw, name, total: AtomicU64::new(bytes), remaining: AtomicUsize::new(1) });
                            walk(&tx, &agg, subs, &mut budget);
                        }
                        Job::Chunk { agg, dirs } => {
                            if GEN.load(Relaxed) != agg.era { continue; } // a new listing: this part is dropped
                            walk(&tx, &agg, dirs, &mut budget);
                        }
                    }
                }
            });
        }
        tx
    });
    let dir = Arc::new(dir);
    let era = GEN.load(Relaxed);
    for name in names { let _ = tx.send(Job::Root { era, hw: h as usize, dir: dir.clone(), name }); }
}

/// Walks the directories in `dirs` depth-first: adds their file bytes to `agg` and puts each subfolder on the stack.
/// With a full stack half of it goes to the shared queue as a `Chunk` for another walker. Out of work, the walker
/// reports to `finish`; a changed listing drops the walk without a report.
fn walk(tx: &std::sync::mpsc::Sender<Job>, agg: &Arc<Agg>, mut dirs: Vec<Vec<u16>>, budget: &mut usize) {
    let stale = || GEN.load(Relaxed) != agg.era;
    let mut bytes = 0u64;
    while let Some(dir) = dirs.pop() {
        match scan_dir(&dir, budget, &stale) {
            Listed::Cancelled => return,
            Listed::Unreadable => {} // an unreadable subfolder adds nothing
            Listed::Ok(n, subs) => {
                bytes = bytes.saturating_add(n);
                dirs.extend(subs);
                if dirs.len() >= SPILL {
                    let chunk: Vec<Vec<u16>> = dirs.drain(dirs.len() / 2..).collect();
                    agg.remaining.fetch_add(1, Relaxed);
                    if tx.send(Job::Chunk { agg: agg.clone(), dirs: chunk }).is_err() { agg.remaining.fetch_sub(1, Relaxed); }
                }
            }
        }
    }
    if stale() { return; }
    agg.total.fetch_add(bytes, Relaxed);
    finish(agg);
}

/// A walker is done with a part of `agg`'s folder: the last one posts the total (unless the listing changed).
fn finish(agg: &Agg) {
    if agg.remaining.fetch_sub(1, AcqRel) == 1 && GEN.load(Relaxed) == agg.era {
        post_size(agg.era, agg.hw, &agg.name, agg.total.load(Acquire));
    }
}

/// Hands a folder size to the UI thread (`WM_DIRSIZE`); the window frees the box. If the window is gone, free it here.
fn post_size(era: u32, hw: usize, name: &str, bytes: u64) {
    let reply = Box::into_raw(Box::new((era, name.to_string(), bytes)));
    if unsafe { PostMessageW(hw as HWND, WM_DIRSIZE, reply as usize, 0) } == 0 {
        unsafe { drop(Box::from_raw(reply)) };
    }
}

#[test]
fn folder_sizes_walk_yields_between_directories_and_drops_cancelled_walks() {
    let root = env::temp_dir().join(format!("rx-totals-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let nested = root.join("音楽".repeat(100));
    fs::create_dir(&nested).unwrap();
    fs::write(root.join("a"), b"abc").unwrap();
    fs::write(nested.join("b"), b"de").unwrap();
    let mut budget = 1;
    let Listed::Ok(bytes, subs) = scan_dir(&wide_path(&root), &mut budget, &|| false) else { panic!("root not listed") };
    assert_eq!((bytes, subs.len(), budget), (3, 1, 0)); // the budget ran out on the first directory
    let Listed::Ok(bytes, subs) = scan_dir(&subs[0], &mut budget, &|| false) else { panic!("subfolder not listed") };
    assert_eq!((bytes, subs.len(), budget), (2, 0, 31)); // the walk yielded to the other threads, 31 directories left to go
    let calls = std::cell::Cell::new(0);
    let cancelled = scan_dir(&wide_path(&root), &mut budget, &|| calls.replace(calls.get() + 1) > 2);
    assert!(matches!(cancelled, Listed::Cancelled));
    assert!(matches!(scan_dir(&wide_path(&root.join("gone")), &mut budget, &|| false), Listed::Unreadable));
    fs::remove_file(nested.join("b")).unwrap();
    fs::remove_file(root.join("a")).unwrap();
    fs::remove_dir(nested).unwrap();
    fs::remove_dir(root).unwrap();
}

#[cfg(test)]
mod unc_tests {
    use super::{unc_root_server, unc_server, unc_share};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_share_to_connect_to_is_the_server_and_share_of_a_unc_path() {
        let share = |s: &str| unc_share(Path::new(s));
        assert_eq!(share(r"\\nas\media"), Some(PathBuf::from(r"\\nas\media")));
        assert_eq!(share(r"\\nas\media\films\2020"), Some(PathBuf::from(r"\\nas\media")), "a folder inside: the share is what is connected");
        assert_eq!(share(r"\\NAS\Media\"), Some(PathBuf::from(r"\\NAS\Media")));
        for other in [r"C:\Users", r"D:", r"\\?\C:\Users", r"\\.\COM1", r"\\nas", "", "media", r"/nas/media"] {
            assert_eq!(share(other), None, "{other}");
        }
    }

    #[test]
    fn a_bare_server_lists_its_shares_and_a_share_root_goes_up_to_the_server() {
        assert_eq!(unc_server(Path::new(r"\\nas")), Some("nas".into()));
        assert_eq!(unc_server(Path::new(r"\\192.168.31.248")), Some("192.168.31.248".into()));
        assert_eq!(unc_server(Path::new(r"\\nas\")), Some("nas".into()));
        for other in [r"\\nas\media", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", r"\\.\pipe\x", r"\\", "", r"/nas"] {
            assert_eq!(unc_server(Path::new(other)), None, "{other}");
        }
        assert_eq!(unc_root_server(Path::new(r"\\nas\media")), Some("nas".into()));
        assert_eq!(unc_root_server(Path::new(r"\\nas\media\")), Some("nas".into()));
        for other in [r"\\nas", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", ""] {
            assert_eq!(unc_root_server(Path::new(other)), None, "{other}");
        }
    }
}
