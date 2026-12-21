//! topbar: the look files in %ProgramData%\WinRust. The bar runs elevated, so the ones it creates are read-only to the
//! user's other programs; Settings (rust-settings) changes the look too, so users may write them (write only: not delete).

pub(crate) fn let_users_write() {
    use std::os::windows::process::CommandExt;
    let Some(dir) = winrust_common::style::data_dir() else { return };
    let icacls = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\icacls.exe");
    std::thread::spawn(move || {
        for name in winrust_common::style::SHARED_DIRS {
            let d = dir.join(name);
            // the bar creates them elevated; users may then drop .wrtheme themes and custom icon PNGs in
            if std::fs::create_dir_all(&d).is_ok() && std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
                let _ = std::process::Command::new(&icacls).arg(&d).args(["/grant", "*S-1-5-32-545:(OI)(CI)(W)"]).creation_flags(0x0800_0000).output();
            }
        }
        // Settings writes personal.txt (widgets, macOS surfaces, bar
        // material); if the bar never created it, Settings may not be able
        // to create it in the elevated folder, so an empty one (every
        // switch off) is put there first and then made writable.
        let personal = dir.join("personal.txt");
        if std::fs::symlink_metadata(&personal).is_err() {
            let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(&personal);
        }
        for name in winrust_common::style::SHARED_FILES {
            let f = dir.join(name);
            // a plain file only, never through a link
            if std::fs::symlink_metadata(&f).is_ok_and(|m| m.is_file()) {
                let _ = std::process::Command::new(&icacls).arg(&f).args(["/grant", "*S-1-5-32-545:(W)"]).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).output();
            }
        }
    });
}
