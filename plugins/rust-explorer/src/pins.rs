//! Rust Explorer's ordered Quick access list, independent of the Windows Shell's pins.
use std::{env, fs, io::{self, Write}, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr, sync::OnceLock};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};
use windows_sys::Win32::{Foundation::*, Globalization::{CSTR_EQUAL, CompareStringOrdinal}, System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject}, UI::WindowsAndMessaging::RegisterWindowMessageW};
use winrust_common::t;

const HEADER: &str = "# WinRust Quick access v1";

pub struct KnownFolder { pub path: PathBuf, pub label: &'static str, pub glyph: &'static str }

pub fn known_folders() -> Vec<KnownFolder> {
    [
        (&FOLDERID_Desktop, t!("Рабочий стол", "Desktop", ja: "デスクトップ", pt: "Área de Trabalho", zh: "桌面", es: "Escritorio", fr: "Bureau", tr: "Masaüstü", tw: "桌面", ko: "바탕 화면"), "\u{E7F4}"),
        (&FOLDERID_Downloads, t!("Загрузки", "Downloads", ja: "ダウンロード", pt: "Downloads", zh: "下载", es: "Descargas", fr: "Téléchargements", tr: "İndirilenler", tw: "下載", ko: "다운로드"), "\u{E896}"),
        (&FOLDERID_Documents, t!("Документы", "Documents", ja: "ドキュメント", pt: "Documentos", zh: "文档", es: "Documentos", de: "Dokumente", tr: "Belgeler", tw: "文件", ko: "문서"), "\u{E8A5}"),
        (&FOLDERID_Pictures, t!("Изображения", "Pictures", ja: "ピクチャ", pt: "Imagens", zh: "图片", es: "Imágenes", de: "Bilder", fr: "Images", tr: "Resimler", tw: "圖片", ko: "사진"), "\u{E91B}"),
        (&FOLDERID_Music, t!("Музыка", "Music", ja: "ミュージック", pt: "Música", zh: "音乐", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"), "\u{E8D6}"),
        (&FOLDERID_Videos, t!("Видео", "Videos", ja: "ビデオ", pt: "Vídeos", zh: "视频", fr: "Vidéos", tr: "Videolar", tw: "影片", ko: "동영상"), "\u{E714}"),
    ].into_iter().filter_map(|(id, label, glyph)| {
        let path = crate::sh::known_dir(id).and_then(|p| normalize(&p))?;
        path.is_dir().then_some(KnownFolder { path, label, glyph })
    }).collect()
}

fn file() -> io::Result<PathBuf> {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\rust-explorer-pins.txt"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA is not available"))
}

fn normalize(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.to_str()?.contains(['\r', '\n', '\0']) { return None; }
    // Normalize without resolving the target, which may be a disconnected share.
    Some(std::path::absolute(path).ok()?.components().collect())
}

/// Compare paths that have already been normalized at input.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let (a, b): (Vec<u16>, Vec<u16>) = (a.as_os_str().encode_wide().collect(), b.as_os_str().encode_wide().collect());
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == CSTR_EQUAL }
}

fn defaults(folders: &[KnownFolder]) -> Vec<PathBuf> {
    let mut paths = Vec::<PathBuf>::new();
    for folder in folders {
        if !paths.iter().any(|p| same_path(p, &folder.path)) { paths.push(folder.path.clone()); }
    }
    paths
}

fn decode(text: &str, folders: &[KnownFolder]) -> io::Result<Vec<PathBuf>> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().peekable();
    let explicit = lines.peek() == Some(&HEADER);
    let mut paths = if explicit {
        lines.next();
        Vec::new()
    } else if lines.peek().is_some_and(|line| line.starts_with("# WinRust Quick access")) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unsupported Quick access file version"));
    } else {
        defaults(folders)
    };
    for line in lines {
        let Some(path) = normalize(Path::new(if explicit { line } else { line.trim() })) else { continue };
        if !paths.iter().any(|p| same_path(p, &path)) { paths.push(path); }
    }
    Ok(paths)
}

