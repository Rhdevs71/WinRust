//! TeleDrive as a drive location in the explorer (mockup layar C): a tab next to the folder
//! tabs, the address pill on top, and this view in the file list area while the tab is
//! active. It is a sibling of the file lists, never their child: a list view paints its
//! whole client area (background erase, themed column lines) without clipping to a child
//! window, so as its child this view was wiped to a blank box with the column lines
//! showing through on the next click, focus change or tab switch. While TeleDrive is up
//! the lists under it are hidden and disabled outright, and this view repaints in full,
//! controls included, on every click, focus change and tab switch. Toolbar, file table
//! (original size, how it is stored in Telegram, status or
//! progress), and a side panel with auto backup folders, transfers and the account. The
//! sign-in form only shows while not connected; once signed in it never blocks the files.
//!
//! Safety rules kept from the panel this replaces: off by default, the separate `rs-cloud`
//! helper only runs while TeleDrive is enabled (and, for auto backup, signed in), sign-in
//! details are stored by `rs_cloud::creds` for this Windows user only and never shown back,
//! and the phone/code/password typed here go to the helper once and are cleared at once.
//! Auto backup watches/schedules the folders the user picked and uploads what changed; it
//! runs while the explorer is open, enabled and signed in, and never deletes the copy.
//! Icons are drawn vectors in the explorer style, never emoji or glyph-font pictures.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::ui::{pal, sc, ui_face};
use rs_cloud::backup::{self, Folder, Mode};
use rs_cloud::ipc::{Request, Response};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Sender};
use windows_sys::Win32::Graphics::Gdi::{CreatePen, CreateSolidBrush, DeleteObject, Ellipse, FillRect, LineTo, MoveToEx, Polygon, PS_SOLID, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const WM_HELPER: u32 = WM_APP + 41; // worker -> view: lp = Box<(generation, Kind, Response)>
const WM_BACKUP_FOUND: u32 = WM_APP + 42; // scan worker -> view: lp = Box<Vec<Found>>
const WM_BACKUP_CHANGED: u32 = WM_APP + 43; // folder watcher -> view: something changed
/// Pid of the one rs-cloud helper that may exist. A second helper on the same stored
/// session would fight the first over one sign-in, so spawning waits for the previous
/// helper to actually exit (see `pending_spawn`), never runs two at once.
static HELPER_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const TIMER: usize = 41;
const ID_ENABLE: usize = 101;
const ID_ENABLE2: usize = 124; // the same switch inside the sign-in form (narrow windows)
const ID_API_ID: usize = 102;
const ID_API_HASH: usize = 103;
const ID_SAVE: usize = 104;
const ID_DELETE: usize = 105;
const ID_STATUS: usize = 106;
const ID_PHONE: usize = 107;
const ID_SEND_CODE: usize = 108;
const ID_CODE: usize = 109;
const ID_SIGN_IN: usize = 110;
const ID_PASSWORD: usize = 111;
const ID_SIGN_OUT: usize = 112;
const ID_ENTRIES: usize = 113;
const ID_VIEW_ALL: usize = 114;
const ID_REFRESH: usize = 115;
const ID_UPLOAD: usize = 116;
const ID_DOWNLOAD: usize = 117;
const ID_TRASH: usize = 118;
const ID_PURGE: usize = 119;
const ID_JOBS: usize = 120;
const ID_JOB_PAUSE: usize = 121;
const ID_JOB_RESUME: usize = 122;
const ID_JOB_CANCEL: usize = 123;
const ID_VIEW_TRASH: usize = 125;
const ID_BACKUP_LIST: usize = 126;
const ID_BACKUP_ADD: usize = 127;
const ID_BACKUP_REMOVE: usize = 128;
const ID_BACKUP_TOGGLE: usize = 129;
const ID_BACKUP_MODE: usize = 130;
const ID_BACKUP_TIME: usize = 131;
const ID_BACKUP_NOW: usize = 132;
const ID_ACCOUNT: usize = 133;
const ID_PANEL: usize = 134; // toolbar: show / hide the auto backup side panel (a drawer when narrow)
const ID_MORE: usize = 135; // toolbar overflow menu: actions that did not fit, plus the TeleDrive places
const ID_PANEL_CLOSE: usize = 136; // closes the narrow drawer
const ID_VIEW_BACKUP: usize = 137; // menu only: the auto backup place
const ID_VIEW_ACCOUNT: usize = 138; // menu only: the account place
const ID_PANEL_BG: usize = 139; // drawer background: covers the table between panel controls
const ID_BACKUP_HINT: usize = 140; // empty-state note over the backup folder list
const ID_BACKUP_STATUS: usize = 141; // one status line under the backup controls
const ES_PASSWORD: u32 = 0x0020;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;
const LB_ITEMFROMPOINT: u32 = 0x01A9;
const LBN_DBLCLK: usize = 2;
const BS_OWNERDRAW: u32 = 0x000B;
const SS_OWNERDRAW: u32 = 0x000D;
const LBS_OWNERDRAWFIXED: u32 = 0x0010;
const LBS_HASSTRINGS: u32 = 0x0040;
const WM_DRAWITEM: u32 = 0x002B;
const WM_CTLCOLORBTN: u32 = 0x0135;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;
const ODS_FOCUS: u32 = 0x0010;
const CHUNK: u64 = 512 * 1024 * 1024; // one stored piece; a file of any size is more pieces

/// The TeleDrive locations as tab addresses: all files, trash, and the auto backup and
/// account places from the sidebar (the same file table, with the side panel open).
pub(super) fn is_cloud(p: &Path) -> bool {
    let s = p.as_os_str();
    s == ui::CLOUD || s == ui::CLOUD_TRASH || s == ui::CLOUD_BACKUP || s == ui::CLOUD_ACCOUNT
}
pub(super) fn is_trash(p: &Path) -> bool {
    p.as_os_str() == ui::CLOUD_TRASH
}
pub(super) fn is_panel_place(p: &Path) -> bool {
    p.as_os_str() == ui::CLOUD_BACKUP || p.as_os_str() == ui::CLOUD_ACCOUNT
}

/// Which request a response belongs to, so the view knows how to read it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Status,
    Auth,
    List,
    Transfer,
    BackupUpload,
    JobCtl,
    Jobs,
    Other,
}

fn kind_of(req: &Request, backup: bool) -> Kind {
    match req {
        Request::Status => Kind::Status,
        Request::AuthBegin { .. } | Request::AuthCode { .. } | Request::AuthPassword { .. } | Request::SignOut => Kind::Auth,
        Request::List { .. } => Kind::List,
        Request::Upload { .. } if backup => Kind::BackupUpload,
        Request::Upload { .. } | Request::Download { .. } | Request::Trash { .. } | Request::Restore { .. } | Request::Purge { .. } => Kind::Transfer,
        Request::JobPause { .. } | Request::JobResume { .. } | Request::JobCancel { .. } => Kind::JobCtl,
        Request::Jobs => Kind::Jobs,
        _ => Kind::Other,
    }
}

#[derive(Clone)]
struct EntryRow {
    id: u64,
    name: String,
    size: u64,
    modified: i64,
    trashed: bool,
    chunks: u64,
}

#[derive(Clone)]
struct JobRow {
    id: u64,
    upload: bool,
    state: String,
    done: u64,
    total: u64,
    name: String,
    error: String,
}

impl JobRow {
    fn running(&self) -> bool {
        matches!(self.state.as_str(), "queued" | "active" | "paused")
    }
    fn pct(&self) -> u64 {
        if self.total == 0 { 100 } else { (self.done * 100 / self.total).min(100) }
    }
}

/// A job name as one field of the island activity line: no separators, no newlines, bounded.
fn island_name(name: &str) -> String {
    name.chars().map(|c| if matches!(c, '|' | '\r' | '\n') { ' ' } else { c }).take(160).collect::<String>().trim().to_string()
}

/// What the topbar's Dynamic Island shows of TeleDrive, a line per activity, each
/// `kind|title|pct|until_unix_ms`: the top transfer the user started (the first active job that is
/// not a backup copy, else the first running one), and the auto backup while it copies — its top
/// job's percent, or an empty percent while its files are still only waiting to go. A backup copy
/// is never also the transfer: `backup_ids` are its job ids, `backup_waiting` its files not yet
/// jobs, `backup_name` the first of those. Nothing running or waiting is the empty text.
fn island_activity_lines(jobs: &[JobRow], backup_ids: &[u64], backup_waiting: usize, backup_name: &str, until_unix_ms: u64) -> String {
    let mut lines: Vec<String> = Vec::new();
    let transfer = jobs.iter().filter(|j| !backup_ids.contains(&j.id)).find(|j| j.state == "active")
        .or_else(|| jobs.iter().filter(|j| !backup_ids.contains(&j.id)).find(|j| j.running()));
    if let Some(job) = transfer {
        lines.push(format!("{}|{}|{}|{until_unix_ms}", if job.upload { "upload" } else { "download" }, island_name(&job.name), job.pct()));
    }
    let backup_jobs: Vec<&JobRow> = jobs.iter().filter(|j| backup_ids.contains(&j.id) && j.running()).collect();
    let top = backup_jobs.iter().find(|j| j.state == "active").or_else(|| backup_jobs.first());
    if top.is_some() || backup_waiting > 0 {
        let (name, pct, queued) = match top {
            Some(job) => (job.name.as_str(), job.pct().to_string(), backup_waiting + backup_jobs.len() - 1),
            None => (backup_name, String::new(), backup_waiting - 1),
        };
        let mut title = auto_backup_text().to_string();
        if !name.is_empty() {
            title += &format!(" \u{00B7} {name}");
        }
        if queued > 0 {
            title += &format!(" \u{00B7} {}", tf!("в очереди: {}", "{} in queue", ja: "キューに {}", pt: "{} na fila", zh: "队列中 {} 个", cs: "{} ve frontě", es: "{} en cola", de: "{} in der Warteschlange", fr: "{} en file", tr: "kuyrukta {}", tw: "佇列中 {} 個", ko: "대기 중 {}개", queued));
        }
        lines.push(format!("backup|{}|{pct}|{until_unix_ms}", island_name(&title)));
    }
    lines.join("\n")
}

/// Publishes the top transfer and the auto backup for the Dynamic Island
/// (`%APPDATA%\WinRust\island-activity.txt`, the topbar reads it at most once a second). Jobs are
/// polled every second while signed in, so the file is written only when an activity itself changed
/// (kind, name or percent) — plus a renewal shortly before its 15 s deadline, so a paused job does
/// not expire off the island.
fn publish_island_activity(jobs: &[JobRow]) {
    static LAST: std::sync::Mutex<Option<(String, u64)>> = std::sync::Mutex::new(None); // (signature without the deadlines, deadline)
    let now = now_millis();
    let (ids, waiting, name) = PANEL.with_borrow(|p| match p {
        Some(p) => (
            p.backup_jobs.iter().map(|(id, _)| *id).collect::<Vec<u64>>(),
            p.backup_queue.len() + p.backup_sent.len(),
            p.backup_sent.front().or_else(|| p.backup_queue.front()).map_or_else(String::new, |f| f.name.clone()),
        ),
        None => (Vec::new(), 0, String::new()),
    });
    let line = island_activity_lines(jobs, &ids, waiting, &name, now + 15_000);
    let sig = line.lines().map(|l| l.rsplit_once('|').map_or(l, |(s, _)| s)).collect::<Vec<_>>().join("\n");
    {
        let mut last = LAST.lock().unwrap();
        if let Some((old_sig, until)) = last.as_ref() {
            if *old_sig == sig && (sig.is_empty() || now + 5_000 < *until) {
                return; // unchanged and nowhere near expiring: no write
            }
        }
        *last = Some((sig, now + 15_000));
    }
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join("WinRust");
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join("island-activity.txt"), line);
    }
}

/// One file a backup scan found changed, waiting for or in an upload.
#[derive(Clone)]
struct Found {
    folder: PathBuf,
    path: PathBuf,
    size: u64,
    modified: i64,
    name: String,
}

struct Panel {
    win: HWND,
    brush: isize,
    font: isize,
    font_small: isize,
    font_head: isize,
    helper: Option<Sender<(Request, bool)>>,
    in_flight: usize,
    auth: String,
    entries: Vec<EntryRow>,
    jobs: Vec<JobRow>,
    auto_listed: bool,
    /// Bumped on every helper start/stop; answers from an older helper are dropped.
    generation: u64,
    /// A helper start is waiting for the previous helper process to exit.
    pending_spawn: bool,
    /// Job ids already seen done, so the file list refreshes once per finished transfer.
    done_seen: Vec<u64>,
    folders: Vec<Folder>,
    state: backup::State,
    /// Changed files waiting to upload, and the ones sent (job id once known).
    backup_queue: VecDeque<Found>,
    backup_sent: VecDeque<Found>,
    backup_jobs: Vec<(u64, Found)>,
    /// Folder paths with a copy run in progress (for the last-run stamp).
    backup_runs: Vec<PathBuf>,
    /// Watcher thread handles to cancel, by folder path.
    watchers: Vec<(PathBuf, isize)>,
    /// When the next debounced scan of on-change folders is due (unix millis, 0 = none).
    scan_at: u64,
    ticks: u64,
    sig_entries: String,
    sig_jobs: String,
    sig_folders: String,
    /// Wide window: the side panel sits beside the table unless the user hid it.
    /// Narrow window: it is a drawer over the table, closed until asked for.
    side_shown: bool,
    drawer_open: bool,
    /// The explorer lists this view hid (and disabled) while it is up, so leaving the
    /// tab gives back exactly those, never a list the folder view keeps hidden itself.
    hid_main: bool,
    hid_glist: bool,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    static LIST_OLD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static BACKUP_LIST_OLD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
fn now_millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
fn signed_in() -> bool {
    PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.auth == "signed-in"))
}
fn backup_armed() -> bool {
    // The one gate for every backup action: switched on and signed in.
    rs_cloud::settings::load().enabled && signed_in()
}

fn fmt_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else if winrust_common::dot!() {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

/// Unix seconds -> YYYY-MM-DD (UTC), civil-from-days; no date crate for one label.
fn fmt_date(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    let days = unix.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn fmt_time(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    let secs = unix.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

// ---------- words the user reads: plain and professional, no machinery in them ----------

fn trash_text() -> &'static str {
    t!("В корзину", "Trash", ja: "ゴミ箱へ", pt: "Lixeira", zh: "移至回收站", cs: "Do koše", es: "Papelera", de: "Papierkorb", fr: "Corbeille", tr: "Çöp kutusu", tw: "移至回收筒", ko: "휴지통")
}
fn restore_text() -> &'static str {
    t!("Восстановить", "Restore", ja: "復元", pt: "Restaurar", zh: "恢复", cs: "Obnovit", es: "Restaurar", de: "Wiederherstellen", fr: "Restaurer", tr: "Geri yükle", tw: "還原", ko: "복원")
}
pub(super) fn all_files_text() -> &'static str {
    t!("Все файлы", "All files", ja: "すべてのファイル", pt: "Todos os arquivos", zh: "全部文件", cs: "Všechny soubory", es: "Todos los archivos", de: "Alle Dateien", fr: "Tous les fichiers", tr: "Tüm dosyalar", tw: "全部檔案", ko: "모든 파일")
}
pub(super) fn auto_backup_text() -> &'static str {
    t!("Автокопия папок", "Auto backup", ja: "自動バックアップ", pt: "Cópia automática", zh: "自动备份", cs: "Automatická záloha", es: "Copia automática", de: "Automatische Sicherung", fr: "Sauvegarde automatique", tr: "Otomatik yedek", tw: "自動備份", ko: "자동 백업")
}
pub(super) fn account_text() -> &'static str {
    t!("Аккаунт", "Account", ja: "アカウント", pt: "Conta", zh: "账户", cs: "Účet", es: "Cuenta", de: "Konto", fr: "Compte", tr: "Hesap", tw: "帳戶", ko: "계정")
}
fn transfers_text() -> &'static str {
    t!("Передачи", "Transfers", ja: "転送", pt: "Transferências", zh: "传输", cs: "Přenosy", es: "Transferencias", de: "Übertragungen", fr: "Transferts", tr: "Aktarımlar", tw: "傳輸", ko: "전송")
}
fn more_text() -> &'static str {
    t!("Ещё действия", "More actions", ja: "その他の操作", pt: "Mais ações", zh: "更多操作", cs: "Další akce", es: "Más acciones", de: "Weitere Aktionen", fr: "Plus d'actions", tr: "Diğer eylemler", tw: "更多操作", ko: "추가 작업")
}
fn off_text() -> &'static str {
    t!(
        "TeleDrive выключен. Включите его, чтобы видеть файлы и делать резервные копии.",
        "TeleDrive is off. Turn it on to see your files and keep backup copies.",
        ja: "TeleDrive はオフです。オンにするとファイルの表示とバックアップができます。",
        pt: "O TeleDrive está desligado. Ligue para ver seus arquivos e manter cópias de segurança.",
        zh: "TeleDrive 已关闭。打开后即可查看文件并保留备份副本。",
        cs: "TeleDrive je vypnutý. Zapněte ho, abyste viděli soubory a udržovali záložní kopie.",
        es: "TeleDrive está desactivado. Actívalo para ver tus archivos y guardar copias de seguridad.",
        de: "TeleDrive ist aus. Schalten Sie es ein, um Dateien zu sehen und Sicherungskopien zu behalten.",
        fr: "TeleDrive est désactivé. Activez-le pour voir vos fichiers et garder des copies de sauvegarde.",
        tr: "TeleDrive kapalı. Dosyalarınızı görmek ve yedek kopyalar tutmak için açın.",
        tw: "TeleDrive 已關閉。開啟後即可查看檔案並保留備份副本。",
        ko: "TeleDrive가 꺼져 있습니다. 켜면 파일을 보고 백업 사본을 유지할 수 있습니다."
    )
}
fn pieces_text(chunks: u64) -> String {
    match chunks {
        0 => t!("без частей", "no pieces", ja: "分割なし", pt: "sem partes", zh: "无分块", cs: "bez částí", es: "sin partes", de: "ohne Teile", fr: "sans morceaux", tr: "parçasız", tw: "無分塊", ko: "조각 없음").into(),
        1 => t!("1 документ", "1 document", ja: "1 ドキュメント", pt: "1 documento", zh: "1 个文档", cs: "1 dokument", es: "1 documento", de: "1 Dokument", fr: "1 document", tr: "1 belge", tw: "1 個文件", ko: "문서 1개").into(),
        n => tf!(
            "{} частей по 512 МБ",
            "{} pieces of 512 MB",
            ja: "512 MB の {} 分割",
            pt: "{} partes de 512 MB",
            zh: "{} 个 512 MB 分块",
            cs: "{} částí po 512 MB",
            es: "{} partes de 512 MB",
            de: "{} Teile à 512 MB",
            fr: "{} morceaux de 512 Mo",
            tr: "512 MB'lık {} parça",
            tw: "{} 個 512 MB 分塊",
            ko: "512MB 조각 {}개",
            n
        ),
    }
}
fn job_state_text(state: &str) -> &'static str {
    match state {
        "queued" => t!("в очереди", "queued", ja: "待機中", pt: "na fila", zh: "排队中", cs: "ve frontě", es: "en cola", de: "wartend", fr: "en file", tr: "sırada", tw: "排隊中", ko: "대기 중"),
        "active" => t!("идёт", "active", ja: "実行中", pt: "ativo", zh: "进行中", cs: "běží", es: "activo", de: "aktiv", fr: "actif", tr: "etkin", tw: "進行中", ko: "진행 중"),
        "paused" => t!("пауза", "paused", ja: "一時停止", pt: "pausado", zh: "已暂停", cs: "pozastaveno", es: "pausado", de: "pausiert", fr: "en pause", tr: "duraklatıldı", tw: "已暫停", ko: "일시 중지"),
        "done" => t!("готово", "done", ja: "完了", pt: "concluído", zh: "完成", cs: "hotovo", es: "listo", de: "fertig", fr: "terminé", tr: "bitti", tw: "完成", ko: "완료"),
        "failed" => t!("ошибка", "failed", ja: "失敗", pt: "falhou", zh: "失败", cs: "chyba", es: "falló", de: "fehlgeschlagen", fr: "échoué", tr: "başarısız", tw: "失敗", ko: "실패"),
        "cancelled" => t!("отменено", "cancelled", ja: "キャンセル", pt: "cancelado", zh: "已取消", cs: "zrušeno", es: "cancelado", de: "abgebrochen", fr: "annulé", tr: "iptal", tw: "已取消", ko: "취소됨"),
        _ => "?",
    }
}
fn mode_text(folder: &Folder) -> String {
    match folder.mode {
        Mode::OnChange => t!("При каждом изменении", "Whenever it changes", ja: "変更のたび", pt: "A cada mudança", zh: "每次变化时", cs: "Při každé změně", es: "Con cada cambio", de: "Bei jeder Änderung", fr: "À chaque changement", tr: "Her değişiklikte", tw: "每次變化時", ko: "변경될 때마다").into(),
        Mode::Daily => tf!(
            "Каждый день в {:02}:{:02}",
            "Every day at {:02}:{:02}",
            ja: "毎日 {:02}:{:02}",
            pt: "Todos os dias às {:02}:{:02}",
            zh: "每天 {:02}:{:02}",
            cs: "Každý den v {:02}:{:02}",
            es: "Cada día a las {:02}:{:02}",
            de: "Jeden Tag um {:02}:{:02}",
            fr: "Chaque jour à {:02}:{:02}",
            tr: "Her gün {:02}:{:02}",
            tw: "每天 {:02}:{:02}",
            ko: "매일 {:02}:{:02}",
            folder.hour,
            folder.minute
        ),
        Mode::Manual => t!("Только вручную", "Only when you ask", ja: "手動のみ", pt: "Só quando você pedir", zh: "仅手动", cs: "Jen ručně", es: "Solo cuando lo pidas", de: "Nur auf Wunsch", fr: "Seulement à la demande", tr: "Yalnızca siz isteyince", tw: "僅手動", ko: "직접 요청할 때만").into(),
    }
}

fn when_to_copy_text() -> &'static str {
    t!("Когда копировать", "When to copy", ja: "コピーのタイミング", pt: "Quando copiar", zh: "何时复制", cs: "Kdy kopírovat", es: "Cuándo copiar", de: "Wann kopieren", fr: "Quand copier", tr: "Ne zaman kopyala", tw: "何時複製", ko: "복사 시점")
}
fn backup_hint_text() -> &'static str {
    t!(
        "Папок пока нет.\nДобавьте папку, чтобы хранить её копию в TeleDrive.",
        "No folders yet.\nAdd a folder to keep a copy of it in TeleDrive.",
        ja: "フォルダーはまだありません。\nフォルダーを追加すると TeleDrive にコピーが保存されます。",
        pt: "Nenhuma pasta ainda.\nAdicione uma pasta para manter uma cópia dela no TeleDrive.",
        zh: "还没有文件夹。\n添加一个文件夹，即可在 TeleDrive 中保留它的副本。",
        cs: "Zatím žádné složky.\nPřidejte složku, aby se její kopie udržovala v TeleDrive.",
        es: "Aún no hay carpetas.\nAñade una carpeta para guardar una copia en TeleDrive.",
        de: "Noch keine Ordner.\nOrdner hinzufügen, um eine Kopie in TeleDrive zu behalten.",
        fr: "Aucun dossier pour l'instant.\nAjoutez un dossier pour en garder une copie dans TeleDrive.",
        tr: "Henüz klasör yok.\nBir kopyasını TeleDrive'da tutmak için klasör ekleyin.",
        tw: "還沒有資料夾。\n加入資料夾，即可在 TeleDrive 中保留它的副本。",
        ko: "아직 폴더가 없습니다.\n폴더를 추가하면 TeleDrive에 사본이 유지됩니다."
    )
}

