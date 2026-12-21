//! Windows Update through the Windows Update Agent COM API (documented): look for updates, download and install them.
//! Searching and installing take minutes, so they run in a thread; the window shows `state()`. Installing needs administrator
//! rights (Windows says "access denied" otherwise, which is reported as such).
//! Like the Settings app, the updates Windows installs by itself ("Available updates") are kept apart from the optional
//! ones ("Optional updates": drivers, previews and the like), which are installed only when picked one by one (#335).
use std::sync::Mutex;
use windows::{
    Win32::System::{
        Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        UpdateAgent::*,
    },
    core::{BSTR, Interface},
};

/// An update waiting to be installed.
#[derive(Clone)]
pub struct Found {
    pub id: String, // UpdateID: the same update after another search
    pub title: String,
    pub optional: bool,
    pub driver: bool,
}

#[derive(Clone, Default)]
pub struct State {
    pub busy: Option<String>,      // what is going on right now
    pub found: Option<Vec<Found>>, // the updates waiting; None: not looked yet
    pub picked: Vec<String>,       // the optional updates picked to install, by id
    pub note: String,              // the result of the last action
}

static STATE: Mutex<State> = Mutex::new(State { busy: None, found: None, picked: Vec::new(), note: String::new() });

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

fn with<T>(f: impl FnOnce(&mut State) -> T) {
    if let Ok(mut s) = STATE.lock() {
        f(&mut s);
    }
}

/// Picks an optional update to install, or unpicks it.
pub fn pick(id: &str) {
    with(|s| match s.picked.iter().position(|p| p == id) {
        Some(i) => _ = s.picked.remove(i),
        None => s.picked.push(id.to_string()),
    });
}

fn session() -> windows::core::Result<IUpdateSession> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)
    }
}

fn search(s: &IUpdateSession) -> windows::core::Result<IUpdateCollection> {
    // no Type filter: drivers and firmware too, as Windows Update itself offers them (#100); they land among the optional ones
    unsafe { s.CreateUpdateSearcher()?.Search(&BSTR::from("IsInstalled=0 and IsHidden=0"))?.Updates() }
}

/// Optional: Windows would not install it by itself. It is not selected automatically (`AutoSelectOnWebSites`: driver
/// offers, previews) or is offered only to someone who browses for it (`IUpdate3::BrowseOnly`).
fn is_optional(u: &IUpdate) -> bool {
    unsafe {
        let browse_only = u.cast::<IUpdate3>().and_then(|u| u.BrowseOnly()).is_ok_and(|b| b.as_bool());
        browse_only || u.AutoSelectOnWebSites().is_ok_and(|b| !b.as_bool())
    }
}

fn describe(u: &IUpdate) -> Option<Found> {
    unsafe {
        Some(Found {
            id: u.Identity().ok()?.UpdateID().ok()?.to_string(),
            title: u.Title().ok()?.to_string(),
            optional: is_optional(u),
            driver: u.Type().is_ok_and(|t| t == utDriver),
        })
    }
}

fn list(c: &IUpdateCollection) -> Vec<Found> {
    unsafe { (0..c.Count().unwrap_or(0)).filter_map(|i| c.get_Item(i).ok()).filter_map(|u| describe(&u)).collect() }
}

/// How many updates Windows would install by itself.
pub fn available(found: &[Found]) -> usize {
    found.iter().filter(|f| !f.optional).count()
}

fn err_text(e: &windows::core::Error) -> String {
    if e.code().0 as u32 == 0x8007_0005 {
        t!("Нужны права администратора", "Administrator rights are needed", ja: "管理者権限が必要です", pt: "São necessários direitos de administrador", zh: "需要管理员权限", es: "Se necesitan permisos de administrador", de: "Administratorrechte sind erforderlich", fr: "Droits d’administrateur requis", tr: "Yönetici izni gerekiyor", tw: "需要系統管理員權限").into()
    } else {
        e.message()
    }
}

fn start(what: &str, done: impl FnOnce() + Send + 'static, job: impl FnOnce() -> String + Send + 'static) {
    let mut busy = true;
    with(|s| {
        busy = s.busy.is_some();
        if !busy {
            s.busy = Some(what.to_string());
        }
    });
    if busy {
        return;
    }
    std::thread::spawn(move || {
        let note = job();
        with(|s| (s.busy, s.note) = (None, note));
        done();
    });
}