fn read(file: &Path, folders: &[KnownFolder]) -> io::Result<Vec<PathBuf>> {
    match fs::read_to_string(file) {
        Ok(text) => decode(&text, folders),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(defaults(folders)),
        Err(e) => Err(e),
    }
}

pub fn load(folders: &[KnownFolder]) -> Vec<PathBuf> {
    file().and_then(|f| read(&f, folders)).unwrap_or_else(|_| defaults(folders))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action { Pin, Unpin }

impl Action {
    pub fn for_path(path: &Path, pins: &[PathBuf]) -> Option<Self> {
        let path = normalize(path)?;
        if pins.iter().any(|p| same_path(p, &path)) { Some(Self::Unpin) }
        else { path.is_dir().then_some(Self::Pin) }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pin => t!("Закрепить в быстром доступе", "Pin to Quick access", ja: "クイック アクセスにピン留め", pt: "Fixar no Acesso rápido", zh: "固定到快速访问", es: "Anclar a Acceso rápido", de: "An Schnellzugriff anheften", fr: "Épingler à l’accès rapide", tr: "Hızlı erişime sabitle", tw: "釘選到快速存取"),
            Self::Unpin => t!("Открепить от быстрого доступа", "Unpin from Quick access", ja: "クイック アクセスからピン留めを解除", pt: "Desafixar do Acesso rápido", zh: "从快速访问取消固定", es: "Desanclar de Acceso rápido", de: "Von Schnellzugriff lösen", fr: "Désépingler de l’accès rapide", tr: "Hızlı erişimden kaldır", tw: "從快速存取取消釘選"),
        }
    }
}

struct EditLock(HANDLE);

impl EditLock {
    fn acquire() -> io::Result<Self> {
        let name = crate::w(r"Local\WinRust.RustExplorer.QuickAccessEdit");
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() { return Err(io::Error::last_os_error()); }
        match unsafe { WaitForSingleObject(handle, 2_000) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            result => {
                let error = if result == WAIT_TIMEOUT { io::ErrorKind::TimedOut.into() } else { io::Error::last_os_error() };
                unsafe { CloseHandle(handle) };
                Err(error)
            }
        }
    }
}

impl Drop for EditLock {
    fn drop(&mut self) { unsafe { ReleaseMutex(self.0); CloseHandle(self.0); } }
}

pub fn edit(path: &Path, action: Action, folders: &[KnownFolder]) -> io::Result<()> {
    let path = normalize(path).ok_or(io::ErrorKind::InvalidInput)?;
    update(folders, |paths| match (action, paths.iter().position(|p| same_path(p, &path))) {
        (Action::Pin, None) => { paths.push(path); true }
        (Action::Unpin, Some(i)) => { paths.remove(i); true }
        _ => false, // another window has already made this edit
    })
}

/// Moves the pinned folder `path` to place `to` of the list without it (dragged in the left pane).
pub fn move_to(path: &Path, to: usize, folders: &[KnownFolder]) -> io::Result<()> {
    let path = normalize(path).ok_or(io::ErrorKind::InvalidInput)?;
    update(folders, |paths| match paths.iter().position(|p| same_path(p, &path)) {
        Some(from) => reorder(paths, from, to),
        None => false, // another window has unpinned it meanwhile
    })
}

/// `paths` with the entry at `from` moved to place `to` of the list without it; false when nothing moved.
fn reorder(paths: &mut Vec<PathBuf>, from: usize, to: usize) -> bool {
    if from >= paths.len() { return false; }
    let p = paths.remove(from);
    let to = to.min(paths.len());
    paths.insert(to, p);
    to != from
}

/// Where a pin dragged from place `from` lands when dropped at gap `gap` (0 = above the first pin, n = below the last):
/// its place in the list without it.
pub fn drop_place(from: usize, gap: usize) -> usize {
    if gap > from { gap - 1 } else { gap }
}