/// The one status line under the auto backup controls: why copies are not running,
/// that they are, or the chosen folder's full path (the row shows only its name).
fn backup_status_text(win: HWND) -> String {
    if !rs_cloud::settings::load().enabled {
        return t!(
            "Включите TeleDrive ниже, чтобы копировать эти папки.",
            "Turn on TeleDrive below to copy these folders.",
            ja: "下で TeleDrive をオンにすると、これらのフォルダーをコピーできます。",
            pt: "Ligue o TeleDrive abaixo para copiar estas pastas.",
            zh: "在下方打开 TeleDrive 即可复制这些文件夹。",
            cs: "Zapněte TeleDrive níže, aby se tyto složky kopírovaly.",
            es: "Activa TeleDrive abajo para copiar estas carpetas.",
            de: "TeleDrive unten einschalten, um diese Ordner zu kopieren.",
            fr: "Activez TeleDrive ci-dessous pour copier ces dossiers.",
            tr: "Bu klasörleri kopyalamak için aşağıdan TeleDrive'ı açın.",
            tw: "在下方開啟 TeleDrive 即可複製這些資料夾。",
            ko: "아래에서 TeleDrive를 켜면 이 폴더들을 복사할 수 있습니다."
        )
        .into();
    }
    if !signed_in() {
        return t!(
            "Копии начнутся после входа.",
            "Copies start after you sign in.",
            ja: "サインイン後にコピーが始まります。",
            pt: "As cópias começam depois do login.",
            zh: "登录后开始复制。",
            cs: "Kopírování začne po přihlášení.",
            es: "Las copias empiezan después de iniciar sesión.",
            de: "Die Kopien starten nach der Anmeldung.",
            fr: "Les copies commencent après la connexion.",
            tr: "Kopyalar giriş yaptıktan sonra başlar.",
            tw: "登入後開始複製。",
            ko: "로그인한 뒤 복사가 시작됩니다."
        )
        .into();
    }
    let (waiting, folders) = PANEL.with_borrow(|p| {
        p.as_ref().map_or((0, 0), |p| (p.backup_queue.len() + p.backup_sent.len() + p.backup_jobs.len(), p.folders.len()))
    });
    if waiting > 0 {
        return tf!(
            "Копирование… файлов в очереди: {}.",
            "Copying… {} file(s) waiting.",
            ja: "コピー中… 待機中のファイル {} 件。",
            pt: "Copiando… {} arquivo(s) esperando.",
            zh: "正在复制… {} 个文件等待中。",
            cs: "Kopírování… čeká {} soubor(ů).",
            es: "Copiando… {} archivo(s) en espera.",
            de: "Kopieren… {} Datei(en) warten.",
            fr: "Copie en cours… {} fichier(s) en attente.",
            tr: "Kopyalanıyor… {} dosya bekliyor.",
            tw: "正在複製… {} 個檔案等待中。",
            ko: "복사 중… 파일 {}개 대기 중.",
            waiting
        );
    }
    if folders == 0 {
        return t!(
            "Добавьте папку и выберите, когда она копируется.",
            "Add a folder and choose when it copies.",
            ja: "フォルダーを追加して、コピーのタイミングを選んでください。",
            pt: "Adicione uma pasta e escolha quando ela é copiada.",
            zh: "添加文件夹并选择复制时机。",
            cs: "Přidejte složku a zvolte, kdy se kopíruje.",
            es: "Añade una carpeta y elige cuándo se copia.",
            de: "Ordner hinzufügen und wählen, wann er kopiert wird.",
            fr: "Ajoutez un dossier et choisissez quand il est copié.",
            tr: "Bir klasör ekleyip ne zaman kopyalanacağını seçin.",
            tw: "加入資料夾並選擇複製時機。",
            ko: "폴더를 추가하고 복사 시점을 선택하세요."
        )
        .into();
    }
    if let Some(i) = unsafe { selected_folder(win) } {
        if let Some(path) = PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.folders.get(i).map(|f| f.path.to_string_lossy().into_owned()))) {
            return path;
        }
    }
    t!(
        "Готово. Каждая папка копируется по своему расписанию.",
        "Ready. Each folder copies on its schedule.",
        ja: "準備完了。各フォルダーはそれぞれのスケジュールでコピーされます。",
        pt: "Pronto. Cada pasta é copiada no seu horário.",
        zh: "就绪。每个文件夹按自己的计划复制。",
        cs: "Připraveno. Každá složka se kopíruje podle svého plánu.",
        es: "Listo. Cada carpeta se copia según su horario.",
        de: "Bereit. Jeder Ordner kopiert nach seinem Zeitplan.",
        fr: "Prêt. Chaque dossier est copié selon son horaire.",
        tr: "Hazır. Her klasör kendi zamanlamasına göre kopyalanır.",
        tw: "就緒。每個資料夾按自己的排程複製。",
        ko: "준비 완료. 각 폴더가 일정에 따라 복사됩니다."
    )
    .into()
}

/// The status line for a sign-in state, in plain words.
fn auth_status(auth: &str, phone: Option<&str>, hint: Option<&str>) -> String {
    match auth {
        "awaiting-code" => tf!(
            "Код отправлен на {}. Введите его ниже.",
            "Code sent to {}. Enter it below.",
            ja: "{} にコードを送信しました。下に入力してください。",
            pt: "Código enviado para {}. Digite-o abaixo.",
            zh: "验证码已发送至 {}。请在下方输入。",
            cs: "Kód byl odeslán na {}. Zadejte ho níže.",
            es: "Código enviado a {}. Introdúcelo abajo.",
            de: "Code an {} gesendet. Unten eingeben.",
            fr: "Code envoyé à {}. Saisissez-le ci-dessous.",
            tr: "Kod {} numarasına gönderildi. Aşağıya girin.",
            tw: "驗證碼已傳送至 {}。請在下方輸入。",
            ko: "{}로 코드를 보냈습니다. 아래에 입력하세요.",
            phone.unwrap_or("•••")
        ),
        "awaiting-password" => match hint {
            Some(hint) if !hint.is_empty() => tf!(
                "Нужен пароль двухэтапной проверки. Подсказка: {}",
                "Two-step verification password needed. Hint: {}",
                ja: "2段階認証のパスワードが必要です。ヒント: {}",
                pt: "É necessária a senha de verificação em duas etapas. Dica: {}",
                zh: "需要两步验证密码。提示：{}",
                cs: "Je potřeba heslo dvoufázového ověření. Nápověda: {}",
                es: "Se necesita la contraseña de verificación en dos pasos. Pista: {}",
                de: "Passwort für die Zwei-Schritte-Verifizierung nötig. Hinweis: {}",
                fr: "Mot de passe de vérification en deux étapes requis. Indice : {}",
                tr: "İki adımlı doğrulama parolası gerekli. İpucu: {}",
                tw: "需要兩步驟驗證密碼。提示：{}",
                ko: "2단계 인증 비밀번호가 필요합니다. 힌트: {}",
                hint
            ),
            _ => t!(
                "Нужен пароль двухэтапной проверки.",
                "Two-step verification password needed.",
                ja: "2段階認証のパスワードが必要です。",
                pt: "É necessária a senha de verificação em duas etapas.",
                zh: "需要两步验证密码。",
                cs: "Je potřeba heslo dvoufázového ověření.",
                es: "Se necesita la contraseña de verificación en dos pasos.",
                de: "Passwort für die Zwei-Schritte-Verifizierung nötig.",
                fr: "Mot de passe de vérification en deux étapes requis.",
                tr: "İki adımlı doğrulama parolası gerekli.",
                tw: "需要兩步驟驗證密碼。",
                ko: "2단계 인증 비밀번호가 필요합니다."
            )
            .into(),
        },
        "signed-in" => t!(
            "Вы вошли. Файлы лежат в вашем личном пространстве TeleDrive в Telegram.",
            "Signed in. Your files live in your private TeleDrive space in Telegram.",
            ja: "サインイン済み。ファイルは Telegram 内の非公開 TeleDrive スペースにあります。",
            pt: "Login feito. Seus arquivos ficam no seu espaço privado TeleDrive no Telegram.",
            zh: "已登录。您的文件存放在 Telegram 中您的私人 TeleDrive 空间里。",
            cs: "Přihlášeno. Vaše soubory jsou ve vašem soukromém prostoru TeleDrive v Telegramu.",
            es: "Sesión iniciada. Tus archivos viven en tu espacio privado TeleDrive en Telegram.",
            de: "Angemeldet. Ihre Dateien liegen in Ihrem privaten TeleDrive-Bereich in Telegram.",
            fr: "Connecté. Vos fichiers vivent dans votre espace privé TeleDrive sur Telegram.",
            tr: "Giriş yapıldı. Dosyalarınız Telegram'daki özel TeleDrive alanınızda.",
            tw: "已登入。您的檔案存放在 Telegram 中您的私人 TeleDrive 空間裡。",
            ko: "로그인했습니다. 파일은 Telegram의 비공개 TeleDrive 공간에 있습니다."
        )
        .into(),
        _ => t!(
            "Вы не вошли. Введите номер телефона и запросите код.",
            "Signed out. Enter your phone number and request a code.",
            ja: "サインアウト中。電話番号を入力してコードをリクエストしてください。",
            pt: "Desconectado. Digite seu telefone e solicite um código.",
            zh: "未登录。请输入手机号并请求验证码。",
            cs: "Odhlášeno. Zadejte telefonní číslo a vyžádejte kód.",
            es: "Sesión cerrada. Introduce tu teléfono y solicita un código.",
            de: "Abgemeldet. Telefonnummer eingeben und Code anfordern.",
            fr: "Déconnecté. Saisissez votre numéro et demandez un code.",
            tr: "Çıkış yapıldı. Telefon numaranızı girip kod isteyin.",
            tw: "未登入。請輸入手機號碼並請求驗證碼。",
            ko: "로그아웃 상태입니다. 전화번호를 입력하고 코드를 요청하세요."
        )
        .into(),
    }
}

/// Plain words for the stable error codes; an unknown code shows the message as it came.
fn error_text(code: &str, message: &str) -> String {
    let text = match code {
        "bad-phone" => t!("Номер телефона нужен с кодом страны, например +62…", "The phone number needs a country code, like +62…", ja: "電話番号には国番号が必要です（例: +62…）", pt: "O telefone precisa do código do país, como +62…", zh: "手机号需要国家代码，例如 +62…", cs: "Telefonní číslo potřebuje předvolbu země, např. +62…", es: "El teléfono necesita código de país, como +62…", de: "Die Telefonnummer braucht eine Ländervorwahl, z. B. +62…", fr: "Le numéro a besoin d'un indicatif pays, comme +62…", tr: "Telefon numarasına ülke kodu gerekir, örn. +62…", tw: "手機號碼需要國碼，例如 +62…", ko: "전화번호에 국가 코드가 필요합니다(예: +62…)"),
        "bad-code" => t!("Код входа не принят. Проверьте и попробуйте ещё раз.", "The login code was not accepted. Check it and try again.", ja: "ログインコードが受け付けられませんでした。確認して再試行してください。", pt: "O código de login não foi aceito. Verifique e tente de novo.", zh: "登录验证码未被接受。请检查后重试。", cs: "Přihlašovací kód nebyl přijat. Zkontrolujte ho a zkuste znovu.", es: "El código de acceso no fue aceptado. Revísalo e inténtalo otra vez.", de: "Der Anmeldecode wurde nicht akzeptiert. Prüfen und erneut versuchen.", fr: "Le code de connexion n'a pas été accepté. Vérifiez et réessayez.", tr: "Giriş kodu kabul edilmedi. Kontrol edip tekrar deneyin.", tw: "登入驗證碼未被接受。請檢查後重試。", ko: "로그인 코드가 수락되지 않았습니다. 확인하고 다시 시도하세요."),
        "bad-password" => t!("Пароль двухэтапной проверки не принят.", "The two-step verification password was not accepted.", ja: "2段階認証のパスワードが受け付けられませんでした。", pt: "A senha de verificação em duas etapas não foi aceita.", zh: "两步验证密码未被接受。", cs: "Heslo dvoufázového ověření nebylo přijato.", es: "La contraseña de verificación en dos pasos no fue aceptada.", de: "Das Passwort für die Zwei-Schritte-Verifizierung wurde nicht akzeptiert.", fr: "Le mot de passe de vérification en deux étapes n'a pas été accepté.", tr: "İki adımlı doğrulama parolası kabul edilmedi.", tw: "兩步驟驗證密碼未被接受。", ko: "2단계 인증 비밀번호가 수락되지 않았습니다."),
        "code-expired" => t!("Код входа истёк. Запросите новый.", "The login code expired. Request a new one.", ja: "ログインコードの有効期限が切れました。新しいコードをリクエストしてください。", pt: "O código de login expirou. Solicite um novo.", zh: "登录验证码已过期。请请求新的。", cs: "Přihlašovací kód vypršel. Vyžádejte si nový.", es: "El código de acceso caducó. Solicita uno nuevo.", de: "Der Anmeldecode ist abgelaufen. Neuen anfordern.", fr: "Le code de connexion a expiré. Demandez-en un nouveau.", tr: "Giriş kodunun süresi doldu. Yeni kod isteyin.", tw: "登入驗證碼已過期。請請求新的。", ko: "로그인 코드가 만료됐습니다. 새 코드를 요청하세요."),
        "too-many-attempts" => t!("Слишком много неверных попыток. Запросите новый код.", "Too many wrong attempts. Request a new code.", ja: "間違いが多すぎます。新しいコードをリクエストしてください。", pt: "Tentativas erradas demais. Solicite um novo código.", zh: "错误尝试次数过多。请请求新验证码。", cs: "Příliš mnoho chybných pokusů. Vyžádejte si nový kód.", es: "Demasiados intentos fallidos. Solicita un código nuevo.", de: "Zu viele Fehlversuche. Neuen Code anfordern.", fr: "Trop de tentatives incorrectes. Demandez un nouveau code.", tr: "Çok fazla yanlış deneme. Yeni kod isteyin.", tw: "錯誤嘗試次數過多。請請求新驗證碼。", ko: "잘못된 시도가 너무 많습니다. 새 코드를 요청하세요."),
        "resend-too-soon" => t!("Подождите немного перед запросом нового кода.", "Wait a little before requesting another code.", ja: "新しいコードをリクエストする前に少し待ってください。", pt: "Espere um pouco antes de solicitar outro código.", zh: "请稍等再请求新验证码。", cs: "Před vyžádáním dalšího kódu chvíli počkejte.", es: "Espera un poco antes de solicitar otro código.", de: "Kurz warten, bevor ein neuer Code angefordert wird.", fr: "Attendez un peu avant de demander un autre code.", tr: "Yeni kod istemeden önce biraz bekleyin.", tw: "請稍等再請求新驗證碼。", ko: "새 코드를 요청하기 전에 잠시 기다리세요."),
        "no-credentials" | "bad-api-credentials" => t!("Сначала сохраните верные api_id и api_hash с my.telegram.org.", "First save a valid api_id and api_hash from my.telegram.org.", ja: "まず my.telegram.org の正しい api_id と api_hash を保存してください。", pt: "Primeiro salve um api_id e api_hash válidos de my.telegram.org.", zh: "请先保存 my.telegram.org 的有效 api_id 和 api_hash。", cs: "Nejprve uložte platné api_id a api_hash z my.telegram.org.", es: "Primero guarda un api_id y api_hash válidos de my.telegram.org.", de: "Zuerst gültige api_id und api_hash von my.telegram.org speichern.", fr: "Enregistrez d'abord un api_id et un api_hash valides depuis my.telegram.org.", tr: "Önce my.telegram.org adresinden geçerli api_id ve api_hash kaydedin.", tw: "請先儲存 my.telegram.org 的有效 api_id 和 api_hash。", ko: "먼저 my.telegram.org의 유효한 api_id와 api_hash를 저장하세요."),
        "not-signed-in" | "session-revoked" => t!("Вы не вошли. Запросите код и войдите.", "Signed out. Request a code and sign in.", ja: "サインアウト中です。コードをリクエストしてサインインしてください。", pt: "Desconectado. Solicite um código e entre.", zh: "未登录。请请求验证码并登录。", cs: "Odhlášeno. Vyžádejte si kód a přihlaste se.", es: "Sesión cerrada. Solicita un código e inicia sesión.", de: "Abgemeldet. Code anfordern und anmelden.", fr: "Déconnecté. Demandez un code et connectez-vous.", tr: "Çıkış yapıldı. Kod isteyip giriş yapın.", tw: "未登入。請請求驗證碼並登入。", ko: "로그아웃 상태입니다. 코드를 요청해 로그인하세요."),
        "already-exists" => t!("Файл с таким именем уже есть там; ничего не перезаписано.", "A file with that name already exists there; nothing was overwritten.", ja: "その名前のファイルが既にあります。上書きはされていません。", pt: "Já existe um arquivo com esse nome lá; nada foi sobrescrito.", zh: "那里已有同名文件；没有覆盖任何内容。", cs: "Soubor s tímto názvem tam už existuje; nic nebylo přepsáno.", es: "Ya existe un archivo con ese nombre allí; no se sobrescribió nada.", de: "Eine Datei mit diesem Namen existiert dort bereits; nichts wurde überschrieben.", fr: "Un fichier portant ce nom existe déjà là ; rien n'a été écrasé.", tr: "Orada bu adda bir dosya zaten var; hiçbir şeyin üzerine yazılmadı.", tw: "那裡已有同名檔案；沒有覆寫任何內容。", ko: "그 이름의 파일이 이미 있습니다. 덮어쓴 것은 없습니다."),
        "not-trashed" => t!("Сначала отправьте файл в корзину, потом удаляйте навсегда.", "Trash the file first, then delete it for good.", ja: "まずファイルをゴミ箱へ入れ、それから完全削除してください。", pt: "Mova o arquivo para a lixeira primeiro, depois exclua de vez.", zh: "请先将文件移至回收站，再永久删除。", cs: "Nejprve soubor přesuňte do koše, pak ho smažte natrvalo.", es: "Mueve el archivo a la papelera primero y luego elimínalo para siempre.", de: "Datei zuerst in den Papierkorb, dann endgültig löschen.", fr: "Mettez d'abord le fichier à la corbeille, puis supprimez-le définitivement.", tr: "Önce dosyayı çöp kutusuna taşıyın, sonra kalıcı silin.", tw: "請先將檔案移至回收筒，再永久刪除。", ko: "먼저 파일을 휴지통으로 옮긴 뒤 영구 삭제하세요."),
        "flood-wait" => t!("Telegram просит подождать. Попробуйте позже.", "Telegram asks to wait. Try again later.", ja: "Telegram が待機を求めています。後で再試行してください。", pt: "O Telegram pede para esperar. Tente mais tarde.", zh: "Telegram 要求等待。请稍后重试。", cs: "Telegram žádá o počkání. Zkuste to později.", es: "Telegram pide esperar. Inténtalo más tarde.", de: "Telegram bittet zu warten. Später erneut versuchen.", fr: "Telegram demande d'attendre. Réessayez plus tard.", tr: "Telegram beklemenizi istiyor. Daha sonra tekrar deneyin.", tw: "Telegram 要求等待。請稍後重試。", ko: "Telegram이 대기를 요청합니다. 나중에 다시 시도하세요."),
        "channel-missing" => t!("Личное пространство TeleDrive не найдено в этом аккаунте; возможно, оно удалено в Telegram.", "Your private TeleDrive space was not found in this account; it may have been deleted in Telegram.", ja: "このアカウントに TeleDrive の非公開スペースが見つかりません。Telegram で削除された可能性があります。", pt: "Seu espaço privado TeleDrive não foi encontrado nesta conta; pode ter sido excluído no Telegram.", zh: "此账户中未找到您的私人 TeleDrive 空间；它可能已在 Telegram 中被删除。", cs: "Váš soukromý prostor TeleDrive nebyl v tomto účtu nalezen; možná byl v Telegramu smazán.", es: "Tu espacio privado TeleDrive no se encontró en esta cuenta; puede haberse eliminado en Telegram.", de: "Ihr privater TeleDrive-Bereich wurde in diesem Konto nicht gefunden; er wurde vielleicht in Telegram gelöscht.", fr: "Votre espace privé TeleDrive est introuvable dans ce compte ; il a peut-être été supprimé dans Telegram.", tr: "Özel TeleDrive alanınız bu hesapta bulunamadı; Telegram'da silinmiş olabilir.", tw: "此帳戶中未找到您的私人 TeleDrive 空間；它可能已在 Telegram 中被刪除。", ko: "이 계정에서 비공개 TeleDrive 공간을 찾을 수 없습니다. Telegram에서 삭제됐을 수 있습니다."),
        "channel-ambiguous" => t!("В Telegram несколько личных пространств с именем TeleDrive; переименуйте лишние и повторите.", "Telegram has more than one private space named TeleDrive; rename the others there, then retry.", ja: "Telegram に TeleDrive という非公開スペースが複数あります。他の名前を変えて再試行してください。", pt: "O Telegram tem mais de um espaço privado chamado TeleDrive; renomeie os outros lá e tente de novo.", zh: "Telegram 中有多个名为 TeleDrive 的私人空间；请在那里重命名其他空间后重试。", cs: "Telegram má více soukromých prostorů jménem TeleDrive; ostatní tam přejmenujte a zkuste znovu.", es: "Telegram tiene más de un espacio privado llamado TeleDrive; renombra los demás allí y reintenta.", de: "Telegram hat mehrere private Bereiche namens TeleDrive; die anderen dort umbenennen und erneut versuchen.", fr: "Telegram contient plusieurs espaces privés nommés TeleDrive ; renommez les autres là-bas, puis réessayez.", tr: "Telegram'da TeleDrive adlı birden çok özel alan var; diğerlerini orada yeniden adlandırıp tekrar deneyin.", tw: "Telegram 中有多個名為 TeleDrive 的私人空間；請在那裡重新命名其他空間後重試。", ko: "Telegram에 TeleDrive라는 비공개 공간이 여러 개 있습니다. 나머지를 거기서 이름 변경하고 다시 시도하세요."),
        "helper-died" => t!("TeleDrive остановился. Закройте эту вкладку и откройте её снова.", "TeleDrive stopped. Close this tab and open it again.", ja: "TeleDrive が停止しました。このタブを閉じて開き直してください。", pt: "O TeleDrive parou. Feche esta guia e abra de novo.", zh: "TeleDrive 已停止。请关闭此标签页并重新打开。", cs: "TeleDrive se zastavil. Zavřete tuto kartu a otevřete ji znovu.", es: "TeleDrive se detuvo. Cierra esta pestaña y ábrela otra vez.", de: "TeleDrive wurde beendet. Diesen Tab schließen und erneut öffnen.", fr: "TeleDrive s'est arrêté. Fermez cet onglet et rouvrez-le.", tr: "TeleDrive durdu. Bu sekmeyi kapatıp yeniden açın.", tw: "TeleDrive 已停止。請關閉此分頁並重新開啟。", ko: "TeleDrive가 중지됐습니다. 이 탭을 닫았다가 다시 여세요."),
        "sign-up-required" => t!("У этого номера ещё нет аккаунта Telegram; сначала зарегистрируйтесь в официальном приложении.", "This number has no Telegram account yet; register in the official Telegram app first.", ja: "この番号にはまだ Telegram アカウントがありません。まず公式アプリで登録してください。", pt: "Este número ainda não tem conta no Telegram; registre-se primeiro no aplicativo oficial.", zh: "此号码还没有 Telegram 账户；请先在官方应用中注册。", cs: "Toto číslo ještě nemá účet Telegram; nejprve se zaregistrujte v oficiální aplikaci.", es: "Este número aún no tiene cuenta de Telegram; regístrate primero en la aplicación oficial.", de: "Diese Nummer hat noch kein Telegram-Konto; zuerst in der offiziellen App registrieren.", fr: "Ce numéro n'a pas encore de compte Telegram ; inscrivez-vous d'abord dans l'application officielle.", tr: "Bu numaranın henüz Telegram hesabı yok; önce resmi uygulamada kayıt olun.", tw: "此號碼還沒有 Telegram 帳戶；請先在官方應用程式中註冊。", ko: "이 번호에는 아직 Telegram 계정이 없습니다. 먼저 공식 앱에서 가입하세요."),
        "bad-name" => t!("Такое имя файла сохранить нельзя.", "That file name cannot be stored.", ja: "そのファイル名は保存できません。", pt: "Esse nome de arquivo não pode ser guardado.", zh: "该文件名无法保存。", cs: "Tento název souboru nelze uložit.", es: "Ese nombre de archivo no se puede guardar.", de: "Dieser Dateiname kann nicht gespeichert werden.", fr: "Ce nom de fichier ne peut pas être enregistré.", tr: "Bu dosya adı saklanamaz.", tw: "該檔案名稱無法儲存。", ko: "그 파일 이름은 저장할 수 없습니다."),
        "file-changed" => t!("Файл изменился во время чтения. Попробуйте ещё раз.", "The file changed while it was being read. Try again.", ja: "読み取り中にファイルが変わりました。再試行してください。", pt: "O arquivo mudou enquanto era lido. Tente de novo.", zh: "文件在读取时发生了变化。请重试。", cs: "Soubor se během čtení změnil. Zkuste to znovu.", es: "El archivo cambió mientras se leía. Inténtalo otra vez.", de: "Die Datei hat sich beim Lesen geändert. Erneut versuchen.", fr: "Le fichier a changé pendant sa lecture. Réessayez.", tr: "Dosya okunurken değişti. Tekrar deneyin.", tw: "檔案在讀取時發生了變化。請重試。", ko: "읽는 동안 파일이 바뀌었습니다. 다시 시도하세요."),
        _ => return message.to_string(),
    };
    text.to_string()
}

// ---------- the helper process ----------

unsafe fn set_status(win: HWND, text: &str) {
    let item = GetDlgItem(win, ID_STATUS as i32);
    if !item.is_null() {
        SetWindowTextW(item, w(text).as_ptr());
    }
}

/// Start the helper and its pipe thread. Only called while TeleDrive is enabled. If the
/// previous helper has not exited yet, the start waits for the timer instead of running
/// two helpers on one stored sign-in.
unsafe fn spawn_helper(win: HWND) {
    if HELPER_PID.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        PANEL.with_borrow_mut(|p| {
            if let Some(p) = p {
                p.pending_spawn = true;
            }
        });
        set_status(win, t!(
            "Секунду, TeleDrive готовится…",
            "One moment, TeleDrive is getting ready…",
            ja: "少々お待ちください。TeleDrive を準備しています…",
            pt: "Um momento, o TeleDrive está se preparando…",
            zh: "请稍等，TeleDrive 正在准备…",
            cs: "Moment, TeleDrive se připravuje…",
            es: "Un momento, TeleDrive se está preparando…",
            de: "Einen Moment, TeleDrive bereitet sich vor…",
            fr: "Un instant, TeleDrive se prépare…",
            tr: "Bir saniye, TeleDrive hazırlanıyor…",
            tw: "請稍等，TeleDrive 正在準備…",
            ko: "잠시만요, TeleDrive를 준비하고 있습니다…"
        ));
        return;
    }
    let generation = PANEL.with_borrow_mut(|p| match p {
        Some(p) => {
            p.generation += 1;
            p.pending_spawn = false;
            p.generation
        }
        None => 0,
    });
    let (tx, rx) = channel::<(Request, bool)>();
    let win_isize = win as isize;
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        use std::os::windows::process::CommandExt;
        let child = std::env::current_exe()
            .ok()
            .map(|exe| exe.with_file_name("rs-cloud.exe"))
            .and_then(|exe| {
                std::process::Command::new(exe)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
                    .spawn()
                    .ok()
            });
        let Some(mut child) = child else {
            let resp = rs_cloud::ipc::err("helper-missing", "rs-cloud helper not found");
            unsafe { PostMessageW(win_isize as HWND, WM_HELPER, 0, Box::into_raw(Box::new((generation, Kind::Status, resp))) as isize) };
            return;
        };
        HELPER_PID.store(child.id(), std::sync::atomic::Ordering::SeqCst);
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        while let Ok((req, backup)) = rx.recv() {
            let kind = kind_of(&req, backup);
            let quit = req == Request::Quit;
            if writeln!(stdin, "{}", rs_cloud::ipc::encode_request(&req)).is_err() || stdin.flush().is_err() {
                break;
            }
            let mut line = String::new();
            let resp = match stdout.read_line(&mut line) {
                Ok(0) | Err(_) => rs_cloud::ipc::err("helper-died", "rs-cloud helper stopped"),
                Ok(_) => rs_cloud::ipc::decode_response(&line)
                    .unwrap_or_else(|| rs_cloud::ipc::err("helper-died", "rs-cloud helper answered nonsense")),
            };
            unsafe { PostMessageW(win_isize as HWND, WM_HELPER, 0, Box::into_raw(Box::new((generation, kind, resp))) as isize) };
            if quit {
                break;
            }
        }
        drop(stdin);
        // The helper has its quit (or a closed pipe) and is exiting; a successor may start.
        HELPER_PID.store(0, std::sync::atomic::Ordering::SeqCst);
        let _ = child.wait();
    });
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.helper = Some(tx);
            p.in_flight = 0;
        }
    });
}