/// Looks for updates.
pub fn check(done: impl FnOnce() + Send + 'static) {
    start(t!("Поиск обновлений…", "Checking for updates…", ja: "更新プログラムを確認しています…", pt: "Verificando atualizações…", zh: "正在检查更新…", es: "Buscando actualizaciones…", de: "Suche nach Updates …", fr: "Recherche de mises à jour…", tr: "Güncellemeler denetleniyor…", tw: "正在檢查更新…"), done, || match session().and_then(|s| search(&s)) {
        Ok(c) => {
            let t = list(&c);
            let n = available(&t);
            let note = if t.is_empty() {
                t!("Обновлений нет: установлены все", "You're up to date", ja: "最新の状態です", pt: "Você está atualizado", zh: "已安装所有更新", es: "Estás al día", de: "Sie sind auf dem neuesten Stand", fr: "Votre système est à jour", tr: "Her şey güncel", tw: "您的裝置已是最新狀態").into()
            } else {
                tf!("Найдено обновлений: {}", "Updates found: {}", ja: "見つかった更新プログラム: {}", pt: "Atualizações encontradas: {}", zh: "找到更新：{}", es: "Actualizaciones encontradas: {}", de: "Gefundene Updates: {}", fr: "Mises à jour trouvées : {}", tr: "Bulunan güncellemeler: {}", tw: "找到更新：{}", n) + &if n < t.len() { tf!(", необязательных: {}", ", optional: {}", ja: "、オプション: {}", pt: ", opcionais: {}", zh: "，可选：{}", t.len() - n) } else { String::new() }
            };
            with(|s| {
                s.picked.retain(|p| t.iter().any(|f| f.optional && &f.id == p)); // a pick survives a new search
                s.found = Some(t);
            });
            note
        }
        Err(e) => tf!("Не удалось проверить: {}", "Could not check: {}", ja: "確認できませんでした: {}", pt: "Não foi possível verificar: {}", zh: "无法检查：{}", es: "No se pudo comprobar: {}", de: "Prüfung nicht möglich: {}", fr: "Impossible de rechercher les mises à jour : {}", tr: "Denetlenemedi: {}", tw: "無法檢查：{}", err_text(&e)),
    });
}

/// Downloads and installs the updates Windows would install by itself (`picked` false), or the optional ones picked.
pub fn install(picked: bool, done: impl FnOnce() + Send + 'static) {
    let ids = state().picked;
    start(t!("Загрузка и установка обновлений…", "Downloading and installing updates…", ja: "更新プログラムをダウンロードしてインストールしています…", pt: "Baixando e instalando atualizações…", zh: "正在下载并安装更新…", es: "Descargando e instalando actualizaciones…", de: "Updates werden heruntergeladen und installiert …", fr: "Téléchargement et installation des mises à jour…", tr: "Güncellemeler indiriliyor ve yükleniyor…", tw: "正在下載並安裝更新…"), done, move || {
        let wanted = |f: &Found| if picked { f.optional && ids.contains(&f.id) } else { !f.optional };
        let mut done_ids = Vec::new();
        let mut run = || -> windows::core::Result<String> {
            unsafe {
                let s = session()?;
                let all = search(&s)?;
                let found: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER)?;
                for i in 0..all.Count()? {
                    let u = all.get_Item(i)?;
                    if let Some(f) = describe(&u).filter(|f| wanted(f)) {
                        if !u.EulaAccepted()?.as_bool() {
                            u.AcceptEula()?;
                        }
                        found.Add(&u)?;
                        done_ids.push(f.id);
                    }
                }
                if found.Count()? == 0 {
                    return Ok(t!("Нечего устанавливать", "Nothing to install", ja: "インストールするものはありません", pt: "Nada para instalar", zh: "没有要安装的内容").into());
                }
                let d = s.CreateUpdateDownloader()?;
                d.SetUpdates(&found)?;
                d.Download()?;
                let inst = s.CreateUpdateInstaller()?;
                inst.SetUpdates(&found)?;
                let r = inst.Install()?;
                Ok(if r.RebootRequired()?.as_bool() { t!("Установлено. Нужна перезагрузка", "Installed. Restart to finish", ja: "インストールしました。完了するには再起動してください", pt: "Instalado. Reinicie para concluir", zh: "安装完成，需要重启", es: "Instaladas. Reinicia para terminar", de: "Installiert. Neustart zum Abschließen", fr: "Installation terminée. Redémarrez pour terminer", tr: "Yüklendi. Tamamlamak için yeniden başlat", tw: "已安裝。請重新啟動以完成更新").into() } else { t!("Обновления установлены", "Updates installed", ja: "更新プログラムをインストールしました", pt: "Atualizações instaladas", zh: "更新已安装", es: "Actualizaciones instaladas", de: "Updates installiert", fr: "Mises à jour installées", tr: "Güncellemeler yüklendi", tw: "更新已安裝").into() })
            }
        };
        let r = run();
        match r {
            Ok(m) => {
                with(|s| {
                    if let Some(f) = s.found.as_mut() {
                        f.retain(|f| !done_ids.contains(&f.id));
                    }
                    s.picked.retain(|p| !done_ids.contains(p));
                });
                m
            }
            Err(e) => tf!("Не удалось установить: {}", "Could not install: {}", ja: "インストールできませんでした: {}", pt: "Não foi possível instalar: {}", zh: "无法安装：{}", es: "No se pudo instalar: {}", de: "Installation nicht möglich: {}", fr: "Impossible d’installer les mises à jour : {}", tr: "Yüklenemedi: {}", tw: "無法安裝：{}", err_text(&e)),
        }
    });
}

