//! Battery, power plan and drive space: documented Win32 calls (GetSystemPowerStatus, powrprof, GetDiskFreeSpaceExW).
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{Foundation::*, Storage::FileSystem::*, System::Power::*},
    core::GUID,
};

const DRIVE_FIXED: u32 = 3; // GetDriveTypeW

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

pub fn size(bytes: u64) -> String {
    const GB: f64 = (1u64 << 30) as f64;
    let b = bytes as f64;
    if b >= 1024.0 * GB { format!("{:.2} TB", b / (1024.0 * GB)) } else { format!("{:.1} GB", b / GB) }
}

/// "73%, on battery" / "100%, plugged in" / "No battery".
pub fn battery(on_ac: u8, flag: u8, percent: u8) -> String {
    if flag == 128 || flag == 255 || percent > 100 {
        return t!("Нет батареи", "No battery", ja: "バッテリーなし", pt: "Sem bateria", zh: "无电池", es: "Sin batería", de: "Kein Akku", fr: "Aucune batterie", tr: "Pil yok", tw: "無電池").into();
    }
    let src = if on_ac == 1 { t!("от сети", "plugged in", ja: "電源接続中", pt: "conectado à tomada", zh: "已接通电源", es: "enchufado", de: "am Netz", fr: "branché sur secteur", tr: "prize takılı", tw: "已接上電源") } else { t!("от батареи", "on battery", ja: "バッテリー駆動", pt: "na bateria", zh: "使用电池", es: "con batería", de: "im Akkubetrieb", fr: "sur batterie", tr: "pilden çalışıyor", tw: "使用電池") };
    format!("{percent}%, {src}")
}

pub fn battery_text() -> String {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return "?".into();
    }
    battery(s.ACLineStatus, s.BatteryFlag, s.BatteryLifePercent)
}

/// Fixed drives as (letter, free, total).
pub fn drives() -> Vec<(char, u64, u64)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let root: Vec<u16> = format!("{}:\\", (b'A' + i) as char).encode_utf16().chain([0]).collect();
            if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
                return None;
            }
            let (mut free, mut total, mut _all) = (0u64, 0u64, 0u64);
            (unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, &mut _all) } != 0).then_some(((b'A' + i) as char, free, total))
        })
        .collect()
}

fn schemes() -> Vec<GUID> {
    let mut out = vec![];
    for i in 0.. {
        let mut g: GUID = unsafe { std::mem::zeroed() };
        let mut n = size_of::<GUID>() as u32;
        if unsafe { PowerEnumerate(null_mut(), null(), null(), ACCESS_SCHEME, i, &mut g as *mut GUID as *mut u8, &mut n) } != ERROR_SUCCESS {
            break;
        }
        out.push(g);
    }
    out
}

fn active() -> Option<GUID> {
    let mut p: *mut GUID = null_mut();
    if unsafe { PowerGetActiveScheme(null_mut(), &mut p) } != ERROR_SUCCESS || p.is_null() {
        return None;
    }
    let g = unsafe { *p };
    unsafe { LocalFree(p as _) };
    Some(g)
}

fn name_of(g: &GUID) -> String {
    let mut n = 0u32;
    unsafe { PowerReadFriendlyName(null_mut(), g, null(), null(), null_mut(), &mut n) };
    if n < 2 {
        return "?".into();
    }
    let mut buf = vec![0u8; n as usize];
    if unsafe { PowerReadFriendlyName(null_mut(), g, null(), null(), buf.as_mut_ptr(), &mut n) } != ERROR_SUCCESS {
        return "?".into();
    }
    let w: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&w)
}

pub fn plan_text() -> String {
    active().map_or("?".into(), |g| name_of(&g))
}

/// The power plans' names and the index of the active one.
pub fn plans() -> (Vec<String>, Option<usize>) {
    let all = schemes();
    let cur = active().and_then(|c| all.iter().position(|g| same(g, &c)));
    (all.iter().map(name_of).collect(), cur)
}

pub fn set_plan(i: usize) {
    if let Some(g) = schemes().get(i) {
        unsafe { PowerSetActiveScheme(null_mut(), g) };
    }
}

/// Screen-off and sleep timeouts of the active plan (seconds; 0 = never), written for mains and battery alike.
#[derive(Clone, Copy)]
pub enum Timeout {
    Screen,
    Sleep,
}