fn send(req: Request) {
    send_as(req, false);
}
fn send_as(req: Request, backup: bool) {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            if let Some(tx) = &p.helper {
                if tx.send((req, backup)).is_ok() {
                    p.in_flight += 1;
                }
            }
        }
    });
}
fn helper_running() -> bool {
    PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.helper.is_some()))
}

/// Stop the helper (TeleDrive off, sign-in details changed, window closing): quit, then
/// drop the pipe. Backup watching stops with it; queued copies wait for the next sign-in.
fn stop_helper() {
    stop_watchers();
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            if let Some(tx) = p.helper.take() {
                let _ = tx.send((Request::Quit, false));
            }
            p.in_flight = 0;
            p.auth = "signed-out".into();
            p.entries.clear();
            p.jobs.clear();
            p.auto_listed = false;
            p.generation += 1; // late answers from this helper are now stale
            p.pending_spawn = false;
            p.done_seen.clear();
            p.backup_queue.clear();
            p.backup_sent.clear();
            p.backup_jobs.clear();
            p.backup_runs.clear();
            p.scan_at = 0;
        }
    });
}

fn field<'a>(fields: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

unsafe fn edit_text(win: HWND, id: usize) -> String {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let n = GetWindowTextW(item, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

unsafe fn clear_edit(win: HWND, id: usize) {
    let item = GetDlgItem(win, id as i32);
    if !item.is_null() {
        SetWindowTextW(item, w("").as_ptr());
    }
}

unsafe fn selected(win: HWND, id: usize) -> Option<usize> {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return None;
    }
    let sel = SendMessageW(item, LB_GETCURSEL, 0, 0);
    if sel < 0 { None } else { Some(sel as usize) }
}

unsafe fn fill_list(win: HWND, id: usize, count: usize) {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return;
    }
    let keep = selected(win, id);
    SendMessageW(item, LB_RESETCONTENT, 0, 0);
    for _ in 0..count {
        SendMessageW(item, LB_ADDSTRING, 0, w("x").as_ptr() as isize);
    }
    if let Some(sel) = keep {
        if sel < count {
            SendMessageW(item, LB_SETCURSEL, sel, 0);
        }
    }
    InvalidateRect(item, ptr::null(), 0);
}

/// Rows of the file table: the stored files, plus uploads still on their way (so a big
/// file shows its progress in the table, not only in the side panel).
fn display_rows() -> Vec<EntryRow> {
    PANEL.with_borrow(|p| {
        let Some(p) = p else { return Vec::new() };
        let mut rows = p.entries.clone();
        for job in p.jobs.iter().filter(|j| j.upload && j.running()) {
            if !rows.iter().any(|e| e.name == job.name) {
                rows.push(EntryRow { id: 0, name: job.name.clone(), size: job.total, modified: 0, trashed: false, chunks: job.total.div_ceil(CHUNK) });
            }
        }
        rows
    })
}

/// The explorer status line while a TeleDrive tab is active, counted from the same rows
/// the table shows (stored files plus uploads on their way), never from the empty folder
/// listing underneath. `None` on folder tabs, where the explorer counts its own rows.
pub(super) unsafe fn status_text() -> Option<String> {
    if !is_cloud(&cur_dir()) {
        return None;
    }
    let rows = display_rows();
    let mut parts = vec![tf!(
        "объектов: {}",
        "{} item(s)",
        ja: "{} 個の項目",
        pt: "{} item(ns)",
        zh: "{} 个项目",
        cs: "{} položek",
        es: "{} elemento(s)",
        de: "{} Element(e)",
        fr: "{} élément(s)",
        tr: "{} öğe",
        tw: "{} 個項目",
        ko: "{}개 항목",
        rows.len()
    )];
    let win = PANEL.with_borrow(|p| p.as_ref().map(|p| p.win));
    if let Some(win) = win {
        if selected(win, ID_ENTRIES).is_some_and(|i| i < rows.len()) {
            parts.push(tf!(
                "выбрано: {}",
                "{} selected",
                ja: "{} 個選択",
                pt: "{} selecionado(s)",
                zh: "已选择 {} 项",
                cs: "vybráno: {}",
                es: "{} seleccionados",
                de: "{} ausgewählt",
                fr: "{} élément(s) sélectionné(s)",
                tr: "{} seçili",
                tw: "已選取 {} 個項目",
                ko: "{}개 선택됨",
                1
            ));
        }
    }
    let job = PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.jobs.iter().find(|j| j.running()).cloned()));
    if let Some(job) = job {
        parts.push(if job.state == "paused" {
            tf!("Пауза: {} · {}%", "Paused: {} · {}%", ja: "一時停止: {} · {}%", pt: "Pausado: {} · {}%", zh: "已暂停：{} · {}%", cs: "Pozastaveno: {} · {}%", es: "Pausado: {} · {}%", de: "Pause: {} · {}%", fr: "En pause : {} · {}%", tr: "Duraklatıldı: {} · %{}", tw: "已暫停：{} · {}%", ko: "일시 중지: {} · {}%", job.name, job.pct())
        } else if job.upload {
            tf!("Загрузка {} · {}%", "Uploading {} · {}%", ja: "{} をアップロード中 · {}%", pt: "Enviando {} · {}%", zh: "正在上传 {} · {}%", cs: "Nahrávání {} · {}%", es: "Subiendo {} · {}%", de: "{} wird hochgeladen · {}%", fr: "Envoi de {} · {}%", tr: "{} yükleniyor · %{}", tw: "正在上傳 {} · {}%", ko: "{} 업로드 중 · {}%", job.name, job.pct())
        } else {
            tf!("Скачивание {} · {}%", "Downloading {} · {}%", ja: "{} をダウンロード中 · {}%", pt: "Baixando {} · {}%", zh: "正在下载 {} · {}%", cs: "Stahování {} · {}%", es: "Descargando {} · {}%", de: "{} wird heruntergeladen · {}%", fr: "Téléchargement de {} · {}%", tr: "{} indiriliyor · %{}", tw: "正在下載 {} · {}%", ko: "{} 다운로드 중 · {}%", job.name, job.pct())
        });
    }
    Some(parts.join("  \u{00B7}  "))
}

/// Repaint the whole view now, every control included. Invalidating only this window
/// is not enough: it clips its children out of its own paint, so a toolbar button or
/// list row wiped by something else would stay a blank box until it happened to be
/// invalidated itself. Owner-drawn controls only draw again when they are invalidated.
unsafe fn repaint_all(win: HWND) {
    if !win.is_null() && IsWindowVisible(win) != 0 {
        RedrawWindow(win, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
}

/// The view is up on a TeleDrive tab: repaint it in full (a click on a tab, a folder
/// in the pane, or the window becoming active must never leave it half-painted).
pub(super) unsafe fn repaint_if_active() {
    if is_cloud(&cur_dir()) {
        if let Some(win) = PANEL.with_borrow(|p| p.as_ref().map(|p| p.win)) {
            repaint_all(win);
        }
    }
}

/// The WinRust style changed: the view's background brush takes the new colour
/// (its controls already draw from the live palette) and it repaints in full.
pub(super) unsafe fn restyle() {
    let win = PANEL.with_borrow_mut(|p| {
        let p = p.as_mut()?;
        let old = p.brush;
        p.brush = CreateSolidBrush(pal().bg) as isize;
        if old != 0 {
            DeleteObject(old as _);
        }
        Some(p.win)
    });
    if let Some(win) = win {
        layout(win);
        repaint_all(win);
    }
}

/// Give the keyboard focus to the TeleDrive view and repaint it in full.
/// `false` when no TeleDrive tab is active, so the caller focuses the file list.
pub(super) unsafe fn focus_view() -> bool {
    if !is_cloud(&cur_dir()) {
        return false;
    }
    match PANEL.with_borrow(|p| p.as_ref().map(|p| p.win)) {
        Some(win) if IsWindowVisible(win) != 0 => {
            SetFocus(win);
            repaint_all(win);
            true
        }
        _ => false,
    }
}

/// A window's rectangle in its parent's client coordinates.
unsafe fn rect_in_parent(win: HWND) -> RECT {
    let mut r: RECT = std::mem::zeroed();
    if !win.is_null() && GetWindowRect(win, &mut r) != 0 {
        let parent = GetParent(win);
        if !parent.is_null() {
            let mut origin = POINT { x: r.left, y: r.top };
            ScreenToClient(parent, &mut origin);
            r.right = origin.x + (r.right - r.left);
            r.bottom = origin.y + (r.bottom - r.top);
            r.left = origin.x;
            r.top = origin.y;
        }
    }
    r
}

/// Put the view exactly over the file list area it replaces (the main list's place,
/// which follows the sidebar, the window size and a split pane) and repaint it in
/// full. Called from the explorer layout, so the view never lags a resize or a
/// sidebar drag, and from `sync` on every tab switch.
pub(super) unsafe fn place_over_list() {
    let Some(win) = PANEL.with_borrow(|p| p.as_ref().map(|p| p.win)) else { return };
    if IsWindowVisible(win) == 0 || !is_cloud(&cur_dir()) {
        return;
    }
    let main_list = ST.with_borrow(|st| st.main_list);
    if main_list.is_null() {
        return;
    }
    let want = rect_in_parent(main_list);
    if want.right <= want.left || want.bottom <= want.top {
        return;
    }
    let at = rect_in_parent(win);
    let moved = (at.left, at.top, at.right, at.bottom) != (want.left, want.top, want.right, want.bottom);
    if moved {
        // Moving sends WM_SIZE, and the layout there repaints in full; an
        // unchanged place needs no repaint (the timer checks every second).
        MoveWindow(win, want.left, want.top, want.right - want.left, want.bottom - want.top, 1);
        repaint_all(win);
    }
    BringWindowToTop(win);
}

/// Hide and disable the explorer lists under the view, so nothing of theirs can
/// paint, take a click or take the focus while TeleDrive is up: the main list
/// always, the grouped icon list when it shares the main list's place (in a split
/// view the other pane is a real folder and stays). Remembered for `restore_lists`.
unsafe fn hide_lists() {
    let (main_list, glist, grouped) = ST.with_borrow(|st| (st.main_list, st.glist, st.grouped_icons));
    let main_r = rect_in_parent(main_list);
    let glist_r = rect_in_parent(glist);
    let shares = grouped || (glist_r.left < main_r.right && main_r.left < glist_r.right && glist_r.top < main_r.bottom && main_r.top < glist_r.bottom);
    let mut hid = (false, false);
    if !main_list.is_null() {
        ShowWindow(main_list, SW_HIDE);
        EnableWindow(main_list, 0);
        hid.0 = true;
    }
    if shares && !glist.is_null() {
        ShowWindow(glist, SW_HIDE);
        EnableWindow(glist, 0);
        hid.1 = true;
    }
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.hid_main = hid.0;
            p.hid_glist = hid.1;
        }
    });
}

/// Back on a folder tab: the lists work again and the one the folder view uses
/// shows, repainted in full so no TeleDrive remnant or column line stays behind.
unsafe fn restore_lists() {
    let (main_list, glist, grouped) = ST.with_borrow(|st| (st.main_list, st.glist, st.grouped_icons));
    let (hid_main, hid_glist) = PANEL.with_borrow_mut(|p| match p {
        Some(p) => {
            let hid = (p.hid_main, p.hid_glist);
            p.hid_main = false;
            p.hid_glist = false;
            hid
        }
        None => (false, false),
    });
    if !main_list.is_null() {
        EnableWindow(main_list, 1);
    }
    if !glist.is_null() {
        EnableWindow(glist, 1);
    }
    if grouped {
        if hid_glist && !glist.is_null() {
            ShowWindow(glist, SW_SHOW);
            RedrawWindow(glist, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
        }
    } else if hid_main && !main_list.is_null() {
        set_list_header(main_list, true);
        ShowWindow(main_list, SW_SHOW);
        RedrawWindow(main_list, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
    // The focus must not stay inside the hidden TeleDrive view.
    let win = PANEL.with_borrow(|p| p.as_ref().map(|p| p.win));
    if let Some(win) = win {
        let focus = GetFocus();
        if focus == win || (!focus.is_null() && IsChild(win, focus) != 0) {
            let list = if grouped { glist } else { main_list };
            if !list.is_null() {
                SetFocus(list);
            }
        }
    }
}

/// The file list's own column header must not show over the TeleDrive table as a
/// second header. The list itself is hidden while TeleDrive is up, so this only
/// gives the header back on folder tabs, and only in details view (in icon view
/// the list keeps it hidden itself, and forcing it shown would strand it).
unsafe fn set_list_header(list: HWND, show: bool) {
    if list.is_null() {
        return;
    }
    let hdr = SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND;
    if hdr.is_null() {
        return;
    }
    let report = GetWindowLongPtrW(list, GWL_STYLE) & 0x0003 == 0x0001; // LVS_TYPEMASK / LVS_REPORT
    ShowWindow(hdr, if show && report { SW_SHOW } else { SW_HIDE });
}

unsafe fn refresh_lists(win: HWND) {
    // Refill a list only when its rows really changed: the job poll runs every second
    // and must not reset the user's scroll position or selection.
    let (entries_sig, jobs_sig, folders_sig, counts) = PANEL.with_borrow(|p| {
        let Some(p) = p else { return (String::new(), String::new(), String::new(), (0, 0, 0)) };
        let entries_sig = display_rows().iter().map(|r| format!("{}:{}:{}:{}", r.id, r.name, r.size, r.trashed)).collect::<String>();
        let jobs_sig = p.jobs.iter().map(|j| format!("{}:{}:{}:{}", j.id, j.state, j.pct(), j.error)).collect::<String>();
        let folders_sig = p.folders.iter().map(|f| format!("{:?}:{}:{:?}:{}:{}:{}", f.path, f.enabled, f.mode, f.hour, f.minute, f.last_run)).collect::<String>();
        (entries_sig, jobs_sig, folders_sig, (display_rows().len(), p.jobs.len(), p.folders.len()))
    });
    let changed = PANEL.with_borrow_mut(|p| match p {
        Some(p) => {
            let changed = (p.sig_entries != entries_sig, p.sig_jobs != jobs_sig, p.sig_folders != folders_sig);
            p.sig_entries = entries_sig;
            p.sig_jobs = jobs_sig;
            p.sig_folders = folders_sig;
            changed
        }
        None => (false, false, false),
    });
    if changed.0 {
        fill_list(win, ID_ENTRIES, counts.0);
    } else {
        InvalidateRect(GetDlgItem(win, ID_ENTRIES as i32), ptr::null(), 0);
    }
    if changed.1 {
        fill_list(win, ID_JOBS, counts.1);
    } else {
        InvalidateRect(GetDlgItem(win, ID_JOBS as i32), ptr::null(), 0);
    }
    if changed.2 {
        fill_list(win, ID_BACKUP_LIST, counts.2);
    }
    refresh_controls(win);
    // The status line counts these rows and the running transfer, so it follows them.
    let root = GetAncestor(win, GA_ROOT);
    if !root.is_null() {
        ui::status_dirty(root);
    }
}

/// Show the form or the files, and enable only what can work right now.
unsafe fn refresh_controls(win: HWND) {
    let on = rs_cloud::settings::load().enabled;
    let signed = signed_in();
    for id in [ID_ENABLE, ID_ENABLE2] {
        let item = GetDlgItem(win, id as i32);
        if !item.is_null() {
            SendMessageW(item, BM_SETCHECK, usize::from(on), 0);
        }
    }
    let login_ids = [ID_API_ID, ID_API_HASH, ID_SAVE, ID_DELETE, ID_PHONE, ID_SEND_CODE, ID_CODE, ID_SIGN_IN, ID_PASSWORD, 201, 202, 203, 204, 205];
    for id in login_ids {
        let item = GetDlgItem(win, id as i32);
        if !item.is_null() {
            ShowWindow(item, if signed { SW_HIDE } else { SW_SHOW });
        }
    }
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(win, &mut client);
    let enable2 = GetDlgItem(win, ID_ENABLE2 as i32);
    if !enable2.is_null() {
        // The form carries its own switch only while the side panel (with the other
        // switch) is not on screen: narrow drawer closed, or panel hidden by the user.
        let (side_shown, drawer_open) = PANEL.with_borrow(|p| p.as_ref().map_or((true, false), |p| (p.side_shown, p.drawer_open)));
        ShowWindow(enable2, if !signed && !panel_geo(client.right, side_shown, drawer_open, ui::scale()).show_side { SW_SHOW } else { SW_HIDE });
    }
    let entries = GetDlgItem(win, ID_ENTRIES as i32);
    if !entries.is_null() {
        ShowWindow(entries, if signed { SW_SHOW } else { SW_HIDE });
    }
    let trash_view = is_trash(&cur_dir());
    let entry_sel = selected_entry(win).is_some();
    let job_sel = selected(win, ID_JOBS).and_then(|i| PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.jobs.get(i).cloned())));
    let folder = selected_folder(win).and_then(|i| PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.folders.get(i).cloned())));
    let folder_sel = folder.is_some();
    let enable = |id: usize, yes: bool| {
        let item = GetDlgItem(win, id as i32);
        if !item.is_null() {
            EnableWindow(item, i32::from(yes));
        }
    };
    enable(ID_UPLOAD, signed && !trash_view);
    enable(ID_DOWNLOAD, signed && entry_sel);
    enable(ID_TRASH, signed && entry_sel);
    enable(ID_PURGE, signed && entry_sel && trash_view);
    enable(ID_REFRESH, on);
    enable(ID_PANEL, true); // auto backup, transfers and the account are always one click away
    enable(ID_MORE, true);
    enable(ID_PANEL_CLOSE, true);
    let purge = GetDlgItem(win, ID_PURGE as i32);
    if !purge.is_null() {
        ShowWindow(purge, if trash_view { SW_SHOW } else { SW_HIDE }); // only the trash can delete for good
    }
    enable(ID_SIGN_OUT, signed);
    enable(ID_JOB_PAUSE, job_sel.as_ref().is_some_and(|j| matches!(j.state.as_str(), "active" | "queued")));
    enable(ID_JOB_RESUME, job_sel.as_ref().is_some_and(|j| j.state == "paused"));
    enable(ID_JOB_CANCEL, job_sel.as_ref().is_some_and(|j| j.running()));
    enable(ID_BACKUP_ADD, true);
    enable(ID_BACKUP_REMOVE, folder_sel);
    enable(ID_BACKUP_TOGGLE, folder_sel);
    enable(ID_BACKUP_MODE, folder_sel);
    // The daily time only means something on the daily schedule; on the other
    // schedules it is disabled instead of silently storing a time nothing uses.
    enable(ID_BACKUP_TIME, folder.as_ref().is_some_and(|f| f.mode == Mode::Daily));
    enable(ID_BACKUP_NOW, folder_sel && backup_armed());
    // The schedule button carries the chosen folder's schedule, so what is set is
    // readable without opening anything; choosing it moves to the next schedule.
    let mode_btn = GetDlgItem(win, ID_BACKUP_MODE as i32);
    if !mode_btn.is_null() {
        let text = folder.as_ref().map_or_else(|| when_to_copy_text().to_string(), mode_text);
        SetWindowTextW(mode_btn, w(&text).as_ptr());
    }
    if let Some(folder) = &folder {
        let time = GetDlgItem(win, ID_BACKUP_TIME as i32);
        if !time.is_null() && GetFocus() != time {
            SetWindowTextW(time, w(&format!("{:02}:{:02}", folder.hour, folder.minute)).as_ptr());
        }
    }
    // Auto backup setup is visible in the panel itself: an empty-state note where
    // the folders will be, and one status line under the controls.
    let folders_empty = PANEL.with_borrow(|p| p.as_ref().is_none_or(|p| p.folders.is_empty()));
    let (side_shown, drawer_open) = PANEL.with_borrow(|p| p.as_ref().map_or((true, false), |p| (p.side_shown, p.drawer_open)));
    let side_up = panel_geo(client.right, side_shown, drawer_open, ui::scale()).show_side;
    let hint = GetDlgItem(win, ID_BACKUP_HINT as i32);
    if !hint.is_null() {
        ShowWindow(hint, if side_up && folders_empty { SW_SHOW } else { SW_HIDE });
        if side_up && folders_empty {
            BringWindowToTop(hint);
        }
    }
    let backup_status = GetDlgItem(win, ID_BACKUP_STATUS as i32);
    if !backup_status.is_null() {
        SetWindowTextW(backup_status, w(&backup_status_text(win)).as_ptr());
    }
    let trash_btn = GetDlgItem(win, ID_TRASH as i32);
    if !trash_btn.is_null() {
        SetWindowTextW(trash_btn, w(if trash_view { restore_text() } else { trash_text() }).as_ptr());
    }
    let account = GetDlgItem(win, ID_ACCOUNT as i32);
    if !account.is_null() {
        let text = if !on {
            off_text().to_string()
        } else if signed {
            t!(
                "Подключено. Личное пространство TeleDrive в Telegram.",
                "Connected. Your private TeleDrive space in Telegram.",
                ja: "接続済み。Telegram 内の非公開 TeleDrive スペースです。",
                pt: "Conectado. Seu espaço privado TeleDrive no Telegram.",
                zh: "已连接。Telegram 中您的私人 TeleDrive 空间。",
                cs: "Připojeno. Váš soukromý prostor TeleDrive v Telegramu.",
                es: "Conectado. Tu espacio privado TeleDrive en Telegram.",
                de: "Verbunden. Ihr privater TeleDrive-Bereich in Telegram.",
                fr: "Connecté. Votre espace privé TeleDrive sur Telegram.",
                tr: "Bağlı. Telegram'daki özel TeleDrive alanınız.",
                tw: "已連線。Telegram 中您的私人 TeleDrive 空間。",
                ko: "연결됨. Telegram의 비공개 TeleDrive 공간입니다."
            )
            .into()
        } else {
            t!(
                "Не подключено. Войдите слева, чтобы видеть файлы.",
                "Not connected. Sign in on the left to see your files.",
                ja: "未接続です。左でサインインするとファイルが見えます。",
                pt: "Não conectado. Entre à esquerda para ver seus arquivos.",
                zh: "未连接。在左侧登录即可查看文件。",
                cs: "Nepřipojeno. Přihlaste se vlevo, abyste viděli soubory.",
                es: "Sin conexión. Inicia sesión a la izquierda para ver tus archivos.",
                de: "Nicht verbunden. Links anmelden, um Dateien zu sehen.",
                fr: "Non connecté. Connectez-vous à gauche pour voir vos fichiers.",
                tr: "Bağlı değil. Dosyalarınızı görmek için soldan giriş yapın.",
                tw: "未連線。在左側登入即可查看檔案。",
                ko: "연결되지 않았습니다. 왼쪽에서 로그인하면 파일이 보입니다."
            )
            .into()
        };
        SetWindowTextW(account, w(&text).as_ptr());
    }
    InvalidateRect(win, ptr::null(), 0);
}

unsafe fn selected_entry(win: HWND) -> Option<u64> {
    let sel = selected(win, ID_ENTRIES)?;
    display_rows().get(sel).map(|r| r.id).filter(|id| *id != 0)
}
unsafe fn selected_job(win: HWND) -> Option<u64> {
    let sel = selected(win, ID_JOBS)?;
    PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.jobs.get(sel).map(|j| j.id)))
}
unsafe fn selected_folder(win: HWND) -> Option<usize> {
    let sel = selected(win, ID_BACKUP_LIST)?;
    PANEL.with_borrow(|p| p.as_ref().and_then(|p| (sel < p.folders.len()).then_some(sel)))
}

// ---------- auto backup: watcher, schedule, copies ----------

/// Walk the given folders on a worker and report the files that changed. The walk can be
/// long on a big folder, so it never runs on the window thread.
unsafe fn scan_folders(win: HWND, folders: Vec<Folder>) {
    if !backup_armed() || folders.is_empty() {
        return;
    }
    let state = PANEL.with_borrow(|p| p.as_ref().map(|p| p.state.clone())).unwrap_or_default();
    let win_isize = win as isize;
    std::thread::spawn(move || {
        let mut found = Vec::new();
        for folder in &folders {
            let mut stack = vec![folder.path.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let path = entry.path();
                    let Ok(meta) = entry.metadata() else { continue };
                    if meta.is_dir() {
                        // Links and junctions are not followed: a backup must not wander
                        // out of the folder the user picked, or loop forever.
                        if entry.file_type().is_ok_and(|t| !t.is_symlink()) {
                            stack.push(path);
                        }
                        continue;
                    }
                    if !meta.is_file() {
                        continue;
                    }
                    let modified = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs() as i64);
                    if state.changed(&path, meta.len(), modified) {
                        if let Some(name) = backup::drive_name(folder, &path) {
                            found.push(Found { folder: folder.path.clone(), path, size: meta.len(), modified, name });
                        }
                    }
                }
            }
        }
        unsafe { PostMessageW(win_isize as HWND, WM_BACKUP_FOUND, 0, Box::into_raw(Box::new(found)) as isize) };
    });
}