/// Reads the list, lets `change` edit it and writes it back when it says it changed.
fn update(folders: &[KnownFolder], change: impl FnOnce(&mut Vec<PathBuf>) -> bool) -> io::Result<()> {
    let file = file()?;
    // Two windows must not read the same old list and each overwrite the other's edit.
    let _guard = EditLock::acquire()?;
    let mut paths = read(&file, folders)?;
    if !change(&mut paths) { return Ok(()); }
    fs::create_dir_all(file.parent().expect("settings directory"))?;
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut out = fs::File::create(&temp)?;
        writeln!(out, "{HEADER}")?;
        for path in paths { writeln!(out, "{}", path.display())?; }
        drop(out);
        fs::rename(&temp, &file) // readers see either the complete old list or the complete new one
    })();
    if result.is_err() { let _ = fs::remove_file(temp); }
    result
}

// ---------- Frequent + Recent: the local navigation history under the pins ----------
//
// One text file next to folder-views.txt (`%APPDATA%\rust-explorer\quick-access-history.txt`), lines of
// `count<TAB>last-visit-unix-seconds<TAB>path`. Local drive folders only: a dead network share must
// never stall the pane, and the pane only shows folders that still exist. Turning the history off
// (a marker file, like the other explorer switches) stops recording and hides both sections;
// clearing deletes the file. Nothing leaves this machine.

const HISTORY_HEADER: &str = "# WinRust Quick access history v1";
const HISTORY_CAP: usize = 100; // entries kept in the file
const SECTION_CAP: usize = 5; // rows shown per section

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub path: PathBuf,
    pub count: u64,
    pub last: u64,
}

fn history_dir() -> PathBuf {
    env::var_os("APPDATA").map(|a| PathBuf::from(a).join("rust-explorer")).unwrap_or_default()
}

fn history_file() -> PathBuf { history_dir().join("quick-access-history.txt") }
fn history_off_marker() -> PathBuf { history_dir().join("quick-access-history-off") }

pub fn history_enabled() -> bool { !history_off_marker().exists() }

pub fn set_history_enabled(on: bool) {
    let marker = history_off_marker();
    if on {
        let _ = fs::remove_file(marker);
    } else {
        if let Some(d) = marker.parent() {
            let _ = fs::create_dir_all(d);
        }
        let _ = fs::write(marker, "1");
    }
}

pub fn clear_history() {
    let _ = fs::remove_file(history_file());
}

pub fn history_label() -> &'static str {
    t!("Частые и недавние папки", "Frequent and recent folders", ja: "よく使うフォルダーと最近のフォルダー", pt: "Pastas frequentes e recentes", zh: "常用和最近的文件夹", es: "Carpetas frecuentes y recientes", de: "Häufige und zuletzt verwendete Ordner", fr: "Dossiers fréquents et récents", tr: "Sık kullanılan ve son klasörler", tw: "常用與最近的資料夾")
}

pub fn clear_history_label() -> &'static str {
    t!("Очистить историю папок", "Clear folder history", ja: "フォルダー履歴をクリア", pt: "Limpar histórico de pastas", zh: "清除文件夹历史记录", es: "Borrar el historial de carpetas", de: "Ordnerverlauf löschen", fr: "Effacer l’historique des dossiers", tr: "Klasör geçmişini temizle", tw: "清除資料夾歷程記錄")
}

fn parse_history(text: &str) -> Vec<Visit> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut f = line.splitn(3, '\t');
            let count: u64 = f.next()?.parse().ok()?;
            let last: u64 = f.next()?.parse().ok()?;
            let path = plain(Path::new(f.next()?))?;
            (count > 0).then_some(Visit { path, count, last })
        })
        .collect()
}

fn encode_history(visits: &[Visit]) -> String {
    let mut out = String::from(HISTORY_HEADER);
    for v in visits {
        out.push_str(&format!("\n{}\t{}\t{}", v.count, v.last, v.path.display()));
    }
    out
}

