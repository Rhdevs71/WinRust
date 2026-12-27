//! Automatic updates without a UAC prompt: a scheduled task runs `WinRust.exe autoupdate` as SYSTEM at boot and once a day.
//! It reads the latest release's signed manifest (manifest.rs), downloads only the exes whose hash differs from the
//! installed copy, checks each against the manifest and swaps it in. Nothing new is installed and no setting is changed:
//! only files that are already in Program Files get replaced.
//!
//! A running exe cannot be overwritten but can be renamed: the old one becomes `<name>.exe.old` (deleted on the next run)
//! and the new one is used from the program's next start (sign-in, reboot, or when rs-shell restarts it).
use crate::*;
mod engine;
mod manifest;
mod swap;
use engine::{ReleaseConfig, ReleaseTransport, apply_targets, check_release, latest_newer_version, needs_update};
use i18n::install::{ARP_KEY as ARP, autoupdate_enabled, home, self_exe, version_file};
use manifest::{marker_outdated, sha256_hex, ver};

/// The owner's ed25519 public key (`winrust-sign keygen`). The private half never enters the repository.
const KEY: &str = include_str!("../../update-key.pub");
/// This fork's own releases, never upstream's: an upstream release must
/// neither replace this build nor raise the update banner in it (the
/// signed-manifest check then simply finds nothing it can verify here
/// until the fork publishes signed releases of its own, and fails closed).
pub(crate) const BASE: &str = "https://github.com/Rhdevs71/WinRust/releases";
const TASK: &str = "WinRust-update";

/// Where a released file lives once installed (debloat.exe in two places). Names are the ones in payload.txt.
fn targets(name: &str) -> Vec<PathBuf> {
    let pf = program_files();
    match name {
        "WinRust.exe" => vec![self_exe()],
        "rs.exe" | "rs-launcher.exe" => vec![prog_dir().join(name)],
        "Task manager.exe" => vec![tm_dir().join("rtaskmgr-win32.exe")],
        "rs-du.exe" => vec![tm_dir().join(name)],
        "debloat.exe" => vec![tm_dir().join(name), db_dir().join(name)],
        "topbar.exe" | "reshell.exe" | "oxid-settings.exe" | "winrust-agent.exe" => vec![bar_dir().join(name)],
        "rust-explorer.exe" => vec![rx_dir().join(name), files_dir().join(FILES_EXE)],
        "rs-shell.exe" | "rs-cloud.exe" => vec![rx_dir().join(name)],
        "rs-wallpaper.exe" => vec![st_dir().join(name)],
        "wintools.exe" => vec![wt_dir().join(name)],
        "wiztree.exe" => vec![wz_dir().join(name)], // never Program Files\wiztree: that path is also the real WizTree.exe (#410)
        "photoview.exe" | "rust-settings.exe" | "rust-shortcuts.exe" | "purge.exe" => vec![pf.join(name.trim_end_matches(".exe")).join(name)],
        _ => vec![],
    }
}

/// curl.exe ships with Windows 10 1803+ and Windows 11 (schannel TLS, the system's certificates).
/// shortcut: no proxy from the user's settings (the task runs as SYSTEM); switch to WinHTTP if someone needs one.
struct CurlTransport;