/// Start a copy run for folders (a scan, then uploads of what changed).
unsafe fn backup_run(win: HWND, folders: Vec<Folder>) {
    if !backup_armed() {
        return;
    }
    let folders: Vec<Folder> = folders.into_iter().filter(|f| f.enabled).collect();
    if folders.is_empty() {
        return;
    }
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            for f in &folders {
                if !p.backup_runs.contains(&f.path) {
                    p.backup_runs.push(f.path.clone());
                }
            }
        }
    });
    scan_folders(win, folders);
}

/// Send queued copies, at most two at a time, so a big folder does not flood the drive.
unsafe fn backup_feed(win: HWND) {
    if !backup_armed() {
        return;
    }
    loop {
        let next = PANEL.with_borrow_mut(|p| {
            let p = p.as_mut()?;
            if p.backup_jobs.len() + p.backup_sent.len() >= 2 {
                return None;
            }
            let found = p.backup_queue.pop_front()?;
            p.backup_sent.push_back(found.clone());
            Some(found)
        });
        let Some(found) = next else { break };
        send_as(Request::Upload { path: found.path.to_string_lossy().into_owned(), name: found.name.clone() }, true);
    }
    let _ = win;
}

/// A copy run for a folder is over when nothing of it is queued or uploading: stamp it.
fn backup_finish_runs() {
    let done: Vec<PathBuf> = PANEL.with_borrow_mut(|p| {
        let Some(p) = p else { return Vec::new() };
        let busy = |path: &PathBuf, p: &Panel| {
            p.backup_queue.iter().any(|f| &f.folder == path)
                || p.backup_sent.iter().any(|f| &f.folder == path)
                || p.backup_jobs.iter().any(|(_, f)| &f.folder == path)
        };
        let done: Vec<PathBuf> = p.backup_runs.iter().filter(|path| !busy(path, p)).cloned().collect();
        p.backup_runs.retain(|path| !done.contains(path));
        if !done.is_empty() {
            let now = now_unix();
            for folder in &mut p.folders {
                if done.contains(&folder.path) {
                    folder.last_run = now;
                }
            }
            let _ = backup::save_folders(&p.folders);
        }
        done
    });
    let _ = done;
}

/// Watch on-change folders with the system folder watcher. One thread per folder; it
/// posts to the view and the view debounces, so a save storm is one scan.
unsafe fn start_watchers(win: HWND) {
    stop_watchers();
    if !backup_armed() {
        return;
    }
    let folders: Vec<PathBuf> = PANEL.with_borrow(|p| {
        p.as_ref().map_or(Vec::new(), |p| {
            p.folders.iter().filter(|f| f.enabled && f.mode == Mode::OnChange).map(|f| f.path.clone()).collect()
        })
    });
    for folder in folders {
        let win_isize = win as isize;
        let path = folder.clone();
        let handle_slot = std::sync::Arc::new(std::sync::Mutex::new(0isize));
        let slot = handle_slot.clone();
        let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = stop_flag.clone();
        std::thread::spawn(move || {
            use windows_sys::Win32::Storage::FileSystem::{
                CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED,
                FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY,
                FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
                FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            };
            let _ = (FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME);
            let dir = unsafe {
                CreateFileW(
                    w(&path.to_string_lossy()).as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    ptr::null_mut(),
                )
            };
            if dir.is_null() || dir as isize == -1 {
                return;
            }
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                unsafe { CloseHandle(dir) };
                return;
            }
            if let Ok(mut slot) = slot.lock() {
                *slot = dir as isize;
            }
            let mut buffer = [0u8; 8192];
            loop {
                let mut returned = 0u32;
                let ok = unsafe {
                    ReadDirectoryChangesW(
                        dir,
                        buffer.as_mut_ptr().cast(),
                        buffer.len() as u32,
                        1, // the whole subtree
                        FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                        &mut returned,
                        ptr::null_mut(),
                        None,
                    )
                };
                if ok == 0 {
                    break; // cancelled or the folder went away
                }
                unsafe { PostMessageW(win_isize as HWND, WM_BACKUP_CHANGED, 0, 0) };
            }
            if let Ok(mut slot) = slot.lock() {
                *slot = 0;
            }
            unsafe { CloseHandle(dir) };
        });
        // The thread publishes its handle into the slot; keep the slot with the panel so
        // stopping can cancel the blocking read.
        PANEL.with_borrow_mut(|p| {
            if let Some(p) = p {
                p.watchers.push((folder, 0));
            }
        });
        WATCH_SLOTS.with_borrow_mut(|slots| slots.push((handle_slot, stop_flag)));
    }
}

thread_local! {
    static WATCH_SLOTS: RefCell<Vec<(std::sync::Arc<std::sync::Mutex<isize>>, std::sync::Arc<std::sync::atomic::AtomicBool>)>> = const { RefCell::new(Vec::new()) };
}

fn stop_watchers() {
    let slots = WATCH_SLOTS.with_borrow_mut(std::mem::take);
    for (slot, stop) in slots {
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(handle) = slot.lock() {
            if *handle != 0 {
                unsafe {
                    windows_sys::Win32::System::IO::CancelIoEx(*handle as _, ptr::null());
                }
            }
        }
    }
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.watchers.clear();
        }
    });
}

/// Local calendar reading for the daily schedule: (day number, minute of day).
unsafe fn local_now() -> (i64, u32) {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let mut st: SYSTEMTIME = std::mem::zeroed();
    GetLocalTime(&mut st);
    let days = {
        let (y, m, d) = (i64::from(st.wYear), i64::from(st.wMonth), i64::from(st.wDay));
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    };
    (days, u32::from(st.wHour) * 60 + u32::from(st.wMinute))
}

fn local_offset_secs() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    let kind = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if kind == 2 { tz.DaylightBias } else { tz.StandardBias };
    i64::from(bias) * 60
}

fn local_day_of(unix: i64) -> i64 {
    if unix <= 0 {
        return -1;
    }
    // Close enough for a daily stamp: the local offset rarely moves the day, and a run a
    // little early or late is still one run that day.
    (unix - local_offset_secs()).div_euclid(86_400)
}

/// Daily folders whose time has come (checked on the timer, and once at sign-in so a PC
/// that was off at the scheduled time catches up).
unsafe fn backup_daily_check(win: HWND) {
    if !backup_armed() {
        return;
    }
    let (day, minute) = local_now();
    let due: Vec<Folder> = PANEL.with_borrow(|p| {
        p.as_ref().map_or(Vec::new(), |p| {
            p.folders
                .iter()
                .filter(|f| backup::daily_due(f, day, minute, local_day_of(f.last_run)))
                .filter(|f| !p.backup_runs.contains(&f.path))
                .cloned()
                .collect()
        })
    });
    if !due.is_empty() {
        backup_run(win, due);
    }
}

/// After sign-in: watch what should be watched, copy what changed while we were away,
/// and catch up daily folders.
unsafe fn backup_start(win: HWND) {
    if !backup_armed() {
        return;
    }
    start_watchers(win);
    let on_change: Vec<Folder> = PANEL.with_borrow(|p| {
        p.as_ref().map_or(Vec::new(), |p| {
            p.folders.iter().filter(|f| f.enabled && f.mode == Mode::OnChange).cloned().collect()
        })
    });
    backup_run(win, on_change);
    backup_daily_check(win);
    refresh_lists(win);
}

fn save_folders() {
    PANEL.with_borrow(|p| {
        if let Some(p) = p {
            let _ = backup::save_folders(&p.folders);
        }
    });
}

// ---------- answers from the helper ----------

unsafe fn on_response(win: HWND, kind: Kind, resp: Response) {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.in_flight = p.in_flight.saturating_sub(1);
        }
    });
    match resp {
        Response::Err { code, message } => {
            if code == "not-connected" || code == "helper-missing" {
                set_status(win, t!(
                    "В этой версии TeleDrive пока не может подключиться к Telegram.",
                    "TeleDrive cannot connect to Telegram in this version yet.",
                    ja: "このバージョンでは TeleDrive はまだ Telegram に接続できません。",
                    pt: "O TeleDrive ainda não consegue se conectar ao Telegram nesta versão.",
                    zh: "此版本中 TeleDrive 尚无法连接 Telegram。",
                    cs: "TeleDrive se v této verzi zatím nemůže připojit k Telegramu.",
                    es: "TeleDrive aún no puede conectarse a Telegram en esta versión.",
                    de: "TeleDrive kann sich in dieser Version noch nicht mit Telegram verbinden.",
                    fr: "TeleDrive ne peut pas encore se connecter à Telegram dans cette version.",
                    tr: "TeleDrive bu sürümde henüz Telegram'a bağlanamıyor.",
                    tw: "此版本中 TeleDrive 尚無法連線 Telegram。",
                    ko: "이 버전에서는 TeleDrive가 아직 Telegram에 연결할 수 없습니다."
                ));
                refresh_controls(win);
                return;
            }
            if matches!(code.as_str(), "code-expired" | "too-many-attempts" | "sign-up-required" | "session-revoked" | "not-signed-in") {
                stop_watchers();
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.auth = "signed-out".into();
                        p.auto_listed = false;
                    }
                });
            }
            if kind == Kind::BackupUpload {
                // The copy never started; forget it here and let the next run try again.
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.backup_sent.pop_front();
                    }
                });
                backup_finish_runs();
            }
            set_status(win, &tf!(
                "Не получилось: {}",
                "That did not work: {}",
                ja: "うまくいきませんでした: {}",
                pt: "Não deu certo: {}",
                zh: "没有成功：{}",
                cs: "Nepovedlo se: {}",
                es: "No funcionó: {}",
                de: "Das hat nicht geklappt: {}",
                fr: "Cela n'a pas fonctionné : {}",
                tr: "Olmadı: {}",
                tw: "沒有成功：{}",
                ko: "잘되지 않았습니다: {}",
                error_text(&code, &message)
            ));
            refresh_lists(win);
        }
        Response::Ok(fields) => {
            let ok = Response::Ok(fields.clone());
            let pairs = rs_cloud::ipc::fields(&ok);
            if let Some(auth) = field(&pairs, "auth") {
                let was = signed_in();
                let changed = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.auth != auth));
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.auth = auth.to_string();
                    }
                });
                if auth == "signed-in" {
                    if changed || kind == Kind::Auth {
                        set_status(win, &auth_status(auth, field(&pairs, "phone"), field(&pairs, "hint")));
                    }
                    if kind == Kind::Auth || !was {
                        send(Request::List { trashed: is_trash(&cur_dir()), refresh: true });
                        send(Request::Jobs);
                    }
                    if !was {
                        backup_start(win);
                    }
                } else {
                    if was {
                        stop_watchers();
                        PANEL.with_borrow_mut(|p| {
                            if let Some(p) = p {
                                p.backup_queue.clear();
                                p.backup_sent.clear();
                                p.backup_jobs.clear();
                                p.backup_runs.clear();
                                p.entries.clear();
                                p.jobs.clear();
                            }
                        });
                    }
                    if changed || kind == Kind::Auth {
                        set_status(win, &auth_status(auth, field(&pairs, "phone"), field(&pairs, "hint")));
                    }
                }
            }
            match kind {
                Kind::Status => {
                    // A stored sign-in + opening the drive = show the files. Connecting
                    // here is the explicit act of opening TeleDrive, not background work.
                    let should_list = field(&pairs, "session") == Some("stored")
                        && PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| !p.auto_listed && p.auth != "signed-in"));
                    if should_list {
                        PANEL.with_borrow_mut(|p| {
                            if let Some(p) = p {
                                p.auto_listed = true;
                            }
                        });
                        send(Request::List { trashed: is_trash(&cur_dir()), refresh: true });
                        send(Request::Jobs);
                    } else if field(&pairs, "credentials") == Some("none") {
                        set_status(win, t!(
                            "Сначала сохраните api_id и api_hash с my.telegram.org.",
                            "First save your api_id and api_hash from my.telegram.org.",
                            ja: "まず my.telegram.org の api_id と api_hash を保存してください。",
                            pt: "Primeiro salve seu api_id e api_hash de my.telegram.org.",
                            zh: "请先保存 my.telegram.org 的 api_id 和 api_hash。",
                            cs: "Nejprve uložte api_id a api_hash z my.telegram.org.",
                            es: "Primero guarda tu api_id y api_hash de my.telegram.org.",
                            de: "Zuerst api_id und api_hash von my.telegram.org speichern.",
                            fr: "Enregistrez d'abord votre api_id et api_hash depuis my.telegram.org.",
                            tr: "Önce my.telegram.org adresinden api_id ve api_hash değerlerini kaydedin.",
                            tw: "請先儲存 my.telegram.org 的 api_id 和 api_hash。",
                            ko: "먼저 my.telegram.org의 api_id와 api_hash를 저장하세요."
                        ));
                    }
                }
                Kind::List => {
                    let mut rows = Vec::new();
                    for f in &fields {
                        let parts: Vec<&str> = f.split('\t').collect();
                        if parts.len() >= 6 && parts[0] == "entry" {
                            if let Ok(id) = parts[1].parse::<u64>() {
                                let size: u64 = parts[3].parse().unwrap_or(0);
                                rows.push(EntryRow {
                                    id,
                                    name: parts[2].to_string(),
                                    size,
                                    modified: parts[4].parse().unwrap_or(0),
                                    trashed: parts[5] == "1",
                                    chunks: parts.get(6).and_then(|c| c.parse().ok()).unwrap_or_else(|| size.div_ceil(CHUNK)),
                                });
                            }
                        }
                    }
                    PANEL.with_borrow_mut(|p| {
                        if let Some(p) = p {
                            p.entries = rows;
                        }
                    });
                    if let Some(orphans) = field(&pairs, "orphans") {
                        if orphans != "0" {
                            set_status(win, &tf!(
                                "Вы вошли. Осталось незавершённых загрузок: {} — они не удалены и ничему не мешают.",
                                "Signed in. Unfinished uploads left over: {} — they were not deleted and do not get in the way.",
                                ja: "サインイン済み。未完了のアップロードが {} 件残っています。削除されておらず、邪魔にもなりません。",
                                pt: "Login feito. Envios inacabados restantes: {} — não foram excluídos e não atrapalham.",
                                zh: "已登录。剩余未完成的上传：{} — 它们未被删除，也不碍事。",
                                cs: "Přihlášeno. Zbylých nedokončených nahrávání: {} — nebyla smazána a ničemu nevadí.",
                                es: "Sesión iniciada. Subidas sin terminar restantes: {} — no se eliminaron y no estorban.",
                                de: "Angemeldet. Übrige unfertige Uploads: {} — sie wurden nicht gelöscht und stören nicht.",
                                fr: "Connecté. Envois inachevés restants : {} — ils n'ont pas été supprimés et ne gênent pas.",
                                tr: "Giriş yapıldı. Kalan yarım yükleme: {} — silinmediler ve engel olmuyorlar.",
                                tw: "已登入。剩餘未完成的上傳：{} — 它們未被刪除，也不礙事。",
                                ko: "로그인했습니다. 남은 미완성 업로드: {} — 삭제되지 않았고 방해되지도 않습니다.",
                                orphans
                            ));
                        }
                    }
                }
                Kind::Jobs => {
                    let mut rows = Vec::new();
                    let mut newly_done = false;
                    for f in &fields {
                        let parts: Vec<&str> = f.split('\t').collect();
                        if parts.len() == 8 && parts[0] == "job" {
                            if let Ok(id) = parts[1].parse::<u64>() {
                                let job = JobRow {
                                    id,
                                    upload: parts[2] == "upload",
                                    state: parts[3].to_string(),
                                    done: parts[4].parse().unwrap_or(0),
                                    total: parts[5].parse().unwrap_or(0),
                                    name: parts[6].to_string(),
                                    error: parts[7].to_string(),
                                };
                                if job.state == "done" {
                                    newly_done |= PANEL.with_borrow_mut(|p| match p {
                                        Some(p) if !p.done_seen.contains(&id) => {
                                            p.done_seen.push(id);
                                            true
                                        }
                                        _ => false,
                                    });
                                }
                                rows.push(job);
                            }
                        }
                    }
                    // Backup copies that finished are remembered; failed ones are tried
                    // again on the next run, never silently forgotten.
                    let mut state_dirty = false;
                    PANEL.with_borrow_mut(|p| {
                        if let Some(p) = p {
                            p.jobs = rows.clone();
                            let mut still = Vec::new();
                            for (job_id, found) in std::mem::take(&mut p.backup_jobs) {
                                match rows.iter().find(|j| j.id == job_id).map(|j| j.state.as_str()) {
                                    Some("done") => {
                                        p.state.mark(&found.path, found.size, found.modified);
                                        state_dirty = true;
                                    }
                                    Some("failed" | "cancelled") => {}
                                    _ => still.push((job_id, found)),
                                }
                            }
                            p.backup_jobs = still;
                        }
                    });
                    if state_dirty {
                        PANEL.with_borrow(|p| {
                            if let Some(p) = p {
                                let _ = backup::save_state(&p.state);
                            }
                        });
                    }
                    publish_island_activity(&rows); // the Dynamic Island shows the top transfer and the backup
                    backup_finish_runs();
                    backup_feed(win);
                    publish_island_activity(&rows); // feeding may have queued the next backup copies
                    if newly_done && signed_in() {
                        // A finished copy changes the listing; show it without making
                        // the user press Refresh (the saved list, no rescan).
                        send(Request::List { trashed: is_trash(&cur_dir()), refresh: false });
                    }
                }
                Kind::Transfer => {
                    send(Request::List { trashed: is_trash(&cur_dir()), refresh: false });
                    send(Request::Jobs);
                }
                Kind::BackupUpload => {
                    let job_id = field(&pairs, "job").and_then(|v| v.parse::<u64>().ok());
                    PANEL.with_borrow_mut(|p| {
                        if let Some(p) = p {
                            if let Some(found) = p.backup_sent.pop_front() {
                                if let Some(job_id) = job_id {
                                    p.backup_jobs.push((job_id, found));
                                }
                            }
                        }
                    });
                    send(Request::Jobs);
                }
                Kind::JobCtl => send(Request::Jobs),
                _ => {}
            }
            refresh_lists(win);
        }
    }
}

// ---------- drawn icons (vectors in the explorer style, no emoji, no glyph font) ----------

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Upload,
    Download,
    Trash,
    Restore,
    Refresh,
    Folder,
    Cloud,
    Plus,
    Minus,
    Pause,
    Play,
    Cancel,
    Backup,
    Account,
    File,
    More,
}

unsafe fn pen(dc: isize, color: u32, width: i32) -> isize {
    let p = CreatePen(PS_SOLID, width.max(1), color);
    SelectObject(dc as _, p) as isize
}
unsafe fn line(dc: isize, x0: i32, y0: i32, x1: i32, y1: i32) {
    MoveToEx(dc as _, x0, y0, ptr::null_mut());
    LineTo(dc as _, x1, y1);
}

/// Draw `icon` inside `r` in `color`. Simple strokes, like the explorer toolbar.
unsafe fn draw_icon(dc: isize, icon: Icon, r: RECT, color: u32) {
    let (x, y) = (r.left, r.top);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let cx = x + w / 2;
    let old_pen = pen(dc, color, sc(2).max(1));
    let old_brush = SelectObject(dc as _, GetStockObject(5)) as isize; // NULL_BRUSH
    match icon {
        Icon::Upload | Icon::Download => {
            let up = icon == Icon::Upload;
            let (tip, tail) = if up { (y + sc(3), y + h - sc(8)) } else { (y + h - sc(8), y + sc(3)) };
            line(dc, cx, tail, cx, tip);
            let dir = if up { sc(6) } else { -sc(6) };
            line(dc, cx - sc(5), tip + dir, cx, tip);
            line(dc, cx + sc(5), tip + dir, cx, tip);
            line(dc, x + sc(3), y + h - sc(3), x + w - sc(3), y + h - sc(3));
        }
        Icon::Trash => {
            line(dc, x + sc(3), y + sc(6), x + w - sc(3), y + sc(6));
            line(dc, cx - sc(4), y + sc(6), cx - sc(4), y + sc(3));
            line(dc, cx + sc(4), y + sc(6), cx + sc(4), y + sc(3));
            line(dc, cx - sc(4), y + sc(3), cx + sc(4), y + sc(3));
            let pts = [
                POINT { x: x + sc(5), y: y + sc(6) },
                POINT { x: x + w - sc(5), y: y + sc(6) },
                POINT { x: x + w - sc(7), y: y + h - sc(3) },
                POINT { x: x + sc(7), y: y + h - sc(3) },
            ];
            Polygon(dc as _, pts.as_ptr(), pts.len() as i32);
            line(dc, cx, y + sc(10), cx, y + h - sc(7));
        }
        Icon::Restore | Icon::Refresh | Icon::Backup => {
            // An open circular arrow; Restore points the other way.
            let flip = icon == Icon::Restore;
            let steps = 24;
            let mut prev: Option<(i32, i32)> = None;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let a = (0.35 + t * 1.55) * std::f32::consts::PI;
                let px = cx + ((w / 2 - sc(3)) as f32 * a.cos() * if flip { -1.0 } else { 1.0 }) as i32;
                let py = y + h / 2 + ((h / 2 - sc(3)) as f32 * a.sin()) as i32;
                if let Some((ox, oy)) = prev {
                    line(dc, ox, oy, px, py);
                }
                prev = Some((px, py));
            }
            if let Some((ex, ey)) = prev {
                let s = if flip { -1 } else { 1 };
                line(dc, ex, ey, ex - s * sc(6), ey - sc(1));
                line(dc, ex, ey, ex - s * sc(1), ey + sc(6));
            }
            if icon == Icon::Backup {
                line(dc, cx, y + h / 2 - sc(4), cx, y + h / 2 + sc(2));
                line(dc, cx - sc(3), y + h / 2 - sc(1), cx, y + h / 2 + sc(2));
                line(dc, cx + sc(3), y + h / 2 - sc(1), cx, y + h / 2 + sc(2));
            }
        }
        Icon::Folder => {
            let pts = [
                POINT { x: x + sc(2), y: y + sc(6) },
                POINT { x: x + sc(9), y: y + sc(6) },
                POINT { x: x + sc(12), y: y + sc(9) },
                POINT { x: x + w - sc(2), y: y + sc(9) },
                POINT { x: x + w - sc(2), y: y + h - sc(4) },
                POINT { x: x + sc(2), y: y + h - sc(4) },
            ];
            Polygon(dc as _, pts.as_ptr(), pts.len() as i32);
        }
        Icon::Cloud => {
            Ellipse(dc as _, x + sc(2), y + sc(9), x + sc(14), y + h - sc(4));
            Ellipse(dc as _, x + sc(8), y + sc(4), x + w - sc(6), y + h - sc(4));
            Ellipse(dc as _, x + w - sc(14), y + sc(10), x + w - sc(2), y + h - sc(4));
            line(dc, x + sc(5), y + h - sc(4), x + w - sc(5), y + h - sc(4));
        }
        Icon::Plus => {
            line(dc, cx, y + sc(4), cx, y + h - sc(4));
            line(dc, x + sc(4), y + h / 2, x + w - sc(4), y + h / 2);
        }
        Icon::Minus => line(dc, x + sc(4), y + h / 2, x + w - sc(4), y + h / 2),
        Icon::Pause => {
            line(dc, cx - sc(4), y + sc(4), cx - sc(4), y + h - sc(4));
            line(dc, cx + sc(4), y + sc(4), cx + sc(4), y + h - sc(4));
        }
        Icon::Play => {
            let pts = [
                POINT { x: x + sc(7), y: y + sc(4) },
                POINT { x: x + w - sc(5), y: y + h / 2 },
                POINT { x: x + sc(7), y: y + h - sc(4) },
            ];
            Polygon(dc as _, pts.as_ptr(), pts.len() as i32);
        }
        Icon::Cancel => {
            line(dc, x + sc(5), y + sc(5), x + w - sc(5), y + h - sc(5));
            line(dc, x + w - sc(5), y + sc(5), x + sc(5), y + h - sc(5));
        }
        Icon::Account => {
            Ellipse(dc as _, cx - sc(4), y + sc(3), cx + sc(4), y + sc(11));
            Ellipse(dc as _, x + sc(3), y + sc(12), x + w - sc(3), y + h + sc(4));
        }
        Icon::More => {
            // Three dots, drawn as small filled circles.
            let brush = CreateSolidBrush(color);
            let old = SelectObject(dc as _, brush);
            for dx in [-sc(7), 0, sc(7)] {
                Ellipse(dc as _, cx + dx - sc(2), y + h / 2 - sc(2), cx + dx + sc(2), y + h / 2 + sc(2));
            }
            SelectObject(dc as _, old);
            DeleteObject(brush);
        }
        Icon::File => {
            let pts = [
                POINT { x: x + sc(5), y: y + sc(2) },
                POINT { x: x + w - sc(9), y: y + sc(2) },
                POINT { x: x + w - sc(5), y: y + sc(7) },
                POINT { x: x + w - sc(5), y: y + h - sc(2) },
                POINT { x: x + sc(5), y: y + h - sc(2) },
            ];
            Polygon(dc as _, pts.as_ptr(), pts.len() as i32);
            line(dc, x + w - sc(9), y + sc(2), x + w - sc(9), y + sc(7));
            line(dc, x + w - sc(9), y + sc(7), x + w - sc(5), y + sc(7));
        }
    }
    let p = SelectObject(dc as _, old_pen as _);
    DeleteObject(p);
    SelectObject(dc as _, old_brush as _);
}

