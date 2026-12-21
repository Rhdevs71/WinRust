//! rust-settings: video wallpapers: the user's own (Videos\WinRust Wallpapers) and the Wallpaper Engine subscriptions in
//! Steam (a new one shows up the next time Settings opens); rs-wallpaper.exe next to this exe plays the choice.

use super::*;
use std::{cell::Cell, path::Path, path::PathBuf};
use winrust_common::live_wallpaper::{Kind, Live, displays, kind_of};

/// Wallpaper Engine's Steam app id.
const APP_ID: &str = "431960";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "WinRustWallpaper";
const VOLUMES: [u32; 5] = [0, 25, 50, 75, 100];
const SPEEDS: [u32; 6] = [50, 75, 100, 125, 150, 200];
/// What Media Foundation plays without extra codecs.
const EXTS: [&str; 4] = ["mp4", "m4v", "mov", "wmv"];
pub const FILTER: &str = "Wallpaper\0*.mp4;*.m4v;*.mov;*.wmv;*.gif;*.jpg;*.jpeg;*.png;*.bmp;*.webp";
const INTERVALS: [u32; 5] = [5, 15, 30, 60, 120];

thread_local! { static SCREEN: Cell<usize> = const { Cell::new(0) } } // 0 = every display, n = the n-th

/// The chosen display, for the background read of the page: it builds the rows
/// on its own thread, where this choice would otherwise read as "every display".
pub(super) fn screen_index() -> usize {
    SCREEN.get()
}

pub(super) fn set_screen_index(n: usize) {
    SCREEN.set(n);
}

#[derive(Clone)]
pub struct Video {
    pub title: String,
    pub path: String,
    pub preview: Option<PathBuf>,
    pub fav: bool,
}

/// Bounds for folder enumeration: a Workshop library or gallery with more
/// than this is shown up to the bound and said so, instead of building
/// unbounded rows from somebody else's folders.
const MAX_VIDEOS: usize = 1000;
const MAX_SCAN: usize = 4000;
const MAX_PROJECT: u64 = 256 * 1024; // a project.json is a few hundred bytes
const MAX_TITLE: usize = 200; // chars; paint never shapes a longer title

