//! Third-party declarative widgets: `.wrwidget` text files in `%APPDATA%\WinRust\widgets\`,
//! shown as bar pills. Declarative only — a name and a text with `{time}`/`{date}`/`{env:}`/
//! `{file:}` placeholders (see widgetcfg::DeclWidget). No command, no script, no network ever
//! runs from a widget file: the bar is elevated, so someone else's file must not execute.
//! Off by default twice over: the master switch and a per-widget allowance in the choices
//! file; a widget that is not allowed is not even read beyond its name for the settings list.
use crate::widgetcfg::{Cfg, DeclWidget, decl_id_ok};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

pub(crate) fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\widgets"))
}

/// The widgets present on disk: (id, display name), sorted, capped. Reading the name is all
/// the settings list needs; the text is only rendered for allowed widgets.
pub(crate) fn list() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = files()
        .into_iter()
        .filter_map(|(id, path)| {
            let text = std::fs::read_to_string(&path).ok()?;
            DeclWidget::parse(&id, &text).map(|w| (w.id, w.name))
        })
        .collect();
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    v.truncate(20);
    v
}

fn files() -> Vec<(String, PathBuf)> {
    let Some(dir) = dir() else { return vec![] };
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wrwidget")))
        .filter_map(|p| {
            let id = p.file_stem()?.to_string_lossy().into_owned();
            // a theme-sized cap: a widget is a few lines of text, not a data file
            (decl_id_ok(&id) && std::fs::metadata(&p).is_ok_and(|m| m.len() <= 16 * 1024)).then_some((id, p))
        })
        .collect();
    v.sort();
    v.truncate(20);
    v
}

struct Cached {
    id: String,
    at: Instant,
    refresh_secs: u32,
    pill: String,
}

static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());

/// The pills of the allowed widgets, in file order. Empty (and no file is read) while the
/// master switch is off or nothing is allowed. Each widget re-renders at its own refresh
/// interval; between renders the cached pill is returned, so the 1 s bar tick stays cheap.
pub(crate) fn pills(c: &Cfg) -> Vec<String> {
    if !c.thirdparty || c.thirdparty_allow.is_empty() {
        return vec![];
    }
    let mut cache = CACHE.lock().unwrap();
    let mut out = vec![];
    for (id, path) in files() {
        if !c.decl_allowed(&id) {
            continue;
        }
        let fresh = cache.iter().find(|k| k.id == id && k.at.elapsed().as_secs() < k.refresh_secs as u64);
        if let Some(k) = fresh {
            if !k.pill.is_empty() {
                out.push(k.pill.clone());
            }
            continue;
        }
        let Some(w) = std::fs::read_to_string(&path).ok().and_then(|s| DeclWidget::parse(&id, &s)) else { continue };
        let pill = render_pill(&w);
        cache.retain(|k| k.id != id);
        cache.push(Cached { id, at: Instant::now(), refresh_secs: w.refresh_secs, pill: pill.clone() });
        if !pill.is_empty() {
            out.push(pill);
        }
    }
    out
}

fn render_pill(w: &DeclWidget) -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let time = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let date = format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay);
    let base = dir();
    let text = w.render(
        &time,
        &date,
        &|name| {
            // only harmless identity variables: a widget file must not be able to put a
            // token or a path from the bar's environment on screen
            matches!(name, "USERNAME" | "COMPUTERNAME" | "USERDOMAIN" | "OS" | "PROCESSOR_ARCHITECTURE" | "NUMBER_OF_PROCESSORS")
                .then(|| std::env::var(name).ok())
                .flatten()
        },
        &|name| {
            // name is a bare file name (widgetcfg checked): it can only land in the widgets folder
            let path = base.as_ref()?.join(name);
            (std::fs::metadata(&path).ok()?.len() <= 16 * 1024).then(|| std::fs::read_to_string(path).ok()).flatten()
        },
    );
    // the pill is one line: the first line of the rendered text, capped like the mods' pills
    let first = text.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        String::new()
    } else {
        format!("{}: {}", w.name, first.chars().take(48).collect::<String>())
    }
}