/// A file's colour band by kind, like the coloured type marks in a file list.
fn file_color(name: &str) -> u32 {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let rgb = |r: u32, g: u32, b: u32| r | g << 8 | b << 16;
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" => rgb(0x8E, 0x44, 0xAD),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" => rgb(0x1E, 0x9E, 0x57),
        "mp3" | "wav" | "flac" | "ogg" => rgb(0xD4, 0x6A, 0x1F),
        "zip" | "rar" | "7z" | "tar" | "gz" => rgb(0xB7, 0x79, 0x00),
        "pdf" => rgb(0xC0, 0x39, 0x2B),
        "doc" | "docx" | "txt" | "md" | "rtf" => rgb(0x2E, 0x6F, 0xC4),
        "xls" | "xlsx" | "csv" => rgb(0x1D, 0x7A, 0x3A),
        "ppt" | "pptx" => rgb(0xC4, 0x4E, 0x1F),
        _ => pal().dim,
    }
}

fn button_icon(id: usize) -> Option<Icon> {
    match id {
        ID_UPLOAD => Some(Icon::Upload),
        ID_DOWNLOAD => Some(Icon::Download),
        ID_TRASH => Some(Icon::Trash),
        ID_PURGE => Some(Icon::Cancel),
        ID_REFRESH => Some(Icon::Refresh),
        ID_BACKUP_ADD => Some(Icon::Plus),
        ID_BACKUP_REMOVE => Some(Icon::Minus),
        ID_BACKUP_NOW => Some(Icon::Backup),
        ID_JOB_PAUSE => Some(Icon::Pause),
        ID_JOB_RESUME => Some(Icon::Play),
        ID_JOB_CANCEL => Some(Icon::Cancel),
        ID_PANEL => Some(Icon::Backup),
        ID_MORE => Some(Icon::More),
        ID_PANEL_CLOSE => Some(Icon::Cancel),
        _ => None,
    }
}

/// Column edges of the file table inside a main area `w` wide: name, original size,
/// in Telegram, status. The edges always land inside `w` and in order, at any width:
/// a narrow pane (split view, small window) shrinks every column instead of pushing
/// the status column off the right edge.
fn columns(w: i32) -> [i32; 5] {
    columns_scaled(w, ui::scale())
}

fn columns_scaled(w: i32, scale: f32) -> [i32; 5] {
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let w = w.max(0);
    let (size, telegram, status) = (s(104), s(168), s(176));
    if w >= s(140) + size + telegram + status {
        let name_end = w - status - telegram - size;
        return [0, name_end, name_end + size, name_end + size + telegram, w];
    }
    // Narrow: the name keeps a readable share, the rest split what is left.
    let name_end = (w * 38 / 100).clamp(0, w);
    let rest = w - name_end;
    let size = rest * 24 / 100;
    let telegram = rest * 36 / 100;
    [0, name_end, name_end + size, name_end + size + telegram, w]
}

unsafe fn draw_text(dc: isize, text: &str, r: RECT, color: u32, flags: u32) {
    use windows_sys::Win32::Graphics::Gdi::{DrawTextW, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER};
    SetBkMode(dc as _, TRANSPARENT as i32);
    SetTextColor(dc as _, color);
    let mut r = r;
    DrawTextW(dc as _, w(text).as_ptr(), -1, &mut r, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

unsafe fn progress_bar(dc: isize, r: RECT, pct: u64) {
    let p = pal();
    ui::fill(dc as _, r, p.line, sc(6));
    let filled = ((r.right - r.left) as u64 * pct.min(100) / 100) as i32;
    if filled > 0 {
        ui::fill(dc as _, RECT { right: r.left + filled, ..r }, p.accent, sc(6));
    }
}

#[repr(C)]
struct DrawItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: isize,
    rc: RECT,
    item_data: usize,
}

/// Explorer-style owner drawing: rounded buttons with drawn icons, table rows with a
/// file picture and columns, backup rows with a switch, transfer rows with progress.
unsafe fn draw_item(lp: LPARAM) {
    use windows_sys::Win32::Graphics::Gdi::{SelectObject, DT_CENTER, DT_LEFT, DT_RIGHT};
    let di = &*(lp as *const DrawItem);
    let p = pal();
    let dc = di.hdc;
    let (font, font_small) = PANEL.with_borrow(|panel| panel.as_ref().map_or((0, 0), |panel| (panel.font, panel.font_small)));
    if font != 0 {
        SelectObject(dc as _, font as _);
    }
    let id = di.ctl_id as usize;
    let selected = di.item_state & ODS_SELECTED != 0;
    let disabled = di.item_state & ODS_DISABLED != 0;
    if id == ID_ENTRIES {
        let rows = display_rows();
        let Some(row) = rows.get(di.item_id as usize) else { return };
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(di.hwnd_item, &mut client);
        let cols = columns(client.right);
        let bg = if selected { p.active } else { p.bg };
        ui::fill(dc as _, RECT { left: di.rc.left + sc(4), right: di.rc.right - sc(4), top: di.rc.top + 1, bottom: di.rc.bottom - 1 }, bg, sc(10));
        if selected {
            ui::fill(dc as _, RECT { left: di.rc.left + sc(4), right: di.rc.left + sc(7), top: di.rc.top + sc(8), bottom: di.rc.bottom - sc(8) }, p.accent, sc(3));
        }
        let icon_r = RECT { left: di.rc.left + sc(12), top: di.rc.top + sc(7), right: di.rc.left + sc(36), bottom: di.rc.bottom - sc(7) };
        draw_icon(dc, Icon::File, icon_r, file_color(&row.name));
        ui::fill(dc as _, RECT { left: icon_r.left + sc(5), right: icon_r.right - sc(5), top: icon_r.bottom - sc(5), bottom: icon_r.bottom - sc(2) }, file_color(&row.name), sc(2));
        draw_text(dc, &row.name, RECT { left: di.rc.left + sc(44), right: cols[1] - sc(8), ..di.rc }, p.text, DT_LEFT);
        draw_text(dc, &fmt_size(row.size), RECT { left: cols[1] + sc(8), right: cols[2] - sc(8), ..di.rc }, p.dim, DT_LEFT);
        draw_text(dc, &pieces_text(row.chunks), RECT { left: cols[2] + sc(8), right: cols[3] - sc(8), ..di.rc }, p.dim, DT_LEFT);
        // Status: progress while a transfer moves this file, else a quiet badge.
        let job = PANEL.with_borrow(|panel| {
            panel.as_ref().and_then(|panel| panel.jobs.iter().find(|j| j.running() && j.name == row.name).cloned())
        });
        let status_r = RECT { left: cols[3] + sc(8), right: cols[4] - sc(10), ..di.rc };
        if let Some(job) = job {
            let label = if job.state == "paused" {
                tf!("Пауза · {}%", "Paused · {}%", ja: "一時停止 · {}%", pt: "Pausado · {}%", zh: "已暂停 · {}%", cs: "Pozastaveno · {}%", es: "Pausado · {}%", de: "Pause · {}%", fr: "En pause · {}%", tr: "Duraklatıldı · {}%", tw: "已暫停 · {}%", ko: "일시 중지 · {}%", job.pct())
            } else if job.upload {
                tf!("Загрузка · {}%", "Uploading · {}%", ja: "アップロード中 · {}%", pt: "Enviando · {}%", zh: "上传中 · {}%", cs: "Nahrávání · {}%", es: "Subiendo · {}%", de: "Hochladen · {}%", fr: "Envoi · {}%", tr: "Yükleniyor · {}%", tw: "上傳中 · {}%", ko: "업로드 중 · {}%", job.pct())
            } else {
                tf!("Скачивание · {}%", "Downloading · {}%", ja: "ダウンロード中 · {}%", pt: "Baixando · {}%", zh: "下载中 · {}%", cs: "Stahování · {}%", es: "Descargando · {}%", de: "Herunterladen · {}%", fr: "Téléchargement · {}%", tr: "İndiriliyor · {}%", tw: "下載中 · {}%", ko: "다운로드 중 · {}%", job.pct())
            };
            draw_text(dc, &label, RECT { bottom: di.rc.top + sc(22), ..status_r }, p.text, DT_LEFT);
            progress_bar(dc, RECT { top: di.rc.top + sc(24), bottom: di.rc.top + sc(30), ..status_r }, job.pct());
        } else {
            let (label, color) = if row.trashed {
                (t!("В корзине", "In trash", ja: "ゴミ箱内", pt: "Na lixeira", zh: "在回收站", cs: "V koši", es: "En la papelera", de: "Im Papierkorb", fr: "À la corbeille", tr: "Çöp kutusunda", tw: "在回收筒", ko: "휴지통에 있음"), rgb_warn())
            } else {
                (t!("Сохранено", "Stored", ja: "保存済み", pt: "Guardado", zh: "已保存", cs: "Uloženo", es: "Guardado", de: "Gespeichert", fr: "Enregistré", tr: "Saklandı", tw: "已儲存", ko: "저장됨"), rgb_ok())
            };
            let badge = RECT { top: di.rc.top + sc(9), bottom: di.rc.bottom - sc(9), right: (status_r.left + sc(104)).min(status_r.right), ..status_r };
            ui::fill(dc as _, badge, p.hover, sc(12));
            draw_text(dc, label, badge, color, DT_CENTER);
            if row.modified > 0 {
                if font_small != 0 {
                    SelectObject(dc as _, font_small as _);
                }
                draw_text(dc, &fmt_date(row.modified), RECT { left: badge.right + sc(6), ..status_r }, p.dim, DT_LEFT);
            }
        }
        return;
    }
    if id == ID_JOBS {
        let job = PANEL.with_borrow(|panel| panel.as_ref().and_then(|panel| panel.jobs.get(di.item_id as usize).cloned()));
        let Some(job) = job else { return };
        let bg = if selected { p.active } else { p.bg };
        ui::fill(dc as _, RECT { left: di.rc.left + sc(2), right: di.rc.right - sc(2), top: di.rc.top + 1, bottom: di.rc.bottom - 1 }, bg, sc(8));
        let icon_r = RECT { left: di.rc.left + sc(6), top: di.rc.top + sc(6), right: di.rc.left + sc(28), bottom: di.rc.top + sc(28) };
        draw_icon(dc, if job.upload { Icon::Upload } else { Icon::Download }, icon_r, if job.state == "failed" { rgb_warn() } else { p.accent });
        draw_text(dc, &job.name, RECT { left: di.rc.left + sc(34), right: di.rc.right - sc(64), top: di.rc.top, bottom: di.rc.top + sc(22) }, p.text, DT_LEFT);
        draw_text(dc, &format!("{}%", job.pct()), RECT { left: di.rc.right - sc(60), right: di.rc.right - sc(8), top: di.rc.top, bottom: di.rc.top + sc(22) }, p.dim, DT_RIGHT);
        if job.running() || job.state == "paused" {
            progress_bar(dc, RECT { left: di.rc.left + sc(34), right: di.rc.right - sc(10), top: di.rc.top + sc(25), bottom: di.rc.top + sc(30) }, job.pct());
        } else {
            if font_small != 0 {
                SelectObject(dc as _, font_small as _);
            }
            let label = if job.error.is_empty() { job_state_text(&job.state).to_string() } else { job.error.clone() };
            draw_text(dc, &label, RECT { left: di.rc.left + sc(34), right: di.rc.right - sc(10), top: di.rc.top + sc(20), bottom: di.rc.bottom }, p.dim, DT_LEFT);
        }
        return;
    }
    if id == ID_BACKUP_LIST {
        let folder = PANEL.with_borrow(|panel| panel.as_ref().and_then(|panel| panel.folders.get(di.item_id as usize).cloned()));
        let Some(folder) = folder else { return };
        let bg = if selected { p.active } else { p.bg };
        ui::fill(dc as _, RECT { left: di.rc.left + sc(2), right: di.rc.right - sc(2), top: di.rc.top + 1, bottom: di.rc.bottom - 1 }, bg, sc(8));
        let icon_r = RECT { left: di.rc.left + sc(6), top: di.rc.top + sc(7), right: di.rc.left + sc(32), bottom: di.rc.bottom - sc(7) };
        draw_icon(dc, Icon::Folder, icon_r, if folder.enabled { p.accent } else { p.dim });
        draw_text(dc, &folder.label(), RECT { left: di.rc.left + sc(38), right: di.rc.right - sc(58), top: di.rc.top + sc(2), bottom: di.rc.top + sc(24) }, p.text, DT_LEFT);
        if font_small != 0 {
            SelectObject(dc as _, font_small as _);
        }
        let last = if folder.last_run > 0 {
            tf!(
                "{} · копия {} {}",
                "{} · copied {} {}",
                ja: "{} · コピー {} {}",
                pt: "{} · cópia {} {}",
                zh: "{} · 副本 {} {}",
                cs: "{} · kopie {} {}",
                es: "{} · copia {} {}",
                de: "{} · Kopie {} {}",
                fr: "{} · copie {} {}",
                tr: "{} · kopya {} {}",
                tw: "{} · 副本 {} {}",
                ko: "{} · 사본 {} {}",
                mode_text(&folder),
                fmt_date(folder.last_run - local_offset_secs()),
                fmt_time(folder.last_run - local_offset_secs())
            )
        } else {
            tf!(
                "{} · ещё не копировалась",
                "{} · not copied yet",
                ja: "{} · まだコピーされていません",
                pt: "{} · ainda não copiado",
                zh: "{} · 尚未复制",
                cs: "{} · zatím nekopírováno",
                es: "{} · aún no copiado",
                de: "{} · noch nicht kopiert",
                fr: "{} · pas encore copié",
                tr: "{} · henüz kopyalanmadı",
                tw: "{} · 尚未複製",
                ko: "{} · 아직 복사되지 않음",
                mode_text(&folder)
            )
        };
        draw_text(dc, &last, RECT { left: di.rc.left + sc(38), right: di.rc.right - sc(58), top: di.rc.top + sc(22), bottom: di.rc.bottom - sc(2) }, p.dim, DT_LEFT);
        // The switch, drawn like the settings switches.
        let sw = RECT { left: di.rc.right - sc(50), right: di.rc.right - sc(10), top: di.rc.top + sc(13), bottom: di.rc.top + sc(33) };
        ui::fill(dc as _, sw, if folder.enabled { p.accent } else { p.line }, sc(20));
        let knob_x = if folder.enabled { sw.right - sc(19) } else { sw.left + sc(3) };
        ui::fill(dc as _, RECT { left: knob_x, right: knob_x + sc(16), top: sw.top + sc(2), bottom: sw.bottom - sc(2) }, 0x00FF_FFFF, sc(16));
        return;
    }
    if id == ID_PANEL_BG {
        // The narrow drawer's background, with the same headings the wide panel paints:
        // it covers the table beneath, so the headings must be drawn here, not by the
        // parent underneath it.
        use windows_sys::Win32::Graphics::Gdi::DT_LEFT;
        ui::fill(dc as _, di.rc, p.bg, 0);
        ui::fill(dc as _, RECT { left: di.rc.left, right: di.rc.left + 1, ..di.rc }, p.line, 0);
        ui::fill(dc as _, RECT { top: di.rc.top, bottom: di.rc.top + 1, ..di.rc }, p.line, 0);
        let parent = GetParent(di.hwnd_item);
        let mut cr: RECT = std::mem::zeroed();
        if !parent.is_null() {
            GetClientRect(parent, &mut cr);
        }
        let block = side_block(cr.bottom, sc(52), ui::scale());
        let font_head = PANEL.with_borrow(|panel| panel.as_ref().map_or(0, |panel| panel.font_head));
        if font_head != 0 {
            SelectObject(dc as _, font_head as _);
        }
        let head = |text: &str, y: i32, icon: Icon| {
            let y = di.rc.top + y - sc(52);
            draw_icon(dc, icon, RECT { left: di.rc.left + sc(16), top: y, right: di.rc.left + sc(40), bottom: y + sc(24) }, p.accent);
            draw_text(dc, text, RECT { left: di.rc.left + sc(46), right: di.rc.right - sc(14), top: y, bottom: y + sc(24) }, p.text, DT_LEFT);
        };
        head(auto_backup_text(), block.head_backup, Icon::Backup);
        head(transfers_text(), block.head_transfers, Icon::Upload);
        head(account_text(), block.head_account, Icon::Account);
        return;
    }
    // Buttons: rounded, accent for the main action, drawn icon plus label. A button the
    // toolbar shrank to icon width draws the icon alone, centred; the label stays as the
    // button's text (and in the overflow menu) so the action keeps its name.
    let primary = id == ID_UPLOAD || id == ID_SIGN_IN;
    let panel_on = id == ID_PANEL && {
        let mut client: RECT = std::mem::zeroed();
        let parent = GetParent(di.hwnd_item);
        !parent.is_null() && GetClientRect(parent, &mut client) != 0 && PANEL.with_borrow(|panel| {
            panel.as_ref().is_some_and(|panel| panel_geo(client.right, panel.side_shown, panel.drawer_open, ui::scale()).show_side)
        })
    };
    let bg = if primary && !disabled {
        p.accent
    } else if panel_on {
        p.active
    } else {
        p.hover
    };
    let fg = if disabled { p.dim } else if primary { 0x00FF_FFFF } else { p.text };
    ui::fill(dc as _, di.rc, bg, sc(10));
    if di.item_state & ODS_FOCUS != 0 {
        let r = RECT { left: di.rc.left + 2, top: di.rc.top + 2, right: di.rc.right - 2, bottom: di.rc.bottom - 2 };
        ui::fill(dc as _, r, bg, sc(8));
    }
    let len = GetWindowTextLengthW(di.hwnd_item);
    let mut text = String::new();
    if len > 0 {
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(di.hwnd_item, buf.as_mut_ptr(), buf.len() as i32);
        text = String::from_utf16_lossy(&buf[..len as usize]);
    }
    let icon_only = di.rc.right - di.rc.left < sc(64) && button_icon(id).is_some();
    let mut text_r = di.rc;
    if let Some(icon) = button_icon(id) {
        let icon_r = if icon_only {
            let cx = (di.rc.left + di.rc.right) / 2;
            RECT { left: cx - sc(11), top: di.rc.top + sc(6), right: cx + sc(11), bottom: di.rc.bottom - sc(6) }
        } else {
            RECT { left: di.rc.left + sc(9), top: di.rc.top + sc(6), right: di.rc.left + sc(31), bottom: di.rc.bottom - sc(6) }
        };
        draw_icon(dc, if id == ID_TRASH && is_trash(&cur_dir()) { Icon::Restore } else { icon }, icon_r, fg);
        text_r.left += sc(34);
    }
    if !icon_only {
        draw_text(dc, &text, text_r, fg, DT_CENTER);
    }
}

fn rgb_ok() -> u32 {
    if winrust_common::style::style().light() { 0x000F_7B0F } else { 0x006F_C76F }
}
fn rgb_warn() -> u32 {
    if winrust_common::style::style().light() { 0x0000_5D9D } else { 0x005F_C8E6 }
}

// ---------- layout and painting ----------

/// Where the side panel lives at this width. Wide: beside the table, taking its width
/// out of the main area. Narrow: a drawer over the table's right edge, below the toolbar,
/// so auto backup, transfers and the account stay reachable instead of vanishing.
#[derive(Clone, Copy, PartialEq, Debug)]
struct PanelGeo {
    main_w: i32,   // table / form area width
    side_x: i32,   // panel left edge (its divider), when shown
    side_w: i32,   // panel width, when shown
    show_side: bool,
    overlay: bool, // drawer over the table rather than a column beside it
}

fn panel_geo(w: i32, side_shown: bool, drawer_open: bool, scale: f32) -> PanelGeo {
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let w = w.max(0);
    if w > s(820) {
        // Beside the table; the user may hide it for a wider table and bring it back
        // with the toolbar button or the sidebar places.
        let side_w = if side_shown { s(308) } else { 0 };
        PanelGeo { main_w: w - side_w, side_x: w - side_w, side_w, show_side: side_shown, overlay: false }
    } else {
        // Drawer: as wide as the panel wants, never wider than the view minus a strip
        // of table showing beside it, so it reads as a panel and can be closed.
        let side_w = s(308).min((w - s(56)).max(s(120))).min(w);
        PanelGeo { main_w: w, side_x: w - side_w, side_w, show_side: drawer_open, overlay: true }
    }
}

/// One toolbar button placed by `toolbar_layout`: control id, left edge, width, and
/// whether it shrank to its icon alone.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ToolPlace {
    id: usize,
    x: i32,
    w: i32,
    icon_only: bool,
}

/// Lay the TeleDrive toolbar out inside `main_w` so buttons never overlap at any width
/// or scale. Upload keeps its label longest; secondary actions first shrink to icons
/// (refresh, delete-for-good, trash, download, panel, in that order), then move into
/// the overflow menu in the same order. The panel button and the overflow menu sit at
/// the right edge when there is room, otherwise they follow the rest in line. Returns
/// the placements and the ids that went to the menu. Sequential placement by
/// construction: every button starts after the previous one ends.
fn toolbar_layout(main_w: i32, trash_view: bool, scale: f32) -> (Vec<ToolPlace>, Vec<usize>) {
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let (pad, gap, icon_w) = (s(14), s(8), s(40));
    let avail = (main_w - pad * 2).max(0);
    // (id, label width) in display order; delete-for-good only exists in the trash.
    let mut left: Vec<(usize, i32)> = vec![(ID_UPLOAD, s(132)), (ID_DOWNLOAD, s(140)), (ID_TRASH, s(118))];
    if trash_view {
        left.push((ID_PURGE, s(128)));
    }
    left.push((ID_REFRESH, s(122)));
    let right: Vec<(usize, i32)> = vec![(ID_PANEL, s(148)), (ID_MORE, icon_w)];
    // Shrink / overflow priority: least important first. Upload and the menu stay.
    let shrink_order = [ID_REFRESH, ID_PURGE, ID_TRASH, ID_DOWNLOAD, ID_PANEL];
    let mut widths: Vec<(usize, i32)> = left.iter().chain(right.iter()).copied().collect();
    let total = |widths: &[(usize, i32)]| widths.iter().map(|(_, w)| *w).sum::<i32>() + gap * (widths.len().saturating_sub(1) as i32);
    for id in shrink_order {
        if total(&widths) <= avail {
            break;
        }
        if let Some(slot) = widths.iter_mut().find(|(i, _)| *i == id) {
            slot.1 = icon_w;
        }
    }
    let mut overflow: Vec<usize> = Vec::new();
    for id in shrink_order {
        if total(&widths) <= avail {
            break;
        }
        if let Some(pos) = widths.iter().position(|(i, _)| *i == id) {
            widths.remove(pos);
            overflow.push(id);
        }
    }
    if total(&widths) > avail {
        // Absurdly narrow (a sliver of a split pane): Upload becomes an icon too, then
        // the menu alone remains, then nothing overlaps because widths clamp to avail.
        if let Some(slot) = widths.iter_mut().find(|(i, _)| *i == ID_UPLOAD) {
            slot.1 = icon_w;
        }
    }
    if total(&widths) > avail && widths.len() > 1 {
        if let Some(pos) = widths.iter().position(|(i, _)| *i == ID_UPLOAD) {
            widths.remove(pos);
            overflow.push(ID_UPLOAD);
        }
    }
    let right_ids: Vec<usize> = right.iter().map(|(i, _)| *i).collect();
    let right_w: i32 = widths.iter().filter(|(i, _)| right_ids.contains(i)).map(|(_, w)| *w).sum::<i32>()
        + gap * (widths.iter().filter(|(i, _)| right_ids.contains(i)).count().saturating_sub(1) as i32);
    let left_w: i32 = widths.iter().filter(|(i, _)| !right_ids.contains(i)).map(|(_, w)| *w).sum::<i32>()
        + gap * (widths.iter().filter(|(i, _)| !right_ids.contains(i)).count().saturating_sub(1) as i32);
    // Right group hugs the right edge only when a real gap separates the groups;
    // otherwise everything flows in one line from the left.
    let right_x = if left_w + gap + right_w < avail { pad + avail - right_w } else { pad + left_w + if left_w > 0 { gap } else { 0 } };
    let (mut lx, mut rx) = (pad, right_x);
    let mut places = Vec::new();
    for (id, w) in widths {
        let w = w.min(avail).max(0);
        if right_ids.contains(&id) {
            places.push(ToolPlace { id, x: rx, w, icon_only: w <= icon_w });
            rx += w + gap;
        } else {
            places.push(ToolPlace { id, x: lx, w, icon_only: w <= icon_w });
            lx += w + gap;
        }
    }
    (places, overflow)
}

/// Vertical rhythm of the side panel, shared by layout and paint so headings always sit
/// above their lists. `top` is where the panel starts (0 beside the table, below the
/// toolbar as a drawer); short windows shrink the two lists instead of pushing the
/// account block off the bottom.
#[derive(Clone, Copy)]
struct SideBlock {
    head_backup: i32,
    backup_list: i32,
    backup_h: i32,
    head_transfers: i32,
    jobs: i32,
    jobs_h: i32,
    head_account: i32,
    account: i32,
    enable: i32,
}

fn side_block(h: i32, top: i32, scale: f32) -> SideBlock {
    let s = |v: i32| (v as f32 * scale).round() as i32;
    let room = h - top;
    let backup_h = if room < s(560) { s(64) } else if room < s(700) { s(92) } else { s(138) };
    let jobs_h = if room < s(560) { s(56) } else if room < s(700) { s(82) } else { s(118) };
    let head_backup = top + s(16);
    let backup_list = top + s(52);
    let after_backup = backup_list + backup_h + s(8) + s(40) + s(40) + s(52);
    let head_transfers = after_backup;
    let jobs = head_transfers + s(28);
    let head_account = jobs + jobs_h + s(8) + s(32) + s(4);
    let account = head_account + s(28);
    let enable = account + s(48);
    SideBlock { head_backup, backup_list, backup_h, head_transfers, jobs, jobs_h, head_account, account, enable }
}