/// The `"path"  "D:\\SteamLibrary"` lines of libraryfolders.vdf.
fn libraries(vdf: &str) -> Vec<String> {
    vdf.lines()
        .filter_map(|l| l.trim().strip_prefix("\"path\"")?.trim().strip_prefix('"')?.strip_suffix('"'))
        .map(|p| p.replace(r"\\", r"\"))
        .collect()
}

/// One JSON string starting at `at` (the opening quote): its text and the
/// index just past the closing quote. None when it never closes.
fn json_string(text: &[char], at: usize) -> Option<(String, usize)> {
    if text.get(at) != Some(&'"') {
        return None;
    }
    let (mut out, mut i, mut chars) = (String::new(), at + 1, 0usize);
    while let Some(&c) = text.get(i) {
        i += 1;
        match c {
            '"' => return Some((out, i)),
            '\\' => {
                let e = *text.get(i)?;
                i += 1;
                match e {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let hex = |text: &[char], at: usize| -> Option<u32> {
                            let digits: String = text.get(at..at + 4)?.iter().collect();
                            u32::from_str_radix(&digits, 16).ok()
                        };
                        let mut unit = hex(text, i)?;
                        i += 4;
                        // a surrogate pair is one character
                        if (0xD800..0xDC00).contains(&unit) && text.get(i) == Some(&'\\') && text.get(i + 1) == Some(&'u') {
                            if let Some(low) = hex(text, i + 2).filter(|l| (0xDC00..0xE000).contains(l)) {
                                unit = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                                i += 6;
                            }
                        }
                        out.push(char::from_u32(unit).unwrap_or('\u{fffd}'));
                    }
                    _ => return None,
                }
            }
            c => out.push(c),
        }
        chars += 1;
        if chars > 4096 {
            return None; // no field this page reads is longer
        }
    }
    None
}

/// The top-level string fields of a project.json (`type`, `file`, `preview`,
/// `title`). A small scanner instead of WinRT's JsonObject: Workshop folders
/// are somebody else's data, and a malformed or deeply nested file must cost
/// one skipped wallpaper, not a crash inside a COM parser in this process.
/// Nested objects (general.properties) never shadow the top level.
fn project_fields(text: &str) -> std::collections::HashMap<String, String> {
    let text: Vec<char> = text.trim_start_matches('\u{feff}').chars().take(300_000).collect();
    let (mut fields, mut depth, mut i) = (std::collections::HashMap::new(), 0i32, 0usize);
    while i < text.len() {
        match text[i] {
            '{' | '[' => {
                depth += 1;
                i += 1;
            }
            '}' | ']' => {
                depth -= 1;
                i += 1;
            }
            '"' => {
                let Some((word, after)) = json_string(&text, i) else { break };
                i = after;
                if depth != 1 {
                    continue;
                }
                // a top-level key is followed by ':' and, for the fields
                // read here, a string value
                let mut j = i;
                while text.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if text.get(j) != Some(&':') {
                    continue;
                }
                j += 1;
                while text.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if let Some((value, after)) = json_string(&text, j) {
                    fields.entry(word).or_insert(value);
                    i = after;
                }
            }
            _ => i += 1,
        }
    }
    fields
}

/// A Workshop folder that holds a video wallpaper (scenes and web pages need Wallpaper Engine itself).
fn video(dir: &Path) -> Option<Video> {
    let file = dir.join("project.json");
    if std::fs::metadata(&file).map_or(true, |m| !m.is_file() || m.len() > MAX_PROJECT) {
        return None;
    }
    let fields = project_fields(&std::fs::read_to_string(&file).ok()?);
    let get = |k: &str| fields.get(k).cloned();
    if !get("type")?.eq_ignore_ascii_case("video") {
        return None;
    }
    // a file name only: the folder is Workshop content, somebody else's data
    let inside = |k: &str| {
        get(k)
            .filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']) && Path::new(n).file_name().is_some_and(|f| f == n.as_str()))
            .map(|n| dir.join(n))
            .filter(|p| p.is_file())
    };
    let path = inside("file")?;
    let title: String = get("title").unwrap_or_default().chars().take(MAX_TITLE).collect();
    Some(Video { title, path: path.to_string_lossy().into_owned(), preview: inside("preview"), fav: false })
}

pub fn is_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn own_dir() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        // this runs on background threads that may have no apartment yet;
        // balance the initialization this call makes, and only that one
        let init = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let dir = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let dir = p.to_string().ok().map(PathBuf::from);
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            dir
        });
        if init.is_ok() {
            windows::Win32::System::Com::CoUninitialize();
        }
        Some(dir?.join("WinRust Wallpapers"))
    }
}

/// The videos in the user's own folder, named after their files.
fn own(dir: &Path) -> Vec<Video> {
    let files = std::fs::read_dir(dir).into_iter().flatten().take(MAX_SCAN).flatten().map(|e| e.path()).filter(|p| p.is_file() && is_video(p));
    let mut v: Vec<Video> = files
        .take(MAX_VIDEOS)
        .map(|p| Video {
            title: p.file_stem().unwrap_or_default().to_string_lossy().chars().take(MAX_TITLE).collect(),
            path: p.to_string_lossy().into_owned(),
            preview: Some(p),
            fav: false,
        })
        .collect();
    v.sort_by_key(|v| v.title.to_lowercase());
    v
}

