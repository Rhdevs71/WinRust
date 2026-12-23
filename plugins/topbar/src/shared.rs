//! topbar: the look files in %ProgramData%\WinRust. The bar runs elevated, so the ones it creates are read-only to the
//! user's other programs; Settings (rust-settings) changes the look too, so users may read and write them (not delete).
//! Read matters as much as write: Settings shows the current value of every switch from these files and reads its
//! own write back before flipping a row, so a write-only grant made every switch read as off after an update and
//! silently refused the toggle (the widget that would not turn on). These are look settings, not secrets.

/// A shared file Settings must be able to write even when nobody has chosen
/// a value yet, with the content that means exactly what its absence means.
/// Only files whose absence Settings could not repair itself are listed:
/// the folder is created elevated, so an unelevated Settings cannot create
/// a missing style.txt/side.txt there, and a preset then half-applied
/// (personal.txt written, the dock style refused). lang.txt, glass.txt and
/// oxid-welcome.txt stay absent until chosen: their existence itself is a
/// choice (a picked language, the Oxid welcome already answered).
fn defaults() -> Vec<(&'static str, String)> {
    use winrust_common::style as st;
    let flag = |on: bool| if on { "1".to_string() } else { "0".to_string() };
    vec![
        ("style.txt", "normal".into()),
        ("colors.txt", String::new()),
        ("side.txt", "bottom".into()),
        ("autohide.txt", "0".into()),
        ("bar-size.txt", "1".into()),
        ("icon-size.txt", "60".into()),
        ("bar-opacity.txt", "100".into()),
        ("align-left.txt", flag(st::align_left())),
        ("start-left.txt", flag(st::start_left())),
        ("floating.txt", flag(st::floating())),
        ("themes.txt", String::new()),
        ("dock-apps.txt", String::new()),
        ("icons.txt", winrust_common::theme_file::icon_variant_name(winrust_common::icons::variant()).into()),
        ("windows-looks.txt", "light=\ndark=\n".into()),
        ("tray-all.txt", flag(st::tray_all())),
        ("alttab-monitor.txt", flag(st::alttab_per_monitor())),
        ("theme.txt", String::new()),
        ("radius.txt", "8".into()),
        ("personal.txt", String::new()),
    ]
}

pub(crate) fn let_users_write() {
    use std::os::windows::process::CommandExt;
    let Some(dir) = winrust_common::style::data_dir() else { return };
    let icacls = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\icacls.exe");
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        // the folder itself: Settings may create a shared file that does not
        // exist yet (lang.txt, glass.txt before their first choice) without
        // elevation; no delete-child right, so existing files stay put
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            let _ = std::process::Command::new(&icacls).arg(&dir).args(["/grant", "*S-1-5-32-545:(R,W)"]).creation_flags(0x0800_0000).output();
        }
        for name in winrust_common::style::SHARED_DIRS {
            let d = dir.join(name);
            // the bar creates them elevated; users may then drop .wrtheme themes and custom icon PNGs in
            if std::fs::create_dir_all(&d).is_ok() && std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
                let _ = std::process::Command::new(&icacls).arg(&d).args(["/grant", "*S-1-5-32-545:(OI)(CI)(R,W)"]).creation_flags(0x0800_0000).output();
            }
        }
        // Every shared look file exists before Settings needs it (see
        // defaults): an absent one is put there with its no-choice content
        // first and then made writable below, never through a link.
        for (name, text) in defaults() {
            let f = dir.join(name);
            if std::fs::symlink_metadata(&f).is_err() {
                let _ = std::fs::write(&f, text);
            }
        }
        for name in winrust_common::style::SHARED_FILES {
            let f = dir.join(name);
            // a plain file only, never through a link
            if std::fs::symlink_metadata(&f).is_ok_and(|m| m.is_file()) {
                let _ = std::process::Command::new(&icacls).arg(&f).args(["/grant", "*S-1-5-32-545:(R,W)"]).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).output();
            }
        }
    });
}