unsafe fn place(win: HWND, id: usize, x: i32, y: i32, w: i32, h: i32) {
    let item = GetDlgItem(win, id as i32);
    if !item.is_null() {
        MoveWindow(item, x, y, w.max(0), h.max(0), 1);
    }
}

/// Lay the view out at its current size: toolbar, table or sign-in form, side panel.
/// Everything is measured from the visible client area, so the panel can neither be
/// cut off at the right edge nor collide with the toolbar, at any window width.
unsafe fn layout(win: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(win, &mut cr);
    let (w, h) = (cr.right, cr.bottom);
    let scale = ui::scale();
    let (side_shown, drawer_open) = PANEL.with_borrow(|p| p.as_ref().map_or((true, false), |p| (p.side_shown, p.drawer_open)));
    let geo = panel_geo(w, side_shown, drawer_open, scale);
    let main_w = geo.main_w;
    let pad = sc(14);
    // Toolbar: placed by the pure layout above; overflow actions hide into the menu.
    let trash_view = is_trash(&cur_dir());
    let (places, _overflow) = toolbar_layout(main_w, trash_view, scale);
    for id in [ID_UPLOAD, ID_DOWNLOAD, ID_TRASH, ID_PURGE, ID_REFRESH, ID_PANEL, ID_MORE] {
        let item = GetDlgItem(win, id as i32);
        if item.is_null() {
            continue;
        }
        match places.iter().find(|p| p.id == id) {
            Some(p) => {
                MoveWindow(item, p.x, sc(10), p.w, sc(34), 1);
                ShowWindow(item, SW_SHOW);
            }
            None => {
                ShowWindow(item, SW_HIDE);
            }
        }
    }
    // Table under a painted header; status line at the bottom.
    let table_y = sc(84);
    let status_h = sc(40);
    place(win, ID_ENTRIES, 0, table_y, main_w, h - table_y - status_h);
    place(win, ID_STATUS, pad, h - status_h, main_w - pad * 2, status_h - sc(4));
    // Sign-in form in the same area (shown only while not connected). Field widths come
    // from the space there is, so buttons share a row instead of running off the edge.
    let form_w = (main_w - pad * 2).clamp(0, sc(560));
    let fx = pad;
    let label_w = if form_w >= sc(460) { sc(110) } else { sc(76) };
    let edit_x = fx + label_w + sc(6);
    let edit_w = (form_w - label_w - sc(6)).max(0);
    let mut fy = sc(158);
    place(win, ID_ENABLE2, fx, fy, sc(240).min(form_w), sc(26));
    fy += sc(38);
    for (label_id, edit_id) in [(201usize, ID_API_ID), (202, ID_API_HASH)] {
        place(win, label_id, fx, fy + sc(3), label_w, sc(22));
        place(win, edit_id, edit_x, fy, edit_w, sc(28));
        fy += sc(38);
    }
    let half = (edit_w - sc(8)) / 2;
    place(win, ID_SAVE, edit_x, fy, half, sc(32));
    place(win, ID_DELETE, edit_x + half + sc(8), fy, edit_w - half - sc(8), sc(32));
    fy += sc(46);
    let send_w = sc(138).min(edit_w / 3).max(0);
    place(win, 203, fx, fy + sc(3), label_w, sc(22));
    place(win, ID_PHONE, edit_x, fy, edit_w - send_w - sc(8), sc(28));
    place(win, ID_SEND_CODE, edit_x + edit_w - send_w, fy - sc(2), send_w, sc(32));
    fy += sc(38);
    let sign_w = sc(220).min(edit_w / 2).max(0);
    place(win, 204, fx, fy + sc(3), label_w, sc(22));
    place(win, ID_CODE, edit_x, fy, edit_w - sign_w - sc(8), sc(28));
    place(win, ID_SIGN_IN, edit_x + edit_w - sign_w, fy - sc(2), sign_w, sc(32));
    fy += sc(38);
    place(win, 205, fx, fy + sc(3), label_w, sc(22));
    place(win, ID_PASSWORD, edit_x, fy, edit_w, sc(28));
    // Side panel: auto backup, transfers, account. Beside the table when wide, a
    // drawer below the toolbar when narrow; hidden only when the user closed it.
    let side_ids = [ID_BACKUP_LIST, ID_BACKUP_ADD, ID_BACKUP_REMOVE, ID_BACKUP_TOGGLE, ID_BACKUP_MODE, ID_BACKUP_TIME, ID_BACKUP_NOW, ID_BACKUP_STATUS, 206, ID_JOBS, ID_JOB_PAUSE, ID_JOB_RESUME, ID_JOB_CANCEL, ID_ACCOUNT, ID_ENABLE, ID_SIGN_OUT];
    for id in side_ids {
        let item = GetDlgItem(win, id as i32);
        if !item.is_null() {
            ShowWindow(item, if geo.show_side { SW_SHOW } else { SW_HIDE });
        }
    }
    let close = GetDlgItem(win, ID_PANEL_CLOSE as i32);
    if !close.is_null() {
        ShowWindow(close, if geo.show_side && geo.overlay { SW_SHOW } else { SW_HIDE });
    }
    // The drawer's own background window: without it the table (a child window, painted
    // above this view's background) would show through the gaps between panel controls.
    let panel_bg = GetDlgItem(win, ID_PANEL_BG as i32);
    if !panel_bg.is_null() {
        if geo.show_side && geo.overlay {
            MoveWindow(panel_bg, geo.side_x, sc(52), geo.side_w, (h - sc(52)).max(0), 1);
            ShowWindow(panel_bg, SW_SHOW);
            BringWindowToTop(panel_bg);
        } else {
            ShowWindow(panel_bg, SW_HIDE);
        }
    }
    if geo.show_side {
        let sx = geo.side_x + sc(16);
        let sw = (geo.side_w - sc(32)).max(0);
        let top = if geo.overlay { sc(52) } else { 0 };
        let block = side_block(h, top, scale);
        if geo.overlay {
            place(win, ID_PANEL_CLOSE, w - sc(52), top + sc(10), sc(38), sc(32));
        }
        place(win, ID_BACKUP_LIST, sx, block.backup_list, sw, block.backup_h);
        // The empty-state note sits where the folder rows will be, only while empty.
        let hint = GetDlgItem(win, ID_BACKUP_HINT as i32);
        if !hint.is_null() {
            let empty = PANEL.with_borrow(|p| p.as_ref().is_none_or(|p| p.folders.is_empty()));
            MoveWindow(hint, sx + sc(10), block.backup_list + sc(8), (sw - sc(20)).max(0), (block.backup_h - sc(16)).max(0), 1);
            ShowWindow(hint, if empty { SW_SHOW } else { SW_HIDE });
            if empty {
                BringWindowToTop(hint);
            }
        }
        let mut sy = block.backup_list + block.backup_h + sc(8);
        place(win, ID_BACKUP_ADD, sx, sy, (sw - sc(8)) / 2, sc(32));
        place(win, ID_BACKUP_REMOVE, sx + (sw + sc(8)) / 2, sy, (sw - sc(8)) / 2, sc(32));
        sy += sc(40);
        place(win, ID_BACKUP_TOGGLE, sx, sy, (sw - sc(8)) / 2, sc(32));
        place(win, ID_BACKUP_MODE, sx + (sw + sc(8)) / 2, sy, (sw - sc(8)) / 2, sc(32));
        sy += sc(40);
        let now_w = sc(128).min(sw / 2).max(0);
        let time_w = sc(76).min((sw - now_w - sc(8)) / 2).max(0);
        place(win, 206, sx, sy + sc(4), (sw - now_w - time_w - sc(16)).max(0), sc(22));
        place(win, ID_BACKUP_TIME, sx + sw - now_w - time_w - sc(8), sy, time_w, sc(28));
        place(win, ID_BACKUP_NOW, sx + sw - now_w, sy - sc(2), now_w, sc(32));
        place(win, ID_BACKUP_STATUS, sx, sy + sc(32), sw, sc(20));
        place(win, ID_JOBS, sx, block.jobs, sw, block.jobs_h);
        sy = block.jobs + block.jobs_h + sc(8);
        let third = (sw - sc(16)) / 3;
        place(win, ID_JOB_PAUSE, sx, sy, third, sc(32));
        place(win, ID_JOB_RESUME, sx + third + sc(8), sy, third, sc(32));
        place(win, ID_JOB_CANCEL, sx + 2 * (third + sc(8)), sy, sw - 2 * (third + sc(8)), sc(32));
        place(win, ID_ACCOUNT, sx, block.account, sw, sc(44));
        place(win, ID_ENABLE, sx, block.enable, sc(170).min(sw), sc(26));
        place(win, ID_SIGN_OUT, sx + sw - sc(104), block.enable - sc(3), sc(104).min(sw), sc(32));
        // The drawer floats over the table: its controls come to the front together.
        if geo.overlay {
            for id in side_ids {
                let item = GetDlgItem(win, id as i32);
                if !item.is_null() {
                    BringWindowToTop(item);
                }
            }
            if !close.is_null() {
                BringWindowToTop(close);
            }
            // The empty-state note stays above the folder list it sits over.
            let hint = GetDlgItem(win, ID_BACKUP_HINT as i32);
            if !hint.is_null() && IsWindowVisible(hint) != 0 {
                BringWindowToTop(hint);
            }
        }
    } else {
        let hint = GetDlgItem(win, ID_BACKUP_HINT as i32);
        if !hint.is_null() {
            ShowWindow(hint, SW_HIDE);
        }
    }
    // A layout is a tab switch, a resize or the panel opening: repaint everything,
    // controls included, never just the background between them.
    repaint_all(win);
}

unsafe fn paint(win: HWND) {
    use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, SelectObject, DT_LEFT};
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(win, &mut ps) as isize;
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(win, &mut cr);
    let p = pal();
    let brush = PANEL.with_borrow(|panel| panel.as_ref().map_or(0, |panel| panel.brush));
    FillRect(dc as _, &cr, brush as _);
    let (font, font_head, font_small) = PANEL.with_borrow(|panel| panel.as_ref().map_or((0, 0, 0), |panel| (panel.font, panel.font_head, panel.font_small)));
    let (side_shown, drawer_open) = PANEL.with_borrow(|panel| panel.as_ref().map_or((true, false), |panel| (panel.side_shown, panel.drawer_open)));
    let geo = panel_geo(cr.right, side_shown, drawer_open, ui::scale());
    let main_w = geo.main_w;
    if font != 0 {
        SelectObject(dc as _, font as _);
    }
    if signed_in() {
        // Table header
        let cols = columns(main_w);
        let hy = sc(52);
        let headers = [
            t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称", cs: "Název", es: "Nombre", de: "Name", fr: "Nom", tr: "Ad", tw: "名稱", ko: "이름"),
            t!("Исходный размер", "Original size", ja: "元のサイズ", pt: "Tamanho original", zh: "原始大小", cs: "Původní velikost", es: "Tamaño original", de: "Originalgröße", fr: "Taille d'origine", tr: "Özgün boyut", tw: "原始大小", ko: "원래 크기"),
            t!("В Telegram", "In Telegram", ja: "Telegram 上", pt: "No Telegram", zh: "在 Telegram 中", cs: "V Telegramu", es: "En Telegram", de: "In Telegram", fr: "Dans Telegram", tr: "Telegram'da", tw: "在 Telegram 中", ko: "Telegram에서"),
            t!("Состояние", "Status", ja: "状態", pt: "Estado", zh: "状态", cs: "Stav", es: "Estado", de: "Status", fr: "État", tr: "Durum", tw: "狀態", ko: "상태"),
        ];
        for (i, header) in headers.iter().enumerate() {
            let left = if i == 0 { sc(44) } else { cols[i] + sc(8) };
            draw_text(dc, header, RECT { left, right: cols[i + 1] - sc(8), top: hy, bottom: hy + sc(26) }, p.dim, DT_LEFT);
        }
        ui::fill(dc as _, RECT { left: sc(14), right: main_w - sc(14), top: hy + sc(28), bottom: hy + sc(29) }, p.line, 0);
        if display_rows().is_empty() {
            draw_text(
                dc,
                t!(
                    "Здесь пока пусто. Перетащите файлы сюда или нажмите «Загрузить».",
                    "Nothing here yet. Drag files here, or choose Upload.",
                    ja: "まだ何もありません。ファイルをここにドラッグするか、アップロードを選んでください。",
                    pt: "Nada aqui ainda. Arraste arquivos para cá ou escolha Enviar.",
                    zh: "这里还什么都没有。将文件拖到此处，或选择上传。",
                    cs: "Zatím tu nic není. Přetáhněte sem soubory, nebo zvolte Nahrát.",
                    es: "Aún no hay nada. Arrastra archivos aquí o elige Subir.",
                    de: "Hier ist noch nichts. Dateien hierher ziehen oder Hochladen wählen.",
                    fr: "Rien ici pour l'instant. Glissez des fichiers ici ou choisissez Envoyer.",
                    tr: "Burada henüz bir şey yok. Dosyaları buraya sürükleyin ya da Yükle'yi seçin.",
                    tw: "這裡還什麼都沒有。將檔案拖到此處，或選擇上傳。",
                    ko: "아직 아무것도 없습니다. 파일을 여기로 끌거나 업로드를 선택하세요."
                ),
                RECT { left: sc(44), right: main_w - sc(20), top: sc(110), bottom: sc(140) },
                p.dim,
                DT_LEFT,
            );
        }
    } else {
        // Sign-in heading and the plain explanation, above the form.
        if font_head != 0 {
            SelectObject(dc as _, font_head as _);
        }
        draw_icon(dc, Icon::Cloud, RECT { left: sc(14), top: sc(52), right: sc(46), bottom: sc(84) }, p.accent);
        draw_text(
            dc,
            t!(
                "Войдите в Telegram",
                "Sign in to Telegram",
                ja: "Telegram にサインイン",
                pt: "Entre no Telegram",
                zh: "登录 Telegram",
                cs: "Přihlaste se k Telegramu",
                es: "Inicia sesión en Telegram",
                de: "Bei Telegram anmelden",
                fr: "Connectez-vous à Telegram",
                tr: "Telegram'a giriş yapın",
                tw: "登入 Telegram",
                ko: "Telegram에 로그인"
            ),
            RECT { left: sc(54), right: main_w - sc(14), top: sc(52), bottom: sc(84) },
            p.text,
            DT_LEFT,
        );
        if font != 0 {
            SelectObject(dc as _, font as _);
        }
        // What this is and what the keys are for, in plain words, above the form.
        {
            use windows_sys::Win32::Graphics::Gdi::{DrawTextW, DT_NOPREFIX, DT_WORDBREAK};
            SetBkMode(dc as _, TRANSPARENT as i32);
            SetTextColor(dc as _, p.dim);
            let intro = t!(
                "Файлы лежат в вашем личном пространстве TeleDrive в вашем собственном аккаунте Telegram. Для входа нужны api_id и api_hash с my.telegram.org; они хранятся только на этом компьютере и больше не показываются. Размер файла не ограничен: большой файл хранится частями по 512 МБ и при скачивании собирается обратно.",
                "Your files live in your private TeleDrive space in your own Telegram account. Signing in needs an api_id and api_hash from my.telegram.org; they stay on this PC and are never shown again. There is no file size limit: a large file is stored in 512 MB pieces and put back together when you download it.",
                ja: "ファイルはあなた自身の Telegram アカウント内の非公開 TeleDrive スペースにあります。サインインには my.telegram.org の api_id と api_hash が必要です。これらはこの PC にだけ保存され、再表示されません。ファイルサイズの上限はありません。大きなファイルは 512 MB ごとに保存され、ダウンロード時に元に戻ります。",
                pt: "Seus arquivos ficam no seu espaço privado TeleDrive na sua própria conta do Telegram. Para entrar, você precisa de api_id e api_hash de my.telegram.org; eles ficam só neste PC e nunca são mostrados de novo. Não há limite de tamanho: um arquivo grande é guardado em partes de 512 MB e remontado ao baixar.",
                zh: "您的文件存放在您自己的 Telegram 账户的私人 TeleDrive 空间中。登录需要 my.telegram.org 的 api_id 和 api_hash；它们只保存在此电脑上，不会再次显示。文件大小没有限制：大文件以 512 MB 分块存储，下载时再合并还原。",
                cs: "Vaše soubory jsou ve vašem soukromém prostoru TeleDrive ve vašem vlastním účtu Telegram. K přihlášení potřebujete api_id a api_hash z my.telegram.org; zůstávají jen v tomto PC a znovu se nezobrazí. Velikost souboru není omezená: velký soubor se ukládá po částech 512 MB a při stažení se zase složí.",
                es: "Tus archivos viven en tu espacio privado TeleDrive en tu propia cuenta de Telegram. Para entrar necesitas api_id y api_hash de my.telegram.org; se quedan solo en este PC y no se muestran otra vez. No hay límite de tamaño: un archivo grande se guarda en partes de 512 MB y se vuelve a unir al descargarlo.",
                de: "Ihre Dateien liegen in Ihrem privaten TeleDrive-Bereich in Ihrem eigenen Telegram-Konto. Zum Anmelden brauchen Sie api_id und api_hash von my.telegram.org; sie bleiben auf diesem PC und werden nie wieder gezeigt. Es gibt kein Größenlimit: Eine große Datei wird in 512-MB-Teilen gespeichert und beim Herunterladen wieder zusammengesetzt.",
                fr: "Vos fichiers vivent dans votre espace privé TeleDrive, dans votre propre compte Telegram. La connexion demande un api_id et un api_hash de my.telegram.org ; ils restent sur ce PC et ne sont jamais réaffichés. Aucune limite de taille : un gros fichier est enregistré en morceaux de 512 Mo et recollé au téléchargement.",
                tr: "Dosyalarınız kendi Telegram hesabınızdaki özel TeleDrive alanınızda saklanır. Giriş için my.telegram.org adresinden api_id ve api_hash gerekir; bunlar yalnızca bu bilgisayarda kalır ve bir daha gösterilmez. Dosya boyutu sınırı yoktur: büyük bir dosya 512 MB parçalar hâlinde saklanır ve indirirken yeniden birleştirilir.",
                tw: "您的檔案存放在您自己的 Telegram 帳戶的私人 TeleDrive 空間中。登入需要 my.telegram.org 的 api_id 和 api_hash；它們只保存在此電腦上，不會再次顯示。檔案大小沒有限制：大檔案以 512 MB 分塊儲存，下載時再合併還原。",
                ko: "파일은 본인 Telegram 계정의 비공개 TeleDrive 공간에 저장됩니다. 로그인에는 my.telegram.org의 api_id와 api_hash가 필요합니다. 이 값들은 이 PC에만 남고 다시 표시되지 않습니다. 파일 크기 제한은 없습니다. 큰 파일은 512MB 조각으로 저장되고 다운로드할 때 다시 합쳐집니다."
            );
            let mut r = RECT { left: sc(54), right: (main_w - sc(14)).min(sc(614)), top: sc(88), bottom: sc(150) };
            DrawTextW(dc as _, w(intro).as_ptr(), -1, &mut r, DT_WORDBREAK | DT_NOPREFIX);
        }
    }
    if geo.show_side && !geo.overlay {
        // Wide panel only: as a drawer the background window draws this itself, above
        // the table it covers.
        let sx = geo.side_x;
        let top = 0;
        let block = side_block(cr.bottom, top, ui::scale());
        // Panel background first: as a drawer it covers the table beneath it, so no
        // table row or header text shows through the panel.
        ui::fill(dc as _, RECT { left: sx, right: cr.right, top, bottom: cr.bottom }, p.bg, 0);
        ui::fill(dc as _, RECT { left: sx, right: sx + 1, top, bottom: cr.bottom }, p.line, 0);
        if geo.overlay {
            ui::fill(dc as _, RECT { left: sx, right: cr.right, top, bottom: top + 1 }, p.line, 0);
        }
        if font_head != 0 {
            SelectObject(dc as _, font_head as _);
        }
        let head = |text: &str, y: i32, icon: Icon| {
            draw_icon(dc, icon, RECT { left: sx + sc(16), top: y, right: sx + sc(40), bottom: y + sc(24) }, p.accent);
            draw_text(dc, text, RECT { left: sx + sc(46), right: cr.right - sc(14), top: y, bottom: y + sc(24) }, p.text, DT_LEFT);
        };
        head(auto_backup_text(), block.head_backup, Icon::Backup);
        head(transfers_text(), block.head_transfers, Icon::Upload);
        head(account_text(), block.head_account, Icon::Account);
        // The note only where it cannot run into the account controls above it.
        if cr.bottom - sc(58) > block.enable + sc(30) {
            if font_small != 0 {
                SelectObject(dc as _, font_small as _);
            }
            draw_text(
                dc,
                t!(
                    "Удалённый на компьютере файл остаётся в TeleDrive.",
                    "A file deleted on this PC stays in TeleDrive.",
                    ja: "この PC で削除したファイルは TeleDrive に残ります。",
                    pt: "Um arquivo excluído neste PC continua no TeleDrive.",
                    zh: "在此电脑上删除的文件仍保留在 TeleDrive 中。",
                    cs: "Soubor smazaný v tomto PC zůstává v TeleDrive.",
                    es: "Un archivo eliminado en este PC sigue en TeleDrive.",
                    de: "Eine auf diesem PC gelöschte Datei bleibt in TeleDrive.",
                    fr: "Un fichier supprimé sur ce PC reste dans TeleDrive.",
                    tr: "Bu bilgisayarda silinen dosya TeleDrive'da kalır.",
                    tw: "在此電腦上刪除的檔案仍保留在 TeleDrive 中。",
                    ko: "이 PC에서 삭제한 파일은 TeleDrive에 남습니다."
                ),
                RECT { left: sx + sc(16), right: cr.right - sc(14), top: cr.bottom - sc(58), bottom: cr.bottom - sc(28) },
                p.dim,
                DT_LEFT,
            );
        }
    }
    EndPaint(win, &ps);
}

// ---------- actions ----------

unsafe fn save_creds(win: HWND) {
    let api_id: i32 = edit_text(win, ID_API_ID).trim().parse().unwrap_or(0);
    let api_hash = edit_text(win, ID_API_HASH);
    // The hash leaves the edit box into the protected store only; both boxes are cleared
    // either way. Re-saving the same keys keeps the sign-in; different keys start clean.
    let result = rs_cloud::creds::Creds::new(api_id, &api_hash).and_then(|mut c| {
        if let Ok(Some(old)) = rs_cloud::creds::load() {
            if old.api_id == c.api_id && old.api_hash == c.api_hash {
                c.session_hex = old.session_hex;
                c.channel_id = old.channel_id;
                c.channel_access_hash = old.channel_access_hash;
            }
        }
        rs_cloud::creds::save(&c)
    });
    clear_edit(win, ID_API_ID);
    clear_edit(win, ID_API_HASH);
    match result {
        Ok(()) => {
            stop_helper();
            if rs_cloud::settings::load().enabled {
                spawn_helper(win);
                send(Request::Status);
            }
            set_status(win, &auth_status("signed-out", None, None));
            refresh_lists(win);
        }
        Err(_) => warn(win, t!(
            "Не удалось сохранить: api_id — положительное число, api_hash — 32 символа с my.telegram.org.",
            "Could not save: api_id is a positive number and api_hash is 32 characters, both from my.telegram.org.",
            ja: "保存できませんでした。api_id は正の数、api_hash は my.telegram.org の 32 文字です。",
            pt: "Não foi possível salvar: api_id é um número positivo e api_hash são 32 caracteres, ambos de my.telegram.org.",
            zh: "无法保存：api_id 为正数，api_hash 为 my.telegram.org 的 32 个字符。",
            cs: "Nepodařilo se uložit: api_id je kladné číslo a api_hash 32 znaků z my.telegram.org.",
            es: "No se pudo guardar: api_id es un número positivo y api_hash son 32 caracteres, ambos de my.telegram.org.",
            de: "Speichern fehlgeschlagen: api_id ist eine positive Zahl, api_hash sind 32 Zeichen, beides von my.telegram.org.",
            fr: "Enregistrement impossible : api_id est un nombre positif et api_hash compte 32 caractères, tous deux depuis my.telegram.org.",
            tr: "Kaydedilemedi: api_id pozitif bir sayı, api_hash ise my.telegram.org adresinden 32 karakterdir.",
            tw: "無法儲存：api_id 為正數，api_hash 為 my.telegram.org 的 32 個字元。",
            ko: "저장할 수 없습니다. api_id는 양수이고 api_hash는 my.telegram.org의 32자입니다."
        )),
    }
}

unsafe fn delete_creds(win: HWND) {
    let prompt = t!(
        "Удалить сохранённые ключи и вход Telegram с этого компьютера?",
        "Delete the stored Telegram keys and sign-in from this PC?",
        ja: "この PC に保存された Telegram のキーとサインインを削除しますか？",
        pt: "Excluir as chaves e o login do Telegram salvos neste PC?",
        zh: "删除此电脑上保存的 Telegram 密钥和登录？",
        cs: "Smazat uložené klíče a přihlášení Telegramu z tohoto PC?",
        es: "¿Eliminar las claves y la sesión de Telegram guardadas en este PC?",
        de: "Die gespeicherten Telegram-Schlüssel und die Anmeldung von diesem PC löschen?",
        fr: "Supprimer les clés et la connexion Telegram enregistrées sur ce PC ?",
        tr: "Bu bilgisayarda kayıtlı Telegram anahtarları ve girişi silinsin mi?",
        tw: "刪除此電腦上儲存的 Telegram 金鑰和登入？",
        ko: "이 PC에 저장된 Telegram 키와 로그인을 삭제하시겠습니까?"
    );
    if MessageBoxW(win, w(prompt).as_ptr(), w("TeleDrive").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        return;
    }
    stop_helper();
    match rs_cloud::creds::delete() {
        Ok(()) => {
            if rs_cloud::settings::load().enabled {
                spawn_helper(win);
                send(Request::Status);
            }
            set_status(win, &auth_status("signed-out", None, None));
            refresh_lists(win);
        }
        Err(_) => warn(win, t!(
            "Не удалось удалить ключи.",
            "Could not delete the keys.",
            ja: "キーを削除できませんでした。",
            pt: "Não foi possível excluir as chaves.",
            zh: "无法删除密钥。",
            cs: "Nepodařilo se smazat klíče.",
            es: "No se pudieron eliminar las claves.",
            de: "Die Schlüssel konnten nicht gelöscht werden.",
            fr: "Impossible de supprimer les clés.",
            tr: "Anahtarlar silinemedi.",
            tw: "無法刪除金鑰。",
            ko: "키를 삭제할 수 없습니다."
        )),
    }
}