const VIDEO: GUID = GUID { data1: 0x7516b95f, data2: 0xf776, data3: 0x4464, data4: [0x8c, 0x53, 0x06, 0x16, 0x7f, 0x40, 0xcc, 0x99] };
const VIDEO_IDLE: GUID = GUID { data1: 0x3c0bc021, data2: 0xc8a8, data3: 0x4e07, data4: [0xa9, 0x73, 0x6b, 0x14, 0xcb, 0xcb, 0x2b, 0x7e] };
const SLEEP: GUID = GUID { data1: 0x238c9fa8, data2: 0x0aad, data3: 0x41ed, data4: [0x83, 0xf4, 0x97, 0xbe, 0x24, 0x2c, 0x8f, 0x20] };
const SLEEP_IDLE: GUID = GUID { data1: 0x29f6c1db, data2: 0x86da, data3: 0x48c5, data4: [0x9f, 0xdb, 0xf2, 0xb6, 0x7b, 0x1f, 0x44, 0xda] };
const STEPS: [u32; 10] = [60, 120, 180, 300, 600, 900, 1200, 1800, 3600, 0];

fn ids(t: Timeout) -> (&'static GUID, &'static GUID) {
    match t {
        Timeout::Screen => (&VIDEO, &VIDEO_IDLE),
        Timeout::Sleep => (&SLEEP, &SLEEP_IDLE),
    }
}

pub fn timeout(t: Timeout) -> Option<u32> {
    let (g, (sub, set)) = (active()?, ids(t));
    let mut v = 0u32;
    (unsafe { PowerReadACValueIndex(null_mut(), &g, sub, set, &mut v) } == ERROR_SUCCESS).then_some(v)
}

pub fn timeout_text(t: Timeout) -> String {
    timeout(t).map_or("?".into(), secs_text)
}

fn secs_text(s: u32) -> String {
    match s {
        0 => t!("Никогда", "Never", ja: "なし", pt: "Nunca", zh: "从不", es: "Nunca", de: "Nie", fr: "Jamais", tr: "Asla", tw: "永不").into(),
        s if s < 3600 => tf!("{} мин", "{} min", ja: "{} 分", pt: "{} min", zh: "{} min", de: "{} Min.", tr: "{} dk", tw: "{} 分鐘", s / 60),
        s => tf!("{} ч", "{} h", ja: "{} 時間", pt: "{} h", zh: "{} h", de: "{} Std.", tr: "{} sa", tw: "{} 小時", s / 3600),
    }
}

/// The timeouts to pick from and the index of the current one (None: an unusual value set elsewhere).
pub fn timeouts(t: Timeout) -> (Vec<String>, Option<usize>) {
    let cur = timeout(t);
    (STEPS.iter().map(|&s| secs_text(s)).collect(), STEPS.iter().position(|&s| Some(s) == cur))
}

/// Sets the timeout to entry `i` of `timeouts()`, for mains and battery alike.
pub fn set_timeout(t: Timeout, i: usize) {
    let (Some(g), Some(&v)) = (active(), STEPS.get(i)) else { return };
    let (sub, set) = ids(t);
    unsafe {
        PowerWriteACValueIndex(null_mut(), &g, sub, set, v);
        PowerWriteDCValueIndex(null_mut(), &g, sub, set, v);
        PowerSetActiveScheme(null_mut(), &g); // applies the change
    }
}

/// Battery saver right now (SYSTEM_STATUS_FLAG_SAVER_ON); None on a machine with no battery.
pub fn battery_saver_on() -> Option<bool> {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 || s.BatteryFlag == 128 || s.BatteryFlag == 255 {
        return None;
    }
    Some(s.SystemStatusFlag & 1 != 0)
}

/// What the machine can do about hibernation, as one honest line: supported or not, and whether
/// the hibernation file is there (without it neither hibernate nor fast startup can work).
pub fn hibernate_text() -> String {
    let mut caps: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    if !unsafe { GetPwrCapabilities(&mut caps) } {
        return "?".into();
    }
    if !caps.SystemS4 {
        return t!("не поддерживается", "not supported", ja: "未対応", pt: "não suportado", zh: "不支持", cs: "nepodporováno", es: "no compatible", de: "nicht unterstützt", fr: "non pris en charge", tr: "desteklenmiyor", tw: "不支援", ko: "지원되지 않음").into();
    }
    if caps.HiberFilePresent {
        t!("доступна, файл гибернации на месте", "available, hibernation file present", ja: "利用可能、休止状態ファイルあり", pt: "disponível, arquivo de hibernação presente", zh: "可用，休眠文件存在", cs: "dostupná, soubor hibernace existuje", es: "disponible, archivo de hibernación presente", de: "verfügbar, Ruhezustandsdatei vorhanden", fr: "disponible, fichier de veille présent", tr: "kullanılabilir, hazırda bekletme dosyası var", tw: "可用，休眠檔案存在", ko: "사용 가능, 최대 절전 파일 있음").into()
    } else {
        t!("поддерживается, но файл гибернации отсутствует", "supported, but the hibernation file is missing", ja: "対応していますが休止状態ファイルがありません", pt: "suportado, mas o arquivo de hibernação falta", zh: "支持，但休眠文件缺失", cs: "podporováno, ale soubor hibernace chybí", es: "compatible, pero falta el archivo de hibernación", de: "unterstützt, aber die Ruhezustandsdatei fehlt", fr: "pris en charge, mais le fichier de veille est absent", tr: "destekleniyor ama hazırda bekletme dosyası yok", tw: "支援，但休眠檔案缺失", ko: "지원되지만 최대 절전 파일이 없음").into()
    }
}