// ---- Pausing updates (the same values Windows' own page writes) ----

const PAUSE_KEY: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const PAUSE_VALUES: [&str; 6] = [
    "PauseUpdatesStartTime",
    "PauseUpdatesExpiryTime",
    "PauseFeatureUpdatesStartTime",
    "PauseFeatureUpdatesEndTime",
    "PauseQualityUpdatesStartTime",
    "PauseQualityUpdatesEndTime",
];

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm, exact for all years).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The civil date for days since 1970-01-01, the inverse of `days_from_civil`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Seconds since 1970 as Windows writes pause times: "2026-12-28T09:30:00Z" (UTC).
fn iso_utc(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// A pause time Windows wrote, back to seconds since 1970. None when it is not that shape.
fn parse_iso_utc(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let num = |a: usize, n: usize| s.get(a..a + n)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 2)? as u32, num(8, 2)? as u32);
    let (h, mi, se) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Until when updates are paused ("2026-12-28"), when they are; None when they run normally.
pub fn pause_until() -> Option<String> {
    let expiry = crate::sys::string(windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE, PAUSE_KEY, "PauseUpdatesExpiryTime")?;
    let until = parse_iso_utc(expiry.trim())?;
    (until > now_secs()).then(|| expiry.trim()[..10].to_string())
}

fn write_pause(days: u32) -> bool {
    if days == 0 {
        // resume: the pause values go away, as Windows' own Resume button leaves them
        let ok = PAUSE_VALUES.iter().all(|name| crate::sys::delete_hklm_value(PAUSE_KEY, name));
        return ok && pause_until().is_none();
    }
    let (start, end) = (iso_utc(now_secs()), iso_utc(now_secs() + days as i64 * 86_400));
    let ok = PAUSE_VALUES.iter().all(|name| {
        let value = if name.ends_with("StartTime") { &start } else { &end };
        crate::sys::set_hklm_string(PAUSE_KEY, name, value)
    });
    ok && pause_until().is_some()
}

/// Runs this exe elevated for one pause change. None = UAC refused, Some = helper result.
fn run_elevated(days: u32) -> Option<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
    };
    let me = std::env::current_exe().ok()?;
    let args = ["--wu-pause", &days.to_string()].iter().map(|a| crate::security::quote_win_arg(a)).collect::<Vec<_>>().join(" ");
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, exe, params) = (wide("runas"), wide(&me.to_string_lossy()), wide(&args));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    (info.lpVerb, info.lpFile, info.lpParameters) = (verb.as_ptr(), exe.as_ptr(), params.as_ptr());
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            return (GetLastError() != ERROR_CANCELLED).then_some(false);
        }
        if info.hProcess.is_null() {
            return Some(false);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Some(code == 0)
    }
}