unsafe fn pick_file(win: HWND) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut file = [0u16; 8192];
    let filter: Vec<u16> = "All files\0*.*\0\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = GetAncestor(win, GA_ROOT);
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_ALLOWMULTISELECT | OFN_EXPLORER;
    if GetOpenFileNameW(&mut ofn) == 0 {
        return None;
    }
    // Multi-select returns folder, then names; a single pick is the whole path.
    let parts: Vec<String> = file
        .split(|c| *c == 0)
        .take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    match parts.len() {
        0 => None,
        1 => Some(parts[0].clone()),
        _ => Some(parts[1..].iter().map(|name| format!("{}\\{name}", parts[0])).collect::<Vec<_>>().join("\n")),
    }
}

unsafe fn pick_folder(win: HWND) -> Option<String> {
    use windows_sys::Win32::UI::Shell::{BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW, SHGetPathFromIDListW};
    let mut info: BROWSEINFOW = std::mem::zeroed();
    info.hwndOwner = GetAncestor(win, GA_ROOT);
    info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    let mut path = [0u16; 260];
    let item = SHBrowseForFolderW(&info);
    if item.is_null() {
        return None;
    }
    let ok = SHGetPathFromIDListW(item, path.as_mut_ptr()) != 0;
    windows_sys::Win32::System::Com::CoTaskMemFree(item as _);
    ok.then(|| String::from_utf16_lossy(&path[..path.iter().position(|&c| c == 0).unwrap_or(0)]))
}

unsafe fn upload_paths(win: HWND, paths: Vec<String>) {
    if !signed_in() {
        return;
    }
    let mut skipped = 0;
    for path in paths {
        if Path::new(&path).is_file() {
            send(Request::Upload { path, name: String::new() });
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        set_status(win, t!(
            "Папки целиком не загружаются. Выберите файлы внутри или добавьте папку в автокопию справа.",
            "Whole folders do not upload. Pick the files inside, or add the folder to auto backup on the right.",
            ja: "フォルダ全体はアップロードできません。中身のファイルを選ぶか、右の自動バックアップにフォルダを追加してください。",
            pt: "Pastas inteiras não são enviadas. Escolha os arquivos dentro ou adicione a pasta à cópia automática à direita.",
            zh: "整个文件夹无法上传。请选择其中的文件，或将文件夹添加到右侧的自动备份。",
            cs: "Celé složky se nenahrávají. Vyberte soubory uvnitř, nebo složku přidejte do automatické zálohy vpravo.",
            es: "Las carpetas enteras no se suben. Elige los archivos de dentro o añade la carpeta a la copia automática de la derecha.",
            de: "Ganze Ordner werden nicht hochgeladen. Dateien darin wählen oder den Ordner rechts zur automatischen Sicherung hinzufügen.",
            fr: "Les dossiers entiers ne s'envoient pas. Choisissez les fichiers dedans ou ajoutez le dossier à la sauvegarde automatique à droite.",
            tr: "Klasörlerin tamamı yüklenmez. İçindeki dosyaları seçin ya da klasörü sağdaki otomatik yedeğe ekleyin.",
            tw: "整個資料夾無法上傳。請選擇其中的檔案，或將資料夾加入右側的自動備份。",
            ko: "폴더 전체는 업로드되지 않습니다. 안의 파일을 선택하거나 오른쪽 자동 백업에 폴더를 추가하세요."
        ));
    }
    send(Request::Jobs);
}

unsafe fn set_enabled(win: HWND, on: bool) {
    let _ = rs_cloud::settings::save(&rs_cloud::settings::Settings { enabled: on });
    if on {
        if !helper_running() {
            spawn_helper(win);
            send(Request::Status);
        }
    } else {
        stop_helper();
        set_status(win, off_text());
    }
    refresh_lists(win);
}

/// The toolbar overflow menu: the actions that did not fit at this width (same ids and
/// same enable rules as their buttons), then the TeleDrive places, so All files / Auto
/// backup / Trash / Account stay reachable even when the explorer sidebar is hidden in
/// a narrow window.
unsafe fn more_menu(win: HWND) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(win, &mut cr);
    let (side_shown, drawer_open) = PANEL.with_borrow(|p| p.as_ref().map_or((true, false), |p| (p.side_shown, p.drawer_open)));
    let geo = panel_geo(cr.right, side_shown, drawer_open, ui::scale());
    let trash_view = is_trash(&cur_dir());
    let (_, overflow) = toolbar_layout(geo.main_w, trash_view, ui::scale());
    let signed = signed_in();
    let on = rs_cloud::settings::load().enabled;
    let entry_sel = selected_entry(win).is_some();
    let label = |id: usize| -> &'static str {
        match id {
            ID_UPLOAD => t!("Загрузить", "Upload", ja: "アップロード", pt: "Enviar", zh: "上传", cs: "Nahrát", es: "Subir", de: "Hochladen", fr: "Envoyer", tr: "Yükle", tw: "上傳", ko: "업로드"),
            ID_DOWNLOAD => t!("Скачать", "Download", ja: "ダウンロード", pt: "Baixar", zh: "下载", cs: "Stáhnout", es: "Descargar", de: "Herunterladen", fr: "Télécharger", tr: "İndir", tw: "下載", ko: "다운로드"),
            ID_TRASH => if trash_view { restore_text() } else { trash_text() },
            ID_PURGE => t!("Удалить навсегда", "Delete for good", ja: "完全削除", pt: "Excluir de vez", zh: "永久删除", cs: "Smazat natrvalo", es: "Eliminar para siempre", de: "Endgültig löschen", fr: "Supprimer définitivement", tr: "Kalıcı sil", tw: "永久刪除", ko: "영구 삭제"),
            ID_REFRESH => t!("Обновить", "Refresh", ja: "更新", pt: "Atualizar", zh: "刷新", cs: "Obnovit", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", ko: "새로 고침"),
            ID_PANEL => auto_backup_text(),
            _ => "",
        }
    };
    let enabled = |id: usize| match id {
        ID_UPLOAD => signed && !trash_view,
        ID_DOWNLOAD | ID_TRASH => signed && entry_sel,
        ID_PURGE => signed && entry_sel && trash_view,
        ID_REFRESH => on,
        _ => true,
    };
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for id in &overflow {
        AppendMenuW(menu, MF_STRING | if enabled(*id) { 0 } else { MF_GRAYED }, *id, w(label(*id)).as_ptr());
    }
    if !overflow.is_empty() {
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    }
    let dir = cur_dir();
    for (id, text, here) in [
        (ID_VIEW_ALL, all_files_text(), dir.as_os_str() == ui::CLOUD),
        (ID_VIEW_BACKUP, auto_backup_text(), dir.as_os_str() == ui::CLOUD_BACKUP),
        (ID_VIEW_TRASH, trash_text(), trash_view),
        (ID_VIEW_ACCOUNT, account_text(), dir.as_os_str() == ui::CLOUD_ACCOUNT),
    ] {
        AppendMenuW(menu, MF_STRING | if here { MF_CHECKED } else { 0 }, id, w(text).as_ptr());
    }
    // Under the menu button, right-aligned with it.
    let btn = GetDlgItem(win, ID_MORE as i32);
    let mut pt = POINT { x: cr.right - sc(14), y: sc(48) };
    if !btn.is_null() {
        let mut br: RECT = std::mem::zeroed();
        GetWindowRect(btn, &mut br);
        pt = POINT { x: br.right, y: br.bottom + sc(4) };
    } else {
        ClientToScreen(win, &mut pt);
    }
    let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_RIGHTALIGN, pt.x, pt.y, 0, win, ptr::null());
    DestroyMenu(menu);
    if picked > 0 {
        command(win, picked as usize, 0);
    }
}

unsafe fn command(win: HWND, id: usize, code: usize) {
    match (id, code) {
        (ID_ENABLE, 0) | (ID_ENABLE2, 0) => {
            let item = GetDlgItem(win, id as i32);
            set_enabled(win, SendMessageW(item, BM_GETCHECK, 0, 0) == 1);
        }
        (ID_SAVE, 0) => save_creds(win),
        (ID_DELETE, 0) => delete_creds(win),
        (ID_SEND_CODE, 0) => {
            let phone = edit_text(win, ID_PHONE);
            send(Request::AuthBegin { phone });
        }
        (ID_SIGN_IN, 0) => {
            let awaiting_password = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.auth == "awaiting-password"));
            if awaiting_password {
                let password = edit_text(win, ID_PASSWORD);
                clear_edit(win, ID_PASSWORD);
                send(Request::AuthPassword { password });
            } else {
                let code = edit_text(win, ID_CODE);
                clear_edit(win, ID_CODE);
                send(Request::AuthCode { code });
            }
        }
        (ID_SIGN_OUT, 0) => send(Request::SignOut),
        (ID_VIEW_ALL, 0) => load(GetAncestor(win, GA_ROOT), PathBuf::from(ui::CLOUD)),
        (ID_VIEW_TRASH, 0) => load(GetAncestor(win, GA_ROOT), PathBuf::from(ui::CLOUD_TRASH)),
        (ID_VIEW_BACKUP, 0) => load(GetAncestor(win, GA_ROOT), PathBuf::from(ui::CLOUD_BACKUP)),
        (ID_VIEW_ACCOUNT, 0) => load(GetAncestor(win, GA_ROOT), PathBuf::from(ui::CLOUD_ACCOUNT)),
        (ID_PANEL, 0) => {
            // Wide: hide / show the column beside the table. Narrow: open / close the drawer.
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(win, &mut cr);
            PANEL.with_borrow_mut(|p| {
                if let Some(p) = p {
                    if panel_geo(cr.right, p.side_shown, p.drawer_open, ui::scale()).overlay {
                        p.drawer_open = !p.drawer_open;
                    } else {
                        p.side_shown = !p.side_shown;
                    }
                }
            });
            layout(win);
            refresh_controls(win);
        }
        (ID_PANEL_CLOSE, 0) => {
            PANEL.with_borrow_mut(|p| {
                if let Some(p) = p {
                    p.drawer_open = false;
                }
            });
            layout(win);
            refresh_controls(win);
        }
        (ID_MORE, 0) => more_menu(win),
        (ID_REFRESH, 0) => {
            if signed_in() {
                send(Request::List { trashed: is_trash(&cur_dir()), refresh: true });
                send(Request::Jobs);
            } else if rs_cloud::settings::load().enabled && !helper_running() {
                spawn_helper(win);
                send(Request::Status);
            }
        }
        (ID_UPLOAD, 0) => {
            if let Some(picked) = pick_file(win) {
                upload_paths(win, picked.lines().map(str::to_string).collect());
            }
        }
        (ID_DOWNLOAD, 0) | (ID_ENTRIES, LBN_DBLCLK) => {
            if let Some(entry) = selected_entry(win) {
                if let Some(dest_dir) = pick_folder(win) {
                    send(Request::Download { entry, dest_dir });
                    send(Request::Jobs);
                }
            }
        }
        (ID_TRASH, 0) => {
            if let Some(entry) = selected_entry(win) {
                if is_trash(&cur_dir()) {
                    send(Request::Restore { entry });
                } else {
                    send(Request::Trash { entry });
                }
            }
        }
        (ID_PURGE, 0) => {
            if let Some(entry) = selected_entry(win) {
                let prompt = t!(
                    "Удалить этот файл из TeleDrive навсегда? Другие копии того же файла останутся.",
                    "Delete this file from TeleDrive for good? Other copies of the same file will stay.",
                    ja: "このファイルを TeleDrive から完全に削除しますか？同じファイルの他のコピーは残ります。",
                    pt: "Excluir este arquivo do TeleDrive de vez? Outras cópias do mesmo arquivo ficam.",
                    zh: "从 TeleDrive 永久删除此文件？同一文件的其他副本会保留。",
                    cs: "Smazat tento soubor z TeleDrive natrvalo? Jiné kopie téhož souboru zůstanou.",
                    es: "¿Eliminar este archivo de TeleDrive para siempre? Otras copias del mismo archivo se quedan.",
                    de: "Diese Datei endgültig aus TeleDrive löschen? Andere Kopien derselben Datei bleiben.",
                    fr: "Supprimer définitivement ce fichier de TeleDrive ? Les autres copies du même fichier resteront.",
                    tr: "Bu dosya TeleDrive'dan kalıcı olarak silinsin mi? Aynı dosyanın diğer kopyaları kalır.",
                    tw: "從 TeleDrive 永久刪除此檔案？同一檔案的其他副本會保留。",
                    ko: "이 파일을 TeleDrive에서 영구 삭제하시겠습니까? 같은 파일의 다른 사본은 남습니다."
                );
                if MessageBoxW(win, w(prompt).as_ptr(), w("TeleDrive").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES {
                    send(Request::Purge { entry });
                }
            }
        }
        (ID_JOB_PAUSE, 0) => {
            if let Some(job) = selected_job(win) {
                send(Request::JobPause { job });
            }
        }
        (ID_JOB_RESUME, 0) => {
            if let Some(job) = selected_job(win) {
                send(Request::JobResume { job });
            }
        }
        (ID_JOB_CANCEL, 0) => {
            if let Some(job) = selected_job(win) {
                send(Request::JobCancel { job });
            }
        }
        (ID_BACKUP_ADD, 0) => {
            if let Some(path) = pick_folder(win) {
                let path = PathBuf::from(path);
                let added = PANEL.with_borrow_mut(|p| match p {
                    Some(p) if !p.folders.iter().any(|f| f.path == path) => {
                        p.folders.push(Folder::new(path));
                        true
                    }
                    _ => false,
                });
                if added {
                    save_folders();
                    refresh_lists(win);
                    // The new folder is the chosen one at once, so its schedule,
                    // daily time and Copy now are adjustable without another click.
                    let count = PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.folders.len()));
                    let list = GetDlgItem(win, ID_BACKUP_LIST as i32);
                    if !list.is_null() && count > 0 {
                        SendMessageW(list, LB_SETCURSEL, count - 1, 0);
                    }
                    refresh_controls(win);
                    if backup_armed() {
                        start_watchers(win);
                        let folders: Vec<Folder> = PANEL.with_borrow(|p| p.as_ref().map_or(Vec::new(), |p| p.folders.clone()));
                        if let Some(folder) = folders.last() {
                            backup_run(win, vec![folder.clone()]);
                        }
                    }
                }
            }
        }
        (ID_BACKUP_REMOVE, 0) => {
            if let Some(i) = selected_folder(win) {
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        let removed = p.folders.remove(i);
                        p.backup_queue.retain(|f| f.folder != removed.path);
                        p.backup_runs.retain(|path| path != &removed.path);
                    }
                });
                save_folders();
                start_watchers(win);
                refresh_lists(win);
                let count = PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.folders.len()));
                let list = GetDlgItem(win, ID_BACKUP_LIST as i32);
                if !list.is_null() && count > 0 {
                    SendMessageW(list, LB_SETCURSEL, i.min(count - 1), 0);
                }
                refresh_controls(win);
            }
        }
        (ID_BACKUP_TOGGLE, 0) | (ID_BACKUP_LIST, LBN_DBLCLK) => {
            if let Some(i) = selected_folder(win) {
                let folder = PANEL.with_borrow_mut(|p| {
                    let p = p.as_mut()?;
                    let folder = p.folders.get_mut(i)?;
                    folder.enabled = !folder.enabled;
                    Some(folder.clone())
                });
                save_folders();
                start_watchers(win);
                refresh_lists(win);
                if let Some(folder) = folder {
                    if folder.enabled {
                        backup_run(win, vec![folder]);
                    }
                }
            }
        }
        (ID_BACKUP_MODE, 0) => {
            if let Some(i) = selected_folder(win) {
                let folder = PANEL.with_borrow_mut(|p| {
                    let p = p.as_mut()?;
                    let folder = p.folders.get_mut(i)?;
                    folder.mode = folder.mode.next();
                    Some(folder.clone())
                });
                save_folders();
                start_watchers(win);
                refresh_lists(win);
                if let Some(folder) = folder {
                    if folder.mode == Mode::OnChange && folder.enabled {
                        backup_run(win, vec![folder]);
                    } else if folder.mode == Mode::Daily {
                        backup_daily_check(win);
                    }
                }
            }
        }
        (ID_BACKUP_TIME, 0x0200) => {
            // EN_KILLFOCUS: take the typed daily time when it reads as HH:MM.
            if let Some(i) = selected_folder(win) {
                let text = edit_text(win, ID_BACKUP_TIME);
                let parsed = text.trim().split_once(':').and_then(|(h, m)| {
                    let (h, m) = (h.trim().parse::<u8>().ok()?, m.trim().parse::<u8>().ok()?);
                    (h <= 23 && m <= 59).then_some((h, m))
                });
                if let Some((hour, minute)) = parsed {
                    PANEL.with_borrow_mut(|p| {
                        if let Some(folder) = p.as_mut().and_then(|p| p.folders.get_mut(i)) {
                            folder.hour = hour;
                            folder.minute = minute;
                        }
                    });
                    save_folders();
                    refresh_lists(win);
                    backup_daily_check(win);
                }
            }
        }
        (ID_BACKUP_NOW, 0) => {
            if let Some(i) = selected_folder(win) {
                let folder = PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.folders.get(i).cloned()));
                if let Some(mut folder) = folder {
                    // Copy now means this once, also for a folder whose switch is
                    // off (manual-only): the stored switch itself stays as it is.
                    folder.enabled = true;
                    backup_run(win, vec![folder]);
                    refresh_controls(win);
                }
            }
        }
        (ID_ENTRIES, 1) | (ID_JOBS, 1) | (ID_BACKUP_LIST, 1) => {
            // LBN_SELCHANGE: buttons follow the selection; the time box shows the folder's.
            if id == ID_BACKUP_LIST {
                if let Some(i) = selected_folder(win) {
                    let folder = PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.folders.get(i).cloned()));
                    if let Some(folder) = folder {
                        let item = GetDlgItem(win, ID_BACKUP_TIME as i32);
                        if !item.is_null() {
                            SetWindowTextW(item, w(&format!("{:02}:{:02}", folder.hour, folder.minute)).as_ptr());
                        }
                    }
                }
            }
            refresh_controls(win);
            let root = GetAncestor(win, GA_ROOT);
            if !root.is_null() {
                ui::status_dirty(root);
            }
        }
        _ => {}
    }
    // Every click and selection change ends with the whole view repainted, toolbar
    // and panel included: nothing stays a blank box after being clicked.
    repaint_all(win);
}

unsafe extern "system" fn list_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = LIST_OLD.get();
    match m {
        WM_RBUTTONDOWN => {
            // Select the row under the pointer, then offer the same actions as the toolbar.
            let (x, y) = ((lp & 0xffff) as i32, ((lp >> 16) & 0xffff) as i32);
            let hit = SendMessageW(h, LB_ITEMFROMPOINT, 0, lp);
            if hit >= 0 && (hit >> 16) == 0 {
                SendMessageW(h, LB_SETCURSEL, hit as usize & 0xffff, 0);
            }
            let parent = GetParent(h);
            refresh_controls(parent);
            if selected_entry(parent).is_some() {
                let menu = CreatePopupMenu();
                let trash_view = is_trash(&cur_dir());
                AppendMenuW(menu, MF_STRING, ID_DOWNLOAD, w(t!("Скачать…", "Download…", ja: "ダウンロード…", pt: "Baixar…", zh: "下载…", cs: "Stáhnout…", es: "Descargar…", de: "Herunterladen…", fr: "Télécharger…", tr: "İndir…", tw: "下載…", ko: "다운로드…")).as_ptr());
                AppendMenuW(menu, MF_STRING, ID_TRASH, w(if trash_view { restore_text() } else { trash_text() }).as_ptr());
                if trash_view {
                    AppendMenuW(menu, MF_STRING, ID_PURGE, w(t!("Удалить навсегда…", "Delete for good…", ja: "完全削除…", pt: "Excluir de vez…", zh: "永久删除…", cs: "Smazat natrvalo…", es: "Eliminar para siempre…", de: "Endgültig löschen…", fr: "Supprimer définitivement…", tr: "Kalıcı sil…", tw: "永久刪除…", ko: "영구 삭제…")).as_ptr());
                }
                let mut pt = POINT { x, y };
                ClientToScreen(h, &mut pt);
                let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, parent, ptr::null());
                DestroyMenu(menu);
                if picked > 0 {
                    command(parent, picked as usize, 0);
                }
            }
            0
        }
        WM_KEYDOWN if wp == 0x2E => {
            command(GetParent(h), if is_trash(&cur_dir()) { ID_PURGE } else { ID_TRASH }, 0);
            0
        }
        WM_KEYDOWN if wp == 0x0D => {
            command(GetParent(h), ID_DOWNLOAD, 0);
            0
        }
        WM_KEYDOWN if wp == 0x1B => {
            command(GetParent(h), ID_PANEL_CLOSE, 0); // Esc closes the narrow drawer
            0
        }
        _ => CallWindowProcW(std::mem::transmute::<isize, Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>>(old), h, m, wp, lp),
    }
}

