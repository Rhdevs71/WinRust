//! Startup apps: the Run keys and Startup folders Explorer starts at sign-in, with the on/off word
//! Task Manager and Windows Settings keep in `Explorer\StartupApproved`. Scheduled tasks and
//! services also start programs at boot, but no Settings page controls them, so they are not listed.

use winrust_common::reg;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone)]
pub(super) struct Entry {
    pub name: String,
    /// The command (Run entries) or the file name (Startup folder), shown dim under the name.
    pub detail: String,
    /// Where it starts from, shown dim under the name: "Run", "Startup folder", ...
    pub source: &'static str,
    pub on: bool,
    /// All-users (HKLM) entry: toggling asks for administrator rights through UAC.
    pub admin: bool,
    /// StartupApproved subkey: "Run", "Run32" or "StartupFolder" (the elevated helper's allowlist).
    sub: &'static str,
    approved_key: String,
    value_name: String,
}

/// The StartupApproved verdict: no word means on (Windows' default); an even first byte
/// (02, 06) is on, an odd one (01, 03, 07) is off.
pub(super) fn approved_on(word: Option<&[u8]>) -> bool {
    word.and_then(|b| b.first()).is_none_or(|f| f & 1 == 0)
}

/// The 12-byte StartupApproved word Windows writes: 02 + zero time when on,
/// 03 + the FILETIME of the change when off.
pub(super) fn approved_bytes(on: bool, filetime: u64) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[0] = if on { 2 } else { 3 };
    if !on {
        b[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    b
}

/// Unix seconds -> Windows FILETIME (100 ns ticks since 1601).
pub(super) fn filetime(unix_secs: u64) -> u64 {
    (unix_secs + 11_644_473_600) * 10_000_000
}

/// The StartupApproved words of one key, read once for all its entries.
fn verdicts(approved_key: &str) -> Vec<(String, Vec<u8>)> {
    reg::values(approved_key).into_iter().filter(|(_, ty, _)| *ty == 3).map(|(n, _, b)| (n.to_lowercase(), b)).collect()
}

fn verdict(words: &[(String, Vec<u8>)], name: &str) -> bool {
    approved_on(words.iter().find(|(n, _)| *n == name.to_lowercase()).map(|(_, b)| b.as_slice()))
}

fn run_entries(key: &str, approved_sub: &'static str, source: &'static str, admin: bool, out: &mut Vec<Entry>) {
    let hive = key.split('\\').next().unwrap_or("HKCU");
    let approved_key = format!(r"{hive}\{APPROVED}\{approved_sub}");
    let words = verdicts(&approved_key);
    for (name, ty, data) in reg::values(key) {
        let Some(cmd) = reg::text(ty, &data).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { continue };
        out.push(Entry { on: verdict(&words, &name), name: name.clone(), detail: cmd, source, admin, sub: approved_sub, approved_key: approved_key.clone(), value_name: name });
    }
}

fn folder_entries(dir: Option<std::path::PathBuf>, hive: &str, source: &'static str, admin: bool, out: &mut Vec<Entry>) {
    let Some(dir) = dir else { return };
    let approved_key = format!(r"{hive}\{APPROVED}\StartupFolder");
    let words = verdicts(&approved_key);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        out.push(Entry { on: verdict(&words, &name), detail: e.path().display().to_string(), name: name.clone(), source, admin, sub: "StartupFolder", approved_key: approved_key.clone(), value_name: name });
    }
}

/// Every startup entry Settings can switch, sorted by name.
pub(super) fn entries() -> Vec<Entry> {
    let mut out = vec![];
    run_entries(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "Run", "Run", true, &mut out);
    run_entries(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run", "Run", "Run (all users)", false, &mut out);
    run_entries(r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32", "Run (32-bit, all users)", false, &mut out);
    let user = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
    folder_entries(user, "HKCU", "Startup folder", true, &mut out);
    let common = std::env::var_os("ProgramData").map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp"));
    folder_entries(common, "HKLM", "Startup folder (all users)", false, &mut out);
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.source.cmp(b.source)));
    out
}

fn write_word(approved_key: &str, value_name: &str, on: bool) -> bool {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    reg::set_binary(approved_key, value_name, &approved_bytes(on, filetime(secs)))
}