/// Copies `src` into `dir` (the original may be moved or deleted later). A file already there is reused when it is the
/// same, else the copy gets a number.
/// True when both files hold the same bytes, compared in chunks: a
/// wallpaper video can be gigabytes and must never be read whole.
fn same_file(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut ba, mut bb) = ([0u8; 64 * 1024], [0u8; 64 * 1024]);
    loop {
        let (na, nb) = (fa.read(&mut ba)?, fb.read(&mut bb)?);
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn keep(src: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let (stem, ext) = (src.file_stem().unwrap_or_default().to_string_lossy(), src.extension().unwrap_or_default().to_string_lossy());
    for n in 1..=1000 {
        let dst = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") });
        if !dst.exists() {
            std::fs::copy(src, &dst).inspect_err(|_| { let _ = std::fs::remove_file(&dst); })?;
            return Ok(dst);
        }
        if same_file(&dst, src)? {
            return Ok(dst);
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "wallpaper name taken"))
}

/// Keeps a copy of the user's video and plays it.
pub fn add(src: &Path) -> Result<(), String> {
    if kind_of(&src.to_string_lossy()) == Kind::Other {
        return Err(t!("Нужно видео: mp4, m4v, mov или wmv", "A video is needed: mp4, m4v, mov or wmv", ja: "動画が必要です: mp4、m4v、mov、wmv", pt: "É preciso um vídeo: mp4, m4v, mov ou wmv", zh: "需要视频文件：mp4、m4v、mov 或 wmv", es: "Se necesita un vídeo: mp4, m4v, mov o wmv", de: "Ein Video wird benötigt: mp4, m4v, mov oder wmv", fr: "Il faut une vidéo : mp4, m4v, mov ou wmv", tr: "Video gerekli: mp4, m4v, mov veya wmv", tw: "需要影片：mp4、m4v、mov 或 wmv", ko: "동영상이 필요합니다: mp4, m4v, mov, wmv").into());
    }
    let dir = own_dir().ok_or_else(|| "Videos?".to_string())?;
    let dst = keep(src, &dir).map_err(|e| e.to_string())?;
    let path = dst.to_string_lossy().into_owned();
    let mut live = Live::load();
    live.add_gallery(&path);
    let _ = live.save();
    // a picture joins the gallery (particles/clock go over the desktop picture); video/GIF plays at once
    if kind_of(&path) == Kind::Image { ensure_player(&live); Ok(()) } else { play(Some(&path)) }
}

/// The videos to list, and whether more exist than the bound shows.
fn videos() -> (Vec<Video>, bool) {
    let mut all = own_dir().map(|d| own(&d)).unwrap_or_default();
    let (workshop, cut) = workshop();
    all.extend(workshop);
    let cut = cut || all.len() > MAX_VIDEOS;
    all.truncate(MAX_VIDEOS);
    (all, cut)
}

fn workshop() -> (Vec<Video>, bool) {
    let Some(steam) = sys::string_long(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") else { return (vec![], false) };
    let steam = steam.replace('/', r"\");
    // bounded: libraryfolders.vdf is another program's file
    let vdf = std::fs::File::open(format!(r"{steam}\steamapps\libraryfolders.vdf"))
        .and_then(|f| {
            use std::io::Read;
            let mut text = String::new();
            f.take(1024 * 1024).read_to_string(&mut text).map(|_| text)
        })
        .unwrap_or_default();
    let mut libs = libraries(&vdf);
    libs.truncate(64);
    libs.push(steam);
    libs.iter_mut().for_each(|l| *l = l.to_lowercase());
    libs.sort();
    libs.dedup();
    let mut scanned = 0usize;
    let mut v: Vec<Video> = Vec::new();
    'libs: for l in &libs {
        let Ok(entries) = std::fs::read_dir(format!(r"{l}\steamapps\workshop\content\{APP_ID}")) else { continue };
        for entry in entries.flatten() {
            scanned += 1;
            if scanned > MAX_SCAN || v.len() >= MAX_VIDEOS {
                break 'libs;
            }
            if let Some(video) = video(&entry.path()) {
                v.push(video);
            }
        }
    }
    let cut = scanned > MAX_SCAN || v.len() >= MAX_VIDEOS;
    v.sort_by_key(|v| v.title.to_lowercase());
    (v, cut)
}

/// The key of the display the rows act on; None = all of them.
fn screen() -> Option<String> {
    displays().into_iter().nth(SCREEN.get().checked_sub(1)?).map(|d| d.key)
}

/// The display key the rows act on, read once for a whole page instead of
/// once per video row.
pub(super) fn screen_key() -> Option<String> {
    screen()
}

pub fn chosen_on(live: &Live, path: &str, screen: Option<&str>) -> bool {
    screen.map_or(live.video == path, |m| live.video_for(m) == Some(path))
}

/// The still picture standing for the video that plays, for the preview box. None = no video.
pub fn shown(live: &Live) -> Option<(Option<PathBuf>, Option<std::time::SystemTime>)> {
    let path = match screen() {
        Some(m) => live.video_for(&m)?,
        None => Some(live.video.as_str()).filter(|v| !v.is_empty()).or_else(|| live.per.iter().map(|(_, v)| v.as_str()).find(|v| !v.is_empty()))?,
    };
    let dir = Path::new(path).parent()?;
    // a video of the user's own has no preview file: the video stands for itself
    let preview = ["preview.jpg", "preview.gif", "preview.png"].iter().map(|n| dir.join(n)).find(|p| p.is_file()).or_else(|| Some(path.into()));
    Some((preview, None))
}

/// Plays `video` on the chosen display (None: stops it), starts the player and keeps it starting at sign-in.
pub fn play(video: Option<&str>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("rs-wallpaper.exe");
    if video.is_some() && !exe.is_file() {
        return Err(t!("Нет rs-wallpaper.exe: переустановите «Параметры» через WinRust", "rs-wallpaper.exe is missing: reinstall Settings with WinRust", ja: "rs-wallpaper.exe がありません。WinRust で設定を再インストールしてください", pt: "Falta rs-wallpaper.exe: reinstale as Configurações pelo WinRust", zh: "缺少 rs-wallpaper.exe：请用 WinRust 重新安装“设置”", es: "Falta rs-wallpaper.exe: reinstala Configuración con WinRust", de: "rs-wallpaper.exe fehlt: Einstellungen mit WinRust neu installieren", fr: "rs-wallpaper.exe est absent : réinstallez Paramètres avec WinRust", tr: "rs-wallpaper.exe yok: Ayarlar’ı WinRust ile yeniden kurun", tw: "缺少 rs-wallpaper.exe：請用 WinRust 重新安裝「設定」", ko: "rs-wallpaper.exe가 없습니다. WinRust로 설정을 다시 설치하세요").into());
    }
    let mut live = Live::load();
    if let Some(v) = video.filter(|v| kind_of(v) == Kind::Image) {
        live.add_gallery(v); // a picture is gallery/playlist material; the desktop picture itself stays
        live.save().map_err(|e| e.to_string())?;
        ensure_player(&live);
        return Ok(());
    }
    live.set_video(screen().as_deref(), video.unwrap_or_default());
    if let Some(v) = video {
        live.add_gallery(v);
    } else {
        live.playlist = false;
        live.particles = 0;
        live.clock = false;
        live.audio_react = false;
    }
    live.save().map_err(|e| e.to_string())?;
    ensure_player(&live);
    Ok(())
}

/// Keeps the player starting at sign-in while anything is on, and starts it now (a second copy exits at once).
fn ensure_player(live: &Live) {
    if let Ok(exe) = std::env::current_exe().map(|e| e.with_file_name("rs-wallpaper.exe")) {
        let run = if live.active() { format!("\"{}\"", exe.display()) } else { String::new() };
        sys::set_hkcu_string(RUN, RUN_NAME, &run);
        if live.active() && exe.is_file() {
            winrust_common::launch::executable_args(&exe, &[]);
        }
    }
}

fn current_path(live: &Live) -> Option<String> {
    match screen() {
        Some(m) => live.video_for(&m).map(str::to_string),
        None => Some(live.video.clone()).filter(|v| !v.is_empty()),
    }
}

pub(super) fn fav_current() {
    let mut live = Live::load();
    if let Some(path) = current_path(&live) {
        live.add_gallery(&path);
        live.toggle_fav(&path);
        let _ = live.save();
    }
}

pub(super) fn remove_current() {
    let mut live = Live::load();
    if let Some(path) = current_path(&live) {
        live.remove_gallery(&path);
        let _ = live.save();
    }
}

/// Puts the playing wallpaper into the selected display's own rotation queue.
pub(super) fn queue_current() {
    let mut live = Live::load();
    if let Some(path) = current_path(&live) {
        // "All displays" selected: the queue entry goes to every display, not nowhere
        let targets: Vec<String> = screen().map(|m| vec![m]).unwrap_or_else(|| displays().into_iter().map(|d| d.key).collect());
        for m in targets {
            if !live.queue.iter().any(|(k, p)| k.eq_ignore_ascii_case(&m) && p.eq_ignore_ascii_case(&path)) {
                live.queue.push((m, path.clone()));
            }
        }
        live.playlist = true;
        let _ = live.save();
        ensure_player(&live);
    }
}

fn after(steps: &[u32], now: u32) -> u32 {
    steps.iter().copied().find(|&s| s > now).unwrap_or(steps[0])
}

pub(super) fn change(op: Op) {
    if matches!(op, Op::LiveScreen) {
        SCREEN.set((SCREEN.get() + 1) % (displays().len() + 1));
        return;
    }
    let mut live = Live::load();
    match op {
        Op::LiveVolume => live.volume = after(&VOLUMES, live.volume),
        Op::LiveSpeed => live.speed = after(&SPEEDS, live.speed),
        Op::LiveFit => live.fit = !live.fit,
        Op::LivePause => live.pause = !live.pause,
        Op::LivePlaylist => live.playlist = !live.playlist,
        Op::LiveInterval => live.interval_min = after(&INTERVALS, live.interval_min),
        Op::LiveShuffle => live.shuffle = !live.shuffle,
        Op::LiveFavOnly => live.fav_only = !live.fav_only,
        Op::LiveParticles => live.particles = (live.particles + 1) % 4,
        Op::LiveParallax => live.parallax = !live.parallax,
        Op::LiveClock => live.clock = !live.clock,
        Op::LiveAudio => live.audio_react = !live.audio_react,
        _ => return,
    }
    let _ = live.save();
    ensure_player(&live);
}

fn screen_text() -> String {
    match SCREEN.get() {
        0 => t!("Все", "All", ja: "すべて", pt: "Todas", zh: "全部", es: "Todas", de: "Alle", fr: "Tous", tr: "Tümü", tw: "全部", ko: "모두").into(),
        n => n.to_string(),
    }
}
fn volume_text(live: &Live) -> String { format!("{}%", live.volume) }
fn speed_text(live: &Live) -> String { format!("{}%", live.speed) }
fn fit_text(live: &Live) -> String {
    if live.fit {
        t!("Целиком", "Fit", ja: "全体を表示", pt: "Ajustar", zh: "适应", es: "Ajustar", de: "Anpassen", fr: "Ajuster", tr: "Sığdır", tw: "符合", ko: "맞춤").into()
    } else {
        t!("Заполнение", "Fill", ja: "画面に合わせる", pt: "Preencher", zh: "填充", es: "Rellenar", de: "Ausfüllen", fr: "Remplir", tr: "Doldur", tw: "填滿", ko: "채우기").into()
    }
}
fn pause_on(live: &Live) -> Option<bool> { Some(live.pause) }
fn playlist_on(live: &Live) -> Option<bool> { Some(live.playlist) }
fn shuffle_on(live: &Live) -> Option<bool> { Some(live.shuffle) }
fn fav_only_on(live: &Live) -> Option<bool> { Some(live.fav_only) }
fn parallax_on(live: &Live) -> Option<bool> { Some(live.parallax) }
fn clock_on(live: &Live) -> Option<bool> { Some(live.clock) }
fn audio_on(live: &Live) -> Option<bool> { Some(live.audio_react) }
fn interval_text(live: &Live) -> String { format!("{} min", live.interval_min) }
fn particles_text(live: &Live) -> String {
    match live.particles {
        1 => t!("Снег", "Snow").into(),
        2 => t!("Звёзды", "Stars").into(),
        3 => t!("Листья", "Leaves").into(),
        _ => t!("Выкл", "Off").into(),
    }
}

/// The player's own measurements (wallpaper-perf.txt, written by rs-wallpaper every few
/// seconds while it runs): CPU/GPU of this process and the overlay paint cost, as measured
/// on this machine. None when the player has not run yet.
fn perf_text() -> Option<String> {
    let file = winrust_common::live_wallpaper::file()?.with_file_name("wallpaper-perf.txt");
    let text = {
        use std::io::Read;
        let mut text = String::new();
        std::fs::File::open(file).ok()?.take(4096).read_to_string(&mut text).ok()?;
        text
    };
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.chars().take(24).collect::<String>());
    let cpu = get("cpu_pct_one_core")?;
    let gpu = get("gpu_pct")?;
    let paint = get("paint_avg_us")?;
    let gpu = if gpu == "-1" { "?".into() } else { format!("{gpu}%") };
    Some(format!("CPU {cpu}% · GPU {gpu} · paint {paint} µs"))
}

/// The end of the Personalization page.
pub(super) fn rows() -> Vec<Row> {
    let mut rows = vec![
        Row::Header(t!("Живые обои", "Live wallpapers", ja: "ライブ壁紙", pt: "Planos de fundo animados", zh: "动态壁纸", es: "Fondos animados", de: "Live-Hintergründe", fr: "Fonds animés", tr: "Canlı duvar kâğıtları", tw: "動態桌布", ko: "라이브 배경 화면").into()),
        Row::Item(t!("Добавить видео…", "Add a video…", ja: "動画を追加…", pt: "Adicionar vídeo…", zh: "添加视频…", es: "Añadir un vídeo…", de: "Video hinzufügen …", fr: "Ajouter une vidéo…", tr: "Video ekle…", tw: "新增影片…", ko: "동영상 추가…").into(), String::new(), Cmd::AddVideo),
    ];
    // the page's state is read once: every value below comes from this copy,
    // not from a fresh read of the player's file per row
    let live = Live::load();
    let (videos, cut) = videos();
    if videos.is_empty() && live.gallery.is_empty() {
        rows.push(Row::Info(t!("Видео", "Videos", ja: "動画", pt: "Vídeos", zh: "视频", es: "Vídeos", de: "Videos", fr: "Vidéos", tr: "Videolar", tw: "影片", ko: "동영상").into(), t!("пока нет", "none yet", ja: "まだありません", pt: "nenhum ainda", zh: "暂无", es: "todavía ninguno", de: "noch keine", fr: "aucune pour l’instant", tr: "henüz yok", tw: "尚無", ko: "아직 없음").into()));
        return rows;
    }
    if displays().len() > 1 {
        rows.push(Row::Cycle(t!("Экран", "Display", ja: "ディスプレイ", pt: "Tela", zh: "显示器", es: "Pantalla", de: "Bildschirm", fr: "Écran", tr: "Ekran", tw: "顯示器", ko: "디스플레이").into(), screen_text(), Op::LiveScreen));
    }
    rows.extend([
        Row::Cycle(t!("Громкость", "Volume", ja: "音量", pt: "Volume", zh: "音量", es: "Volumen", de: "Lautstärke", tr: "Ses düzeyi", tw: "音量", ko: "볼륨").into(), volume_text(&live), Op::LiveVolume),
        Row::Cycle(t!("Скорость", "Speed", ja: "速度", pt: "Velocidade", zh: "速度", es: "Velocidad", de: "Geschwindigkeit", fr: "Vitesse", tr: "Hız", tw: "速度", ko: "속도").into(), speed_text(&live), Op::LiveSpeed),
        Row::Cycle(t!("Размещение", "Placement", ja: "表示方法", pt: "Ajuste", zh: "契合度", es: "Ajuste", de: "Anpassung", fr: "Ajustement", tr: "Yerleşim", tw: "顯示方式", ko: "맞춤 방식").into(), fit_text(&live), Op::LiveFit),
        Row::Switch(t!("Пауза в играх и на весь экран", "Pause in games and fullscreen", ja: "ゲームと全画面表示中は一時停止", pt: "Pausar em jogos e tela cheia", zh: "游戏和全屏时暂停", es: "Pausar en juegos y pantalla completa", de: "Bei Spielen und Vollbild anhalten", fr: "Pause en jeu et en plein écran", tr: "Oyunlarda ve tam ekranda duraklat", tw: "遊戲與全螢幕時暫停", ko: "게임 및 전체 화면에서 일시 중지").into(), pause_on(&live), Op::LivePause),
        Row::Switch(t!("Плейлист из галереи", "Gallery playlist").into(), playlist_on(&live), Op::LivePlaylist),
        Row::Cycle(t!("Смена каждые", "Change every").into(), interval_text(&live), Op::LiveInterval),
        Row::Switch(t!("В случайном порядке", "Shuffle").into(), shuffle_on(&live), Op::LiveShuffle),
        Row::Switch(t!("Только избранное", "Favourites only").into(), fav_only_on(&live), Op::LiveFavOnly),
        Row::Item(t!("Избранное: текущие обои", "Favourite the playing wallpaper").into(), String::new(), Cmd::LiveFavCurrent),
        Row::Item(t!("Убрать текущие из галереи", "Remove the playing one from the gallery").into(), String::new(), Cmd::LiveRemoveCurrent),
        Row::Item(t!("Текущие — в очередь этого экрана", "Add the playing one to this display's queue").into(), String::new(), Cmd::LiveQueueCurrent),
        Row::Cycle(t!("Частицы поверх обоев", "Particles over the wallpaper").into(), particles_text(&live), Op::LiveParticles),
        Row::Switch(t!("Параллакс от мыши", "Mouse parallax").into(), parallax_on(&live), Op::LiveParallax),
        Row::Switch(t!("Часы и дата", "Clock and date").into(), clock_on(&live), Op::LiveClock),
        Row::Switch(t!("Реакция на звук (визуализатор)", "React to sound (visualizer)").into(), audio_on(&live), Op::LiveAudio),
        Row::Info(t!("Звук", "Sound").into(), t!("слушается только вывод, ничего не записывается и не отправляется", "only playback is listened to; nothing is recorded or sent").into()),
        Row::Info(t!("Измеренная нагрузка плеера", "Measured player load", ja: "プレーヤーの実測負荷", pt: "Carga medida do reprodutor", zh: "播放器实测负载", cs: "Naměřená zátěž přehrávače", es: "Carga medida del reproductor", de: "Gemessene Player-Last", fr: "Charge mesurée du lecteur", tr: "Ölçülen oynatıcı yükü", tw: "播放器實測負載", ko: "측정된 플레이어 부하").into(), perf_text().unwrap_or_else(|| t!("плеер ещё не запускался", "the player has not run yet", ja: "プレーヤーはまだ実行されていません", pt: "o reprodutor ainda não rodou", zh: "播放器尚未运行", cs: "přehrávač ještě neběžel", es: "el reproductor aún no se ejecutó", de: "der Player lief noch nicht", fr: "le lecteur n’a pas encore tourné", tr: "oynatıcı henüz çalışmadı", tw: "播放器尚未執行", ko: "플레이어가 아직 실행되지 않음").into())),
        Row::Item(t!("Выключить живые обои", "Turn live wallpaper off", ja: "ライブ壁紙をオフにする", pt: "Desativar plano de fundo animado", zh: "关闭动态壁纸", es: "Desactivar el fondo animado", de: "Live-Hintergrund ausschalten", fr: "Désactiver le fond animé", tr: "Canlı duvar kâğıdını kapat", tw: "關閉動態桌布", ko: "라이브 배경 화면 끄기").into(), String::new(), Cmd::LiveOff),
    ]);
    let known: std::collections::HashSet<String> = videos.iter().map(|v| v.path.to_lowercase()).collect();
    let favs: std::collections::HashSet<String> = live.gallery.iter().filter(|i| i.fav).map(|i| i.path.to_lowercase()).collect();
    rows.extend(videos.into_iter().map(|mut v| {
        v.fav = favs.contains(&v.path.to_lowercase());
        Row::Item(v.title.clone(), String::new(), Cmd::Video(v))
    }));
    // gallery entries the folders do not list (GIFs and pictures added by hand)
    let gallery: Vec<_> = live.gallery.iter().filter(|i| !known.contains(&i.path.to_lowercase())).take(MAX_VIDEOS).collect();
    let cut = cut || live.gallery.len() > MAX_VIDEOS;
    rows.extend(gallery.into_iter().map(|i| {
        let title: String = Path::new(&i.path).file_stem().unwrap_or_default().to_string_lossy().chars().take(MAX_TITLE).collect();
        let kind = match kind_of(&i.path) { Kind::Gif => "GIF", Kind::Image => "picture", _ => "video" };
        Row::Item(title, kind.into(), Cmd::Video(Video { title: String::new(), path: i.path.clone(), preview: Some(i.path.clone().into()), fav: i.fav }))
    }));
    if cut {
        rows.push(Row::Info(
            t!("Список обрезан", "List shortened", ja: "リストを短縮しました", pt: "Lista encurtada", zh: "列表已缩短", cs: "Seznam zkrácen", es: "Lista acortada", de: "Liste gekürzt", fr: "Liste raccourcie", tr: "Liste kısaltıldı", tw: "清單已縮短", ko: "목록이 줄었습니다").into(),
            tf!("показаны первые {}", "showing the first {}", ja: "最初の {} 件を表示", pt: "mostrando os primeiros {}", zh: "显示前 {} 个", cs: "zobrazeno prvních {}", es: "se muestran los primeros {}", de: "die ersten {} werden gezeigt", fr: "affichage des {} premiers", tr: "ilk {} gösteriliyor", tw: "顯示前 {} 個", ko: "처음 {}개 표시", MAX_VIDEOS),
        ));
    }
    rows
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_fields_read_only_the_top_level() {
        let text = r#"{"general":{"properties":{"type":"color","file":"nested.mp4"}},"type":"video","file":"a \"quoted\" \\ b.mp4","title":"Rain \u2603 \ud83d\ude00"}"#;
        let fields = super::project_fields(text);
        assert_eq!(fields.get("type").map(String::as_str), Some("video"));
        assert_eq!(fields.get("file").map(String::as_str), Some(r#"a "quoted" \ b.mp4"#));
        assert_eq!(fields.get("title").map(String::as_str), Some("Rain \u{2603} \u{1f600}"));
        // malformed and deeply nested input ends the scan, never the process
        assert!(super::project_fields("{\"type\":").is_empty());
        assert!(super::project_fields(&"[".repeat(100_000)).is_empty());
    }

    #[test]
    fn steam_libraries_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n}\n";
        assert_eq!(super::libraries(vdf), [r"D:\Games\Steam"]);
    }

    #[test]
    fn a_click_goes_to_the_next_step_and_around() {
        assert_eq!(super::after(&super::SPEEDS, 100), 125);
        assert_eq!(super::after(&super::SPEEDS, 200), 50);
        assert_eq!(super::after(&super::VOLUMES, 30), 50);
    }

    #[test]
    fn own_videos_are_kept_once_and_listed_by_name() {
        let base = std::env::temp_dir().join(format!("winrust-own-{}", std::process::id()));
        let (from, to) = (base.join("from"), base.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("Rain.MP4"), b"a").unwrap();
        let first = super::keep(&from.join("Rain.MP4"), &to).unwrap();
        assert_eq!(super::keep(&from.join("Rain.MP4"), &to).unwrap(), first); // the same file: no second copy
        std::fs::write(from.join("Rain.MP4"), b"b").unwrap();
        assert!(super::keep(&from.join("Rain.MP4"), &to).unwrap().ends_with("Rain (2).MP4"));
        std::fs::write(to.join("note.txt"), b"x").unwrap();
        assert_eq!(super::own(&to).iter().map(|v| v.title.as_str()).collect::<Vec<_>>(), ["Rain", "Rain (2)"]);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn only_video_projects_with_a_file_inside_the_folder() {
        let dir = std::env::temp_dir().join(format!("winrust-we-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mp4"), b"x").unwrap();
        let project = |t: &str, f: &str| std::fs::write(dir.join("project.json"), format!(r#"{{"general":{{"properties":{{"type":"color"}}}},"type":"{t}","file":"{f}","title":"T"}}"#)).unwrap();
        project("Video", "a.mp4");
        assert_eq!(super::video(&dir).unwrap().title, "T");
        project("scene", "a.mp4");
        assert!(super::video(&dir).is_none());
        project("video", "..\\\\a.mp4");
        assert!(super::video(&dir).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