const FAST_BOOT_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";

/// Fast startup (HiberbootEnabled): None when the value is absent (hibernation off or never
/// configured — the switch then has nothing real to flip, so it is drawn disabled).
pub fn fast_startup() -> Option<bool> {
    crate::sys::dword(windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE, FAST_BOOT_KEY, "HiberbootEnabled").map(|v| v != 0)
}

fn write_fast_startup(on: bool) -> bool {
    crate::sys::set_hklm_dword(FAST_BOOT_KEY, "HiberbootEnabled", u32::from(on)) && fast_startup() == Some(on)
}

/// Runs this exe elevated for the fast-startup switch. None = UAC refused, Some = helper result.
fn run_elevated(on: bool) -> Option<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
    };
    let me = std::env::current_exe().ok()?;
    let args = ["--power", "fastboot", if on { "1" } else { "0" }].iter().map(|a| crate::security::quote_win_arg(a)).collect::<Vec<_>>().join(" ");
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

/// Flips fast startup in the background: old value to the backup first, UAC when this window
/// has no administrator rights, and the result reported only after a re-read confirms it.
pub fn set_fast_startup_async(on: bool) {
    crate::backup::record_old_full(&format!(r"HKLM\{FAST_BOOT_KEY}"), "HiberbootEnabled");
    std::thread::spawn(move || {
        let done = if crate::security::is_admin() { Some(write_fast_startup(on)) } else { run_elevated(on) };
        crate::note(match done {
            None => t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", cs: "Zrušeno", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", ko: "취소됨").into(),
            Some(true) if on => t!("Быстрый запуск включён", "Fast startup on", ja: "高速スタートアップを有効にしました", pt: "Inicialização rápida ligada", zh: "快速启动已开启", cs: "Rychlé spuštění zapnuto", es: "Inicio rápido activado", de: "Schnellstart ein", fr: "Démarrage rapide activé", tr: "Hızlı başlatma açık", tw: "快速啟動已開啟", ko: "빠른 시작 켜짐").into(),
            Some(true) => t!("Быстрый запуск выключен", "Fast startup off", ja: "高速スタートアップを無効にしました", pt: "Inicialização rápida desligada", zh: "快速启动已关闭", cs: "Rychlé spuštění vypnuto", es: "Inicio rápido desactivado", de: "Schnellstart aus", fr: "Démarrage rapide désactivé", tr: "Hızlı başlatma kapalı", tw: "快速啟動已關閉", ko: "빠른 시작 꺼짐").into(),
            Some(false) => t!("Не удалось изменить быстрый запуск", "Could not change fast startup", ja: "高速スタートアップを変更できませんでした", pt: "Não foi possível mudar a inicialização rápida", zh: "无法更改快速启动", cs: "Rychlé spuštění se nepodařilo změnit", es: "No se pudo cambiar el inicio rápido", de: "Schnellstart konnte nicht geändert werden", fr: "Impossible de changer le démarrage rapide", tr: "Hızlı başlatma değiştirilemedi", tw: "無法變更快速啟動", ko: "빠른 시작을 바꾸지 못했습니다").into(),
        });
    });
}

/// Entry point for the elevated helper: `rust-settings.exe --power fastboot <0|1>`.
/// Exit code: 0 ok, 1 failed, 2 invalid arguments.
pub fn run_cli(args: &[String]) -> i32 {
    match args {
        [what, on] if what == "fastboot" && matches!(on.as_str(), "0" | "1") => {
            if write_fast_startup(on == "1") { 0 } else { 1 }
        }
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_gb_and_tb() {
        assert_eq!(size(500 << 30), "500.0 GB");
        assert_eq!(size(2 << 40), "2.00 TB");
    }

    #[test]
    fn battery_text_covers_no_battery_and_both_sources() {
        assert_eq!(battery(1, 128, 255), "Нет батареи");
        assert_eq!(battery(0, 0, 73), "73%, от батареи");
        assert_eq!(battery(1, 8, 100), "100%, от сети");
    }

    #[test]
    fn timeout_names() {
        assert_eq!(secs_text(0), "Никогда");
        assert_eq!(secs_text(300), "5 мин");
        assert_eq!(secs_text(3600), "1 ч");
        assert_eq!(STEPS.len(), 10);
    }
}