/// Writes the new verdict the way Windows does. The old word is backed up first (uninstall
/// restores it). An all-users entry without administrator rights goes through one UAC prompt
/// (`rust-settings.exe --startup ...`, the same shape as security's `--sec` helper); if the
/// prompt is refused nothing changes and the page simply reads the real state again.
pub(super) fn set(entry: &Entry, on: bool) -> bool {
    super::backup::record_old_full(&entry.approved_key, &entry.value_name);
    if !entry.admin || super::security::is_admin() {
        return write_word(&entry.approved_key, &entry.value_name, on);
    }
    let (sub, name) = (entry.sub, entry.value_name.clone());
    std::thread::spawn(move || {
        match run_elevated(sub, on, &name) {
            Some(true) => super::ping(),
            Some(false) => super::note(t!("Не удалось изменить автозапуск", "Could not change the startup entry", ja: "スタートアップ項目を変更できませんでした", pt: "Não foi possível alterar o item de inicialização", zh: "无法更改启动项", es: "No se pudo cambiar el elemento de inicio", de: "Autostart-Eintrag konnte nicht geändert werden", fr: "Impossible de modifier l’élément de démarrage", tr: "Başlangıç öğesi değiştirilemedi", tw: "無法變更啟動項目", ko: "시작 항목을 변경할 수 없습니다").into()),
            None => super::note(t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消", es: "Cancelado", de: "Abgebrochen", fr: "Annulé", tr: "İptal edildi", tw: "已取消", ko: "취소됨").into()),
        }
    });
    true
}

/// Runs this exe elevated for one all-users verdict. None = UAC refused, Some = helper result.
fn run_elevated(sub: &str, on: bool, name: &str) -> Option<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError},
        System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
    };
    let me = std::env::current_exe().ok()?;
    let args = ["--startup", sub, if on { "1" } else { "0" }, name].iter().map(|a| super::security::quote_win_arg(a)).collect::<Vec<_>>().join(" ");
    let (verb, exe, params) = (super::wide("runas"), super::wide(&me.to_string_lossy()), super::wide(&args));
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

/// A value name the helper may touch: a plain Run value or Startup-folder file name,
/// never a path, a journal separator or a control character.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | '|'))
}

/// Parses `--startup <Run|Run32|StartupFolder> <0|1> <name>`; anything else is refused.
fn parse_cli(args: &[String]) -> Option<(&'static str, bool, &str)> {
    let [sub, on, name] = args else { return None };
    let sub = match sub.as_str() {
        "Run" => "Run",
        "Run32" => "Run32",
        "StartupFolder" => "StartupFolder",
        _ => return None,
    };
    let on = match on.as_str() { "0" => false, "1" => true, _ => return None };
    valid_name(name).then_some((sub, on, name.as_str()))
}

/// The entry must really start from that all-users source; the helper writes no other verdict.
fn source_exists(sub: &str, name: &str) -> bool {
    match sub {
        "Run" => reg::values(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run").iter().any(|(n, ..)| n.eq_ignore_ascii_case(name)),
        "Run32" => reg::values(r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run").iter().any(|(n, ..)| n.eq_ignore_ascii_case(name)),
        _ => std::env::var_os("ProgramData")
            .map(|a| std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp"))
            .and_then(|d| std::fs::read_dir(d).ok())
            .is_some_and(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))),
    }
}

/// Entry point for the elevated helper: `rust-settings.exe --startup ...`.
/// Exit code: 0 ok, 1 refused/failed, 2 invalid arguments.
pub(super) fn run_cli(args: &[String]) -> i32 {
    let Some((sub, on, name)) = parse_cli(args) else { return 2 };
    if !source_exists(sub, name) {
        return 1;
    }
    let approved_key = format!(r"HKLM\{APPROVED}\{sub}");
    super::backup::record_old_full(&approved_key, name);
    if write_word(&approved_key, name, on) { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_word_verdicts() {
        assert!(approved_on(None)); // no word: Windows' default is on
        assert!(approved_on(Some(&[2, 0, 0, 0])));
        assert!(approved_on(Some(&[6, 0, 0, 0])));
        assert!(!approved_on(Some(&[3, 0, 0, 0])));
        assert!(!approved_on(Some(&[7, 0, 0, 0])));
        assert!(!approved_on(Some(&[1, 0, 0, 0]))); // written by some tools, seen on a live PC
        assert!(approved_on(Some(&[])));
    }

    #[test]
    fn approved_word_bytes_match_windows() {
        assert_eq!(approved_bytes(true, 123), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let off = approved_bytes(false, 0x01DD_0000_0000_0000);
        assert_eq!(off[0], 3);
        assert_eq!(u64::from_le_bytes(off[4..].try_into().unwrap()), 0x01DD_0000_0000_0000);
        assert!(approved_on(Some(&approved_bytes(true, 0))));
        assert!(!approved_on(Some(&approved_bytes(false, 0))));
    }

    #[test]
    fn helper_arguments_are_allowlisted() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_cli(&a(&["Run32", "0", "SunJavaUpdateSched"])), Some(("Run32", false, "SunJavaUpdateSched")));
        assert_eq!(parse_cli(&a(&["StartupFolder", "1", "Tailscale.lnk"])), Some(("StartupFolder", true, "Tailscale.lnk")));
        assert_eq!(parse_cli(&a(&["Run", "2", "X"])), None);
        assert_eq!(parse_cli(&a(&["HKLM\\Software\\X", "1", "X"])), None);
        assert_eq!(parse_cli(&a(&["Run", "1", "..\\evil"])), None);
        assert_eq!(parse_cli(&a(&["Run", "1", "a|b"])), None);
        assert_eq!(parse_cli(&a(&["Run", "1"])), None);
        assert_eq!(parse_cli(&a(&["Run", "1", "X", "extra"])), None);
    }

    #[test]
    fn filetime_epoch() {
        assert_eq!(filetime(0), 116_444_736_000_000_000);
    }
}