impl ReleaseTransport for CurlTransport {
    fn fetch(&self, url: &str, dst: &Path) -> Result<(), String> {
        let curl = PathBuf::from(env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\curl.exe");
        run(&curl.to_string_lossy(), &["-fsSL", "--retry", "2", "--max-time", "600", "-o", &dst.to_string_lossy(), url])
    }
}

/// Leftovers of earlier swaps whose program has exited since.
fn sweep() {
    let names = PAYLOAD.iter().map(|(n, _)| *n).chain(["WinRust.exe"]);
    let dirs: Vec<PathBuf> = names.flat_map(targets).filter_map(|t| t.parent().map(Path::to_path_buf)).collect();
    for d in dirs {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.contains(".exe.old") || n.ends_with(".exe.new") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// One update run at a time, across the SYSTEM task, a person pressing
/// check-for-updates and the respawned copy: two runs swapping the same
/// files (and deleting each other's work folder) is how an install gets
/// half-replaced. A named mutex, so a crashed run releases it by itself;
/// Global because the task runs as SYSTEM in session 0 while a manual
/// check runs in the user's session. Access denied opening it means an
/// elevated/SYSTEM run already holds it: that reads as busy, not as free.
struct UpdateLock(windows_sys::Win32::Foundation::HANDLE);

impl UpdateLock {
    /// `Ok(None)`: another run holds the lock. `Err`: the lock itself failed.
    fn acquire() -> Result<Option<Self>, String> {
        use windows_sys::Win32::{
            Foundation::{ERROR_ACCESS_DENIED, GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::{CreateMutexW, WaitForSingleObject},
        };
        let name: Vec<u16> = "Global\\WinRust-autoupdate-lock\0".encode_utf16().collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            return if err == ERROR_ACCESS_DENIED { Ok(None) } else { Err(format!("update lock: {err}")) };
        }
        match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(Self(handle))),
            WAIT_TIMEOUT => {
                unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
                Ok(None)
            }
            other => {
                unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
                Err(format!("update lock: wait {other}"))
            }
        }
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// `autoupdate`: one check. Each file is on its own: a failed download leaves the others updated and itself as it was.
/// `now`: a person asked, so the switch that turns the daily check off does not apply.
pub(crate) fn autoupdate(now: bool) -> Result<String, String> {
    if !now && !autoupdate_enabled() {
        return Ok(t!("автообновление отключено", "autoupdate: disabled", ja: "自動更新: 無効", pt: "autoupdate: desativado", zh: "自动更新：已禁用").into());
    }
    let Some(lock) = UpdateLock::acquire()? else {
        let msg = t!("автообновление уже выполняется", "autoupdate: already running", ja: "自動更新は実行中です", pt: "autoupdate: já em execução", zh: "自动更新已在运行").to_string();
        log(&msg);
        return Ok(msg);
    };
    sweep();
    // an older release left WinRust Disk in the real WizTree's folder (#410): move it to its own before anything else
    if wz_old_install() {
        match wz_install() {
            Ok(()) => log(&format!("autoupdate: WinRust Disk -> {}", wz_dir().display())),
            Err(e) => log(&format!("autoupdate: WinRust Disk: {e}")),
        }
    }
    let work = home().join("update"); // under Program Files: a normal user cannot swap a file between check and copy
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let r = check(&work);
    let own = from_self(&work);
    let _ = fs::remove_dir_all(&work);
    for r in [&r, &own] {
        match r {
            Ok(m) if m.is_empty() => {}
            Ok(m) => log(&format!("autoupdate: {m}")),
            Err(e) => log(&tf!("autoupdate: ОШИБКА {e}", "autoupdate: ERROR {e}", ja: "自動更新: エラー {e}", pt: "autoupdate: ERRO {e}", zh: "autoupdate: 错误 {e}", es: "actualización automática: ERROR {e}", de: "autoupdate: FEHLER {e}", fr: "mise à jour automatique : ERREUR {e}", tr: "autoupdate: HATA {e}", tw: "autoupdate：錯誤 {e}")),
        }
    }
    // a new WinRust.exe was swapped in: it brings its plugins now (from_self), not at the next daily run.
    // The respawn keeps `now`: a person who asked for a check while automatic
    // updates are off must not have the new copy refuse the second half.
    drop(lock); // the respawned copy must be able to take the lock itself
    if r.as_ref().is_ok_and(|m| m.contains("WinRust.exe")) {
        let mut cmd = std::process::Command::new(self_exe());
        cmd.arg("autoupdate");
        if now {
            cmd.arg("now");
        }
        let _ = cmd.spawn();
    }
    r.and(own)
}

/// A release may ship WinRust.exe alone (the plugins ride inside it). Once the auto-updater has put such a release in
/// (version.txt is this copy's own version), this copy replaces installed plugins that differ from the ones it carries,
/// once per version (plugins.txt). A plugin updated by hand afterwards (`update`, a dev build) is left alone.
fn from_self(work: &Path) -> Result<String, String> {
    let own = format!("v{}", env!("CARGO_PKG_VERSION"));
    let read = |f: &str| fs::read_to_string(home().join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
    let me = env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    if read("version.txt") != own || read("plugins.txt") == own || me != self_exe().canonicalize().ok() {
        return Ok(String::new());
    }
    let (mut done, mut errs) = (vec![], vec![]);
    for (name, bytes) in PAYLOAD.iter() {
        let sha = sha256_hex(bytes);
        let stale: Vec<PathBuf> = targets(name).into_iter().filter(|t| needs_update(name, t, &sha)).collect();
        if stale.is_empty() {
            continue;
        }
        let tmp = work.join(name);
        match fs::write(&tmp, bytes).map_err(|e| format!("{name}: {e}")).and_then(|_| apply_targets(&tmp, &stale, &put)) {
            Ok(()) => done.push(*name),
            Err(e) => errs.push(e),
        }
    }
    let msg = if done.is_empty() { String::new() } else { tf!("{own}: обновлено {}", "{own}: updated {}", ja: "{own}: {} を更新しました", pt: "{own}: atualizado {}", zh: "{own}：已更新 {}", es: "{own}: actualizado {}", de: "{own}: {} aktualisiert", fr: "{own} : {} mis à jour", tr: "{own}: {} güncellendi", tw: "{own}：已更新 {}", done.join(", ")) };
    if errs.is_empty() {
        let _ = fs::write(home().join("plugins.txt"), &own); // failed files are retried on the next run
        Ok(msg)
    } else { Err(format!("{msg}; {}", errs.join("; "))) }
}

/// A newer signed release than this one, found by the installer window (None until found, or when up to date).
pub(crate) static NEWER: Mutex<Option<String>> = Mutex::new(None);

/// This build's version. Not the installed one: an old WinRust.exe then called itself new and hid the update (#311).
pub(crate) fn current() -> &'static str {
    concat!("v", env!("CARGO_PKG_VERSION"))
}

/// Asks GitHub for the latest signed manifest (only to compare versions, nothing is installed); remembers a newer one in `NEWER`.
pub(crate) fn look_for_update() -> Option<String> {
    // The installer window's background check is an automatic check too:
    // with automatic updates off it must not ask GitHub at all (a person
    // asking explicitly goes through `autoupdate now`, not this path).
    if !autoupdate_enabled() {
        *NEWER.lock().unwrap() = None;
        return None;
    }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let work = env::temp_dir().join(format!("winrust-vercheck-{}-{nonce}", std::process::id()));
    fs::create_dir(&work).ok()?;
    let r = latest_newer_version(BASE, &work, KEY, current(), &CurlTransport);
    let _ = fs::remove_dir_all(&work);
    *NEWER.lock().unwrap() = r.clone();
    r
}

fn check(work: &Path) -> Result<String, String> {
    let running = env::current_exe().ok().and_then(|p| p.canonicalize().ok()).zip(self_exe().canonicalize().ok());
    let running_own = running.is_some_and(|(running, own)| running == own).then(|| ver(current())).flatten();
    let own = ver(current());
    let cfg = ReleaseConfig { base: BASE, work, home: &home(), running_own: running_own.as_deref(), own_floor: own.as_deref(), key: KEY };
    check_release(&cfg, &CurlTransport, &targets, &put)
}

/// After install / uninstall: the task and the installer copy exist exactly while at least one plugin is installed.
pub(crate) fn updater_sync() {
    if PLUGINS.iter().any(|p| (p.installed)()) {
        soft(t!("автообновление не включено", "automatic updates were not enabled", ja: "自動更新は有効になりませんでした", pt: "as atualizações automáticas não foram ativadas", zh: "未启用自动更新", es: "no se activaron las actualizaciones automáticas", de: "automatische Updates wurden nicht aktiviert", fr: "les mises à jour automatiques n’étaient pas activées", tr: "otomatik güncellemeler etkinleştirilmedi", tw: "未啟用自動更新"), enable(false));
    } else {
        soft(t!("автообновление не удалено", "automatic updates were not removed", ja: "自動更新を削除できませんでした", pt: "as atualizações automáticas não foram removidas", zh: "未移除自动更新", es: "no se eliminaron las actualizaciones automáticas", de: "automatische Updates wurden nicht entfernt", fr: "les mises à jour automatiques n’ont pas été supprimées", tr: "otomatik güncellemeler kaldırılamadı", tw: "未移除自動更新"), remove_updater());
    }
}

/// No plugin left: stop the watcher instance already running, remove its
/// task and the installer copy, and clear the Installed-apps entry value
/// by value. `AutoUpdate` itself is never deleted: deleting an explicit
/// `AutoUpdate=0` (or the whole key) is exactly what lets a later
/// upstream installer read "missing" as enabled and turn updates back on.
/// A missing value is persisted as 0 for the same reason.
fn remove_updater() -> Result<(), String> {
    crate::task::stop(TASK)?;
    if crate::task::enabled(TASK)?.is_some() {
        crate::task::delete(TASK)?;
    }
    for name in ["DisplayName", "DisplayVersion", "Publisher", "DisplayIcon", "UninstallString", "NoModify", "NoRepair"] {
        let _ = run("reg", &["delete", ARP, "/v", name, "/f"]); // a missing value is already gone
    }
    if i18n::reg::get_dword(ARP, "AutoUpdate").is_none() {
        run("reg", &["add", ARP, "/v", "AutoUpdate", "/t", "REG_DWORD", "/d", "0", "/f"])?;
    }
    let _ = fs::remove_dir_all(home()); // fails harmlessly if this very copy is running
    Ok(())
}

/// Turns automatic updates on or off: persists `AutoUpdate` in HKLM and enables or disables the scheduled task.
pub(crate) fn set_autoupdate(on: bool) -> Result<String, String> {
    run("reg", &["add", ARP, "/v", "AutoUpdate", "/t", "REG_DWORD", "/d", if on { "1" } else { "0" }, "/f"])?;
    if on {
        // explicit on: also overrides a task disabled by hand. On failure the
        // registry goes back to 0, so the switch never claims on while the
        // task behind it was not actually enabled.
        if let Err(e) = enable(true) {
            let _ = run("reg", &["add", ARP, "/v", "AutoUpdate", "/t", "REG_DWORD", "/d", "0", "/f"]);
            return Err(e);
        }
        let msg = t!("автообновление включено", "automatic updates enabled", ja: "自動更新を有効にしました", pt: "atualizações automáticas ativadas", zh: "已启用自动更新").to_string();
        log(&format!("autoupdate: {msg}"));
        Ok(msg)
    } else {
        disable_task()?;
        let msg = t!("автообновление отключено", "automatic updates disabled", ja: "自動更新を無効にしました", pt: "atualizações automáticas desativadas", zh: "已禁用自动更新").to_string();
        log(&format!("autoupdate: {msg}"));
        Ok(msg)
    }
}

/// Disables the update task when one exists; a missing task is already the
/// wanted state, any other failure is reported, never swallowed.
fn disable_task() -> Result<(), String> {
    match crate::task::enabled(TASK)? {
        Some(_) => {
            crate::task::set_enabled(TASK, false)?;
            crate::task::stop(TASK) // disabling alone leaves the running watcher going
        }
        None => Ok(()),
    }
}

/// `explicit_on`: a person just turned automatic updates on, so a task they
/// had disabled by hand is re-enabled. The install/update sync path passes
/// false and respects that manual disable instead (see below).
fn enable(explicit_on: bool) -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    fs::create_dir_all(home()).map_err(|e| e.to_string())?;
    let same = me.canonicalize().ok().zip(self_exe().canonicalize().ok()).is_some_and(|(a, b)| a == b);
    // No downgrade: an older downloaded installer syncing state must not
    // replace a newer installed WinRust.exe (or its recorded version).
    let recorded = fs::read_to_string(version_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let recorded_newer = recorded.as_deref().is_some_and(|r| ver(r).zip(ver(current())).is_some_and(|(r, own)| r > own));
    if !same && !recorded_newer {
        put(&me, &self_exe())?;
        // installed by hand over an older release: the old marker kept About on it (#836); from_self now brings the other plugins
        let marker = version_file();
        if fs::read_to_string(&marker).is_ok_and(|s| marker_outdated(&s, current())) {
            soft("version.txt", fs::write(&marker, current()).map_err(|e| e.to_string()));
        }
    }
    let exe = self_exe().display().to_string();
    let uninstall = format!("\"{exe}\" rollback --yes");
    let display_version = if recorded_newer { recorded.as_deref().unwrap_or(current()).trim_start_matches('v') } else { env!("CARGO_PKG_VERSION") };
    let vals = [("DisplayName", "REG_SZ", "WinRust"), ("DisplayVersion", "REG_SZ", display_version), ("Publisher", "REG_SZ", "Lemxy"), ("DisplayIcon", "REG_SZ", &exe), ("UninstallString", "REG_SZ", &uninstall), ("NoModify", "REG_DWORD", "1"), ("NoRepair", "REG_DWORD", "1")];
    for (name, kind, data) in vals {
        soft(t!("нет записи в «Установленных приложениях»", "no entry in Installed apps", ja: "インストール済みアプリに登録されませんでした", pt: "sem entrada em Aplicativos instalados", zh: "未添加到“已安装的应用”", es: "no hay entrada en Aplicaciones instaladas", de: "kein Eintrag unter „Installierte Apps“", fr: "aucune entrée dans les applications installées", tr: "Yüklü uygulamalar listesinde kayıt yok", tw: "「已安裝的應用程式」中沒有項目"), run("reg", &["add", ARP, "/v", name, "/t", kind, "/d", data, "/f"]));
    }
    // Fork default off, persisted so a later upstream installer cannot
    // silently turn it back on by treating a missing value as enabled.
    // An explicit non-zero opt-in is respected; otherwise no task is
    // registered here and any task left by an upstream install is disabled.
    if i18n::reg::get_dword(ARP, "AutoUpdate").is_none() {
        // Not soft(): if this write fails, a missing value is exactly what an
        // upstream installer reads as enabled, so the failure must surface.
        run("reg", &["add", ARP, "/v", "AutoUpdate", "/t", "REG_DWORD", "/d", "0", "/f"])?;
    }
    if !autoupdate_enabled() {
        disable_task()?;
        return Ok(());
    }
    if crate::task::respect_manual_disable(explicit_on, crate::task::enabled(TASK)?) {
        // Opted in once, then disabled WinRust-update by hand in Task
        // Scheduler: an install/update sync must not silently re-register
        // (and thereby re-enable) it. Sync the registry to that choice so
        // Settings, the background check and the task all agree; turning
        // automatic updates on explicitly still re-enables everything.
        run("reg", &["add", ARP, "/v", "AutoUpdate", "/t", "REG_DWORD", "/d", "0", "/f"])?;
        log("autoupdate: WinRust-update task disabled by hand, AutoUpdate synced to 0");
        return Ok(());
    }
    // SYSTEM: writes Program Files without asking. At boot (after 5 min: the network is up) and daily at a random time.
    crate::task::Task { name: TASK, exe: &self_exe(), args: "autoupdate", user: None, highest: true, when: crate::task::When::BootAndDaily }.register()?;
    // Registering over a disabled task does not by itself prove it is back
    // on; say so explicitly (the manual-disable case returned above, so
    // this can never override it on the sync path).
    crate::task::set_enabled(TASK, true)
}