/// The backup folder list: the switch drawn at a row's right edge is a real switch
/// (one click on it turns that folder on or off, like the mockup), Delete removes
/// the chosen folder and Enter toggles it. The rest is the list's own behaviour.
unsafe extern "system" fn backup_list_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let old = BACKUP_LIST_OLD.get();
    let call_old = |h: HWND, m: u32, wp: WPARAM, lp: LPARAM| {
        CallWindowProcW(std::mem::transmute::<isize, Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>>(old), h, m, wp, lp)
    };
    match m {
        WM_LBUTTONDOWN => {
            let (x, _y) = ((lp & 0xffff) as i32, ((lp >> 16) & 0xffff) as i32);
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            let hit = SendMessageW(h, LB_ITEMFROMPOINT, 0, lp);
            // The switch sits in the row's right sc(50)..sc(10) band (see draw_item).
            if hit >= 0 && (hit >> 16) == 0 && x >= cr.right - sc(54) {
                SendMessageW(h, LB_SETCURSEL, hit as usize & 0xffff, 0);
                SetFocus(h);
                command(GetParent(h), ID_BACKUP_TOGGLE, 0);
                return 0;
            }
            call_old(h, m, wp, lp)
        }
        WM_KEYDOWN if wp == 0x2E => {
            command(GetParent(h), ID_BACKUP_REMOVE, 0);
            0
        }
        WM_KEYDOWN if wp == 0x0D => {
            command(GetParent(h), ID_BACKUP_TOGGLE, 0);
            0
        }
        _ => call_old(h, m, wp, lp),
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(h);
            0
        }
        WM_SIZE => {
            layout(h);
            0
        }
        // Clicks and focus: the whole view repaints, controls included, so a click
        // on the folder area, the panel or a control can never leave the toolbar
        // a blank white box or the panel half-painted.
        WM_MOUSEACTIVATE => {
            repaint_all(h);
            MA_ACTIVATE as isize
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            SetFocus(h);
            repaint_all(h);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            repaint_all(h);
            0
        }
        WM_PARENTNOTIFY if matches!((wp & 0xffff) as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) => {
            // A control is about to take the click: restore the full picture first,
            // then the control draws its own pressed/selected state over it.
            repaint_all(h);
            0
        }
        WM_SHOWWINDOW => {
            if wp != 0 {
                repaint_all(h);
            }
            0
        }
        WM_WINDOWPOSCHANGED => {
            // Moved, resized or shown: repaint in full. A pure z-order touch
            // (BringWindowToTop from the layout/timer) must not repaint every time.
            let pos = &*(lp as *const WINDOWPOS);
            if IsWindowVisible(h) != 0 && (pos.flags & (SWP_NOMOVE | SWP_NOSIZE) != SWP_NOMOVE | SWP_NOSIZE || pos.flags & SWP_SHOWWINDOW != 0) {
                repaint_all(h);
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_KEYDOWN if wp == 0x1B => {
            command(h, ID_PANEL_CLOSE, 0);
            0
        }
        WM_TIMER => {
            // Self-healing once a second: while TeleDrive is the active tab the
            // explorer lists stay hidden and disabled and the view stays exactly
            // over their place, whatever else moved or re-showed them (a split
            // toggle, a pane switch, a layout this view was not told about).
            if IsWindowVisible(h) != 0 && is_cloud(&cur_dir()) {
                let (main_list, glist) = ST.with_borrow(|st| (st.main_list, st.glist));
                let hid = PANEL.with_borrow(|p| p.as_ref().map_or((false, false), |p| (p.hid_main, p.hid_glist)));
                if (hid.0 && IsWindowVisible(main_list) != 0) || (hid.1 && IsWindowVisible(glist) != 0) {
                    hide_lists();
                    if GetFocus() == main_list || GetFocus() == glist {
                        SetFocus(h);
                    }
                    repaint_all(h);
                }
                place_over_list();
            } else if IsWindowVisible(h) != 0 || is_cloud(&cur_dir()) {
                // Shown on a folder tab, or hidden on a TeleDrive tab (a pane
                // switch that did not go through a folder load): sync settles it.
                sync(GetAncestor(h, GA_ROOT));
            }
            // A deferred helper start (previous helper still exiting) lands here.
            let pending = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.pending_spawn));
            if pending && rs_cloud::settings::load().enabled && HELPER_PID.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                spawn_helper(h);
                send(Request::Status);
            }
            // Transfer progress while signed in; skipped while a request is in flight so
            // a slow answer cannot pile polls up behind it.
            let poll = PANEL.with_borrow(|p| {
                p.as_ref().is_some_and(|p| p.helper.is_some() && p.in_flight == 0 && p.auth == "signed-in")
            });
            if poll {
                send(Request::Jobs);
            }
            // Debounced backup scan after folder changes settle.
            let due = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.scan_at != 0 && now_millis() >= p.scan_at));
            if due {
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.scan_at = 0;
                    }
                });
                let folders: Vec<Folder> = PANEL.with_borrow(|p| {
                    p.as_ref().map_or(Vec::new(), |p| {
                        p.folders.iter().filter(|f| f.enabled && f.mode == Mode::OnChange).cloned().collect()
                    })
                });
                backup_run(h, folders);
            }
            // The daily schedule, checked twice a minute.
            let tick = PANEL.with_borrow_mut(|p| match p {
                Some(p) => {
                    p.ticks = if p.ticks >= 29 { 0 } else { p.ticks + 1 };
                    p.ticks
                }
                None => 1,
            });
            if tick == 0 {
                backup_daily_check(h);
            }
            0
        }
        WM_HELPER => {
            let (generation, kind, resp) = *Box::from_raw(lp as *mut (u64, Kind, Response));
            // Only from the current helper while still enabled: a late answer must not
            // resurrect a status after disabling or overwrite a restarted helper's state.
            let current = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.generation == generation));
            if current && rs_cloud::settings::load().enabled {
                on_response(h, kind, resp);
            }
            0
        }
        WM_BACKUP_CHANGED => {
            if backup_armed() {
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.scan_at = now_millis() + 2000;
                    }
                });
            }
            0
        }
        WM_BACKUP_FOUND => {
            let found = *Box::from_raw(lp as *mut Vec<Found>);
            if backup_armed() {
                let count = found.len();
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        for item in found {
                            let already = p.backup_queue.iter().any(|f| f.path == item.path)
                                || p.backup_sent.iter().any(|f| f.path == item.path)
                                || p.backup_jobs.iter().any(|(_, f)| f.path == item.path);
                            if !already {
                                p.backup_queue.push_back(item);
                            }
                        }
                    }
                });
                if count > 0 {
                    set_status(h, &tf!(
                        "Автокопия: файлов к копированию — {}.",
                        "Auto backup: {} file(s) to copy.",
                        ja: "自動バックアップ: コピーするファイル {} 件。",
                        pt: "Cópia automática: {} arquivo(s) para copiar.",
                        zh: "自动备份：{} 个文件待复制。",
                        cs: "Automatická záloha: {} soubor(ů) ke kopírování.",
                        es: "Copia automática: {} archivo(s) por copiar.",
                        de: "Automatische Sicherung: {} Datei(en) zu kopieren.",
                        fr: "Sauvegarde automatique : {} fichier(s) à copier.",
                        tr: "Otomatik yedek: kopyalanacak {} dosya.",
                        tw: "自動備份：{} 個檔案待複製。",
                        ko: "자동 백업: 복사할 파일 {}개.",
                        count
                    ));
                }
                backup_feed(h);
                backup_finish_runs();
                refresh_lists(h);
            }
            0
        }
        WM_DROPFILES => {
            use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW};
            let drop = wp as isize;
            let count = DragQueryFileW(drop as _, 0xFFFF_FFFF, ptr::null_mut(), 0);
            let mut paths = Vec::new();
            for i in 0..count {
                let mut buf = [0u16; 1024];
                let n = DragQueryFileW(drop as _, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
                if n > 0 {
                    paths.push(String::from_utf16_lossy(&buf[..n.min(buf.len())]));
                }
            }
            DragFinish(drop as _);
            upload_paths(h, paths);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            let quiet = [ID_BACKUP_HINT, ID_BACKUP_STATUS].iter().any(|id| GetDlgItem(h, *id as i32) == lp as HWND);
            SetTextColor(wp as _, if quiet { pal().dim } else { pal().text });
            SetBkColor(wp as _, pal().bg);
            PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.brush)) as LRESULT
        }
        WM_DRAWITEM => {
            draw_item(lp);
            1
        }
        WM_COMMAND => {
            let (id, code) = (wp & 0xffff, (wp >> 16) & 0xffff);
            command(h, id, code);
            0
        }
        WM_DESTROY => {
            stop_helper();
            if let Some(p) = PANEL.take() {
                DeleteObject(p.brush as _);
                DeleteObject(p.font as _);
                DeleteObject(p.font_small as _);
                DeleteObject(p.font_head as _);
            }
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

unsafe fn control(win: HWND, inst: HINSTANCE, font: isize, class: &str, text: &str, style: u32, id: usize) -> HWND {
    // Push buttons and lists are owner-drawn in the explorer palette; checkboxes and
    // edit boxes stay native so their tick and caret remain the system ones.
    let style = if class == "BUTTON" && style & BS_AUTOCHECKBOX == 0 {
        style | BS_OWNERDRAW
    } else if class == "LISTBOX" {
        style | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS
    } else {
        style
    };
    // WS_CLIPSIBLINGS: the narrow drawer floats over the table, and the table repainting
    // (every transfer poll) must not paint its rows over the panel controls.
    let c = CreateWindowExW(0, w(class).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, 0, 0, 10, 10, win, id as HMENU, inst, ptr::null());
    if class == "LISTBOX" && !c.is_null() {
        let height = match id {
            ID_ENTRIES => 38,
            ID_BACKUP_LIST => 46,
            _ => 36,
        };
        SendMessageW(c, 0x01A0, 0, sc(height) as isize); // LB_SETITEMHEIGHT: explorer-like rows
    }
    if !c.is_null() {
        SendMessageW(c, WM_SETFONT, font as usize, 1);
    }
    c
}

/// Create the TeleDrive view over the file list, once. It stays alive (hidden on folder
/// tabs) so transfers and auto backup keep working while the explorer is open.
unsafe fn ensure(main: HWND) -> Option<HWND> {
    if let Some(win) = PANEL.with_borrow(|p| p.as_ref().map(|p| p.win)) {
        return Some(win);
    }
    let (main_list, glist) = ST.with_borrow(|st| (st.main_list, st.glist));
    if main_list.is_null() || desk() {
        return None;
    }
    let inst = GetModuleHandleW(ptr::null());
    let class = w("RxCloud");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: class.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), ..std::mem::zeroed() });
    // A sibling of the file lists in the main window, over the main list's place:
    // as the list's child it was painted over by the list itself (see the module
    // note). `place_over_list` keeps it on that place from here on.
    let at = rect_in_parent(main_list);
    let win = CreateWindowExW(0, class.as_ptr(), w("TeleDrive").as_ptr(), WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, at.left, at.top, (at.right - at.left).max(0), (at.bottom - at.top).max(0), main, ptr::null_mut(), inst, ptr::null());
    if win.is_null() {
        return None;
    }
    let font = ui::font(13, 400, ui_face());
    let font_small = ui::font(11, 400, ui_face());
    let font_head = ui::font(15, 600, ui_face());
    let brush = CreateSolidBrush(pal().bg) as isize;
    PANEL.set(Some(Panel {
        win,
        brush,
        font,
        font_small,
        font_head,
        helper: None,
        in_flight: 0,
        auth: "signed-out".into(),
        entries: Vec::new(),
        jobs: Vec::new(),
        auto_listed: false,
        generation: 0,
        pending_spawn: false,
        done_seen: Vec::new(),
        folders: backup::load_folders(),
        state: backup::load_state(),
        backup_queue: VecDeque::new(),
        backup_sent: VecDeque::new(),
        backup_jobs: Vec::new(),
        backup_runs: Vec::new(),
        watchers: Vec::new(),
        scan_at: 0,
        ticks: 0,
        sig_entries: String::new(),
        sig_jobs: String::new(),
        sig_folders: String::new(),
        side_shown: true,
        drawer_open: false,
        hid_main: false,
        hid_glist: false,
    }));
    let btn = |text: &str, id: usize| control(win, inst, font, "BUTTON", text, WS_TABSTOP, id);
    btn(t!("Загрузить", "Upload", ja: "アップロード", pt: "Enviar", zh: "上传", cs: "Nahrát", es: "Subir", de: "Hochladen", fr: "Envoyer", tr: "Yükle", tw: "上傳", ko: "업로드"), ID_UPLOAD);
    btn(t!("Скачать", "Download", ja: "ダウンロード", pt: "Baixar", zh: "下载", cs: "Stáhnout", es: "Descargar", de: "Herunterladen", fr: "Télécharger", tr: "İndir", tw: "下載", ko: "다운로드"), ID_DOWNLOAD);
    btn(trash_text(), ID_TRASH);
    btn(t!("Удалить навсегда", "Delete for good", ja: "完全削除", pt: "Excluir de vez", zh: "永久删除", cs: "Smazat natrvalo", es: "Eliminar para siempre", de: "Endgültig löschen", fr: "Supprimer définitivement", tr: "Kalıcı sil", tw: "永久刪除", ko: "영구 삭제"), ID_PURGE);
    btn(t!("Обновить", "Refresh", ja: "更新", pt: "Atualizar", zh: "刷新", cs: "Obnovit", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", ko: "새로 고침"), ID_REFRESH);
    // All files / Trash live in the explorer sidebar (and the overflow menu), not as a
    // second toolbar toggle competing for the same row.
    btn(auto_backup_text(), ID_PANEL);
    btn(more_text(), ID_MORE);
    btn(t!("Закрыть панель", "Close panel", ja: "パネルを閉じる", pt: "Fechar painel", zh: "关闭面板", cs: "Zavřít panel", es: "Cerrar panel", de: "Panel schließen", fr: "Fermer le panneau", tr: "Paneli kapat", tw: "關閉面板", ko: "패널 닫기"), ID_PANEL_CLOSE);
    let entries = control(win, inst, font, "LISTBOX", "", WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, ID_ENTRIES);
    if !entries.is_null() {
        let old = SetWindowLongPtrW(entries, GWLP_WNDPROC, list_proc as *const () as isize);
        LIST_OLD.set(old);
    }
    control(win, inst, font, "STATIC", "", 0, ID_STATUS);
    // Sign-in form (hidden once connected).
    let enable_text = t!("Включить TeleDrive", "Turn on TeleDrive", ja: "TeleDrive をオンにする", pt: "Ligar o TeleDrive", zh: "打开 TeleDrive", cs: "Zapnout TeleDrive", es: "Activar TeleDrive", de: "TeleDrive einschalten", fr: "Activer TeleDrive", tr: "TeleDrive'ı aç", tw: "開啟 TeleDrive", ko: "TeleDrive 켜기");
    control(win, inst, font, "BUTTON", enable_text, BS_AUTOCHECKBOX | WS_TABSTOP, ID_ENABLE2);
    control(win, inst, font, "STATIC", "api_id", 0, 201);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, ID_API_ID);
    control(win, inst, font, "STATIC", "api_hash", 0, 202);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, ID_API_HASH);
    btn(t!("Сохранить ключи", "Save keys", ja: "キーを保存", pt: "Salvar chaves", zh: "保存密钥", cs: "Uložit klíče", es: "Guardar claves", de: "Schlüssel speichern", fr: "Enregistrer les clés", tr: "Anahtarları kaydet", tw: "儲存金鑰", ko: "키 저장"), ID_SAVE);
    btn(t!("Удалить ключи…", "Delete keys…", ja: "キーを削除…", pt: "Excluir chaves…", zh: "删除密钥…", cs: "Smazat klíče…", es: "Eliminar claves…", de: "Schlüssel löschen…", fr: "Supprimer les clés…", tr: "Anahtarları sil…", tw: "刪除金鑰…", ko: "키 삭제…"), ID_DELETE);
    control(win, inst, font, "STATIC", t!("Телефон", "Phone", ja: "電話番号", pt: "Telefone", zh: "手机号", cs: "Telefon", es: "Teléfono", de: "Telefon", fr: "Téléphone", tr: "Telefon", tw: "手機號碼", ko: "전화번호"), 0, 203);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, ID_PHONE);
    btn(t!("Отправить код", "Send code", ja: "コードを送信", pt: "Enviar código", zh: "发送验证码", cs: "Odeslat kód", es: "Enviar código", de: "Code senden", fr: "Envoyer le code", tr: "Kod gönder", tw: "傳送驗證碼", ko: "코드 보내기"), ID_SEND_CODE);
    control(win, inst, font, "STATIC", t!("Код входа", "Login code", ja: "ログインコード", pt: "Código de login", zh: "登录验证码", cs: "Přihlašovací kód", es: "Código de acceso", de: "Anmeldecode", fr: "Code de connexion", tr: "Giriş kodu", tw: "登入驗證碼", ko: "로그인 코드"), 0, 204);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, ID_CODE);
    btn(t!("Войти", "Sign in", ja: "サインイン", pt: "Entrar", zh: "登录", cs: "Přihlásit se", es: "Iniciar sesión", de: "Anmelden", fr: "Se connecter", tr: "Giriş yap", tw: "登入", ko: "로그인"), ID_SIGN_IN);
    control(win, inst, font, "STATIC", t!("Пароль 2FA", "2FA password", ja: "2FA パスワード", pt: "Senha 2FA", zh: "2FA 密码", cs: "Heslo 2FA", es: "Contraseña 2FA", de: "2FA-Passwort", fr: "Mot de passe 2FA", tr: "2FA parolası", tw: "2FA 密碼", ko: "2FA 비밀번호"), 0, 205);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, ID_PASSWORD);
    // Side panel (background first, so the drawer covers the table beneath it).
    control(win, inst, font, "STATIC", "", SS_OWNERDRAW, ID_PANEL_BG);
    let backup_list = control(win, inst, font, "LISTBOX", "", WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, ID_BACKUP_LIST);
    if !backup_list.is_null() {
        let old = SetWindowLongPtrW(backup_list, GWLP_WNDPROC, backup_list_proc as *const () as isize);
        BACKUP_LIST_OLD.set(old);
    }
    control(win, inst, font_small, "STATIC", backup_hint_text(), 0, ID_BACKUP_HINT);
    control(win, inst, font_small, "STATIC", "", 0x4000, ID_BACKUP_STATUS); // SS_ENDELLIPSIS: a long folder path ends in …
    btn(t!("Добавить папку…", "Add folder…", ja: "フォルダを追加…", pt: "Adicionar pasta…", zh: "添加文件夹…", cs: "Přidat složku…", es: "Añadir carpeta…", de: "Ordner hinzufügen…", fr: "Ajouter un dossier…", tr: "Klasör ekle…", tw: "加入資料夾…", ko: "폴더 추가…"), ID_BACKUP_ADD);
    btn(t!("Убрать", "Remove", ja: "削除", pt: "Remover", zh: "移除", cs: "Odebrat", es: "Quitar", de: "Entfernen", fr: "Retirer", tr: "Kaldır", tw: "移除", ko: "제거"), ID_BACKUP_REMOVE);
    btn(t!("Вкл / выкл", "On / off", ja: "オン / オフ", pt: "Ligar / desligar", zh: "开 / 关", cs: "Zap / vyp", es: "Activar / desactivar", de: "An / aus", fr: "Marche / arrêt", tr: "Aç / kapat", tw: "開 / 關", ko: "켜기 / 끄기"), ID_BACKUP_TOGGLE);
    btn(when_to_copy_text(), ID_BACKUP_MODE);
    control(win, inst, font, "STATIC", t!("Время каждый день", "Daily time", ja: "毎日の時刻", pt: "Hora diária", zh: "每日时间", cs: "Denní čas", es: "Hora diaria", de: "Tägliche Zeit", fr: "Heure quotidienne", tr: "Günlük saat", tw: "每日時間", ko: "매일 시간"), 0, 206);
    control(win, inst, font, "EDIT", "21:00", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, ID_BACKUP_TIME);
    btn(t!("Копировать сейчас", "Copy now", ja: "今すぐコピー", pt: "Copiar agora", zh: "立即复制", cs: "Kopírovat teď", es: "Copiar ahora", de: "Jetzt kopieren", fr: "Copier maintenant", tr: "Şimdi kopyala", tw: "立即複製", ko: "지금 복사"), ID_BACKUP_NOW);
    control(win, inst, font, "LISTBOX", "", WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, ID_JOBS);
    btn(t!("Пауза", "Pause", ja: "一時停止", pt: "Pausar", zh: "暂停", cs: "Pozastavit", es: "Pausar", de: "Pause", fr: "Pause", tr: "Duraklat", tw: "暫停", ko: "일시 중지"), ID_JOB_PAUSE);
    btn(t!("Продолжить", "Resume", ja: "再開", pt: "Retomar", zh: "继续", cs: "Pokračovat", es: "Reanudar", de: "Fortsetzen", fr: "Reprendre", tr: "Sürdür", tw: "繼續", ko: "계속"), ID_JOB_RESUME);
    btn(t!("Отменить", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소"), ID_JOB_CANCEL);
    control(win, inst, font, "STATIC", "", 0, ID_ACCOUNT);
    control(win, inst, font, "BUTTON", enable_text, BS_AUTOCHECKBOX | WS_TABSTOP, ID_ENABLE);
    btn(t!("Выйти", "Sign out", ja: "サインアウト", pt: "Sair", zh: "退出登录", cs: "Odhlásit se", es: "Cerrar sesión", de: "Abmelden", fr: "Se déconnecter", tr: "Çıkış yap", tw: "登出", ko: "로그아웃"), ID_SIGN_OUT);
    windows_sys::Win32::UI::Shell::DragAcceptFiles(win, 1);
    SetTimer(win, TIMER, 1000, None);
    layout(win);
    refresh_lists(win);
    let _ = (main, glist);
    Some(win)
}

/// Called after every folder load: show the TeleDrive view on its tabs, hide it on folder
/// tabs, and start it quietly when auto backup is set up (enabled, a folder chosen, and a
/// stored sign-in), so copies happen without opening the tab first.
pub(super) unsafe fn sync(main: HWND) {
    if desk() {
        return;
    }
    let dir = cur_dir();
    let on_cloud = is_cloud(&dir);
    if !on_cloud && PANEL.with_borrow(|p| p.is_none()) {
        // Not opened yet: only wake for a configured auto backup.
        if !rs_cloud::settings::load().enabled {
            return;
        }
        let folders = backup::load_folders();
        if !folders.iter().any(|f| f.enabled) {
            return;
        }
        let stored = matches!(rs_cloud::creds::load(), Ok(Some(c)) if c.has_session());
        if !stored {
            return;
        }
    }
    let Some(win) = ensure(main) else { return };
    if on_cloud {
        // The Auto backup / Account places are this same table with the panel open.
        if is_panel_place(&dir) {
            PANEL.with_borrow_mut(|p| {
                if let Some(p) = p {
                    p.side_shown = true;
                    p.drawer_open = true;
                }
            });
        }
        // The explorer lists under the view go away completely (hidden and
        // disabled): they cannot paint their background or column lines over
        // the panel, take a click, or keep the keyboard focus.
        let (main_list, glist) = ST.with_borrow(|st| (st.main_list, st.glist));
        let focus_was_list = GetFocus() == main_list || GetFocus() == glist;
        hide_lists();
        ShowWindow(win, SW_SHOW);
        place_over_list();
        layout(win);
        if focus_was_list {
            // The focus was on a list that just went away: it lands on the view,
            // never on a hidden list. Focus elsewhere (address box, a field in
            // the panel) is left alone on a reload of the same tab.
            SetFocus(win);
        }
        if rs_cloud::settings::load().enabled {
            if !helper_running() {
                spawn_helper(win);
                send(Request::Status);
            } else if signed_in() {
                send(Request::List { trashed: is_trash(&dir), refresh: false });
                send(Request::Jobs);
            }
        } else {
            set_status(win, off_text());
        }
        refresh_lists(win);
        repaint_all(win);
        ui::status_dirty(main);
    } else {
        ShowWindow(win, SW_HIDE);
        // Back to folder tabs: the lists work and show again (header included in
        // details view), however fast the tabs were switched, repainted in full
        // so no TeleDrive remnant stays, and the status line counts folders again.
        restore_lists();
        ui::status_dirty(main);
        // Leaving the tab keeps transfers and auto backup going. With neither, the
        // helper stops instead of idling behind folder tabs.
        let keep = PANEL.with_borrow(|p| {
            p.as_ref().is_some_and(|p| {
                p.jobs.iter().any(|j| j.running())
                    || (p.auth == "signed-in" && p.folders.iter().any(|f| f.enabled))
            })
        });
        if !keep && helper_running() {
            stop_helper();
        }
    }
}


#[cfg(test)]
mod layout_tests {
    use super::*;

    fn job(upload: bool, state: &str, done: u64, total: u64, name: &str) -> JobRow {
        JobRow { id: 1, upload, state: state.to_string(), done, total, name: name.to_string(), error: String::new() }
    }

    #[test]
    fn island_activity_names_the_top_running_job_sanitised() {
        assert_eq!(island_activity_lines(&[], &[], 0, "", 2000), "");
        assert_eq!(island_activity_lines(&[job(true, "done", 5, 5, "a.zip"), job(false, "failed", 1, 5, "b.zip")], &[], 0, "", 2000), "");
        // the active job wins over an earlier queued one; separators and newlines leave the name
        let jobs = [job(true, "queued", 0, 10, "first.zip"), job(false, "active", 1, 4, "ho|liday\nfinal.mp4")];
        assert_eq!(island_activity_lines(&jobs, &[], 0, "", 2000), "download|ho liday final.mp4|25|2000");
        assert_eq!(island_activity_lines(&[job(true, "paused", 3, 4, "a.zip")], &[], 0, "", 2000), "upload|a.zip|75|2000");
        // a backup copy is its own line, never also the transfer; waiting files have no percent yet
        let mut copy = job(true, "active", 1, 2, "docs.zip");
        copy.id = 7;
        let lines = island_activity_lines(&[copy, job(false, "active", 1, 4, "film.mp4")], &[7], 3, "next.txt", 2000);
        let mut it = lines.lines();
        assert_eq!(it.next(), Some("download|film.mp4|25|2000"));
        let backup = it.next().unwrap();
        assert!(backup.starts_with("backup|") && backup.contains("docs.zip") && backup.contains('3') && backup.ends_with("|50|2000"), "{backup}");
        let waiting = island_activity_lines(&[], &[], 2, "a.txt", 2000);
        assert!(waiting.starts_with("backup|") && waiting.contains("a.txt") && waiting.ends_with("||2000"), "{waiting}");
    }

    /// No two toolbar buttons overlap and none runs past the main area, at the plan's
    /// window widths and scales, in both places. Upload or the menu always remains.
    #[test]
    fn toolbar_never_overlaps() {
        for scale in [1.0f32, 1.25, 1.5] {
            for logical in [320, 480, 640, 800, 1024, 1280, 1600] {
                for trash_view in [false, true] {
                    // main_w is what is left beside the side panel when it is shown.
                    let geo = panel_geo((logical as f32 * scale) as i32, true, false, scale);
                    for main_w in [geo.main_w, (logical as f32 * scale) as i32] {
                        let (places, overflow) = toolbar_layout(main_w, trash_view, scale);
                        let mut sorted = places.clone();
                        sorted.sort_by_key(|p| p.x);
                        for pair in sorted.windows(2) {
                            assert!(pair[0].x + pair[0].w <= pair[1].x, "overlap {pair:?} main_w={main_w} scale={scale} trash={trash_view}");
                        }
                        for p in &places {
                            assert!(p.x >= 0 && p.x + p.w <= main_w, "past edge {p:?} main_w={main_w} scale={scale}");
                            assert!(!overflow.contains(&p.id), "placed and overflowed {p:?}");
                        }
                        assert!(places.iter().any(|p| p.id == ID_MORE), "menu always reachable main_w={main_w}");
                        if main_w >= (640.0 * scale) as i32 {
                            assert!(places.iter().any(|p| p.id == ID_UPLOAD && !p.icon_only), "upload labelled main_w={main_w} scale={scale}");
                            assert!(places.iter().any(|p| p.id == ID_PANEL), "panel reachable main_w={main_w}");
                        }
                    }
                }
            }
        }
    }

    /// Wide windows get the panel beside the table; narrow ones a drawer inside the
    /// view, and the table keeps the full width under it.
    #[test]
    fn panel_geo_wide_and_narrow() {
        for scale in [1.0f32, 1.25, 1.5] {
            let wide = panel_geo((1280.0 * scale) as i32, true, false, scale);
            assert!(wide.show_side && !wide.overlay);
            assert_eq!(wide.main_w + wide.side_w, (1280.0 * scale) as i32);
            let hidden = panel_geo((1280.0 * scale) as i32, false, false, scale);
            assert!(!hidden.show_side && hidden.main_w == (1280.0 * scale) as i32);
            let narrow = panel_geo((640.0 * scale) as i32, true, true, scale);
            assert!(narrow.show_side && narrow.overlay);
            assert_eq!(narrow.main_w, (640.0 * scale) as i32);
            assert!(narrow.side_x >= 0 && narrow.side_x + narrow.side_w <= narrow.main_w);
            let closed = panel_geo((640.0 * scale) as i32, true, false, scale);
            assert!(!closed.show_side && closed.overlay);
        }
    }

    /// Table columns stay ordered and inside the area at every width.
    #[test]
    fn columns_stay_inside() {
        for scale in [1.0f32, 1.25, 1.5] {
            for logical in [240, 320, 480, 640, 900, 1400] {
                let w = (logical as f32 * scale) as i32;
                let cols = columns_scaled(w, scale);
                assert_eq!(cols[0], 0);
                assert_eq!(cols[4], w);
                for pair in cols.windows(2) {
                    assert!(pair[0] <= pair[1], "columns out of order {cols:?} w={w} scale={scale}");
                }
            }
        }
    }
}