/// One spelling for history paths: normalized, without the verbatim prefix `absolute` adds,
/// so a stored entry and a fresh visit to the same folder compare equal (case aside).
fn plain(path: &Path) -> Option<PathBuf> {
    let path = normalize(path)?;
    Some(match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) => PathBuf::from(rest),
        None => path,
    })
}

/// `text` with a visit to `path` at `now` recorded (counted, moved to newest, capped).
fn record_in(text: &str, path: &Path, now: u64) -> String {
    let Some(path) = plain(path) else { return text.to_string() };
    let mut visits = parse_history(text);
    match visits.iter_mut().find(|v| same_path(&v.path, &path)) {
        Some(v) => {
            v.count += 1;
            v.last = now;
        }
        None => visits.push(Visit { path, count: 1, last: now }),
    }
    visits.sort_by_key(|v| v.last);
    if visits.len() > HISTORY_CAP {
        visits.drain(..visits.len() - HISTORY_CAP);
    }
    encode_history(&visits)
}

/// The Frequent (visited at least twice, most first) and Recent (newest first) rows: never a pinned
/// or excluded folder, never a path `exists` says is gone, and Recent does not repeat Frequent.
fn sections(visits: &[Visit], exclude: &[PathBuf], exists: impl Fn(&Path) -> bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let usable: Vec<&Visit> = visits
        .iter()
        .filter(|v| !exclude.iter().any(|p| same_path(p, &v.path)) && exists(&v.path))
        .collect();
    let mut frequent: Vec<&Visit> = usable.iter().copied().filter(|v| v.count >= 2).collect();
    frequent.sort_by(|a, b| b.count.cmp(&a.count).then(b.last.cmp(&a.last)));
    frequent.truncate(SECTION_CAP);
    let mut recent: Vec<&Visit> = usable.iter().copied().filter(|v| !frequent.iter().any(|f| same_path(&f.path, &v.path))).collect();
    recent.sort_by(|a, b| b.last.cmp(&a.last));
    recent.truncate(SECTION_CAP);
    (
        frequent.into_iter().map(|v| v.path.clone()).collect(),
        recent.into_iter().map(|v| v.path.clone()).collect(),
    )
}