/// Pauses updates for `days` (0 = resume now) in the background: the old values go to the
/// backup first, administrator rights are asked through UAC when this window has none, and
/// the result is reported only after a re-read confirms it.
pub fn set_pause(days: u32, done: impl FnOnce() + Send + 'static) {
    for name in PAUSE_VALUES {
        crate::backup::record_old_full(&format!(r"HKLM\{PAUSE_KEY}"), name);
    }
    start(
        if days == 0 {
            t!("Возобновление обновлений…", "Resuming updates…", ja: "更新を再開中…", pt: "Retomando atualizações…", zh: "正在恢复更新…", cs: "Obnovování aktualizací…", es: "Reanudando actualizaciones…", de: "Updates werden fortgesetzt …", fr: "Reprise des mises à jour…", tr: "Güncellemeler sürdürülüyor…", tw: "正在繼續更新…", ko: "업데이트 재개 중…")
        } else {
            t!("Пауза обновлений…", "Pausing updates…", ja: "更新を一時停止中…", pt: "Pausando atualizações…", zh: "正在暂停更新…", cs: "Pozastavování aktualizací…", es: "Pausando actualizaciones…", de: "Updates werden pausiert …", fr: "Pause des mises à jour…", tr: "Güncellemeler duraklatılıyor…", tw: "正在暫停更新…", ko: "업데이트 일시 중지 중…")
        },
        done,
        move || {
            let done = if crate::security::is_admin() { Some(write_pause(days)) } else { run_elevated(days) };
            match done {
                None => t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", cs: "Zrušeno", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", ko: "취소됨").into(),
                Some(true) if days == 0 => t!("Обновления возобновлены", "Updates resumed", ja: "更新を再開しました", pt: "Atualizações retomadas", zh: "更新已恢复", cs: "Aktualizace obnoveny", es: "Actualizaciones reanudadas", de: "Updates fortgesetzt", fr: "Mises à jour reprises", tr: "Güncellemeler devam ediyor", tw: "更新已繼續", ko: "업데이트가 재개됨").into(),
                Some(true) => tf!("Обновления на паузе до {}", "Updates paused until {}", ja: "{} まで更新を一時停止", pt: "Atualizações pausadas até {}", zh: "更新已暂停至 {}", cs: "Aktualizace pozastaveny do {}", es: "Actualizaciones pausadas hasta el {}", de: "Updates pausiert bis {}", fr: "Mises à jour en pause jusqu’au {}", tr: "Güncellemeler {} tarihine kadar duraklatıldı", tw: "更新已暫停至 {}", ko: "{}까지 업데이트 일시 중지", pause_until().unwrap_or_default()),
                Some(false) => t!("Не удалось изменить паузу обновлений", "Could not change the update pause", ja: "更新の一時停止を変更できませんでした", pt: "Não foi possível mudar a pausa de atualizações", zh: "无法更改更新暂停", cs: "Pauzu aktualizací se nepodařilo změnit", es: "No se pudo cambiar la pausa de actualizaciones", de: "Update-Pause konnte nicht geändert werden", fr: "Impossible de changer la pause des mises à jour", tr: "Güncelleme duraklatması değiştirilemedi", tw: "無法變更更新暫停", ko: "업데이트 일시 중지를 바꾸지 못했습니다").into(),
            }
        },
    );
}

/// Entry point for the elevated helper: `rust-settings.exe --wu-pause <days 0..=35>`.
/// Exit code: 0 ok, 1 failed, 2 invalid arguments.
pub fn run_cli(args: &[String]) -> i32 {
    match args {
        [days] => match days.parse::<u32>() {
            Ok(days) if days <= 35 => {
                if write_pause(days) { 0 } else { 1 }
            }
            _ => 2,
        },
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_times_round_trip() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(parse_iso_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_utc(&iso_utc(1_800_000_000)), Some(1_800_000_000));
        assert_eq!(iso_utc(parse_iso_utc("2026-12-28T09:30:00Z").unwrap()), "2026-12-28T09:30:00Z");
        assert_eq!(parse_iso_utc("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso_utc("28.12.2026"), None);
        assert_eq!(parse_iso_utc(""), None);
    }
}