/// Records a navigation to `path` when the history is on. Local drive folders only (see above).
pub fn record_visit(path: &Path) {
    use std::path::{Component, Prefix};
    if cfg!(test) || !history_enabled() {
        return;
    }
    let local = matches!(
        path.components().next(),
        Some(Component::Prefix(pre)) if matches!(pre.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    );
    if !local || !path.is_dir() {
        return;
    }
    let Some(path) = plain(path) else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let file = history_file();
    if let Some(d) = file.parent() {
        let _ = fs::create_dir_all(d);
    }
    let _ = fs::write(&file, record_in(&fs::read_to_string(&file).unwrap_or_default(), &path, now));
}

/// The Frequent and Recent rows for the pane, minus `exclude` (pins, Home) and folders that are gone.
pub fn frequent_recent(exclude: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    if cfg!(test) || !history_enabled() {
        return (vec![], vec![]);
    }
    let visits = parse_history(&fs::read_to_string(history_file()).unwrap_or_default());
    sections(&visits, exclude, |p| p.is_dir())
}

pub fn changed_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(crate::w("WinRustQuickAccessChanged").as_ptr()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> [KnownFolder; 2] {
        [KnownFolder { path: r"C:\Users\ex\Desktop".into(), label: "Desktop", glyph: "" },
            KnownFolder { path: r"D:\My Pictures".into(), label: "Pictures", glyph: "" }]
    }

    #[test]
    fn legacy_pins_keep_defaults_and_skip_duplicate_spellings() {
        let paths = decode("d:/MY PICTURES/\r\nE:\\目录\r\nE:\\目录\\.\\\r\n", &folders()).unwrap();
        assert_eq!(paths, [PathBuf::from(r"C:\Users\ex\Desktop"), r"D:\My Pictures".into(), r"E:\目录".into()]);
    }

    #[test]
    fn an_explicit_list_preserves_order_and_can_remove_all_defaults() {
        let paths = decode(&format!("\u{feff}{HEADER}\r\n\\\\server\\share\\文件夹\r\nD:\\My Pictures\r\n"), &folders()).unwrap();
        assert_eq!(paths, [PathBuf::from(r"\\server\share\文件夹"), r"D:\My Pictures".into()]);
        assert!(decode(&format!("{HEADER}\n"), &folders()).unwrap().is_empty());
        assert!(decode("# WinRust Quick access v2\n", &folders()).is_err());
    }


    #[test]
    fn history_records_counts_and_caps() {
        let mut text = record_in("", Path::new(r"C:\Docs"), 100);
        text = record_in(&text, Path::new(r"C:\Pics"), 200);
        text = record_in(&text, Path::new(r"c:\docs\"), 300); // same folder, other spelling
        let visits = parse_history(&text);
        assert_eq!(visits.len(), 2);
        let docs = visits.iter().find(|v| v.path == Path::new(r"C:\Docs")).unwrap();
        assert_eq!((docs.count, docs.last), (2, 300));
        assert!(parse_history("junk\n0\t1\tC:\\x\n2\tbad\tC:\\y").is_empty(), "bad lines are skipped");
        let mut many = String::new();
        for i in 0..150u64 {
            many = record_in(&many, &PathBuf::from(format!(r"C:\f{i}")), i);
        }
        let visits = parse_history(&many);
        assert_eq!(visits.len(), HISTORY_CAP);
        assert_eq!(visits.first().unwrap().path, PathBuf::from(r"C:\f50"), "the oldest fall off");
    }

    #[test]
    fn frequent_and_recent_exclude_pins_gone_and_each_other() {
        let v = |p: &str, count: u64, last: u64| Visit { path: p.into(), count, last };
        let visits = vec![
            v(r"C:\pinned", 9, 900),
            v(r"C:\gone", 8, 800),
            v(r"C:\often", 5, 100),
            v(r"C:\often2", 5, 200),
            v(r"C:\new", 1, 950),
            v(r"C:\newer", 1, 960),
            v(r"C:\twice", 2, 50),
        ];
        let (frequent, recent) = sections(&visits, &[PathBuf::from(r"C:\pinned")], |p| p != Path::new(r"C:\gone"));
        assert_eq!(frequent, [PathBuf::from(r"C:\often2"), r"C:\often".into(), r"C:\twice".into()]);
        assert_eq!(recent, [PathBuf::from(r"C:\newer"), r"C:\new".into()]);
    }

    #[test]
    fn a_dragged_pin_lands_in_the_gap_it_was_dropped_in() {
        let list = || -> Vec<PathBuf> { ["a", "b", "c", "d"].map(PathBuf::from).into() };
        let dropped = |from: usize, gap: usize| {
            let mut v = list();
            let moved = reorder(&mut v, from, drop_place(from, gap));
            (v.iter().map(|p| p.to_string_lossy().into_owned()).collect::<String>(), moved)
        };
        assert_eq!(dropped(0, 4), ("bcda".into(), true)); // the first one below the last
        assert_eq!(dropped(3, 0), ("dabc".into(), true)); // the last one above the first
        assert_eq!(dropped(1, 3), ("acbd".into(), true)); // down past one
        assert_eq!(dropped(2, 1), ("acbd".into(), true)); // up past one
        assert_eq!(dropped(1, 1), ("abcd".into(), false)); // the gap above itself
        assert_eq!(dropped(1, 2), ("abcd".into(), false)); // the gap below itself
        let mut v = list();
        assert!(!reorder(&mut v, 9, 0)); // gone meanwhile
        assert!(reorder(&mut v, 0, 99) && v.last() == Some(&PathBuf::from("a"))); // past the end: last
    }
}
