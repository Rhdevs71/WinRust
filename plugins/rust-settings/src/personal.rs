//! Personalization beyond the look: the one-click macOS / Windows style
//! presets, the Dynamic Island, desktop widgets, the taskbar material and
//! the macOS surfaces. Every switch writes the file the topbar actually
//! reads — `%ProgramData%\WinRust\personal.txt` for the switches (the
//! island's look and behaviour are its `island-*` keys there),
//! `%APPDATA%\topbar-widgets.txt` for card placement and per-card look,
//! and the `%APPDATA%\topbar-island*.txt` option files for the island's
//! on/shape/rest/quiet — line by line, so unknown keys and other choices
//! in those files survive, and the result is read back before the row is
//! allowed to flip. The topbar reloads personal.txt on the style
//! broadcast (and by mtime every 5 s) and the widget file once a second,
//! so a change lands without a restart.
use super::*;
use winrust_common::personal::{BarEffect, HotCornerAction, PersonalConfig};
use winrust_common::style::{self as st, Side, Style};

/// The twenty desktop cards, in the topbar's own order: the twelve glass
/// widgets, then the eight creative ones.
const DESK_NAMES: [&str; 20] = [
    "clock", "calendar", "weather", "note", "system", "photo", "agenda", "network", "analog-clock", "disk", "music", "countdown",
    "sun-moon", "vinyl", "orbit", "polaroid", "plant", "aquarium", "rocket", "living-weather",
];

/// Each card's switch id, in `DESK_NAMES` order (for its label and state).
const DESK_SWITCH_IDS: [u8; 20] = [21, 22, 23, 31, 24, 29, 28, 26, 20, 25, 27, 30, 80, 81, 82, 83, 84, 85, 86, 87];

fn read_bounded(path: &std::path::Path) -> String {
    use std::io::Read;
    if std::fs::metadata(path).map_or(true, |m| !m.is_file() || m.len() > 1024 * 1024) {
        return String::new();
    }
    let mut text = String::new();
    let _ = std::fs::File::open(path).and_then(|f| f.take(1024 * 1024).read_to_string(&mut text));
    text
}

fn personal_path() -> Option<std::path::PathBuf> {
    winrust_common::style::data_file("personal.txt")
}

fn widgets_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("topbar-widgets.txt"))
}

pub(super) fn cfg() -> PersonalConfig {
    personal_path().map(|p| PersonalConfig::from_text(&read_bounded(&p))).unwrap_or_default()
}

/// Replaces `key=value` lines in place (first occurrence wins the new value,
/// later duplicates go), appends absent keys, and leaves every other line —
/// comments, unknown keys, other features — exactly as it was.
fn edit_lines(text: &str, pairs: &[(&str, String)]) -> String {
    let mut done: Vec<&str> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let key = line.split_once('=').map(|(k, _)| k.trim().to_ascii_lowercase());
        match key.as_deref().and_then(|k| pairs.iter().find(|(pk, _)| *pk == k)) {
            Some((pk, value)) => {
                if !done.contains(pk) {
                    out.push(format!("{pk}={value}"));
                    done.push(pk);
                }
            }
            None => out.push(line.to_string()),
        }
    }
    for (pk, value) in pairs {
        if !done.contains(pk) {
            out.push(format!("{pk}={value}"));
        }
    }
    out.join("\n") + "\n"
}

fn esc_value(v: &str) -> String {
    // the personal.txt escaping (common::personal::esc): backslash first
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ',' => out.push_str("\\,"),
            '|' => out.push_str("\\|"),
            '>' => out.push_str("\\>"),
            _ => out.push(c),
        }
    }
    out
}

fn verified(text: &str, pairs: &[(&str, String)]) -> bool {
    pairs.iter().all(|(pk, value)| {
        text.lines().filter_map(|l| l.split_once('=')).rfind(|(k, _)| k.trim().eq_ignore_ascii_case(pk)).is_some_and(|(_, v)| v.trim() == value)
    })
}

/// Writes personal.txt in place (users hold read+write access to the shared
/// files, so no rename), syncs, and reads it back: success means the value
/// is really on disk where the topbar reads it at start.
fn write_personal(pairs: &[(&str, String)]) -> bool {
    use std::io::Write;
    let Some(path) = personal_path() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = edit_lines(&read_bounded(&path), pairs);
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || !verified(&read_bounded(&path), pairs) {
        look::write_denied_note();
        return false;
    }
    winrust_common::style::broadcast(); // the topbar ticks personal.txt at once
    true
}

/// Writes topbar-widgets.txt atomically (it is the user's own %APPDATA%, so
/// rename is allowed there) and reads it back.
fn write_widgets(pairs: &[(&str, String)]) -> bool {
    use std::io::Write;
    let Some(path) = widgets_path() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = edit_lines(&read_bounded(&path), pairs);
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&tmp, &path).is_err() || !verified(&read_bounded(&path), pairs) {
        let _ = std::fs::remove_file(&tmp);
        look::write_denied_note();
        return false;
    }
    winrust_common::style::broadcast();
    true
}

// ---------------------------------------------------------------- island

/// The Dynamic Island option files in %APPDATA%, in row order: on/off,
/// shape (0 floating, 1 notch), at rest (0 thin line, 1 nothing, 2 clock),
/// quiet (1: changes are not shown by themselves). Like the topbar's own
/// option writer, 0 is stored by deleting the file.
const ISLAND_FILES: [&str; 4] = ["topbar-island.txt", "topbar-island-notch.txt", "topbar-island-rest.txt", "topbar-island-quiet.txt"];

fn island_path(i: usize) -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(ISLAND_FILES[i]))
}

fn island_file_value(name: &str) -> u32 {
    std::env::var_os("APPDATA")
        .map(|a| read_bounded(&std::path::PathBuf::from(a).join(name)))
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn island_value(i: usize) -> u32 {
    island_file_value(ISLAND_FILES[i])
}

fn island_on() -> bool {
    island_value(0) != 0
}

/// What is left of the island at rest. The topbar still honours the two
/// older files while the rest file is absent, so the row reads the same
/// way instead of promising a line the topbar would not draw.
fn island_rest() -> u32 {
    let rest = island_path(2).map(|p| read_bounded(&p)).and_then(|text| text.trim().parse::<u32>().ok());
    match rest {
        Some(v) => v,
        None if island_file_value("topbar-island-slim.txt") != 0 => 0,
        None if island_file_value("topbar-island-keep-open.txt") != 0 => 2,
        None => 0,
    }
}

/// Writes one island option the topbar's way (0 deletes the file) and reads
/// it back. Saving the rest choice also clears the two older files, so a
/// deleted rest file cannot resurrect the old choice at the next start.
fn write_island_file(i: usize, v: u32) -> bool {
    use std::io::Write;
    let Some(path) = island_path(i) else { return false };
    let done = if v == 0 {
        match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    } else {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
            f.write_all(v.to_string().as_bytes())?;
            f.sync_all()
        }).is_ok()
    };
    if i == 2 {
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_file(dir.join("topbar-island-slim.txt"));
            let _ = std::fs::remove_file(dir.join("topbar-island-keep-open.txt"));
        }
    }
    done && (if i == 2 { island_rest() } else { island_value(i) }) == v
}

fn write_island(i: usize, v: u32) -> bool {
    if write_island_file(i, v) {
        st::broadcast();
        true
    } else {
        look::write_denied_note();
        false
    }
}

// ---------------------------------------------------------------- switches

fn switch_key(id: u8) -> Option<&'static str> {
    Some(match id {
        0 => "macos-dock-magnification",
        1 => "macos-dock-stacks",
        2 => "macos-menu-bar",
        3 => "macos-frosted-glass",
        4 => "macos-mission-control",
        5 => "macos-launchpad",
        6 => "macos-spotlight",
        7 => "hot-corners",
        8 => "macos-stage-manager",
        9 => "macos-genie",
        10 => "macos-rounded-icons",
        20 => "widget-analog-clock",
        21 => "widget-clock",
        22 => "widget-calendar",
        23 => "widget-weather",
        24 => "widget-system",
        25 => "widget-disk",
        26 => "widget-network",
        27 => "widget-music",
        28 => "widget-agenda",
        29 => "widget-photo",
        30 => "widget-countdown",
        31 => "widget-note",
        80 => "widget-sun-moon",
        81 => "widget-vinyl",
        82 => "widget-orbit",
        83 => "widget-polaroid",
        84 => "widget-plant",
        85 => "widget-aquarium",
        86 => "widget-rocket",
        87 => "widget-living-weather",
        _ => return None,
    })
}

fn switch_on(cfg: &PersonalConfig, id: u8) -> bool {
    match id {
        0 => cfg.macos_dock_magnification,
        1 => cfg.macos_dock_stacks,
        2 => cfg.macos_menu_bar,
        3 => cfg.macos_frosted_glass,
        4 => cfg.macos_mission_control,
        5 => cfg.macos_launchpad,
        6 => cfg.macos_spotlight,
        7 => cfg.hot_corners,
        8 => cfg.macos_stage_manager,
        9 => cfg.macos_genie,
        10 => cfg.macos_rounded_icons,
        20 => cfg.widget_analog_clock,
        21 => cfg.widget_clock,
        22 => cfg.widget_calendar,
        23 => cfg.widget_weather,
        24 => cfg.widget_system,
        25 => cfg.widget_disk,
        26 => cfg.widget_network,
        27 => cfg.widget_music,
        28 => cfg.widget_agenda,
        29 => cfg.widget_photo,
        30 => cfg.widget_countdown,
        31 => cfg.widget_note,
        80 => cfg.widget_sun_moon,
        81 => cfg.widget_vinyl,
        82 => cfg.widget_orbit,
        83 => cfg.widget_polaroid,
        84 => cfg.widget_plant,
        85 => cfg.widget_aquarium,
        86 => cfg.widget_rocket,
        87 => cfg.widget_living_weather,
        _ => false,
    }
}

fn switch_label(id: u8) -> &'static str {
    match id {
        0 => t!("Увеличение дока", "Dock magnification", ja: "Dock の拡大", pt: "Ampliação do dock", zh: "Dock 放大", cs: "Zvětšování docku", es: "Ampliación del dock", de: "Dock-Vergrößerung", fr: "Grossissement du dock", tr: "Dock büyütme", tw: "Dock 放大", ko: "Dock 확대"),
        1 => t!("Стеки папок в доке", "Dock folder stacks", ja: "Dock のフォルダ スタック", pt: "Pilhas de pastas no dock", zh: "Dock 文件夹堆栈", cs: "Složky v docku", es: "Pilas de carpetas en el dock", de: "Ordnerstapel im Dock", fr: "Piles de dossiers du dock", tr: "Dock klasör yığınları", tw: "Dock 資料夾堆疊", ko: "Dock 폴더 스택"),
        2 => t!("Строка меню", "Menu bar", ja: "メニュー バー", pt: "Barra de menus", zh: "菜单栏", cs: "Řádek nabídek", es: "Barra de menús", de: "Menüleiste", fr: "Barre de menus", tr: "Menü çubuğu", tw: "選單列", ko: "메뉴 막대"),
        3 => t!("Матовое стекло", "Frosted glass", ja: "すりガラス", pt: "Vidro fosco", zh: "磨砂玻璃", cs: "Matné sklo", es: "Cristal esmerilado", de: "Milchglas", fr: "Verre dépoli", tr: "Buzlu cam", tw: "毛玻璃", ko: "프로스티드 글래스"),
        4 => t!("Mission Control", "Mission Control", ja: "Mission Control", pt: "Mission Control", zh: "Mission Control", cs: "Mission Control", es: "Mission Control", de: "Mission Control", fr: "Mission Control", tr: "Mission Control", tw: "Mission Control", ko: "Mission Control"),
        5 => t!("Launchpad", "Launchpad", ja: "Launchpad", pt: "Launchpad", zh: "Launchpad", cs: "Launchpad", es: "Launchpad", de: "Launchpad", fr: "Launchpad", tr: "Launchpad", tw: "Launchpad", ko: "Launchpad"),
        6 => t!("Spotlight", "Spotlight", ja: "Spotlight", pt: "Spotlight", zh: "Spotlight", cs: "Spotlight", es: "Spotlight", de: "Spotlight", fr: "Spotlight", tr: "Spotlight", tw: "Spotlight", ko: "Spotlight"),
        7 => t!("Активные углы", "Hot corners", ja: "ホット コーナー", pt: "Cantos ativos", zh: "触发角", cs: "Aktivní rohy", es: "Esquinas activas", de: "Aktive Ecken", fr: "Coins actifs", tr: "Etkin köşeler", tw: "熱點角落", ko: "핫 코너"),
        8 => t!("Stage Manager", "Stage Manager", ja: "Stage Manager", pt: "Stage Manager", zh: "Stage Manager", cs: "Stage Manager", es: "Stage Manager", de: "Stage Manager", fr: "Stage Manager", tr: "Stage Manager", tw: "Stage Manager", ko: "Stage Manager"),
        9 => t!("Эффект «джинн»", "Genie effect", ja: "ジニー エフェクト", pt: "Efeito gênio", zh: "神灯效果", cs: "Efekt džina", es: "Efecto genio", de: "Genie-Effekt", fr: "Effet génie", tr: "Cin efekti", tw: "神燈效果", ko: "지니 효과"),
        10 => t!("Круглые значки", "Rounded icons", ja: "丸いアイコン", pt: "Ícones arredondados", zh: "圆角图标", cs: "Zaoblené ikony", es: "Iconos redondeados", de: "Runde Symbole", fr: "Icônes arrondies", tr: "Yuvarlak simgeler", tw: "圓角圖示", ko: "둥근 아이콘"),
        20 => t!("Аналоговые часы", "Analog clock", ja: "アナログ時計", pt: "Relógio analógico", zh: "模拟时钟", cs: "Analogové hodiny", es: "Reloj analógico", de: "Analoguhr", fr: "Horloge analogique", tr: "Analog saat", tw: "類比時鐘", ko: "아날로그 시계"),
        21 => t!("Цифровые часы", "Digital clock", ja: "デジタル時計", pt: "Relógio digital", zh: "数字时钟", cs: "Digitální hodiny", es: "Reloj digital", de: "Digitaluhr", fr: "Horloge numérique", tr: "Dijital saat", tw: "數位時鐘", ko: "디지털 시계"),
        22 => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
        23 => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨"),
        24 => t!("Процессор, память и сеть", "CPU, memory and network", ja: "CPU・メモリ・ネットワーク", pt: "CPU, memória e rede", zh: "CPU、内存和网络", cs: "Procesor, paměť a síť", es: "CPU, memoria y red", de: "CPU, Speicher und Netzwerk", fr: "Processeur, mémoire et réseau", tr: "CPU, bellek ve ağ", tw: "CPU、記憶體與網路", ko: "CPU, 메모리, 네트워크"),
        25 => t!("Диск", "Disk", ja: "ディスク", pt: "Disco", zh: "磁盘", cs: "Disk", es: "Disco", de: "Datenträger", fr: "Disque", tr: "Disk", tw: "磁碟", ko: "디스크"),
        26 => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
        27 => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"),
        28 => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정"),
        29 => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진"),
        30 => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운"),
        31 => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모"),
        80 => t!("Солнце и луна", "Sun and moon", ja: "太陽と月", pt: "Sol e lua", zh: "太阳与月亮", cs: "Slunce a měsíc", es: "Sol y luna", de: "Sonne und Mond", fr: "Soleil et lune", tr: "Güneş ve ay", tw: "太陽與月亮", ko: "해와 달"),
        81 => t!("Виниловая пластинка", "Vinyl record", ja: "レコード", pt: "Disco de vinil", zh: "黑胶唱片", cs: "Vinylová deska", es: "Disco de vinilo", de: "Schallplatte", fr: "Disque vinyle", tr: "Plak", tw: "黑膠唱片", ko: "바이닐 레코드"),
        82 => t!("Орбита", "Orbit", ja: "軌道", pt: "Órbita", zh: "轨道", cs: "Oběžná dráha", es: "Órbita", de: "Umlaufbahn", fr: "Orbite", tr: "Yörünge", tw: "軌道", ko: "궤도"),
        83 => t!("Полароид", "Polaroid", ja: "ポラロイド", pt: "Polaroid", zh: "拍立得", cs: "Polaroid", es: "Polaroid", de: "Polaroid", fr: "Polaroid", tr: "Polaroid", tw: "拍立得", ko: "폴라로이드"),
        84 => t!("Растение в горшке", "Potted plant", ja: "鉢植え", pt: "Planta no vaso", zh: "盆栽", cs: "Rostlina v květináči", es: "Planta en maceta", de: "Topfpflanze", fr: "Plante en pot", tr: "Saksı bitkisi", tw: "盆栽", ko: "화분 식물"),
        85 => t!("Аквариум", "Aquarium", ja: "水槽", pt: "Aquário", zh: "鱼缸", cs: "Akvárium", es: "Acuario", de: "Aquarium", fr: "Aquarium", tr: "Akvaryum", tw: "魚缸", ko: "수족관"),
        86 => t!("Ракета", "Rocket", ja: "ロケット", pt: "Foguete", zh: "火箭", cs: "Raketa", es: "Cohete", de: "Rakete", fr: "Fusée", tr: "Roket", tw: "火箭", ko: "로켓"),
        87 => t!("Живая погода", "Living weather", ja: "生きている天気", pt: "Tempo vivo", zh: "活天气", cs: "Živé počasí", es: "Tiempo vivo", de: "Lebendiges Wetter", fr: "Météo vivante", tr: "Canlı hava durumu", tw: "活天氣", ko: "살아 있는 날씨"),
        _ => "",
    }
}

/// Puts personal.txt back exactly as it was (in place, synced, read back).
fn restore_personal(text: &str) -> bool {
    use std::io::Write;
    let Some(path) = personal_path() else { return false };
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    written.is_ok() && read_bounded(&path) == text
}

pub(super) fn toggle(id: u8) {
    if matches!(id, 130 | 135 | 140 | 144 | 146 | 147 | 148) {
        pet_toggle(id);
        return;
    }
    match id {
        60 | 61 => {
            toggle_desk_flag(id == 60);
            return;
        }
        72 => {
            write_island(0, if island_on() { 0 } else { 1 });
            return;
        }
        73 => {
            // "show changes" is the quiet file read the other way round
            write_island(3, if island_value(3) == 0 { 1 } else { 0 });
            return;
        }
        94 | 95 => {
            toggle_target_flag(id == 94);
            return;
        }
        // the ready-made docks; clicking the active one re-applies it
        124..=127 => {
            apply_dock_preset(&dock_presets()[(id - 124) as usize]);
            return;
        }
        128 => {
            let on = !st::floating();
            if st::try_set_floating(on).is_err() || st::floating() != on {
                look::write_denied_note();
            } else {
                look::refresh_snapshot();
                st::broadcast();
            }
            return;
        }
        // the island's face and which activities it may show: plain
        // personal.txt switches, like the widget ones below
        105..=110 => {
            let cfg = cfg();
            let (key, on) = match id {
                105 => ("island-expression", cfg.island_expression),
                106 => ("island-show-transfer", cfg.island_show_transfer),
                107 => ("island-show-music", cfg.island_show_music),
                108 => ("island-show-timer", cfg.island_show_timer),
                109 => ("island-show-notes", cfg.island_show_notes),
                _ => ("island-show-system", cfg.island_show_system),
            };
            write_personal(&[(key, if on { "0".into() } else { "1".into() })]);
            return;
        }
        _ => {}
    }
    let Some(key) = switch_key(id) else { return };
    let on = !switch_on(&cfg(), id);
    write_personal(&[(key, if on { "1".into() } else { "0".into() })]);
}

// ---------------------------------------------------------------- desk cards

/// One card's saved state, the topbar's own shape: `desk.<name>` is
/// on,locked,click-through,monitor,rx,ry,opacity,scale,shape,accent. The
/// last three (scale percent 70..=150, shape 0..=3, accent 0..=6) came
/// later, so an old seven-field line still parses with their defaults.
#[derive(Clone, Copy)]
struct DeskState {
    on: bool,
    locked: bool,
    click_through: bool,
    monitor: usize,
    rx: i32,
    ry: i32,
    opacity: u8,
    scale: u16,
    shape: u8,
    accent: u8,
}

fn desk_default(i: usize) -> DeskState {
    // the first twelve keep their old places; the creative cards take the
    // two middle columns instead of stacking past the bottom of the screen
    let (rx, ry) = match i {
        0..=7 => (1000, (40 + i as i32 * 150).min(900)),
        8..=11 => (0, 40 + (i as i32 - 8) * 220),
        12..=15 => (333, 40 + (i as i32 - 12) * 220),
        _ => (666, 40 + (i as i32 - 16) * 220),
    };
    DeskState { on: false, locked: true, click_through: false, monitor: 0, rx, ry, opacity: 92, scale: 100, shape: 0, accent: 0 }
}

/// One `desk.<name>` value over the card's current state; None when the
/// line is too short to be a card at all. Trailing fields a line does not
/// carry keep what was there, so a partial hand edit loses nothing.
fn parse_desk(v: &str, was: DeskState) -> Option<DeskState> {
    let f: Vec<&str> = v.split(',').map(str::trim).collect();
    if f.len() < 7 {
        return None;
    }
    let n = |j: usize| f.get(j).and_then(|s| s.parse::<i32>().ok());
    Some(DeskState {
        on: f[0] == "1",
        locked: f[1] == "1",
        click_through: f[2] == "1",
        monitor: n(3).unwrap_or(0).clamp(0, 15) as usize,
        rx: n(4).unwrap_or(0).clamp(0, 1000),
        ry: n(5).unwrap_or(0).clamp(0, 1000),
        opacity: n(6).unwrap_or(92).clamp(30, 100) as u8,
        scale: n(7).map_or(was.scale, |v| v.clamp(70, 150) as u16),
        shape: n(8).map_or(was.shape, |v| v.clamp(0, 3) as u8),
        accent: n(9).map_or(was.accent, |v| v.clamp(0, 6) as u8),
    })
}

fn desk_states() -> [DeskState; 20] {
    let mut states: [DeskState; 20] = std::array::from_fn(desk_default);
    let text = widgets_path().map(|p| read_bounded(&p)).unwrap_or_default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let Some(name) = k.trim().strip_prefix("desk.") else { continue };
        let Some(i) = DESK_NAMES.iter().position(|n| *n == name) else { continue };
        if let Some(s) = parse_desk(v, states[i]) {
            states[i] = s;
        }
    }
    states
}

fn desk_pairs(states: &[DeskState; 20]) -> Vec<(String, String)> {
    DESK_NAMES
        .iter()
        .zip(states)
        .map(|(name, s)| {
            (
                format!("desk.{name}"),
                format!(
                    "{},{},{},{},{},{},{},{},{},{}",
                    s.on as u8,
                    s.locked as u8,
                    s.click_through as u8,
                    s.monitor,
                    s.rx,
                    s.ry,
                    s.opacity,
                    s.scale.clamp(70, 150),
                    s.shape.min(3),
                    s.accent.min(6)
                ),
            )
        })
        .collect()
}

fn write_desk(states: &[DeskState; 20]) -> bool {
    let pairs = desk_pairs(states);
    let refs: Vec<(&str, String)> = pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    write_widgets(&refs)
}

/// Cards the layout rows act on: the ones switched on (either switch), or
/// every card when none is on yet, so the choice is ready when one appears.
fn layout_targets(cfg: &PersonalConfig, states: &[DeskState; 20]) -> Vec<usize> {
    let on: Vec<usize> = (0..20).filter(|&i| states[i].on || switch_on(cfg, DESK_SWITCH_IDS[i])).collect();
    if on.is_empty() { (0..20).collect() } else { on }
}

/// The one card the customise rows act on: `widget-customize-target` in
/// personal.txt, the clock when it names nothing the desk knows.
fn target_index(cfg: &PersonalConfig) -> usize {
    DESK_NAMES.iter().position(|n| *n == cfg.widget_customize_target.trim()).unwrap_or(0)
}

/// Lock / click-through for the customise target alone (the rows above
/// the creative widgets do every shown card at once).
fn toggle_target_flag(lock: bool) {
    let t = target_index(&cfg());
    let mut states = desk_states();
    if lock {
        states[t].locked = !states[t].locked;
    } else {
        states[t].click_through = !states[t].click_through;
    }
    write_desk(&states);
}

fn toggle_desk_flag(lock: bool) {
    let cfg = cfg();
    let mut states = desk_states();
    let targets = layout_targets(&cfg, &states);
    let current = targets.iter().all(|&i| if lock { states[i].locked } else { states[i].click_through });
    for &i in &targets {
        if lock {
            states[i].locked = !current;
        } else {
            states[i].click_through = !current;
        }
    }
    write_desk(&states);
}

// ---------------------------------------------------------------- choices

const EFFECT_OPACITIES: [u8; 8] = [0, 15, 30, 45, 55, 70, 85, 100];
const TINTS: [u8; 6] = [0, 15, 35, 55, 75, 100];
const WIDGET_OPACITIES: [u8; 6] = [40, 55, 70, 85, 92, 100];
const WIDGET_SCALES: [u16; 6] = [70, 85, 100, 115, 130, 150];
const ISLAND_SIZES: [u8; 6] = [80, 90, 100, 110, 120, 130];

fn effect_name(e: BarEffect) -> &'static str {
    match e {
        BarEffect::Off => t!("Как панель", "Bar setting", ja: "バーの設定どおり", pt: "Como a barra", zh: "跟随任务栏", cs: "Podle panelu", es: "Como la barra", de: "Wie die Leiste", fr: "Comme la barre", tr: "Çubuk ayarı", tw: "跟隨工作列", ko: "작업 표시줄 설정"),
        BarEffect::Transparent => t!("Прозрачная", "Transparent", ja: "透明", pt: "Transparente", zh: "透明", cs: "Průhledná", es: "Transparente", de: "Transparent", fr: "Transparente", tr: "Saydam", tw: "透明", ko: "투명"),
        BarEffect::Blur => t!("Размытие", "Blur", ja: "ぼかし", pt: "Desfoque", zh: "模糊", cs: "Rozmazání", es: "Desenfoque", de: "Unschärfe", fr: "Flou", tr: "Bulanıklık", tw: "模糊", ko: "흐림"),
        BarEffect::Acrylic => t!("Акрил", "Acrylic", ja: "アクリル", pt: "Acrílico", zh: "亚克力", cs: "Akryl", es: "Acrílico", de: "Acryl", fr: "Acrylique", tr: "Akrilik", tw: "壓克力", ko: "아크릴"),
        BarEffect::Tinted => t!("С оттенком", "Tinted", ja: "色付き", pt: "Com cor", zh: "着色", cs: "Tónovaná", es: "Con tinte", de: "Getönt", fr: "Teintée", tr: "Renkli", tw: "著色", ko: "틴트"),
    }
}

fn corner_name(a: HotCornerAction) -> &'static str {
    match a {
        HotCornerAction::Off => t!("Ничего", "Nothing", ja: "なし", pt: "Nada", zh: "无", cs: "Nic", es: "Nada", de: "Nichts", fr: "Rien", tr: "Hiçbir şey", tw: "無", ko: "없음"),
        HotCornerAction::Desktop => t!("Рабочий стол", "Desktop", ja: "デスクトップ", pt: "Área de trabalho", zh: "桌面", cs: "Plocha", es: "Escritorio", de: "Desktop", fr: "Bureau", tr: "Masaüstü", tw: "桌面", ko: "바탕 화면"),
        HotCornerAction::Settings => t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", cs: "Nastavení", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tr: "Ayarlar", tw: "設定", ko: "설정"),
        HotCornerAction::Start => t!("Пуск", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작"),
        HotCornerAction::MissionControl => "Mission Control",
        HotCornerAction::Launchpad => "Launchpad",
        HotCornerAction::Spotlight => "Spotlight",
        HotCornerAction::StageManager => "Stage Manager",
    }
}

fn island_shape_names() -> [&'static str; 2] {
    [
        t!("Парящий", "Floating", ja: "浮遊", pt: "Flutuante", zh: "悬浮", cs: "Plovoucí", es: "Flotante", de: "Schwebend", fr: "Flottante", tr: "Yüzen", tw: "懸浮", ko: "떠 있음"),
        t!("Вырез", "Notch", ja: "ノッチ", pt: "Entalhe", zh: "刘海", cs: "Výřez", es: "Muesca", de: "Notch", fr: "Encoche", tr: "Çentik", tw: "瀏海", ko: "노치"),
    ]
}

fn island_rest_names() -> [&'static str; 3] {
    [
        t!("Тонкая черта", "Thin line", ja: "細い線", pt: "Linha fina", zh: "细线", cs: "Tenká čára", es: "Línea fina", de: "Dünne Linie", fr: "Ligne fine", tr: "İnce çizgi", tw: "細線", ko: "얇은 선"),
        t!("Ничего", "Nothing", ja: "なし", pt: "Nada", zh: "无", cs: "Nic", es: "Nada", de: "Nichts", fr: "Rien", tr: "Hiçbir şey", tw: "無", ko: "없음"),
        t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
    ]
}

/// The island's place along the top edge (`island-position` 0..=2).
fn island_position_names() -> [&'static str; 3] {
    [
        t!("Сверху по центру", "Top centre", ja: "上部中央", pt: "Topo, no centro", zh: "顶部居中", cs: "Nahoře uprostřed", es: "Arriba, en el centro", de: "Oben mittig", fr: "En haut, au centre", tr: "Üstte ortada", tw: "頂部置中", ko: "위쪽 가운데"),
        t!("Сверху слева", "Top left", ja: "左上", pt: "Topo, à esquerda", zh: "顶部左侧", cs: "Nahoře vlevo", es: "Arriba, a la izquierda", de: "Oben links", fr: "En haut à gauche", tr: "Sol üstte", tw: "頂部左側", ko: "위쪽 왼쪽"),
        t!("Сверху справа", "Top right", ja: "右上", pt: "Topo, à direita", zh: "顶部右侧", cs: "Nahoře vpravo", es: "Arriba, a la derecha", de: "Oben rechts", fr: "En haut à droite", tr: "Sağ üstte", tw: "頂部右側", ko: "위쪽 오른쪽"),
    ]
}

/// What the island is made of (`island-material` 0..=3).
fn island_material_names() -> [&'static str; 4] {
    [
        t!("Сплошная", "Solid", ja: "ベタ塗り", pt: "Sólida", zh: "实色", cs: "Plná", es: "Sólida", de: "Deckend", fr: "Pleine", tr: "Düz", tw: "實色", ko: "단색"),
        t!("Стекло", "Glass", ja: "ガラス", pt: "Vidro", zh: "玻璃", cs: "Sklo", es: "Cristal", de: "Glas", fr: "Verre", tr: "Cam", tw: "玻璃", ko: "유리"),
        t!("С оттенком", "Tinted", ja: "色付き", pt: "Com cor", zh: "着色", cs: "Tónovaná", es: "Con tinte", de: "Getönt", fr: "Teintée", tr: "Renkli", tw: "著色", ko: "틴트"),
        t!("Прозрачная", "Clear", ja: "透明", pt: "Transparente", zh: "透明", cs: "Průhledná", es: "Transparente", de: "Klar", fr: "Transparente", tr: "Saydam", tw: "透明", ko: "투명"),
    ]
}

/// One accent palette for the island's colour and a card's accent
/// (both 0..=6; 0 follows the theme).
fn accent_names() -> [&'static str; 7] {
    [
        t!("Как тема", "Theme colour", ja: "テーマの色", pt: "Cor do tema", zh: "主题色", cs: "Barva motivu", es: "Color del tema", de: "Designfarbe", fr: "Couleur du thème", tr: "Tema rengi", tw: "主題色", ko: "테마 색상"),
        t!("Синий", "Blue", ja: "青", pt: "Azul", zh: "蓝色", cs: "Modrá", es: "Azul", de: "Blau", fr: "Bleu", tr: "Mavi", tw: "藍色", ko: "파란색"),
        t!("Розовый", "Pink", ja: "ピンク", pt: "Rosa", zh: "粉色", cs: "Růžová", es: "Rosa", de: "Rosa", fr: "Rose", tr: "Pembe", tw: "粉色", ko: "분홍색"),
        t!("Зелёный", "Green", ja: "緑", pt: "Verde", zh: "绿色", cs: "Zelená", es: "Verde", de: "Grün", fr: "Vert", tr: "Yeşil", tw: "綠色", ko: "초록색"),
        t!("Янтарный", "Amber", ja: "琥珀色", pt: "Âmbar", zh: "琥珀色", cs: "Jantarová", es: "Ámbar", de: "Bernstein", fr: "Ambre", tr: "Kehribar", tw: "琥珀色", ko: "호박색"),
        t!("Фиолетовый", "Violet", ja: "紫", pt: "Violeta", zh: "紫色", cs: "Fialová", es: "Violeta", de: "Violett", fr: "Violet", tr: "Mor", tw: "紫色", ko: "보라색"),
        t!("Монохром", "Mono", ja: "モノクロ", pt: "Mono", zh: "单色", cs: "Mono", es: "Mono", de: "Mono", fr: "Mono", tr: "Mono", tw: "單色", ko: "모노"),
    ]
}

/// How the island moves between activities (`island-animation` 0..=2).
fn island_animation_names() -> [&'static str; 3] {
    [
        t!("Пружина", "Spring", ja: "バネ", pt: "Mola", zh: "弹簧", cs: "Pružina", es: "Resorte", de: "Federnd", fr: "Ressort", tr: "Yay", tw: "彈簧", ko: "스프링"),
        t!("Плавно", "Smooth", ja: "なめらか", pt: "Suave", zh: "平滑", cs: "Plynule", es: "Suave", de: "Sanft", fr: "Doux", tr: "Yumuşak", tw: "平滑", ko: "부드럽게"),
        t!("Без анимации", "No animation", ja: "アニメーションなし", pt: "Sem animação", zh: "无动画", cs: "Bez animace", es: "Sin animación", de: "Keine Animation", fr: "Sans animation", tr: "Animasyon yok", tw: "無動畫", ko: "애니메이션 없음"),
    ]
}

/// Which activity wins when several want the island (`island-priority` 0..=3).
fn island_priority_names() -> [&'static str; 4] {
    [
        t!("Сначала передача", "Transfers first", ja: "転送を先に", pt: "Transferências primeiro", zh: "传输优先", cs: "Nejprve přenosy", es: "Transferencias primero", de: "Übertragungen zuerst", fr: "Transferts d'abord", tr: "Önce aktarımlar", tw: "傳輸優先", ko: "전송 먼저"),
        t!("Сначала музыка", "Music first", ja: "音楽を先に", pt: "A música primeiro", zh: "音乐优先", cs: "Hudba první", es: "La música primero", de: "Musik zuerst", fr: "La musique d'abord", tr: "Önce müzik", tw: "音樂優先", ko: "음악 먼저"),
        t!("Сначала таймер", "Timer first", ja: "タイマーを先に", pt: "Temporizador primeiro", zh: "计时器优先", cs: "Nejprve časovač", es: "Temporizador primero", de: "Timer zuerst", fr: "Minuteur d'abord", tr: "Önce zamanlayıcı", tw: "計時器優先", ko: "타이머 먼저"),
        t!("Сначала уведомления", "Notifications first", ja: "通知を先に", pt: "Notificações primeiro", zh: "通知优先", cs: "Nejprve oznámení", es: "Notificaciones primero", de: "Mitteilungen zuerst", fr: "Notifications d'abord", tr: "Önce bildirimler", tw: "通知優先", ko: "알림 먼저"),
    ]
}

/// The island while a window is maximised (`island-maximized` 0..=2).
fn island_maximized_names() -> [&'static str; 3] {
    [
        t!("Сворачивать в черту", "Shrink to a line", ja: "線に縮める", pt: "Encolher para uma linha", zh: "缩成一条线", cs: "Zmenšit na čáru", es: "Reducir a una línea", de: "Auf eine Linie schrumpfen", fr: "Réduire à une ligne", tr: "Çizgiye küçült", tw: "縮成一條線", ko: "선으로 줄이기"),
        t!("Показывать как обычно", "Show as usual", ja: "通常どおり表示", pt: "Mostrar como de costume", zh: "照常显示", cs: "Zobrazovat jako obvykle", es: "Mostrar como siempre", de: "Wie üblich zeigen", fr: "Afficher comme d'habitude", tr: "Her zamanki gibi göster", tw: "照常顯示", ko: "평소대로 표시"),
        t!("Скрывать", "Hide", ja: "隠す", pt: "Ocultar", zh: "隐藏", cs: "Skrýt", es: "Ocultar", de: "Ausblenden", fr: "Masquer", tr: "Gizle", tw: "隱藏", ko: "숨기기"),
    ]
}

/// What a click on the island does (`island-click` 0..=2).
fn island_click_names() -> [&'static str; 3] {
    [
        t!("Открывать приложение", "Open the app", ja: "アプリを開く", pt: "Abrir o aplicativo", zh: "打开应用", cs: "Otevřít aplikaci", es: "Abrir la aplicación", de: "App öffnen", fr: "Ouvrir l'application", tr: "Uygulamayı aç", tw: "開啟應用程式", ko: "앱 열기"),
        t!("Раскрывать активность", "Expand the activity", ja: "アクティビティを広げる", pt: "Expandir a atividade", zh: "展开活动", cs: "Rozbalit aktivitu", es: "Expandir la actividad", de: "Aktivität ausklappen", fr: "Déplier l'activité", tr: "Etkinliği genişlet", tw: "展開活動", ko: "활동 펼치기"),
        t!("Ничего", "Nothing", ja: "なし", pt: "Nada", zh: "无", cs: "Nic", es: "Nada", de: "Nichts", fr: "Rien", tr: "Hiçbir şey", tw: "無", ko: "없음"),
    ]
}

/// A card's outline (`desk.<name>` shape 0..=3).
fn widget_shape_names() -> [&'static str; 4] {
    [
        t!("Скруглённая", "Rounded", ja: "角丸", pt: "Arredondada", zh: "圆角", cs: "Zaoblená", es: "Redondeada", de: "Abgerundet", fr: "Arrondie", tr: "Yuvarlak köşeli", tw: "圓角", ko: "둥근 모서리"),
        t!("Пилюля", "Pill", ja: "ピル型", pt: "Pílula", zh: "药丸形", cs: "Pilulka", es: "Píldora", de: "Pille", fr: "Pilule", tr: "Hap", tw: "藥丸形", ko: "알약 모양"),
        t!("Прямые углы", "Square corners", ja: "直角", pt: "Cantos retos", zh: "直角", cs: "Rovné rohy", es: "Esquinas rectas", de: "Eckig", fr: "Angles droits", tr: "Keskin köşeli", tw: "直角", ko: "각진 모서리"),
        t!("Круг", "Circle", ja: "円", pt: "Círculo", zh: "圆形", cs: "Kruh", es: "Círculo", de: "Kreis", fr: "Cercle", tr: "Daire", tw: "圓形", ko: "원"),
    ]
}

fn position_names() -> [&'static str; 4] {
    [
        t!("Столбец справа", "Right column", ja: "右の列", pt: "Coluna à direita", zh: "右侧列", cs: "Sloupec vpravo", es: "Columna derecha", de: "Spalte rechts", fr: "Colonne à droite", tr: "Sağ sütun", tw: "右側欄", ko: "오른쪽 열"),
        t!("Столбец слева", "Left column", ja: "左の列", pt: "Coluna à esquerda", zh: "左侧列", cs: "Sloupec vlevo", es: "Columna izquierda", de: "Spalte links", fr: "Colonne à gauche", tr: "Sol sütun", tw: "左側欄", ko: "왼쪽 열"),
        t!("Ряд сверху", "Top row", ja: "上の行", pt: "Linha superior", zh: "顶部行", cs: "Řada nahoře", es: "Fila superior", de: "Reihe oben", fr: "Rangée du haut", tr: "Üst sıra", tw: "頂部列", ko: "위쪽 행"),
        t!("Ряд снизу", "Bottom row", ja: "下の行", pt: "Linha inferior", zh: "底部行", cs: "Řada dole", es: "Fila inferior", de: "Reihe unten", fr: "Rangée du bas", tr: "Alt sıra", tw: "底部列", ko: "아래쪽 행"),
    ]
}

pub(super) fn choices(id: u8) -> Option<(Vec<String>, Option<usize>)> {
    if matches!(id, 131..=134 | 141..=143 | 145 | 149) {
        return pet_choices(id);
    }
    let cfg = cfg();
    let pct = |v: &[u8]| v.iter().map(|v| format!("{v} %")).collect::<Vec<_>>();
    Some(match id {
        40 => (BarEffect::ALL.iter().map(|e| effect_name(*e).to_string()).collect(), BarEffect::ALL.iter().position(|e| *e == cfg.bar_effect_desktop)),
        41 => (BarEffect::ALL.iter().map(|e| effect_name(*e).to_string()).collect(), BarEffect::ALL.iter().position(|e| *e == cfg.bar_effect_window)),
        42 => (BarEffect::ALL.iter().map(|e| effect_name(*e).to_string()).collect(), BarEffect::ALL.iter().position(|e| *e == cfg.bar_effect_start)),
        43 => (pct(&EFFECT_OPACITIES), EFFECT_OPACITIES.iter().position(|v| *v == cfg.bar_effect_opacity_pct)),
        44 => (pct(&TINTS), TINTS.iter().position(|v| *v == cfg.bar_tint_pct)),
        45 => {
            let states = desk_states();
            let targets = layout_targets(&cfg, &states);
            let cur = targets.first().map(|&i| states[i].opacity).unwrap_or(92);
            (pct(&WIDGET_OPACITIES), WIDGET_OPACITIES.iter().position(|v| *v == cur))
        }
        46 => (position_names().iter().map(|s| s.to_string()).collect(), None),
        50..=53 => {
            let cur = [cfg.hot_corner_top_left, cfg.hot_corner_top_right, cfg.hot_corner_bottom_left, cfg.hot_corner_bottom_right][(id - 50) as usize];
            (HotCornerAction::ALL.iter().map(|a| corner_name(*a).to_string()).collect(), HotCornerAction::ALL.iter().position(|a| *a == cur))
        }
        74 => (island_shape_names().iter().map(|s| s.to_string()).collect(), Some(island_value(1).min(1) as usize)),
        75 => (island_rest_names().iter().map(|s| s.to_string()).collect(), Some(island_rest().min(2) as usize)),
        // the customise target and its own look, one card at a time
        88 => (DESK_SWITCH_IDS.iter().map(|&id| switch_label(id).to_string()).collect(), Some(target_index(&cfg))),
        89 => (accent_names().iter().map(|s| s.to_string()).collect(), Some(desk_states()[target_index(&cfg)].accent.min(6) as usize)),
        90 => (widget_shape_names().iter().map(|s| s.to_string()).collect(), Some(desk_states()[target_index(&cfg)].shape.min(3) as usize)),
        91 => {
            let cur = desk_states()[target_index(&cfg)].scale;
            (WIDGET_SCALES.iter().map(|v| format!("{v} %")).collect(), WIDGET_SCALES.iter().position(|v| *v == cur))
        }
        92 => {
            let cur = desk_states()[target_index(&cfg)].opacity;
            (pct(&WIDGET_OPACITIES), WIDGET_OPACITIES.iter().position(|v| *v == cur))
        }
        93 => {
            let s = desk_states()[target_index(&cfg)];
            let cur = if s.rx >= 1000 {
                Some(0)
            } else if s.rx <= 0 {
                Some(1)
            } else if s.ry <= 0 {
                Some(2)
            } else if s.ry >= 1000 {
                Some(3)
            } else {
                None // dragged somewhere of its own: no column or row to name
            };
            (position_names().iter().map(|s| s.to_string()).collect(), cur)
        }
        // the island's look and behaviour, personal.txt choice indices
        100 => (island_position_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_position.min(2) as usize)),
        101 => (pct(&ISLAND_SIZES), ISLAND_SIZES.iter().position(|v| *v == cfg.island_size_pct)),
        102 => (island_material_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_material.min(3) as usize)),
        103 => (accent_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_color.min(6) as usize)),
        104 => (island_animation_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_animation.min(2) as usize)),
        111 => (island_priority_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_priority.min(3) as usize)),
        112 => (
            vec![
                t!("Скрывать", "Hide", ja: "隠す", pt: "Ocultar", zh: "隐藏", cs: "Skrýt", es: "Ocultar", de: "Ausblenden", fr: "Masquer", tr: "Gizle", tw: "隱藏", ko: "숨기기").to_string(),
                t!("Показывать", "Show", ja: "表示する", pt: "Mostrar", zh: "显示", cs: "Zobrazovat", es: "Mostrar", de: "Zeigen", fr: "Afficher", tr: "Göster", tw: "顯示", ko: "표시").to_string(),
            ],
            Some(cfg.island_fullscreen.min(1) as usize),
        ),
        113 => (island_maximized_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_maximized.min(2) as usize)),
        114 => (island_click_names().iter().map(|s| s.to_string()).collect(), Some(cfg.island_click.min(2) as usize)),
        120 => (DOCK_SCALES.iter().map(|v| format!("{v} %")).collect(), DOCK_SCALES.iter().position(|v| *v == cfg.dock_max_scale_pct)),
        121 => (DOCK_RADII.iter().map(|v| format!("{v} px")).collect(), DOCK_RADII.iter().position(|v| *v == cfg.dock_radius_px)),
        122 => (indicator_names().iter().map(|s| s.to_string()).collect(), Some(indicator_value().min(3) as usize)),
        _ => return None,
    })
}

pub(super) fn choose(id: u8, i: usize) {
    if matches!(id, 131..=134 | 141..=143 | 145 | 149) {
        pet_choose(id, i);
        return;
    }
    match id {
        40..=42 => {
            let Some(e) = BarEffect::ALL.get(i) else { return };
            let key = ["bar-effect-desktop", "bar-effect-window", "bar-effect-start"][(id - 40) as usize];
            write_personal(&[(key, e.as_str().into())]);
        }
        43 => {
            if let Some(v) = EFFECT_OPACITIES.get(i) {
                write_personal(&[("bar-effect-opacity", v.to_string())]);
            }
        }
        44 => {
            if let Some(v) = TINTS.get(i) {
                write_personal(&[("bar-tint", v.to_string())]);
            }
        }
        45 => {
            let Some(v) = WIDGET_OPACITIES.get(i) else { return };
            let cfg = cfg();
            let mut states = desk_states();
            for t in layout_targets(&cfg, &states) {
                states[t].opacity = *v;
            }
            write_desk(&states);
        }
        46 => {
            let cfg = cfg();
            let mut states = desk_states();
            for (n, t) in layout_targets(&cfg, &states).into_iter().enumerate() {
                let (rx, ry) = match i {
                    0 => (1000, (30 + n as i32 * 80).min(950)),
                    1 => (0, (30 + n as i32 * 80).min(950)),
                    2 => ((30 + n as i32 * 90).min(950), 0),
                    _ => ((30 + n as i32 * 90).min(950), 1000),
                };
                states[t].rx = rx;
                states[t].ry = ry;
            }
            write_desk(&states);
        }
        50..=53 => {
            let Some(a) = HotCornerAction::ALL.get(i) else { return };
            let key = ["hot-corner-top-left", "hot-corner-top-right", "hot-corner-bottom-left", "hot-corner-bottom-right"][(id - 50) as usize];
            write_personal(&[(key, a.as_str().into())]);
        }
        74 => {
            if i < 2 {
                write_island(1, i as u32);
            }
        }
        75 => {
            if i < 3 {
                write_island(2, i as u32);
            }
        }
        88 => {
            if let Some(name) = DESK_NAMES.get(i) {
                write_personal(&[("widget-customize-target", name.to_string())]);
            }
        }
        89..=93 => {
            let t = target_index(&cfg());
            let mut states = desk_states();
            match id {
                89 if i <= 6 => states[t].accent = i as u8,
                90 if i <= 3 => states[t].shape = i as u8,
                91 => match WIDGET_SCALES.get(i) {
                    Some(v) => states[t].scale = *v,
                    None => return,
                },
                92 => match WIDGET_OPACITIES.get(i) {
                    Some(v) => states[t].opacity = *v,
                    None => return,
                },
                93 if i <= 3 => {
                    // to that edge, keeping the place along it
                    match i {
                        0 => states[t].rx = 1000,
                        1 => states[t].rx = 0,
                        2 => states[t].ry = 0,
                        _ => states[t].ry = 1000,
                    }
                }
                _ => return,
            }
            write_desk(&states);
        }
        120 => {
            if let Some(v) = DOCK_SCALES.get(i) {
                write_personal(&[("dock-max-scale", v.to_string())]);
            }
        }
        121 => {
            if let Some(v) = DOCK_RADII.get(i) {
                write_personal(&[("dock-radius", v.to_string())]);
            }
        }
        122 => {
            if i <= 3 && write_indicator(i as u32) {
                look::refresh_snapshot();
                st::broadcast();
            } else if i <= 3 {
                look::write_denied_note();
            }
        }
        100..=104 | 111..=114 => {
            let (key, max) = match id {
                100 => ("island-position", 2),
                102 => ("island-material", 3),
                103 => ("island-color", 6),
                104 => ("island-animation", 2),
                111 => ("island-priority", 3),
                112 => ("island-fullscreen", 1),
                113 => ("island-maximized", 2),
                114 => ("island-click", 2),
                _ => ("island-size-pct", 0), // 101, handled below
            };
            if id == 101 {
                if let Some(v) = ISLAND_SIZES.get(i) {
                    write_personal(&[(key, v.to_string())]);
                }
            } else if i <= max {
                write_personal(&[(key, i.to_string())]);
            }
        }
        _ => {}
    }
}

fn value(id: u8) -> String {
    choices(id).and_then(|(list, cur)| cur.and_then(|i| list.into_iter().nth(i))).unwrap_or_default()
}

// ---------------------------------------------------------------- prompts

pub(super) fn set_weather_place(place: &str) {
    let place = place.trim();
    write_personal(&[("weather-place", esc_value(place)), ("widget-weather", "1".into())]);
}

pub(super) fn set_photo_folder(folder: &str) {
    if write_widgets(&[("photos", folder.to_string())]) {
        write_personal(&[("widget-photo", "1".into())]);
    }
}

pub(super) fn set_countdown_date(date: &str) -> bool {
    if winrust_common::personal::parse_countdown_date(date.trim()).is_none() {
        return false;
    }
    write_personal(&[("countdown-date", date.trim().into()), ("widget-countdown", "1".into())])
}

pub(super) fn set_countdown_label(label: &str) {
    write_personal(&[("countdown-label", esc_value(label.trim()))]);
}


// ---------------------------------------------------------------- the pet
//
// Who the pet is and how it guards focus live in personal.txt as pet-*
// keys (common::pet owns the model); the topbar card reads them itself,
// so these rows write the same file the same line-editing way and read
// back before a row is allowed to flip. The pet is off by default, focus
// is off by default, and the foreground program is only ever looked at
// while a focus session runs.

fn pet_cfg() -> winrust_common::pet::PetConfig {
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    winrust_common::pet::PetConfig::from_personal_text(&text)
}

fn pet_focus_cfg() -> winrust_common::pet::FocusConfig {
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    winrust_common::pet::FocusConfig::from_personal_text(&text)
}

fn write_pet(cfg: &winrust_common::pet::PetConfig) -> bool {
    write_personal(&cfg.to_pairs())
}

fn write_pet_focus(cfg: &winrust_common::pet::FocusConfig) -> bool {
    write_personal(&cfg.to_pairs())
}

fn pet_species_names() -> [&'static str; 2] {
    [
        t!("Кошка", "Cat", ja: "猫", pt: "Gato", zh: "猫", cs: "Kočka", es: "Gato", de: "Katze", fr: "Chat", tr: "Kedi", tw: "貓", ko: "고양이"),
        t!("Собака", "Dog", ja: "犬", pt: "Cachorro", zh: "狗", cs: "Pes", es: "Perro", de: "Hund", fr: "Chien", tr: "Köpek", tw: "狗", ko: "강아지"),
    ]
}

fn pet_fur_names() -> [&'static str; 6] {
    [
        t!("Рыжая", "Ginger", ja: "茶トラ", pt: "Laranja", zh: "橘色", cs: "Zrzavá", es: "Pelirrojo", de: "Rot", fr: "Roux", tr: "Kızıl", tw: "橘色", ko: "치즈"),
        t!("Серая", "Grey", ja: "グレー", pt: "Cinza", zh: "灰色", cs: "Šedá", es: "Gris", de: "Grau", fr: "Gris", tr: "Gri", tw: "灰色", ko: "회색"),
        t!("Чёрная", "Black", ja: "黒", pt: "Preto", zh: "黑色", cs: "Černá", es: "Negro", de: "Schwarz", fr: "Noir", tr: "Siyah", tw: "黑色", ko: "검정"),
        t!("Кремовая", "Cream", ja: "クリーム", pt: "Creme", zh: "奶油色", cs: "Krémová", es: "Crema", de: "Creme", fr: "Crème", tr: "Krem", tw: "奶油色", ko: "크림"),
        t!("Коричневая", "Brown", ja: "茶色", pt: "Marrom", zh: "棕色", cs: "Hnědá", es: "Marrón", de: "Braun", fr: "Marron", tr: "Kahverengi", tw: "棕色", ko: "갈색"),
        t!("Белая", "White", ja: "白", pt: "Branco", zh: "白色", cs: "Bílá", es: "Blanco", de: "Weiß", fr: "Blanc", tr: "Beyaz", tw: "白色", ko: "흰색"),
    ]
}

fn pet_accessory_names() -> [&'static str; 5] {
    [
        t!("Без аксессуара", "No accessory", ja: "アクセサリーなし", pt: "Sem acessório", zh: "无配饰", cs: "Bez doplňku", es: "Sin accesorio", de: "Kein Accessoire", fr: "Aucun accessoire", tr: "Aksesuar yok", tw: "無配飾", ko: "액세서리 없음"),
        t!("Бантик", "Bow", ja: "リボン", pt: "Laço", zh: "蝴蝶结", cs: "Mašle", es: "Lazo", de: "Schleife", fr: "Nœud", tr: "Fiyonk", tw: "蝴蝶結", ko: "리본"),
        t!("Ошейник", "Collar", ja: "首輪", pt: "Coleira", zh: "项圈", cs: "Obojek", es: "Collar", de: "Halsband", fr: "Collier", tr: "Tasma", tw: "項圈", ko: "목줄"),
        t!("Шарф", "Scarf", ja: "マフラー", pt: "Cachecol", zh: "围巾", cs: "Šála", es: "Bufanda", de: "Schal", fr: "Écharpe", tr: "Atkı", tw: "圍巾", ko: "목도리"),
        t!("Очки", "Glasses", ja: "眼鏡", pt: "Óculos", zh: "眼镜", cs: "Brýle", es: "Gafas", de: "Brille", fr: "Lunettes", tr: "Gözlük", tw: "眼鏡", ko: "안경"),
    ]
}

/// Ready names per species; a name written into personal.txt by hand is
/// kept as its own first choice instead of being silently replaced.
fn pet_name_choices(cfg: &winrust_common::pet::PetConfig) -> Vec<String> {
    let presets: &[&str] = match cfg.species {
        winrust_common::pet::Species::Cat => &["Mochi", "Barsik", "Murka", "Simba"],
        winrust_common::pet::Species::Dog => &["Rex", "Buddy", "Sharik", "Max"],
    };
    let mut names: Vec<String> = presets.iter().map(|s| s.to_string()).collect();
    if !cfg.name.trim().is_empty() && !names.contains(&cfg.name) {
        names.insert(0, cfg.name.clone());
    }
    names
}

/// Allowed-program presets for focus. The list itself is plain text in
/// personal.txt (`pet-focus-apps`), and the pet card can add the program
/// it just scolded for; a hand-written list shows as no preset picked.
const PET_ALLOW_PRESETS: [&str; 4] = [
    "",
    "code.exe,winword.exe,excel.exe,powerpnt.exe,notion.exe,obsidian.exe",
    "code.exe,devenv.exe,idea64.exe,windowsterminal.exe",
    "winword.exe,excel.exe,powerpnt.exe,acrobat.exe,notion.exe,obsidian.exe,anki.exe",
];

fn pet_allow_names() -> [&'static str; 4] {
    [
        t!("Только отвлекающие сайты", "Only distracting sites", ja: "気が散るサイトだけ", pt: "Só sites que distraem", zh: "仅拦截分心网站", cs: "Jen rušivé weby", es: "Solo sitios que distraen", de: "Nur ablenkende Seiten", fr: "Seulement les sites distrayants", tr: "Yalnızca dikkat dağıtan siteler", tw: "僅攔截分心網站", ko: "주의 산만 사이트만"),
        t!("Код и офис", "Code and office", ja: "コードとオフィス", pt: "Código e escritório", zh: "代码与办公", cs: "Kód a kancelář", es: "Código y oficina", de: "Code und Büro", fr: "Code et bureau", tr: "Kod ve ofis", tw: "程式碼與辦公", ko: "코드와 오피스"),
        t!("Только код", "Code only", ja: "コードだけ", pt: "Só código", zh: "仅代码", cs: "Jen kód", es: "Solo código", de: "Nur Code", fr: "Code seulement", tr: "Yalnızca kod", tw: "僅程式碼", ko: "코드만"),
        t!("Учёба и документы", "Study and documents", ja: "勉強と文書", pt: "Estudo e documentos", zh: "学习与文档", cs: "Studium a dokumenty", es: "Estudio y documentos", de: "Lernen und Dokumente", fr: "Étude et documents", tr: "Çalışma ve belgeler", tw: "學習與文件", ko: "공부와 문서"),
    ]
}

fn pet_weather_names() -> [&'static str; 4] {
    [
        t!("Выключена", "Off", ja: "オフ", pt: "Desligada", zh: "关闭", cs: "Vypnuta", es: "Apagada", de: "Aus", fr: "Désactivée", tr: "Kapalı", tw: "關閉", ko: "꺼짐"),
        t!("Как настоящая погода", "Following the real weather", ja: "実際の天気に合わせる", pt: "Seguindo o tempo real", zh: "跟随真实天气", cs: "Podle skutečného počasí", es: "Según el tiempo real", de: "Nach dem echten Wetter", fr: "Selon la météo réelle", tr: "Gerçek havaya göre", tw: "跟隨真實天氣", ko: "실제 날씨에 맞춰"),
        t!("Снег", "Snow", ja: "雪", pt: "Neve", zh: "雪", cs: "Sníh", es: "Nieve", de: "Schnee", fr: "Neige", tr: "Kar", tw: "雪", ko: "눈"),
        t!("Дождь", "Rain", ja: "雨", pt: "Chuva", zh: "雨", cs: "Déšť", es: "Lluvia", de: "Regen", fr: "Pluie", tr: "Yağmur", tw: "雨", ko: "비"),
    ]
}

fn pet_toggle(id: u8) {
    match id {
        130 => {
            let mut cfg = pet_cfg();
            cfg.enabled = !cfg.enabled;
            write_pet(&cfg);
        }
        135 => {
            let mut cfg = pet_cfg();
            cfg.eyes_follow = !cfg.eyes_follow;
            write_pet(&cfg);
        }
        140 => {
            let mut focus = pet_focus_cfg();
            focus.enabled = !focus.enabled;
            if focus.enabled && !pet_cfg().enabled {
                // a guard nobody can see guards nothing: the pet comes too
                let mut cfg = pet_cfg();
                cfg.enabled = true;
                write_pet(&cfg);
            }
            write_pet_focus(&focus);
        }
        144 => {
            let mut focus = pet_focus_cfg();
            focus.sound = !focus.sound;
            write_pet_focus(&focus);
        }
        // where the pet lives: dock, roaming, home corner. Switching a
        // surface on brings the pet itself too, like focus does; off
        // means that window and its timer are gone entirely.
        146..=148 => {
            let mut cfg = pet_cfg();
            let on = match id {
                146 => {
                    cfg.dock = !cfg.dock;
                    cfg.dock
                }
                147 => {
                    cfg.roam = !cfg.roam;
                    cfg.roam
                }
                _ => {
                    cfg.home = !cfg.home;
                    cfg.home
                }
            };
            if on {
                cfg.enabled = true;
            }
            write_pet(&cfg);
        }
        _ => {}
    }
}

fn pet_choices(id: u8) -> Option<(Vec<String>, Option<usize>)> {
    let cfg = pet_cfg();
    let focus = pet_focus_cfg();
    Some(match id {
        131 => (
            pet_species_names().iter().map(|s| s.to_string()).collect(),
            winrust_common::pet::Species::ALL.iter().position(|s| *s == cfg.species),
        ),
        132 => {
            let names = pet_name_choices(&cfg);
            let cur = names.iter().position(|n| *n == cfg.name);
            (names, cur)
        }
        133 => (
            pet_fur_names().iter().map(|s| s.to_string()).collect(),
            winrust_common::pet::Fur::ALL.iter().position(|f| *f == cfg.fur),
        ),
        134 => (
            pet_accessory_names().iter().map(|s| s.to_string()).collect(),
            winrust_common::pet::Accessory::ALL.iter().position(|a| *a == cfg.accessory),
        ),
        141 | 142 => {
            let cur = if id == 141 { focus.start_min } else { focus.end_min };
            ((0..24).map(|h| winrust_common::pet::hhmm(h * 60)).collect(), Some((cur / 60) as usize))
        }
        143 => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let left = focus.until_unix.saturating_sub(now);
            let cur = if left == 0 {
                Some(0)
            } else if left <= 25 * 60 {
                Some(1)
            } else if left <= 50 * 60 {
                Some(2)
            } else {
                Some(3)
            };
            (
                vec![
                    t!("Выключена", "Off", ja: "オフ", pt: "Desligada", zh: "关闭", cs: "Vypnuta", es: "Apagada", de: "Aus", fr: "Désactivée", tr: "Kapalı", tw: "關閉", ko: "꺼짐").to_string(),
                    tf!("{} мин", "{} min", ja: "{} 分", pt: "{} min", zh: "{} 分钟", cs: "{} min", es: "{} min", de: "{} Min.", fr: "{} min", tr: "{} dk", tw: "{} 分鐘", ko: "{}분", 25),
                    tf!("{} мин", "{} min", ja: "{} 分", pt: "{} min", zh: "{} 分钟", cs: "{} min", es: "{} min", de: "{} Min.", fr: "{} min", tr: "{} dk", tw: "{} 分鐘", ko: "{}분", 50),
                    tf!("{} мин", "{} min", ja: "{} 分", pt: "{} min", zh: "{} 分钟", cs: "{} min", es: "{} min", de: "{} Min.", fr: "{} min", tr: "{} dk", tw: "{} 分鐘", ko: "{}분", 90),
                ],
                cur,
            )
        }
        145 => (
            pet_allow_names().iter().map(|s| s.to_string()).collect(),
            PET_ALLOW_PRESETS.iter().position(|p| *p == focus.allow.trim()),
        ),
        149 => (
            pet_weather_names().iter().map(|s| s.to_string()).collect(),
            winrust_common::pet::WeatherFx::ALL.iter().position(|w| *w == cfg.weather),
        ),
        _ => return None,
    })
}

fn pet_choose(id: u8, i: usize) {
    let mut cfg = pet_cfg();
    let mut focus = pet_focus_cfg();
    match id {
        131 => {
            if let Some(s) = winrust_common::pet::Species::ALL.get(i) {
                cfg.species = *s;
                write_pet(&cfg);
            }
        }
        132 => {
            if let Some(name) = pet_name_choices(&cfg).get(i) {
                cfg.name = name.clone();
                write_pet(&cfg);
            }
        }
        133 => {
            if let Some(f) = winrust_common::pet::Fur::ALL.get(i) {
                cfg.fur = *f;
                write_pet(&cfg);
            }
        }
        134 => {
            if let Some(a) = winrust_common::pet::Accessory::ALL.get(i) {
                cfg.accessory = *a;
                write_pet(&cfg);
            }
        }
        141 | 142 => {
            if i < 24 {
                if id == 141 {
                    focus.start_min = i as u16 * 60;
                } else {
                    focus.end_min = i as u16 * 60;
                }
                write_pet_focus(&focus);
            }
        }
        143 => {
            let mins = [0u64, 25, 50, 90].get(i).copied().unwrap_or(0);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            focus.until_unix = if mins == 0 { 0 } else { now + mins * 60 };
            if mins > 0 {
                focus.enabled = true;
                if !cfg.enabled {
                    cfg.enabled = true;
                    write_pet(&cfg);
                }
            }
            write_pet_focus(&focus);
        }
        145 => {
            if let Some(preset) = PET_ALLOW_PRESETS.get(i) {
                focus.allow = preset.to_string();
                write_pet_focus(&focus);
            }
        }
        149 => {
            if let Some(w) = winrust_common::pet::WeatherFx::ALL.get(i) {
                cfg.weather = *w;
                if cfg.weather != winrust_common::pet::WeatherFx::Off {
                    cfg.enabled = true;
                }
                write_pet(&cfg);
            }
        }
        _ => {}
    }
}

/// The pet and focus rows for the Widgets page, in one group each.
fn pet_rows() -> Vec<Row> {
    let cfg = pet_cfg();
    let focus = pet_focus_cfg();
    let cycle = |label: &str, id: u8| Row::Cycle(label.into(), pet_choices(id).and_then(|(list, cur)| cur.and_then(|i| list.into_iter().nth(i))).unwrap_or_default(), Op::Personal(id));
    vec![
        Row::Header(t!("Питомец", "Pet", ja: "ペット", pt: "Animal de estimação", zh: "宠物", cs: "Mazlíček", es: "Mascota", de: "Haustier", fr: "Animal", tr: "Evcil hayvan", tw: "寵物", ko: "반려동물").into()),
        Row::Switch(
            t!("Питомец на рабочем столе", "Pet on the desktop", ja: "デスクトップのペット", pt: "Animal na área de trabalho", zh: "桌面宠物", cs: "Mazlíček na ploše", es: "Mascota en el escritorio", de: "Haustier auf dem Desktop", fr: "Animal sur le bureau", tr: "Masaüstünde evcil hayvan", tw: "桌面寵物", ko: "바탕 화면 반려동물").into(),
            Some(cfg.enabled),
            Op::Personal(130),
        ),
        cycle(t!("Кто это", "Species", ja: "種類", pt: "Espécie", zh: "种类", cs: "Druh", es: "Especie", de: "Art", fr: "Espèce", tr: "Tür", tw: "種類", ko: "종류"), 131),
        cycle(t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名字", cs: "Jméno", es: "Nombre", de: "Name", fr: "Nom", tr: "İsim", tw: "名字", ko: "이름"), 132),
        cycle(t!("Цвет шерсти", "Fur colour", ja: "毛の色", pt: "Cor do pelo", zh: "毛色", cs: "Barva srsti", es: "Color del pelaje", de: "Fellfarbe", fr: "Couleur du pelage", tr: "Tüy rengi", tw: "毛色", ko: "털 색상"), 133),
        cycle(t!("Аксессуар", "Accessory", ja: "アクセサリー", pt: "Acessório", zh: "配饰", cs: "Doplněk", es: "Accesorio", de: "Accessoire", fr: "Accessoire", tr: "Aksesuar", tw: "配飾", ko: "액세서리"), 134),
        Row::Switch(
            t!("Глаза следят за курсором", "Eyes follow the pointer", ja: "目がポインターを追う", pt: "Olhos seguem o ponteiro", zh: "眼睛跟随指针", cs: "Oči sledují ukazatel", es: "Los ojos siguen el puntero", de: "Augen folgen dem Zeiger", fr: "Les yeux suivent le pointeur", tr: "Gözler işaretçiyi izler", tw: "眼睛跟隨指標", ko: "눈이 포인터를 따라감").into(),
            Some(cfg.eyes_follow),
            Op::Personal(135),
        ),
        Row::Switch(
            t!("Питомец рядом с доком", "Pet beside the dock", ja: "Dock のそばのペット", pt: "Animal ao lado do dock", zh: "Dock 旁的宠物", cs: "Mazlíček vedle docku", es: "Mascota junto al dock", de: "Haustier neben dem Dock", fr: "Animal près du dock", tr: "Dock'un yanında evcil hayvan", tw: "Dock 旁的寵物", ko: "Dock 옆의 반려동물").into(),
            Some(cfg.dock),
            Op::Personal(146),
        ),
        Row::Switch(
            t!("Гуляет по рабочему столу", "Roams the desktop", ja: "デスクトップを歩く", pt: "Passeia pela área de trabalho", zh: "在桌面上漫步", cs: "Prochází se po ploše", es: "Pasea por el escritorio", de: "Streift über den Desktop", fr: "Se promène sur le bureau", tr: "Masaüstünde dolaşır", tw: "在桌面上漫步", ko: "바탕 화면을 돌아다님").into(),
            Some(cfg.roam),
            Op::Personal(147),
        ),
        Row::Switch(
            t!("Домик в углу", "A home in the corner", ja: "隅のおうち", pt: "Uma casinha no canto", zh: "角落里的小窝", cs: "Domeček v rohu", es: "Una casita en la esquina", de: "Ein Zuhause in der Ecke", fr: "Une maison dans le coin", tr: "Köşede bir yuva", tw: "角落裡的小窩", ko: "구석의 집").into(),
            Some(cfg.home),
            Op::Personal(148),
        ),
        cycle(t!("Погода на рабочем столе", "Desktop weather", ja: "デスクトップの天気", pt: "Tempo na área de trabalho", zh: "桌面天气", cs: "Počasí na ploše", es: "Tiempo en el escritorio", de: "Wetter auf dem Desktop", fr: "Météo sur le bureau", tr: "Masaüstü havası", tw: "桌面天氣", ko: "바탕 화면 날씨"), 149),
        Row::Header(t!("Фокус", "Focus", ja: "集中", pt: "Foco", zh: "专注", cs: "Soustředění", es: "Concentración", de: "Fokus", fr: "Concentration", tr: "Odak", tw: "專注", ko: "집중").into()),
        Row::Switch(
            t!("Питомец охраняет фокус", "Pet guards my focus", ja: "ペットが集中を見守る", pt: "O animal guarda meu foco", zh: "宠物守护专注", cs: "Mazlíček hlídá soustředění", es: "La mascota cuida mi concentración", de: "Haustier bewacht meinen Fokus", fr: "L'animal veille sur ma concentration", tr: "Evcil hayvan odağımı korur", tw: "寵物守護專注", ko: "반려동물이 집중을 지켜줌").into(),
            Some(focus.enabled),
            Op::Personal(140),
        ),
        cycle(t!("Фокус с", "Focus from", ja: "集中の開始", pt: "Foco a partir de", zh: "专注开始", cs: "Soustředění od", es: "Concentración desde", de: "Fokus ab", fr: "Concentration dès", tr: "Odak başlangıcı", tw: "專注開始", ko: "집중 시작"), 141),
        cycle(t!("Фокус до", "Focus until", ja: "集中の終了", pt: "Foco até", zh: "专注结束", cs: "Soustředění do", es: "Concentración hasta", de: "Fokus bis", fr: "Concentration jusqu'à", tr: "Odak bitişi", tw: "專注結束", ko: "집중 종료"), 142),
        cycle(t!("Сессия сейчас", "Session now", ja: "今すぐセッション", pt: "Sessão agora", zh: "立即专注", cs: "Relace teď", es: "Sesión ahora", de: "Sitzung jetzt", fr: "Session maintenant", tr: "Şimdi oturum", tw: "立即專注", ko: "지금 세션"), 143),
        cycle(t!("Разрешённые программы", "Allowed programs", ja: "許可するプログラム", pt: "Programas permitidos", zh: "允许的程序", cs: "Povolené programy", es: "Programas permitidos", de: "Erlaubte Programme", fr: "Programmes autorisés", tr: "İzin verilen programlar", tw: "允許的程式", ko: "허용된 프로그램"), 145),
        Row::Switch(
            t!("Голос питомца", "Pet voice", ja: "ペットの声", pt: "Voz do animal", zh: "宠物声音", cs: "Hlas mazlíčka", es: "Voz de la mascota", de: "Stimme des Haustiers", fr: "Voix de l'animal", tr: "Evcil hayvan sesi", tw: "寵物聲音", ko: "반려동물 소리").into(),
            Some(focus.sound),
            Op::Personal(144),
        ),
    ]
}

// ---------------------------------------------------------------- rows

/// The rows this module owns, split by the page each belongs on:
/// (Taskbar & dock, Widgets, the Theme page's taskbar material). One read of
/// the config files builds all three, in the background stage. No config key
/// changed in the split: every switch and choice keeps its id, so choices
/// made before it read back exactly.
pub(super) fn pages() -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let cfg = cfg();
    let states = desk_states();
    let targets = layout_targets(&cfg, &states);
    let head = |s: &str| Row::Header(s.into());
    let switch = |id: u8| Row::Switch(switch_label(id).into(), Some(switch_on(&cfg, id)), Op::Personal(id));
    let cycle = |label: &str, id: u8| Row::Cycle(label.into(), value(id), Op::Personal(id));
    let mut taskbar = dock_rows(&cfg);
    taskbar.extend([
        cycle(t!("Левый верхний угол", "Top-left corner", ja: "左上の角", pt: "Canto superior esquerdo", zh: "左上角", cs: "Levý horní roh", es: "Esquina superior izquierda", de: "Ecke oben links", fr: "Coin supérieur gauche", tr: "Sol üst köşe", tw: "左上角", ko: "왼쪽 위 모서리"), 50),
        cycle(t!("Правый верхний угол", "Top-right corner", ja: "右上の角", pt: "Canto superior direito", zh: "右上角", cs: "Pravý horní roh", es: "Esquina superior derecha", de: "Ecke oben rechts", fr: "Coin supérieur droit", tr: "Sağ üst köşe", tw: "右上角", ko: "오른쪽 위 모서리"), 51),
        cycle(t!("Левый нижний угол", "Bottom-left corner", ja: "左下の角", pt: "Canto inferior esquerdo", zh: "左下角", cs: "Levý dolní roh", es: "Esquina inferior izquierda", de: "Ecke unten links", fr: "Coin inférieur gauche", tr: "Sol alt köşe", tw: "左下角", ko: "왼쪽 아래 모서리"), 52),
        cycle(t!("Правый нижний угол", "Bottom-right corner", ja: "右下の角", pt: "Canto inferior direito", zh: "右下角", cs: "Pravý dolní roh", es: "Esquina inferior derecha", de: "Ecke unten rechts", fr: "Coin inférieur droit", tr: "Sağ alt köşe", tw: "右下角", ko: "오른쪽 아래 모서리"), 53),
    ]);
    // Widgets: one list of every widget, then customising only the picked
    // one, the all-widgets rows, and Dynamic Island as one group. The
    // island's colour follows the theme unless a colour is picked for it
    // (its first choice), like a widget's accent.
    let mut widgets = vec![head(t!("Виджеты", "Widgets", ja: "ウィジェット", pt: "Widgets", zh: "小组件", cs: "Widgety", es: "Widgets", de: "Widgets", fr: "Widgets", tr: "Widget'lar", tw: "小工具", ko: "위젯"))];
    widgets.extend((20..=31).map(switch));
    widgets.extend((80..=87).map(switch));
    widgets.extend(pet_rows());
    widgets.extend([
        head(t!("Настроить виджет", "Customise a widget", ja: "ウィジェットをカスタマイズ", pt: "Personalizar um widget", zh: "自定义小组件", cs: "Přizpůsobit widget", es: "Personalizar un widget", de: "Widget anpassen", fr: "Personnaliser un widget", tr: "Widget'ı özelleştir", tw: "自訂小工具", ko: "위젯 사용자 지정")),
        cycle(t!("Виджет", "Widget", ja: "ウィジェット", pt: "Widget", zh: "小组件", cs: "Widget", es: "Widget", de: "Widget", fr: "Widget", tr: "Widget", tw: "小工具", ko: "위젯"), 88),
        cycle(t!("Цвет виджета", "Widget colour", ja: "ウィジェットの色", pt: "Cor do widget", zh: "小组件颜色", cs: "Barva widgetu", es: "Color del widget", de: "Widget-Farbe", fr: "Couleur du widget", tr: "Widget rengi", tw: "小工具顏色", ko: "위젯 색상"), 89),
        cycle(t!("Форма виджета", "Widget shape", ja: "ウィジェットの形", pt: "Forma do widget", zh: "小组件形状", cs: "Tvar widgetu", es: "Forma del widget", de: "Widget-Form", fr: "Forme du widget", tr: "Widget şekli", tw: "小工具形狀", ko: "위젯 모양"), 90),
        cycle(t!("Размер виджета", "Widget size", ja: "ウィジェットのサイズ", pt: "Tamanho do widget", zh: "小组件大小", cs: "Velikost widgetu", es: "Tamaño del widget", de: "Widget-Größe", fr: "Taille du widget", tr: "Widget boyutu", tw: "小工具大小", ko: "위젯 크기"), 91),
        cycle(t!("Непрозрачность виджета", "Widget opacity", ja: "ウィジェットの不透明度", pt: "Opacidade do widget", zh: "小组件不透明度", cs: "Neprůhlednost widgetu", es: "Opacidad del widget", de: "Widget-Deckkraft", fr: "Opacité du widget", tr: "Widget opaklığı", tw: "小工具不透明度", ko: "위젯 불투명도"), 92),
        cycle(t!("Положение виджета", "Widget position", ja: "ウィジェットの位置", pt: "Posição do widget", zh: "小组件位置", cs: "Poloha widgetu", es: "Posición del widget", de: "Widget-Position", fr: "Position du widget", tr: "Widget konumu", tw: "小工具位置", ko: "위젯 위치"), 93),
        Row::Switch(
            t!("Закрепить этот виджет", "Lock this widget", ja: "このウィジェットを固定", pt: "Bloquear este widget", zh: "锁定此小组件", cs: "Zamknout tento widget", es: "Bloquear este widget", de: "Dieses Widget sperren", fr: "Verrouiller ce widget", tr: "Bu widget'ı kilitle", tw: "鎖定此小工具", ko: "이 위젯 잠금").into(),
            Some(states[target_index(&cfg)].locked),
            Op::Personal(94),
        ),
        Row::Switch(
            t!("Клики сквозь этот виджет", "Clicks through this widget", ja: "このウィジェットをクリック透過", pt: "Cliques através deste widget", zh: "点击穿透此小组件", cs: "Kliknutí skrz tento widget", es: "Clics a través de este widget", de: "Klicks durch dieses Widget", fr: "Clics à travers ce widget", tr: "Bu widget'tan tıklamalar geçer", tw: "點擊穿透此小工具", ko: "이 위젯을 통과하는 클릭").into(),
            Some(states[target_index(&cfg)].click_through),
            Op::Personal(95),
        ),
    ]);
    // the picked widget's own extra rows, only while it is picked
    match DESK_NAMES[target_index(&cfg)] {
        "weather" => widgets.push(
        Row::Item(
            t!("Город для погоды…", "Weather city…", ja: "天気の都市…", pt: "Cidade do tempo…", zh: "天气城市…", cs: "Město pro počasí…", es: "Ciudad del tiempo…", de: "Stadt für Wetter…", fr: "Ville météo…", tr: "Hava durumu şehri…", tw: "天氣城市…", ko: "날씨 도시…").into(),
            cfg.weather_place.clone(),
            Cmd::WeatherPlace,
        )
        ),
        "photo" => widgets.push(
        Row::Item(
            t!("Папка фото…", "Photo folder…", ja: "写真フォルダー…", pt: "Pasta de fotos…", zh: "照片文件夹…", cs: "Složka fotek…", es: "Carpeta de fotos…", de: "Fotoordner…", fr: "Dossier photos…", tr: "Fotoğraf klasörü…", tw: "照片資料夾…", ko: "사진 폴더…").into(),
            widgets_path().map(|p| read_bounded(&p)).and_then(|text| text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "photos").map(|(_, v)| v.trim().to_string())).unwrap_or_default(),
            Cmd::PhotoFolder,
        )
        ),
        "countdown" => {
            widgets.push(
        Row::Item(
            t!("Дата обратного отсчёта…", "Countdown date…", ja: "カウントダウンの日付…", pt: "Data da contagem…", zh: "倒计时日期…", cs: "Datum odpočtu…", es: "Fecha de la cuenta atrás…", de: "Countdown-Datum…", fr: "Date du compte à rebours…", tr: "Geri sayım tarihi…", tw: "倒數日期…", ko: "카운트다운 날짜…").into(),
            cfg.countdown_date.clone(),
            Cmd::CountdownDate,
        )
            );
            widgets.push(
        Row::Item(
            t!("Название события…", "Event name…", ja: "イベント名…", pt: "Nome do evento…", zh: "事件名称…", cs: "Název události…", es: "Nombre del evento…", de: "Ereignisname…", fr: "Nom de l'événement…", tr: "Etkinlik adı…", tw: "事件名稱…", ko: "이벤트 이름…").into(),
            cfg.countdown_label.clone(),
            Cmd::CountdownLabel,
        )
            );
        }
        _ => {}
    }
    widgets.push(head(t!("Все виджеты", "All widgets", ja: "すべてのウィジェット", pt: "Todos os widgets", zh: "所有小组件", cs: "Všechny widgety", es: "Todos los widgets", de: "Alle Widgets", fr: "Tous les widgets", tr: "Tüm widget'lar", tw: "所有小工具", ko: "모든 위젯")));
    widgets.extend([
        cycle(t!("Непрозрачность всех виджетов", "Opacity for all widgets", ja: "すべてのウィジェットの不透明度", pt: "Opacidade de todos os widgets", zh: "所有小组件的不透明度", cs: "Neprůhlednost všech widgetů", es: "Opacidad de todos los widgets", de: "Deckkraft aller Widgets", fr: "Opacité de tous les widgets", tr: "Tüm widget'ların opaklığı", tw: "所有小工具的不透明度", ko: "모든 위젯의 불투명도"), 45),
        Row::Cycle(t!("Расположение всех виджетов", "Placement of all widgets", ja: "ウィジェットの配置", pt: "Posição dos widgets", zh: "小组件位置", cs: "Umístění widgetů", es: "Posición de los widgets", de: "Widget-Platzierung", fr: "Placement des widgets", tr: "Widget yerleşimi", tw: "小工具位置", ko: "위젯 배치").into(), String::new(), Op::Personal(46)),
        Row::Switch(
            t!("Закрепить все за значками", "Lock all behind the icons", ja: "アイコンの後ろに固定", pt: "Bloquear atrás dos ícones", zh: "锁定在图标后面", cs: "Zamknout za ikonami", es: "Bloquear tras los iconos", de: "Hinter den Symbolen sperren", fr: "Verrouiller derrière les icônes", tr: "Simgelerin arkasına kilitle", tw: "鎖定在圖示後面", ko: "아이콘 뒤에 잠금").into(),
            Some(targets.iter().all(|&i| states[i].locked)),
            Op::Personal(60),
        ),
        Row::Switch(
            t!("Клики сквозь все виджеты", "Click through all widgets", ja: "すべてのウィジェットをクリック透過", pt: "Cliques atravessam", zh: "点击穿透", cs: "Kliknutí procházejí", es: "Los clics atraviesan", de: "Klicks durchlassen", fr: "Les clics traversent", tr: "Tıklamalar geçer", tw: "點擊穿透", ko: "클릭 통과").into(),
            Some(targets.iter().all(|&i| states[i].click_through)),
            Op::Personal(61),
        ),
    ]);
    widgets.push(head("Dynamic Island"));
    widgets.extend([
        Row::Switch(
            t!("Dynamic Island", "Dynamic Island", ja: "Dynamic Island", pt: "Dynamic Island", zh: "Dynamic Island", cs: "Dynamic Island", es: "Dynamic Island", de: "Dynamic Island", fr: "Dynamic Island", tr: "Dynamic Island", tw: "Dynamic Island", ko: "Dynamic Island").into(),
            Some(island_on()),
            Op::Personal(72),
        ),
        cycle(t!("Положение острова", "Island position", ja: "アイランドの位置", pt: "Posição da ilha", zh: "灵动岛位置", cs: "Poloha ostrova", es: "Posición de la isla", de: "Position der Insel", fr: "Position de l'île", tr: "Ada konumu", tw: "靈動島位置", ko: "아일랜드 위치"), 100),
        cycle(t!("Форма острова", "Island shape", ja: "アイランドの形", pt: "Forma da ilha", zh: "灵动岛形状", cs: "Tvar ostrova", es: "Forma de la isla", de: "Form der Insel", fr: "Forme de l'île", tr: "Ada şekli", tw: "靈動島形狀", ko: "아일랜드 모양"), 74),
        cycle(t!("Размер острова", "Island size", ja: "アイランドのサイズ", pt: "Tamanho da ilha", zh: "灵动岛大小", cs: "Velikost ostrova", es: "Tamaño de la isla", de: "Größe der Insel", fr: "Taille de l'île", tr: "Ada boyutu", tw: "靈動島大小", ko: "아일랜드 크기"), 101),
        cycle(t!("Материал острова", "Island material", ja: "アイランドの素材", pt: "Material da ilha", zh: "灵动岛材质", cs: "Materiál ostrova", es: "Material de la isla", de: "Material der Insel", fr: "Matériau de l'île", tr: "Ada malzemesi", tw: "靈動島材質", ko: "아일랜드 재질"), 102),
        cycle(t!("Цвет острова", "Island colour", ja: "アイランドの色", pt: "Cor da ilha", zh: "灵动岛颜色", cs: "Barva ostrova", es: "Color de la isla", de: "Farbe der Insel", fr: "Couleur de l'île", tr: "Ada rengi", tw: "靈動島顏色", ko: "아일랜드 색상"), 103),
        cycle(t!("Анимация острова", "Island animation", ja: "アイランドのアニメーション", pt: "Animação da ilha", zh: "灵动岛动画", cs: "Animace ostrova", es: "Animación de la isla", de: "Animation der Insel", fr: "Animation de l'île", tr: "Ada animasyonu", tw: "靈動島動畫", ko: "아일랜드 애니메이션"), 104),
        Row::Switch(
            t!("Лицо на острове", "A face on the island", ja: "アイランドの顔", pt: "Um rosto na ilha", zh: "灵动岛上的表情", cs: "Obličej na ostrově", es: "Una cara en la isla", de: "Ein Gesicht auf der Insel", fr: "Un visage sur l'île", tr: "Adada bir yüz", tw: "靈動島上的表情", ko: "아일랜드의 얼굴").into(),
            Some(cfg.island_expression),
            Op::Personal(105),
        ),
        Row::Switch(
            t!("Показывать передачи файлов", "Show file transfers", ja: "ファイル転送を表示", pt: "Mostrar transferências de arquivos", zh: "显示文件传输", cs: "Zobrazovat přenosy souborů", es: "Mostrar transferencias de archivos", de: "Dateiübertragungen zeigen", fr: "Afficher les transferts de fichiers", tr: "Dosya aktarımlarını göster", tw: "顯示檔案傳輸", ko: "파일 전송 표시").into(),
            Some(cfg.island_show_transfer),
            Op::Personal(106),
        ),
        Row::Switch(
            t!("Показывать музыку", "Show music", ja: "音楽を表示", pt: "Mostrar música", zh: "显示音乐", cs: "Zobrazovat hudbu", es: "Mostrar música", de: "Musik zeigen", fr: "Afficher la musique", tr: "Müziği göster", tw: "顯示音樂", ko: "음악 표시").into(),
            Some(cfg.island_show_music),
            Op::Personal(107),
        ),
        Row::Switch(
            t!("Показывать таймеры", "Show timers", ja: "タイマーを表示", pt: "Mostrar temporizadores", zh: "显示计时器", cs: "Zobrazovat časovače", es: "Mostrar temporizadores", de: "Timer zeigen", fr: "Afficher les minuteurs", tr: "Zamanlayıcıları göster", tw: "顯示計時器", ko: "타이머 표시").into(),
            Some(cfg.island_show_timer),
            Op::Personal(108),
        ),
        Row::Switch(
            t!("Показывать уведомления", "Show notifications", ja: "通知を表示", pt: "Mostrar notificações", zh: "显示通知", cs: "Zobrazovat oznámení", es: "Mostrar notificaciones", de: "Benachrichtigungen zeigen", fr: "Afficher les notifications", tr: "Bildirimleri göster", tw: "顯示通知", ko: "알림 표시").into(),
            Some(cfg.island_show_notes),
            Op::Personal(109),
        ),
        Row::Switch(
            t!("Показывать системные события", "Show system events", ja: "システム イベントを表示", pt: "Mostrar eventos do sistema", zh: "显示系统事件", cs: "Zobrazovat systémové události", es: "Mostrar eventos del sistema", de: "Systemereignisse zeigen", fr: "Afficher les événements système", tr: "Sistem olaylarını göster", tw: "顯示系統事件", ko: "시스템 이벤트 표시").into(),
            Some(cfg.island_show_system),
            Op::Personal(110),
        ),
        cycle(t!("Какая активность важнее", "Which activity wins", ja: "どのアクティビティを優先するか", pt: "Qual atividade vence", zh: "哪个活动优先", cs: "Která aktivita vyhraje", es: "Qué actividad gana", de: "Welche Aktivität gewinnt", fr: "Quelle activité gagne", tr: "Hangi etkinlik kazanır", tw: "哪個活動優先", ko: "어떤 활동이 우선인지"), 111),
        cycle(t!("В полноэкранном режиме", "In full screen", ja: "全画面表示では", pt: "Em tela cheia", zh: "全屏时", cs: "Na celé obrazovce", es: "En pantalla completa", de: "Im Vollbild", fr: "En plein écran", tr: "Tam ekranda", tw: "全螢幕時", ko: "전체 화면에서"), 112),
        cycle(t!("С развёрнутым окном", "With a maximised window", ja: "最大化したウィンドウでは", pt: "Com uma janela maximizada", zh: "窗口最大化时", cs: "S maximalizovaným oknem", es: "Con una ventana maximizada", de: "Mit maximiertem Fenster", fr: "Avec une fenêtre agrandie", tr: "Ekranı kaplayan pencerede", tw: "視窗最大化時", ko: "최대화된 창에서"), 113),
        cycle(t!("Клик по острову", "Clicking the island", ja: "アイランドのクリック", pt: "Clique na ilha", zh: "点击灵动岛", cs: "Kliknutí na ostrov", es: "Clic en la isla", de: "Klick auf die Insel", fr: "Clic sur l'île", tr: "Adaya tıklama", tw: "點擊靈動島", ko: "아일랜드 클릭"), 114),
        cycle(t!("Остров в покое", "Island at rest", ja: "静止時のアイランド", pt: "Ilha em repouso", zh: "静止时的灵动岛", cs: "Ostrov v klidu", es: "Isla en reposo", de: "Insel in Ruhe", fr: "Île au repos", tr: "Ada dinlenirken", tw: "靜止時的靈動島", ko: "쉴 때 아일랜드"), 75),
        Row::Switch(
            t!("Показывать изменения на миг", "Show changes briefly", ja: "変化を少しの間表示", pt: "Mostrar mudanças por um momento", zh: "短暂显示变化", cs: "Zobrazovat změny na chvíli", es: "Mostrar cambios un momento", de: "Änderungen kurz zeigen", fr: "Afficher les changements un instant", tr: "Değişiklikleri kısa süre göster", tw: "短暫顯示變化", ko: "변화를 잠시 표시").into(),
            Some(island_value(3) == 0),
            Op::Personal(73),
        ),
    ]);
    let material = vec![
        head(t!("Материал панели задач", "Taskbar material", ja: "タスクバーの素材", pt: "Material da barra de tarefas", zh: "任务栏材质", cs: "Materiál hlavního panelu", es: "Material de la barra de tareas", de: "Taskleisten-Material", fr: "Matériau de la barre des tâches", tr: "Görev çubuğu malzemesi", tw: "工作列材質", ko: "작업 표시줄 재질")),
        cycle(t!("На рабочем столе", "On the desktop", ja: "デスクトップでは", pt: "Na área de trabalho", zh: "在桌面时", cs: "Na ploše", es: "En el escritorio", de: "Auf dem Desktop", fr: "Sur le bureau", tr: "Masaüstünde", tw: "在桌面時", ko: "바탕 화면에서"), 40),
        cycle(t!("С открытым окном", "With a window open", ja: "ウィンドウが開いている時", pt: "Com uma janela aberta", zh: "有窗口打开时", cs: "S otevřeným oknem", es: "Con una ventana abierta", de: "Mit offenem Fenster", fr: "Avec une fenêtre ouverte", tr: "Pencere açıkken", tw: "有視窗開啟時", ko: "창이 열려 있을 때"), 41),
        cycle(t!("С открытым Пуском", "With Start open", ja: "スタートが開いている時", pt: "Com o Iniciar aberto", zh: "开始菜单打开时", cs: "S otevřeným Startem", es: "Con Inicio abierto", de: "Mit offenem Start", fr: "Avec Démarrer ouvert", tr: "Başlat açıkken", tw: "開始功能表開啟時", ko: "시작이 열려 있을 때"), 42),
        cycle(t!("Непрозрачность эффекта", "Effect opacity", ja: "効果の不透明度", pt: "Opacidade do efeito", zh: "效果不透明度", cs: "Neprůhlednost efektu", es: "Opacidad del efecto", de: "Effekt-Deckkraft", fr: "Opacité de l'effet", tr: "Efekt opaklığı", tw: "效果不透明度", ko: "효과 불투명도"), 43),
        cycle(t!("Сила оттенка", "Tint strength", ja: "色の強さ", pt: "Intensidade da cor", zh: "着色强度", cs: "Síla tónu", es: "Intensidad del tinte", de: "Tönungsstärke", fr: "Force de la teinte", tr: "Renk gücü", tw: "著色強度", ko: "틴트 강도"), 44),
    ];
    (taskbar, widgets, material)
}


// ---------------------------------------------------------------- templates

/// One whole look, applied in one click from the Template Style gallery:
/// the colour theme, the bar style and edge, the dock, the Dynamic Island,
/// the package widgets and the taskbar material together. Every field is a
/// value in a file the topbar already reads; a template is only shown as
/// active when every field it controls still matches exactly, anything
/// else is the honest mixed state.
struct Tpl {
    name: String,
    theme: Option<String>,
    style: Style,
    side: Side,
    bar_size: u8,
    icon_size: u8,
    align_left: bool,
    start_left: bool,
    autohide: st::AutoHide,
    floating: bool,
    radius: u8,
    opacity: u8,
    icon_variant: u8,
    island: [u32; 4],
    indicator: u32,
    /// The personal.txt keys this template controls, with their values.
    pairs: Vec<(String, String)>,
    /// Which desk cards are on: the five package cards, or all twenty for
    /// a template the user saved from their own desktop.
    desk_on: [bool; 20],
    full_desk: bool,
    /// The user's own colours: all unset for a built-in template.
    colors: [u32; 7],
    /// The pet glass themes' mascot: applying one brings that species to
    /// the dock, the desktop and its home corner. Other templates leave
    /// the pet exactly as the user keeps it.
    pet: Option<winrust_common::pet::Species>,
}

/// The personal.txt keys a template controls, with the plain-desktop
/// values. A template that wants something else overrides its keys, so
/// applying one never leaves half of the previous template behind.
fn tpl_pairs() -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = [
        "macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar", "macos-frosted-glass",
        "macos-mission-control", "macos-launchpad", "macos-spotlight", "macos-stage-manager",
        "macos-genie", "macos-rounded-icons", "hot-corners",
        "widget-clock", "widget-calendar", "widget-weather", "widget-system", "widget-music",
        "island-expression",
    ].iter().map(|k| (k.to_string(), "0".to_string())).collect();
    for (k, v) in [
        ("hot-corner-top-left", "desktop"), ("hot-corner-top-right", "settings"),
        ("hot-corner-bottom-left", "start"), ("hot-corner-bottom-right", "desktop"),
        ("bar-effect-desktop", "off"), ("bar-effect-window", "off"), ("bar-effect-start", "off"),
        ("bar-effect-opacity", "55"), ("bar-tint", "35"),
        ("dock-max-scale", "160"), ("dock-radius", "90"),
        ("island-position", "0"), ("island-size-pct", "100"), ("island-material", "0"),
        ("island-color", "0"), ("island-animation", "0"),
        ("island-show-transfer", "1"), ("island-show-music", "1"), ("island-show-timer", "1"),
        ("island-show-notes", "1"), ("island-show-system", "1"),
        ("island-priority", "0"), ("island-fullscreen", "0"), ("island-maximized", "0"), ("island-click", "0"),
    ] {
        pairs.push((k.to_string(), v.to_string()));
    }
    pairs
}

fn tpl_set(tpl: &mut Tpl, key: &str, value: &str) {
    if let Some(pair) = tpl.pairs.iter_mut().find(|(k, _)| k == key) {
        pair.1 = value.to_string();
    } else {
        tpl.pairs.push((key.to_string(), value.to_string()));
    }
}

fn tpl_on(tpl: &mut Tpl, keys: &[&str]) {
    for key in keys {
        tpl_set(tpl, key, "1");
    }
}

/// The plain desktop every template starts from before its own choices.
fn tpl_base(name: String) -> Tpl {
    Tpl {
        name,
        theme: None,
        style: Style::Normal,
        side: Side::Bottom,
        bar_size: 1,
        icon_size: 60,
        align_left: false,
        start_left: false,
        autohide: st::AutoHide::Off,
        floating: false,
        radius: 8,
        opacity: 100,
        icon_variant: 2,
        island: [0, 0, 0, 0],
        indicator: 0,
        pairs: tpl_pairs(),
        desk_on: [false; 20],
        full_desk: false,
        colors: [u32::MAX; 7],
        pet: None,
    }
}

fn tpl_widgets(tpl: &mut Tpl, names: &[&str]) {
    for name in names {
        tpl_set(tpl, &format!("widget-{name}"), "1");
        if let Some(i) = DESK_NAMES.iter().position(|n| n == name) {
            tpl.desk_on[i] = true;
        }
    }
}

/// The ten built-in templates. A template with a colour theme carries
/// that theme's own style, radius, opacity and icons, so what the gallery
/// shows is exactly what applying it leaves behind.
fn builtin_templates() -> Vec<Tpl> {
    let mut out = Vec::new();
    // Windows: the plain taskbar, centred, nothing floating
    out.push(tpl_base("Windows".into()));
    // macOS: the whole package, dock and menu bar and island together
    let mut t = tpl_base("macOS".into());
    t.style = Style::Mac;
    t.radius = 16;
    t.opacity = 85;
    t.icon_variant = 1;
    t.icon_size = 70;
    t.indicator = 1;
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &[
        "macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar", "macos-frosted-glass",
        "macos-mission-control", "macos-launchpad", "macos-spotlight", "macos-stage-manager",
        "macos-genie", "macos-rounded-icons", "hot-corners", "island-expression",
    ]);
    tpl_set(&mut t, "hot-corner-top-left", "mission-control");
    tpl_set(&mut t, "hot-corner-top-right", "spotlight");
    tpl_set(&mut t, "hot-corner-bottom-left", "launchpad");
    tpl_set(&mut t, "bar-effect-desktop", "acrylic");
    tpl_set(&mut t, "bar-effect-window", "blur");
    tpl_set(&mut t, "bar-effect-start", "acrylic");
    tpl_set(&mut t, "island-material", "1");
    tpl_widgets(&mut t, &["clock", "calendar", "weather", "system", "music"]);
    out.push(t);
    // Terminal: square, amber on black, no island, no widgets
    let mut t = tpl_base(t!("Терминал", "Terminal", ja: "ターミナル", pt: "Terminal", zh: "终端", cs: "Terminál", es: "Terminal", de: "Terminal", fr: "Terminal", tr: "Terminal", tw: "終端機", ko: "터미널").into());
    t.theme = Some("builtin:amber-terminal".into());
    t.style = Style::Terminal;
    t.radius = 0;
    t.align_left = true;
    t.start_left = true;
    t.indicator = 2;
    out.push(t);
    // Kopi: warm and calm, the island and the everyday widgets
    let mut t = tpl_base(t!("Кофе", "Coffee", ja: "コーヒー", pt: "Café", zh: "咖啡", cs: "Káva", es: "Café", de: "Kaffee", fr: "Café", tr: "Kahve", tw: "咖啡", ko: "커피").into());
    t.theme = Some("builtin:kopi-susu".into());
    t.radius = 12;
    t.opacity = 95;
    t.icon_variant = 0;
    t.indicator = 1;
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &["island-expression"]);
    tpl_set(&mut t, "island-material", "2");
    tpl_set(&mut t, "island-color", "4");
    tpl_set(&mut t, "bar-effect-desktop", "tinted");
    tpl_set(&mut t, "bar-effect-window", "tinted");
    tpl_set(&mut t, "bar-effect-start", "tinted");
    tpl_set(&mut t, "bar-tint", "55");
    tpl_widgets(&mut t, &["clock", "calendar", "weather"]);
    out.push(t);
    // Focus: the bar steps aside, the island stays quiet, no widgets
    let mut t = tpl_base(t!("Фокус", "Focus", ja: "集中", pt: "Foco", zh: "专注", cs: "Soustředění", es: "Concentración", de: "Fokus", fr: "Concentration", tr: "Odak", tw: "專注", ko: "집중").into());
    t.theme = Some("builtin:grafit-biru".into());
    t.opacity = 94;
    t.icon_variant = 0;
    t.autohide = st::AutoHide::Smart;
    t.indicator = 1;
    t.island = [1, 0, 1, 1];
    tpl_set(&mut t, "bar-effect-desktop", "blur");
    tpl_set(&mut t, "bar-effect-window", "blur");
    tpl_set(&mut t, "bar-effect-start", "blur");
    tpl_set(&mut t, "island-show-notes", "0");
    tpl_set(&mut t, "island-fullscreen", "0");
    out.push(t);
    // Game: a floating dock that hides, system and music at hand
    let mut t = tpl_base(t!("Игра", "Game", ja: "ゲーム", pt: "Jogo", zh: "游戏", cs: "Hra", es: "Juego", de: "Spiel", fr: "Jeu", tr: "Oyun", tw: "遊戲", ko: "게임").into());
    t.theme = Some("builtin:cyberpunk-neon".into());
    t.style = Style::Dock;
    t.radius = 6;
    t.opacity = 88;
    t.icon_variant = 1;
    t.autohide = st::AutoHide::Always;
    t.island = [1, 0, 0, 0];
    tpl_on(&mut t, &["macos-dock-magnification", "island-expression"]);
    tpl_set(&mut t, "dock-max-scale", "140");
    tpl_set(&mut t, "bar-effect-desktop", "acrylic");
    tpl_set(&mut t, "bar-effect-window", "acrylic");
    tpl_set(&mut t, "bar-effect-start", "acrylic");
    tpl_set(&mut t, "island-color", "2");
    tpl_widgets(&mut t, &["system", "music"]);
    out.push(t);
    // Glass: light frosted surfaces, menu bar and island in glass
    let mut t = tpl_base(t!("Стекло", "Glass", ja: "ガラス", pt: "Vidro", zh: "玻璃", cs: "Sklo", es: "Cristal", de: "Glas", fr: "Verre", tr: "Cam", tw: "玻璃", ko: "유리").into());
    t.theme = Some("builtin:glass-terang".into());
    t.style = Style::Mac;
    t.radius = 16;
    t.opacity = 80;
    t.icon_variant = 1;
    t.icon_size = 70;
    t.indicator = 1;
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &["macos-dock-magnification", "macos-menu-bar", "macos-frosted-glass", "macos-rounded-icons", "island-expression"]);
    tpl_set(&mut t, "bar-effect-desktop", "acrylic");
    tpl_set(&mut t, "bar-effect-window", "acrylic");
    tpl_set(&mut t, "bar-effect-start", "acrylic");
    tpl_set(&mut t, "bar-effect-opacity", "45");
    tpl_set(&mut t, "island-material", "1");
    tpl_widgets(&mut t, &["clock", "calendar", "weather", "system", "music"]);
    out.push(t);
    // Minimal: small, quiet, almost nothing on screen
    let mut t = tpl_base(t!("Минимализм", "Minimal", ja: "ミニマル", pt: "Mínimo", zh: "极简", cs: "Minimalistický", es: "Mínimo", de: "Minimal", fr: "Minimal", tr: "Sade", tw: "極簡", ko: "미니멀").into());
    t.bar_size = 0;
    t.icon_size = 50;
    t.autohide = st::AutoHide::Smart;
    t.radius = 20;
    t.opacity = 70;
    t.icon_variant = 0;
    t.indicator = 3;
    tpl_set(&mut t, "bar-effect-desktop", "transparent");
    tpl_set(&mut t, "bar-effect-window", "transparent");
    tpl_set(&mut t, "bar-effect-start", "transparent");
    tpl_set(&mut t, "bar-effect-opacity", "15");
    out.push(t);
    // Kucing Glass / Anjing Glass: the pet is the mascot of the theme —
    // its colours, its preview card and the living pet on dock + desktop
    for (theme, name) in [
        (st::PET_GLASS_THEMES[0], t!("Стеклянная кошка", "Kucing Glass", ja: "Kucing Glass", pt: "Kucing Glass", zh: "Kucing Glass", cs: "Kucing Glass", es: "Kucing Glass", de: "Kucing Glass", fr: "Kucing Glass", tr: "Kucing Glass", tw: "Kucing Glass", ko: "Kucing Glass")),
        (st::PET_GLASS_THEMES[1], t!("Стеклянная собака", "Anjing Glass", ja: "Anjing Glass", pt: "Anjing Glass", zh: "Anjing Glass", cs: "Anjing Glass", es: "Anjing Glass", de: "Anjing Glass", fr: "Anjing Glass", tr: "Anjing Glass", tw: "Anjing Glass", ko: "Anjing Glass")),
    ] {
        let mut t = tpl_base(name.into());
        t.style = Style::Mac;
        t.radius = theme.radius;
        t.opacity = theme.opacity;
        t.icon_variant = 1;
        t.icon_size = 70;
        t.indicator = 1;
        t.island = [1, 0, 2, 0];
        t.colors = theme.colors();
        t.pet = Some(theme.species);
        tpl_on(&mut t, &["macos-dock-magnification", "macos-menu-bar", "macos-frosted-glass", "macos-rounded-icons", "island-expression"]);
        tpl_set(&mut t, "bar-effect-desktop", "acrylic");
        tpl_set(&mut t, "bar-effect-window", "acrylic");
        tpl_set(&mut t, "bar-effect-start", "acrylic");
        tpl_set(&mut t, "bar-effect-opacity", "45");
        tpl_set(&mut t, "island-material", "1");
        tpl_widgets(&mut t, &["clock", "calendar", "weather", "system", "music"]);
        out.push(t);
    }
    out
}

/// The user's own templates: one small text file each in
/// %APPDATA%\WinRust\templates, the same key=value shape as everything
/// else here, read tolerantly and bounded.
fn templates_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\templates"))
}

fn saved_templates() -> Vec<Tpl> {
    let Some(dir) = templates_dir() else { return Vec::new() };
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().take(256).flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")))
        .collect();
    files.sort();
    files.into_iter().take(32).filter_map(|p| {
        if std::fs::metadata(&p).map_or(true, |m| !m.is_file() || m.len() > 64 * 1024) {
            return None;
        }
        let stem = p.file_stem()?.to_string_lossy().into_owned();
        Some(tpl_parse(&read_bounded(&p), &stem))
    }).collect()
}

fn tpl_parse(text: &str, stem: &str) -> Tpl {
    let mut tpl = tpl_base(stem.to_string());
    tpl.full_desk = true;
    // a saved template also controls every widget switch, not just the five
    for (i, name) in DESK_NAMES.iter().enumerate() {
        let key = format!("widget-{name}");
        if !tpl.pairs.iter().any(|(k, _)| *k == key) {
            tpl.pairs.push((key, "0".into()));
        }
        let _ = i;
    }
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "tpl-name" => tpl.name = v.chars().take(48).collect(),
            "tpl-theme" => tpl.theme = (!v.is_empty()).then(|| v.to_string()),
            "tpl-style" => tpl.style = Style::parse(v),
            "tpl-side" => tpl.side = Side::parse(v),
            "tpl-bar-size" => tpl.bar_size = v.parse().unwrap_or(1).min(2),
            "tpl-icon-size" => tpl.icon_size = v.parse().unwrap_or(60),
            "tpl-align-left" => tpl.align_left = v == "1",
            "tpl-start-left" => tpl.start_left = v == "1",
            "tpl-autohide" => tpl.autohide = match v { "1" => st::AutoHide::Always, "2" => st::AutoHide::Smart, _ => st::AutoHide::Off },
            "tpl-floating" => tpl.floating = v == "1",
            "tpl-radius" => tpl.radius = v.parse().unwrap_or(8).min(24),
            "tpl-opacity" => tpl.opacity = v.parse().unwrap_or(100).clamp(30, 100),
            "tpl-icons" => tpl.icon_variant = v.parse().unwrap_or(2).min(2),
            "tpl-indicator" => tpl.indicator = v.parse().unwrap_or(0).min(3),
            "tpl-island" => {
                for (i, part) in v.split(',').take(4).enumerate() {
                    tpl.island[i] = part.trim().parse().unwrap_or(0);
                }
            }
            "tpl-desk" => {
                for name in v.split(',') {
                    if let Some(i) = DESK_NAMES.iter().position(|n| *n == name.trim()) {
                        tpl.desk_on[i] = true;
                    }
                }
            }
            "tpl-colors" => {
                for (i, part) in v.split(',').take(7).enumerate() {
                    if let Ok(n) = u32::from_str_radix(part.trim(), 16) {
                        tpl.colors[i] = n;
                    }
                }
            }
            _ => tpl_set(&mut tpl, k, v),
        }
    }
    if tpl.name.is_empty() {
        tpl.name = stem.to_string();
    }
    tpl
}

fn tpl_text(tpl: &Tpl) -> String {
    let mut s = String::from("# WinRust template - key=value, unknown keys are ignored\n");
    let mut put = |k: &str, v: String| s.push_str(&format!("{k}={v}\n"));
    put("tpl-name", tpl.name.clone());
    put("tpl-theme", tpl.theme.clone().unwrap_or_default());
    put("tpl-style", tpl.style.name().into());
    put("tpl-side", tpl.side.name().into());
    put("tpl-bar-size", tpl.bar_size.to_string());
    put("tpl-icon-size", tpl.icon_size.to_string());
    put("tpl-align-left", (tpl.align_left as u8).to_string());
    put("tpl-start-left", (tpl.start_left as u8).to_string());
    put("tpl-autohide", (tpl.autohide as u8).to_string());
    put("tpl-floating", (tpl.floating as u8).to_string());
    put("tpl-radius", tpl.radius.to_string());
    put("tpl-opacity", tpl.opacity.to_string());
    put("tpl-icons", tpl.icon_variant.to_string());
    put("tpl-indicator", tpl.indicator.to_string());
    put("tpl-island", tpl.island.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    put("tpl-desk", DESK_NAMES.iter().zip(tpl.desk_on).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<Vec<_>>().join(","));
    put("tpl-colors", tpl.colors.iter().map(|c| format!("{c:08X}")).collect::<Vec<_>>().join(","));
    for (k, v) in &tpl.pairs {
        put(k, v.clone());
    }
    s
}

fn all_templates() -> Vec<Tpl> {
    let mut out = builtin_templates();
    out.extend(saved_templates());
    out
}

/// The current value of a controlled personal.txt key, as the text a
/// template stores for it. None for a key no template controls.
fn pair_value(cfg: &PersonalConfig, key: &str) -> Option<String> {
    let flag = |on: bool| if on { "1".to_string() } else { "0".to_string() };
    Some(match key {
        "macos-dock-magnification" => flag(cfg.macos_dock_magnification),
        "macos-dock-stacks" => flag(cfg.macos_dock_stacks),
        "macos-menu-bar" => flag(cfg.macos_menu_bar),
        "macos-frosted-glass" => flag(cfg.macos_frosted_glass),
        "macos-mission-control" => flag(cfg.macos_mission_control),
        "macos-launchpad" => flag(cfg.macos_launchpad),
        "macos-spotlight" => flag(cfg.macos_spotlight),
        "macos-stage-manager" => flag(cfg.macos_stage_manager),
        "macos-genie" => flag(cfg.macos_genie),
        "macos-rounded-icons" => flag(cfg.macos_rounded_icons),
        "hot-corners" => flag(cfg.hot_corners),
        "hot-corner-top-left" => cfg.hot_corner_top_left.as_str().to_string(),
        "hot-corner-top-right" => cfg.hot_corner_top_right.as_str().to_string(),
        "hot-corner-bottom-left" => cfg.hot_corner_bottom_left.as_str().to_string(),
        "hot-corner-bottom-right" => cfg.hot_corner_bottom_right.as_str().to_string(),
        "bar-effect-desktop" => cfg.bar_effect_desktop.as_str().to_string(),
        "bar-effect-window" => cfg.bar_effect_window.as_str().to_string(),
        "bar-effect-start" => cfg.bar_effect_start.as_str().to_string(),
        "bar-effect-opacity" => cfg.bar_effect_opacity_pct.to_string(),
        "bar-tint" => cfg.bar_tint_pct.to_string(),
        "dock-max-scale" => cfg.dock_max_scale_pct.to_string(),
        "dock-radius" => cfg.dock_radius_px.to_string(),
        "island-position" => cfg.island_position.to_string(),
        "island-size-pct" => cfg.island_size_pct.to_string(),
        "island-material" => cfg.island_material.to_string(),
        "island-color" => cfg.island_color.to_string(),
        "island-animation" => cfg.island_animation.to_string(),
        "island-expression" => flag(cfg.island_expression),
        "island-show-transfer" => flag(cfg.island_show_transfer),
        "island-show-music" => flag(cfg.island_show_music),
        "island-show-timer" => flag(cfg.island_show_timer),
        "island-show-notes" => flag(cfg.island_show_notes),
        "island-show-system" => flag(cfg.island_show_system),
        "island-priority" => cfg.island_priority.to_string(),
        "island-fullscreen" => cfg.island_fullscreen.to_string(),
        "island-maximized" => cfg.island_maximized.to_string(),
        "island-click" => cfg.island_click.to_string(),
        _ => {
            let name = key.strip_prefix("widget-")?;
            let i = DESK_NAMES.iter().position(|n| *n == name)?;
            flag(switch_on(cfg, DESK_SWITCH_IDS[i]))
        }
    })
}

/// The running-app indicator choice, from the file the topbar reads
/// (%APPDATA%\topbar-indicator-style.txt, 0 pill, 1 dot, 2 line, 3 none).
fn indicator_value() -> u32 {
    std::env::var_os("APPDATA")
        .map(|a| read_bounded(&std::path::PathBuf::from(a).join("topbar-indicator-style.txt")))
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

/// Writes the indicator choice (0 deletes the file, the topbar's way) and
/// the macOS dock's dots with it, then reads both back.
fn write_indicator(v: u32) -> bool {
    use std::io::Write;
    let Some(appdata) = std::env::var_os("APPDATA") else { return false };
    let path = std::path::PathBuf::from(appdata).join("topbar-indicator-style.txt");
    let done = if v == 0 {
        match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    } else {
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path)
            .and_then(|mut f| f.write_all(v.to_string().as_bytes()).and_then(|()| f.sync_all()))
            .is_ok()
    };
    if !done || indicator_value() != v {
        return false;
    }
    // the macOS dock draws its own dots from glass.txt; keep the two in step
    let mut glass = st::glass_cfg();
    if glass.dots != (v != 3) {
        glass.dots = v != 3;
        if let Some(file) = st::glass_file() {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let text = st::glass_text(&glass);
            let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&file)
                .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
                .is_ok();
            if !written || st::parse_glass(&read_bounded(&file)).dots != glass.dots {
                return st::style() != Style::Mac; // only the macOS dock needs the dots file
            }
        }
    }
    true
}

/// Whether the desktop is exactly this template right now, field by field.
fn tpl_active(tpl: &Tpl, cfg: &PersonalConfig, desk: &[DeskState; 20]) -> bool {
    let desk_ok = if tpl.full_desk {
        (0..20).all(|i| desk[i].on == tpl.desk_on[i])
    } else {
        ["clock", "calendar", "weather", "system", "music"].iter().all(|name| {
            DESK_NAMES.iter().position(|n| n == name).is_some_and(|i| desk[i].on == tpl.desk_on[i])
        })
    };
    st::style() == tpl.style
        && st::side() == tpl.side
        && st::bar_size() == tpl.bar_size
        && st::icon_size() == tpl.icon_size
        && st::align_left() == tpl.align_left
        && st::start_left() == tpl.start_left
        && st::autohide_mode() == tpl.autohide
        && st::floating() == tpl.floating
        && winrust_common::theme_file::active_id() == tpl.theme
        && st::corner_radius() == tpl.radius
        && st::bar_opacity() == tpl.opacity
        && winrust_common::icons::variant() == tpl.icon_variant
        && [island_value(0), island_value(1), island_rest(), island_value(3)] == tpl.island
        && indicator_value() == tpl.indicator
        && st::custom_colors().unwrap_or([u32::MAX; 7]) == tpl.colors
        && tpl.pairs.iter().all(|(k, v)| pair_value(cfg, k).as_deref() == Some(v.as_str()))
        && tpl.pet.is_none_or(|species| {
            let pet = pet_cfg();
            pet.enabled && pet.dock && pet.roam && pet.home && pet.species == species
        })
        && desk_ok
}

/// Everything a template or dock preset may move, captured for rollback.
struct LookBefore {
    style: Style,
    side: Side,
    bar_size: u8,
    icon_size: u8,
    align_left: bool,
    start_left: bool,
    autohide: st::AutoHide,
    floating: bool,
    radius: u8,
    opacity: u8,
    icon_variant: u8,
    theme: Option<String>,
    colors: [u32; 7],
    personal: String,
    island: [u32; 4],
    indicator: u32,
    desk: [DeskState; 20],
}

fn look_before() -> LookBefore {
    LookBefore {
        style: st::style(),
        side: st::side(),
        bar_size: st::bar_size(),
        icon_size: st::icon_size(),
        align_left: st::align_left(),
        start_left: st::start_left(),
        autohide: st::autohide_mode(),
        floating: st::floating(),
        radius: st::corner_radius(),
        opacity: st::bar_opacity(),
        icon_variant: winrust_common::icons::variant(),
        theme: winrust_common::theme_file::active_id(),
        colors: st::custom_colors().unwrap_or([u32::MAX; 7]),
        personal: personal_path().map(|p| read_bounded(&p)).unwrap_or_default(),
        island: [island_value(0), island_value(1), island_rest(), island_value(3)],
        indicator: indicator_value(),
        desk: desk_states(),
    }
}

fn look_rollback(before: &LookBefore) {
    let _ = restore_personal(&before.personal);
    match &before.theme {
        Some(id) => {
            if let Some(t) = winrust_common::theme_file::by_id(id) {
                let _ = winrust_common::theme_file::apply(id, &t);
            }
        }
        None => {
            let _ = winrust_common::theme_file::clear_active();
        }
    }
    let _ = st::try_set_style(before.style);
    let _ = st::try_set_side(before.side);
    let _ = st::try_set_bar_size(before.bar_size);
    let _ = st::try_set_icon_size(before.icon_size);
    let _ = st::try_set_align_left(before.align_left);
    let _ = st::try_set_start_left(before.start_left);
    let _ = st::try_set_autohide_mode(before.autohide);
    let _ = st::try_set_floating(before.floating);
    let _ = st::try_set_corner_radius(before.radius);
    let _ = st::try_set_bar_opacity(before.opacity);
    let _ = winrust_common::icons::try_set_variant(before.icon_variant);
    for (i, c) in before.colors.into_iter().enumerate() {
        let _ = st::try_set_custom_color(i, (c != u32::MAX).then_some(c));
    }
    for (i, v) in before.island.into_iter().enumerate() {
        let _ = write_island_file(i, v);
    }
    let _ = write_indicator(before.indicator);
    let _ = write_desk(&before.desk);
    look::refresh_snapshot();
    st::broadcast();
}

/// Applies a whole template. The shared look files go first (the steps an
/// unelevated Settings may be refused), every step is read back, and any
/// refusal rolls the whole desktop back instead of leaving it half in the
/// new template behind a note.
fn apply_template(tpl: &Tpl) -> bool {
    let before = look_before();
    let theme_ok = match &tpl.theme {
        Some(id) => winrust_common::theme_file::by_id(id)
            .is_some_and(|t| winrust_common::theme_file::apply(id, &t).is_ok()),
        None => winrust_common::theme_file::clear_active().is_ok(),
    };
    let mut ok = theme_ok && winrust_common::theme_file::active_id() == tpl.theme;
    ok = ok && st::try_set_style(tpl.style).is_ok() && st::style() == tpl.style;
    ok = ok && st::try_set_side(tpl.side).is_ok() && st::side() == tpl.side;
    ok = ok && st::try_set_bar_size(tpl.bar_size).is_ok() && st::bar_size() == tpl.bar_size;
    ok = ok && st::try_set_icon_size(tpl.icon_size).is_ok() && st::icon_size() == tpl.icon_size;
    ok = ok && st::try_set_align_left(tpl.align_left).is_ok() && st::align_left() == tpl.align_left;
    ok = ok && st::try_set_start_left(tpl.start_left).is_ok() && st::start_left() == tpl.start_left;
    ok = ok && st::try_set_autohide_mode(tpl.autohide).is_ok() && st::autohide_mode() == tpl.autohide;
    ok = ok && st::try_set_floating(tpl.floating).is_ok() && st::floating() == tpl.floating;
    ok = ok && winrust_common::icons::try_set_variant(tpl.icon_variant).is_ok()
        && winrust_common::icons::variant() == tpl.icon_variant;
    // the user's own colours: the template's, or none for a built-in
    if ok {
        for (i, c) in tpl.colors.into_iter().enumerate() {
            ok = ok && st::try_set_custom_color(i, (c != u32::MAX).then_some(c)).is_ok();
        }
        ok = ok && st::custom_colors().unwrap_or([u32::MAX; 7]) == tpl.colors;
    }
    // radius and opacity last of the shared files: a theme carries its own,
    // and these read back as the effective values either way
    ok = ok && st::try_set_corner_radius(tpl.radius).is_ok() && st::corner_radius() == tpl.radius;
    ok = ok && st::try_set_bar_opacity(tpl.opacity).is_ok() && st::bar_opacity() == tpl.opacity;
    if ok {
        let mut pairs: Vec<(&str, String)> = tpl.pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        if let Some(species) = tpl.pet {
            if let Some(theme) = st::PET_GLASS_THEMES.iter().find(|t| t.species == species) {
                pairs.extend(theme.pet_pairs());
            }
        }
        ok = write_personal(&pairs);
    }
    if ok {
        for (i, v) in tpl.island.into_iter().enumerate() {
            ok = ok && write_island_file(i, v);
        }
    }
    if ok {
        let mut states = desk_states();
        if tpl.full_desk {
            for i in 0..20 {
                states[i].on = tpl.desk_on[i];
            }
        } else {
            for name in ["clock", "calendar", "weather", "system", "music"] {
                if let Some(i) = DESK_NAMES.iter().position(|n| *n == name) {
                    states[i].on = tpl.desk_on[i];
                }
            }
        }
        ok = write_desk(&states);
    }
    ok = ok && write_indicator(tpl.indicator);
    if ok && tpl_active(tpl, &cfg(), &desk_states()) {
        look::refresh_snapshot();
        st::broadcast();
        true
    } else {
        look_rollback(&before);
        look::write_denied_note();
        false
    }
}

/// A click on the Template Style gallery's row `slot`.
pub(super) fn pick_template(x: i32, left: i32, right: i32, slot: u8) {
    let card = look::column(x, left, right, look::GALLERY_COLS).map(|c| slot as usize / 2 * look::GALLERY_COLS + c);
    if let Some(tpl) = card.and_then(|i| all_templates().into_iter().nth(i)) {
        apply_template(&tpl);
    }
}

/// Saves the desktop exactly as it is now as the user's own template, so
/// it can be applied again in one click from the same gallery.
pub(super) fn save_current_template(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let cfg = cfg();
    let desk = desk_states();
    let mut tpl = tpl_base(name.chars().take(48).collect());
    tpl.theme = winrust_common::theme_file::active_id();
    tpl.style = st::style();
    tpl.side = st::side();
    tpl.bar_size = st::bar_size();
    tpl.icon_size = st::icon_size();
    tpl.align_left = st::align_left();
    tpl.start_left = st::start_left();
    tpl.autohide = st::autohide_mode();
    tpl.floating = st::floating();
    tpl.radius = st::corner_radius();
    tpl.opacity = st::bar_opacity();
    tpl.icon_variant = winrust_common::icons::variant();
    tpl.island = [island_value(0), island_value(1), island_rest(), island_value(3)];
    tpl.indicator = indicator_value();
    tpl.colors = st::custom_colors().unwrap_or([u32::MAX; 7]);
    tpl.full_desk = true;
    for i in 0..20 {
        tpl.desk_on[i] = desk[i].on;
        tpl_set(&mut tpl, &format!("widget-{}", DESK_NAMES[i]), if switch_on(&cfg, DESK_SWITCH_IDS[i]) { "1" } else { "0" });
    }
    let keys: Vec<String> = tpl.pairs.iter().map(|(k, _)| k.clone()).collect();
    for key in keys {
        if let Some(v) = pair_value(&cfg, &key) {
            tpl_set(&mut tpl, &key, &v);
        }
    }
    let Some(dir) = templates_dir() else { return false };
    if std::fs::create_dir_all(&dir).is_err() {
        look::write_denied_note();
        return false;
    }
    let base = winrust_common::theme_file::slug(name);
    let mut stem = base.clone();
    let mut n = 2;
    while dir.join(format!("{stem}.txt")).exists() {
        stem = format!("{base}-{n}");
        n += 1;
    }
    let path = dir.join(format!("{stem}.txt"));
    let text = tpl_text(&tpl);
    let written = std::fs::write(&path, &text).is_ok() && read_bounded(&path) == text;
    if written {
        look::refresh_snapshot();
        true
    } else {
        look::write_denied_note();
        false
    }
}

/// One card of the Template Style gallery, for paint: its name, its colours,
/// and whether the desktop is exactly it right now.
pub(super) struct TemplateCard {
    pub name: String,
    pub pal: st::Pal,
    pub square: bool,
    pub active: bool,
    pub dock: bool,
    pub menu_bar: bool,
    pub island: bool,
    /// The pet glass themes: paint draws this species as the card's
    /// mascot. None for every other template.
    #[allow(dead_code)] // read by the gallery paint hook in look.rs
    pub pet: Option<winrust_common::pet::Species>,
}

pub(super) fn template_cards() -> Vec<TemplateCard> {
    let cfg = cfg();
    let desk = desk_states();
    all_templates().iter().map(|tpl| {
        let base = st::PALS[st::ALL.iter().position(|s| *s == tpl.style).unwrap_or(0)];
        let pal = tpl.theme.as_deref().and_then(winrust_common::theme_file::by_id)
            .map_or(base, |t| t.pal(&base));
        TemplateCard {
            name: tpl.name.clone(),
            pal,
            square: tpl.style.square(),
            active: tpl_active(tpl, &cfg, &desk),
            dock: matches!(tpl.style, Style::Mac | Style::Dock) || tpl.floating,
            menu_bar: tpl.pairs.iter().any(|(k, v)| k == "macos-menu-bar" && v == "1"),
            island: tpl.island[0] != 0,
            pet: tpl.pet,
        }
    }).collect()
}

/// The Template Style gallery rows for the Theme page: the cards, the
/// honest current state, and saving the current desktop as a template.
pub(super) fn template_rows() -> Vec<Row> {
    let cards = template_cards();
    let active = cards.iter().find(|c| c.active).map(|c| c.name.clone());
    let mut rows = vec![
        Row::Header(t!("Шаблон стиля", "Template Style", ja: "スタイル テンプレート", pt: "Modelo de estilo", zh: "样式模板", cs: "Šablona stylu", es: "Plantilla de estilo", de: "Stilvorlage", fr: "Modèle de style", tr: "Stil şablonu", tw: "樣式範本", ko: "스타일 템플릿").into()),
        Row::Note(t!("Один клик меняет цвета, панель, док, остров, виджеты и материал вместе.", "One click changes the colours, bar, dock, island, widgets and material together.", ja: "ワンクリックで色、バー、Dock、アイランド、ウィジェット、素材をまとめて変更します。", pt: "Um clique muda cores, barra, dock, ilha, widgets e material juntos.", zh: "一键同时更改颜色、任务栏、Dock、灵动岛、小组件和材质。", cs: "Jedno kliknutí změní barvy, panel, dock, ostrov, widgety i materiál najednou.", es: "Un clic cambia colores, barra, dock, isla, widgets y material a la vez.", de: "Ein Klick ändert Farben, Leiste, Dock, Insel, Widgets und Material zusammen.", fr: "Un clic change couleurs, barre, dock, île, widgets et matériau ensemble.", tr: "Tek tık renkleri, çubuğu, dock'u, adayı, widget'ları ve malzemeyi birlikte değiştirir.", tw: "一鍵同時變更色彩、工作列、Dock、靈動島、小工具與材質。", ko: "한 번의 클릭으로 색상, 작업 표시줄, Dock, 아일랜드, 위젯, 재질을 함께 바꿉니다.").into()),
    ];
    rows.extend((0..(cards.len().div_ceil(look::GALLERY_COLS) * 2) as u8).map(Row::Templates));
    rows.push(Row::Info(
        t!("Текущий шаблон", "Current template", ja: "現在のテンプレート", pt: "Modelo atual", zh: "当前模板", cs: "Aktuální šablona", es: "Plantilla actual", de: "Aktuelle Vorlage", fr: "Modèle actuel", tr: "Geçerli şablon", tw: "目前範本", ko: "현재 템플릿").into(),
        active.unwrap_or_else(|| t!("Смешанный — изменён вручную", "Mixed — changed by hand", ja: "混合 — 手動で変更済み", pt: "Misto — alterado à mão", zh: "混合 — 已手动更改", cs: "Smíšený — upraveno ručně", es: "Mixto — cambiado a mano", de: "Gemischt — von Hand geändert", fr: "Mixte — modifié à la main", tr: "Karışık — elle değiştirilmiş", tw: "混合 — 已手動變更", ko: "혼합 — 직접 변경됨").into()),
    ));
    rows.push(Row::Item(
        t!("Сохранить текущий вид как шаблон…", "Save the current look as a template…", ja: "現在の見た目をテンプレートとして保存…", pt: "Salvar a aparência atual como modelo…", zh: "将当前外观另存为模板…", cs: "Uložit aktuální vzhled jako šablonu…", es: "Guardar el aspecto actual como plantilla…", de: "Aktuelles Aussehen als Vorlage speichern …", fr: "Enregistrer l’apparence actuelle comme modèle…", tr: "Geçerli görünümü şablon olarak kaydet…", tw: "將目前外觀另存為範本…", ko: "현재 모양을 템플릿으로 저장…").into(),
        String::new(),
        Cmd::SaveTemplate,
    ));
    rows
}

// ---------------------------------------------------------------- dock

/// The dock as paint needs it for the live preview: read with the page,
/// never in paint.
pub(super) struct DockPreview {
    pub pal: st::Pal,
    pub side: Side,
    pub bar_size: u8,
    pub icon_size: u8,
    pub align_left: bool,
    pub magnification: bool,
    pub stacks: bool,
    pub indicator: u32,
    pub autohide: st::AutoHide,
    pub floating: bool,
    pub dock: bool,
    pub menu_bar: bool,
}

pub(super) fn dock_preview() -> DockPreview {
    let cfg = cfg();
    DockPreview {
        pal: *st::pal(),
        side: st::side(),
        bar_size: st::bar_size(),
        icon_size: st::icon_size(),
        align_left: st::align_left(),
        magnification: cfg.macos_dock_magnification,
        stacks: cfg.macos_dock_stacks,
        indicator: indicator_value(),
        autohide: st::autohide_mode(),
        floating: st::floating(),
        dock: matches!(st::style(), Style::Mac | Style::Dock),
        menu_bar: cfg.macos_menu_bar,
    }
}

/// A ready-made dock: every field the dock surface controls, in one click.
struct DockPreset {
    style: Style,
    side: Side,
    bar_size: u8,
    icon_size: u8,
    align_left: bool,
    start_left: bool,
    autohide: st::AutoHide,
    floating: bool,
    magnification: bool,
    stacks: bool,
    scale: u32,
    radius: i32,
    indicator: u32,
}

fn dock_presets() -> [DockPreset; 4] {
    [
        // Classic: the plain taskbar, buttons at the left
        DockPreset { style: Style::Normal, side: Side::Bottom, bar_size: 1, icon_size: 60, align_left: true, start_left: true, autohide: st::AutoHide::Off, floating: false, magnification: false, stacks: false, scale: 160, radius: 90, indicator: 0 },
        // macOS: the glass dock, magnifying, with folder stacks and dots
        DockPreset { style: Style::Mac, side: Side::Bottom, bar_size: 1, icon_size: 70, align_left: false, start_left: false, autohide: st::AutoHide::Off, floating: false, magnification: true, stacks: true, scale: 160, radius: 90, indicator: 1 },
        // Minimal: small and quiet, hides until needed
        DockPreset { style: Style::Normal, side: Side::Bottom, bar_size: 0, icon_size: 50, align_left: false, start_left: false, autohide: st::AutoHide::Smart, floating: false, magnification: false, stacks: false, scale: 140, radius: 70, indicator: 3 },
        // Floating: a pill above the bottom edge that hides away
        DockPreset { style: Style::Dock, side: Side::Bottom, bar_size: 1, icon_size: 70, align_left: false, start_left: false, autohide: st::AutoHide::Always, floating: true, magnification: true, stacks: false, scale: 140, radius: 90, indicator: 1 },
    ]
}

fn dock_preset_active(p: &DockPreset, cfg: &PersonalConfig) -> bool {
    st::style() == p.style
        && st::side() == p.side
        && st::bar_size() == p.bar_size
        && st::icon_size() == p.icon_size
        && st::align_left() == p.align_left
        && st::start_left() == p.start_left
        && st::autohide_mode() == p.autohide
        && st::floating() == p.floating
        && cfg.macos_dock_magnification == p.magnification
        && cfg.macos_dock_stacks == p.stacks
        && cfg.dock_max_scale_pct == p.scale
        && cfg.dock_radius_px == p.radius
        && indicator_value() == p.indicator
}

fn apply_dock_preset(p: &DockPreset) {
    let before = look_before();
    let mut ok = st::try_set_style(p.style).is_ok() && st::style() == p.style;
    ok = ok && st::try_set_side(p.side).is_ok() && st::side() == p.side;
    ok = ok && st::try_set_bar_size(p.bar_size).is_ok() && st::bar_size() == p.bar_size;
    ok = ok && st::try_set_icon_size(p.icon_size).is_ok() && st::icon_size() == p.icon_size;
    ok = ok && st::try_set_align_left(p.align_left).is_ok() && st::align_left() == p.align_left;
    ok = ok && st::try_set_start_left(p.start_left).is_ok() && st::start_left() == p.start_left;
    ok = ok && st::try_set_autohide_mode(p.autohide).is_ok() && st::autohide_mode() == p.autohide;
    ok = ok && st::try_set_floating(p.floating).is_ok() && st::floating() == p.floating;
    if ok {
        ok = write_personal(&[
            ("macos-dock-magnification", if p.magnification { "1".into() } else { "0".into() }),
            ("macos-dock-stacks", if p.stacks { "1".into() } else { "0".into() }),
            ("dock-max-scale", p.scale.to_string()),
            ("dock-radius", p.radius.to_string()),
        ]);
    }
    ok = ok && write_indicator(p.indicator);
    if ok && dock_preset_active(p, &cfg()) {
        look::refresh_snapshot();
        st::broadcast();
    } else {
        look_rollback(&before);
        look::write_denied_note();
    }
}

const DOCK_SCALES: [u32; 5] = [120, 140, 160, 185, 210];
const DOCK_RADII: [i32; 5] = [50, 70, 90, 120, 160];

fn indicator_names() -> [&'static str; 4] {
    [
        t!("Полоска", "Pill", ja: "ピル", pt: "Pílula", zh: "胶囊", cs: "Pilulka", es: "Píldora", de: "Pille", fr: "Pilule", tr: "Hap", tw: "藥丸", ko: "알약"),
        t!("Точка", "Dot", ja: "ドット", pt: "Ponto", zh: "圆点", cs: "Tečka", es: "Punto", de: "Punkt", fr: "Point", tr: "Nokta", tw: "圓點", ko: "점"),
        t!("Линия", "Line", ja: "ライン", pt: "Linha", zh: "线条", cs: "Čára", es: "Línea", de: "Linie", fr: "Ligne", tr: "Çizgi", tw: "線條", ko: "선"),
        t!("Без отметки", "No mark", ja: "印なし", pt: "Sem marca", zh: "无标记", cs: "Bez značky", es: "Sin marca", de: "Ohne Markierung", fr: "Sans marque", tr: "İşaretsiz", tw: "無標記", ko: "표시 없음"),
    ]
}

fn look_cycle(label: &str, id: u8) -> Row {
    let (list, cur) = look::choices(id);
    Row::Cycle(label.into(), cur.and_then(|i| list.into_iter().nth(i)).unwrap_or_default(), Op::Look(id))
}

/// The dock surface of the Taskbar & dock page: the live preview, the
/// ready-made docks, then every dock setting with a short explanation.
/// Each row writes the file the topbar reads for it.
fn dock_rows(cfg: &PersonalConfig) -> Vec<Row> {
    let head = |s: &str| Row::Header(s.into());
    let note = |s: &str| Row::Note(s.into());
    let presets = dock_presets();
    let mut rows = vec![
        head(t!("Док", "Dock", ja: "Dock", pt: "Dock", zh: "Dock", cs: "Dock", es: "Dock", de: "Dock", fr: "Dock", tr: "Dock", tw: "Dock", ko: "Dock")),
        Row::DockPreview(0),
        Row::DockPreview(1),
        head(t!("Готовый док", "Ready-made dock", ja: "既製の Dock", pt: "Dock pronto", zh: "现成的 Dock", cs: "Hotový dock", es: "Dock listo", de: "Fertiges Dock", fr: "Dock prêt à l’emploi", tr: "Hazır dock", tw: "現成的 Dock", ko: "준비된 Dock")),
        Row::Switch(t!("Классический", "Classic", ja: "クラシック", pt: "Clássico", zh: "经典", cs: "Klasický", es: "Clásico", de: "Klassisch", fr: "Classique", tr: "Klasik", tw: "經典", ko: "클래식").into(), Some(dock_preset_active(&presets[0], cfg)), Op::Personal(124)),
        Row::Switch("macOS".into(), Some(dock_preset_active(&presets[1], cfg)), Op::Personal(125)),
        Row::Switch(t!("Минимальный", "Minimal", ja: "ミニマル", pt: "Mínimo", zh: "极简", cs: "Minimalistický", es: "Mínimo", de: "Minimal", fr: "Minimal", tr: "Sade", tw: "極簡", ko: "미니멀").into(), Some(dock_preset_active(&presets[2], cfg)), Op::Personal(126)),
        Row::Switch(t!("Парящий", "Floating", ja: "フローティング", pt: "Flutuante", zh: "悬浮", cs: "Plovoucí", es: "Flotante", de: "Schwebend", fr: "Flottant", tr: "Yüzen", tw: "懸浮", ko: "떠 있음").into(), Some(dock_preset_active(&presets[3], cfg)), Op::Personal(127)),
        head(t!("Настройки дока", "Dock settings", ja: "Dock の設定", pt: "Configurações do dock", zh: "Dock 设置", cs: "Nastavení docku", es: "Ajustes del dock", de: "Dock-Einstellungen", fr: "Réglages du dock", tr: "Dock ayarları", tw: "Dock 設定", ko: "Dock 설정")),
        look_cycle(t!("Положение", "Position", ja: "位置", pt: "Posição", zh: "位置", cs: "Poloha", es: "Posición", de: "Position", fr: "Position", tr: "Konum", tw: "位置", ko: "위치"), 0),
        note(t!("К какому краю экрана прижата панель или док.", "Which screen edge the bar or dock sits on.", ja: "バーや Dock が付く画面の端です。", pt: "Em qual borda da tela a barra ou o dock fica.", zh: "任务栏或 Dock 所在的屏幕边缘。", cs: "U které hrany obrazovky panel nebo dock je.", es: "En qué borde de la pantalla está la barra o el dock.", de: "An welcher Bildschirmkante Leiste oder Dock sitzt.", fr: "Sur quel bord de l’écran se trouve la barre ou le dock.", tr: "Çubuğun veya dock'un durduğu ekran kenarı.", tw: "工作列或 Dock 所在的螢幕邊緣。", ko: "작업 표시줄이나 Dock이 있는 화면 가장자리입니다.")),
        look_cycle(t!("Размер панели", "Bar size", ja: "バーのサイズ", pt: "Tamanho da barra", zh: "任务栏大小", cs: "Velikost panelu", es: "Tamaño de la barra", de: "Größe der Leiste", fr: "Taille de la barre", tr: "Çubuk boyutu", tw: "工作列大小", ko: "작업 표시줄 크기"), 2),
        look_cycle(t!("Размер значков", "Icon size", ja: "アイコンのサイズ", pt: "Tamanho dos ícones", zh: "图标大小", cs: "Velikost ikon", es: "Tamaño de los iconos", de: "Symbolgröße", fr: "Taille des icônes", tr: "Simge boyutu", tw: "圖示大小", ko: "아이콘 크기"), 3),
        note(t!("Высота панели и размер значков на ней.", "The bar's height and the size of its icons.", ja: "バーの高さとアイコンの大きさです。", pt: "A altura da barra e o tamanho dos ícones.", zh: "任务栏高度和图标大小。", cs: "Výška panelu a velikost jeho ikon.", es: "La altura de la barra y el tamaño de sus iconos.", de: "Höhe der Leiste und Größe ihrer Symbole.", fr: "La hauteur de la barre et la taille de ses icônes.", tr: "Çubuğun yüksekliği ve simgelerinin boyutu.", tw: "工作列高度與圖示大小。", ko: "작업 표시줄 높이와 아이콘 크기입니다.")),
        Row::Switch(switch_label(0).into(), Some(cfg.macos_dock_magnification), Op::Personal(0)),
        note(t!("Значки растут под указателем, как в macOS.", "Icons grow under the pointer, as on macOS.", ja: "macOS のようにアイコンがポインターの下で大きくなります。", pt: "Os ícones crescem sob o ponteiro, como no macOS.", zh: "图标会在指针下放大，如同 macOS。", cs: "Ikony rostou pod ukazatelem jako v macOS.", es: "Los iconos crecen bajo el puntero, como en macOS.", de: "Symbole wachsen unter dem Zeiger, wie bei macOS.", fr: "Les icônes grandissent sous le pointeur, comme sur macOS.", tr: "Simgeler macOS'taki gibi işaretçinin altında büyür.", tw: "圖示會在指標下放大，如同 macOS。", ko: "macOS처럼 아이콘이 포인터 아래에서 커집니다.")),
        Row::Cycle(t!("Сила увеличения", "Magnification strength", ja: "拡大の強さ", pt: "Força da ampliação", zh: "放大强度", cs: "Síla zvětšení", es: "Fuerza de ampliación", de: "Stärke der Vergrößerung", fr: "Force du grossissement", tr: "Büyütme gücü", tw: "放大強度", ko: "확대 강도").into(), value(120), Op::Personal(120)),
        Row::Cycle(t!("Дальность увеличения", "Magnification reach", ja: "拡大の範囲", pt: "Alcance da ampliação", zh: "放大范围", cs: "Dosah zvětšení", es: "Alcance de la ampliación", de: "Reichweite der Vergrößerung", fr: "Portée du grossissement", tr: "Büyütme menzili", tw: "放大範圍", ko: "확대 범위").into(), value(121), Op::Personal(121)),
        Row::Switch(switch_label(1).into(), Some(cfg.macos_dock_stacks), Op::Personal(1)),
        note(t!("Папки в доке раскрываются веером файлов.", "Folders in the dock fan out into their files.", ja: "Dock のフォルダーがファイルの扇に開きます。", pt: "Pastas no dock se abrem em leque de arquivos.", zh: "Dock 中的文件夹会展开成文件扇。", cs: "Složky v docku se rozvinou do vějíře souborů.", es: "Las carpetas del dock se abren en abanico de archivos.", de: "Ordner im Dock fächern ihre Dateien auf.", fr: "Les dossiers du dock s’ouvrent en éventail de fichiers.", tr: "Dock'taki klasörler dosya yelpazesi gibi açılır.", tw: "Dock 中的資料夾會展開成檔案扇。", ko: "Dock의 폴더가 파일 부채꼴로 펼쳐집니다.")),
        Row::Cycle(t!("Отметка запущенных", "Running-app mark", ja: "実行中の印", pt: "Marca de execução", zh: "运行标记", cs: "Značka spuštěných", es: "Marca de ejecución", de: "Markierung laufender Apps", fr: "Marque des applications en cours", tr: "Çalışan uygulama işareti", tw: "執行標記", ko: "실행 표시").into(), value(122), Op::Personal(122)),
        note(t!("Отметка под запущенными программами.", "The mark under apps that are running.", ja: "実行中のアプリの下の印です。", pt: "A marca sob os aplicativos em execução.", zh: "正在运行的应用下方的标记。", cs: "Značka pod spuštěnými aplikacemi.", es: "La marca bajo las apps en ejecución.", de: "Die Markierung unter laufenden Apps.", fr: "La marque sous les applications en cours.", tr: "Çalışan uygulamaların altındaki işaret.", tw: "執行中應用程式下方的標記。", ko: "실행 중인 앱 아래의 표시입니다.")),
        look_cycle(t!("Прятать панель, пока она не нужна", "Hide the bar until needed", ja: "必要なときだけバーを表示", pt: "Esconder a barra até ser necessária", zh: "不用时隐藏任务栏", cs: "Skrývat panel, dokud není potřeba", es: "Ocultar la barra hasta que haga falta", de: "Leiste ausblenden, bis sie gebraucht wird", fr: "Masquer la barre jusqu’à ce qu’elle soit nécessaire", tr: "Gerekene kadar çubuğu gizle", tw: "不使用時自動隱藏工作列", ko: "필요할 때까지 작업 표시줄 숨기기"), 1),
        note(t!("Панель прячется и возвращается у края экрана.", "The bar hides and returns at the screen edge.", ja: "バーが隠れて画面の端で戻ります。", pt: "A barra se esconde e volta na borda da tela.", zh: "任务栏会隐藏，并在屏幕边缘返回。", cs: "Panel se schová a vrátí se u hrany obrazovky.", es: "La barra se oculta y vuelve en el borde de la pantalla.", de: "Die Leiste versteckt sich und kehrt am Bildschirmrand zurück.", fr: "La barre se masque et revient au bord de l’écran.", tr: "Çubuk gizlenir ve ekran kenarında geri gelir.", tw: "工作列會隱藏，並在螢幕邊緣返回。", ko: "작업 표시줄이 숨겨졌다가 화면 가장자리에서 돌아옵니다.")),
        Row::Switch(t!("Парящая панель", "Floating bar", ja: "フローティングバー", pt: "Barra flutuante", zh: "悬浮任务栏", cs: "Plovoucí panel", es: "Barra flotante", de: "Schwebende Leiste", fr: "Barre flottante", tr: "Yüzen çubuk", tw: "懸浮工作列", ko: "떠 있는 작업 표시줄").into(), Some(st::floating()), Op::Personal(128)),
        note(t!("Панель парит над нижним краем, а не прижата к нему.", "The bar floats above the bottom edge instead of hugging it.", ja: "バーが下端に張り付かず、その上に浮きます。", pt: "A barra flutua acima da borda inferior em vez de colar nela.", zh: "任务栏悬浮在底部边缘上方，而不是贴紧它。", cs: "Panel se vznáší nad dolní hranou, místo aby k ní přiléhal.", es: "La barra flota sobre el borde inferior en vez de pegarse a él.", de: "Die Leiste schwebt über der Unterkante, statt an ihr zu kleben.", fr: "La barre flotte au-dessus du bord inférieur au lieu de s’y coller.", tr: "Çubuk alt kenara yapışmak yerine üzerinde yüzer.", tw: "工作列懸浮在底部邊緣上方，而不是貼緊它。", ko: "작업 표시줄이 아래쪽 가장자리에 붙지 않고 그 위에 떠 있습니다.")),
        look_cycle(t!("Кнопки программ", "App buttons", ja: "アプリのボタン", pt: "Botões dos aplicativos", zh: "应用按钮", cs: "Tlačítka aplikací", es: "Botones de las apps", de: "App-Schaltflächen", fr: "Boutons des applications", tr: "Uygulama düğmeleri", tw: "應用程式按鈕", ko: "앱 버튼"), 5),
        look_cycle(t!("Кнопка Пуск", "Start button", ja: "スタート ボタン", pt: "Botão Iniciar", zh: "开始按钮", cs: "Tlačítko Start", es: "Botón Inicio", de: "Start-Schaltfläche", fr: "Bouton Démarrer", tr: "Başlat düğmesi", tw: "「開始」按鈕", ko: "시작 버튼"), 6),
        look_cycle(t!("Значки программ", "App icons", ja: "アプリのアイコン", pt: "Ícones dos aplicativos", zh: "应用图标", cs: "Ikony aplikací", es: "Iconos de las apps", de: "App-Symbole", fr: "Icônes des applications", tr: "Uygulama simgeleri", tw: "應用程式圖示", ko: "앱 아이콘"), 7),
        head(t!("Поверхности macOS", "macOS surfaces", ja: "macOS の画面", pt: "Superfícies do macOS", zh: "macOS 界面", cs: "Plochy macOS", es: "Superficies de macOS", de: "macOS-Oberflächen", fr: "Surfaces macOS", tr: "macOS yüzeyleri", tw: "macOS 介面", ko: "macOS 화면")),
    ];
    rows.extend((2..=10).map(|id| Row::Switch(switch_label(id).into(), Some(switch_on(cfg, id)), Op::Personal(id))));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn builtin_templates_are_eight_whole_looks() {
        let all = builtin_templates();
        assert_eq!(all.len(), 10);
        let mut names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 10);
        // the two pet glass themes carry their mascot and its colours
        assert_eq!(all[8].pet, Some(winrust_common::pet::Species::Cat));
        assert_eq!(all[9].pet, Some(winrust_common::pet::Species::Dog));
        assert_eq!(all[8].colors, st::PET_GLASS_THEMES[0].colors());
        assert!(all[..8].iter().all(|t| t.pet.is_none()));
        // macOS is the whole package, not a lone switch
        let mac = &all[1];
        assert_eq!(mac.style, Style::Mac);
        assert_eq!(mac.side, Side::Bottom);
        assert_eq!(mac.island[0], 1);
        for key in ["macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar"] {
            assert!(mac.pairs.iter().any(|(k, v)| k == key && v == "1"), "{key}");
        }
        // every template controls the same keys, so none leaves half of
        // the previous one behind
        let keys: Vec<&str> = all[0].pairs.iter().map(|(k, _)| k.as_str()).collect();
        for tpl in &all {
            assert_eq!(tpl.pairs.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), keys, "{}", tpl.name);
        }
    }

    #[test]
    fn a_saved_template_round_trips() {
        let mut tpl = tpl_base("Mine".into());
        tpl.style = Style::Dock;
        tpl.theme = Some("builtin:kopi-susu".into());
        tpl.autohide = st::AutoHide::Smart;
        tpl.island = [1, 0, 2, 1];
        tpl.indicator = 2;
        tpl.colors[4] = 0x0011_2233;
        tpl.desk_on[0] = true;
        tpl_set(&mut tpl, "macos-menu-bar", "1");
        tpl_set(&mut tpl, "widget-vinyl", "1");
        let back = tpl_parse(&tpl_text(&tpl), "mine");
        assert_eq!(back.name, "Mine");
        assert_eq!(back.style, Style::Dock);
        assert_eq!(back.theme.as_deref(), Some("builtin:kopi-susu"));
        assert_eq!(back.autohide, st::AutoHide::Smart);
        assert_eq!(back.island, [1, 0, 2, 1]);
        assert_eq!(back.indicator, 2);
        assert_eq!(back.colors[4], 0x0011_2233);
        assert!(back.desk_on[0] && back.full_desk);
        assert!(back.pairs.iter().any(|(k, v)| k == "macos-menu-bar" && v == "1"));
        assert!(back.pairs.iter().any(|(k, v)| k == "widget-vinyl" && v == "1"));
    }

    #[test]
    fn template_pair_values_match_the_plain_desktop() {
        // the base template's pairs are the config defaults, so a desktop
        // that never touched them still counts as exactly Windows
        let cfg = PersonalConfig::default();
        for (k, v) in tpl_pairs() {
            assert_eq!(pair_value(&cfg, &k).as_deref(), Some(v.as_str()), "{k}");
        }
    }

    #[test]
    fn dock_presets_are_four_distinct_docks() {
        let presets = dock_presets();
        assert_eq!(presets[0].style, Style::Normal);
        assert_eq!(presets[1].style, Style::Mac);
        assert!(presets[1].magnification && presets[1].stacks);
        assert_eq!(presets[3].style, Style::Dock);
        assert!(presets[3].floating);
        assert!(presets.iter().all(|p| p.side == Side::Bottom));
    }

    #[test]
    fn line_edits_keep_unknown_keys_and_drop_duplicates() {
        let old = "# mine\nfuture-key=keep\nwidget-clock=0\nwidget-clock=1\nbar-effect-desktop=blur\n";
        let new = edit_lines(old, &[("widget-clock", "1".into()), ("widget-music", "1".into())]);
        assert!(new.contains("# mine\nfuture-key=keep\n"));
        assert_eq!(new.matches("widget-clock=").count(), 1);
        assert!(new.contains("widget-clock=1\n"));
        assert!(new.contains("bar-effect-desktop=blur\n"));
        assert!(new.ends_with("widget-music=1\n"));
        assert!(verified(&new, &[("widget-clock", "1".into()), ("widget-music", "1".into())]));
        assert!(!verified(&new, &[("widget-clock", "0".into())]));
    }

    #[test]
    fn desk_states_round_trip_through_pairs() {
        let mut states: [DeskState; 20] = std::array::from_fn(desk_default);
        states[10].on = true;
        states[10].opacity = 70;
        states[19].scale = 150;
        states[19].shape = 3;
        states[19].accent = 6;
        let pairs = desk_pairs(&states);
        assert_eq!(pairs.len(), 20);
        assert_eq!(pairs[10].0, "desk.music");
        assert!(pairs[10].1.starts_with("1,1,0,"));
        assert!(pairs[10].1.ends_with(",70,100,0,0"));
        assert_eq!(pairs[12].0, "desk.sun-moon");
        assert_eq!(pairs[19].0, "desk.living-weather");
        assert!(pairs[19].1.ends_with(",92,150,3,6"));
        // and back: every written line parses to the same look
        for (i, (_, v)) in pairs.iter().enumerate() {
            let s = parse_desk(v, desk_default(i)).expect("written line parses");
            assert_eq!((s.opacity, s.scale, s.shape, s.accent), (states[i].opacity, states[i].scale, states[i].shape, states[i].accent));
        }
    }

    #[test]
    fn old_desk_lines_keep_the_new_fields_at_their_defaults() {
        // seven fields: written before scale/shape/accent existed
        let s = parse_desk("1,0,1,2,500,250,70", desk_default(0)).expect("old line parses");
        assert!(s.on && !s.locked && s.click_through);
        assert_eq!((s.monitor, s.rx, s.ry, s.opacity), (2, 500, 250, 70));
        assert_eq!((s.scale, s.shape, s.accent), (100, 0, 0));
        // a partial line (only scale added) fills the rest from what was there
        let mut was = desk_default(0);
        was.shape = 2;
        was.accent = 5;
        let s = parse_desk("0,1,0,0,1000,40,92,120", was).expect("partial line parses");
        assert_eq!((s.scale, s.shape, s.accent), (120, 2, 5));
        // out-of-range look values clamp instead of breaking the card
        let s = parse_desk("0,1,0,0,0,0,5,999,9,9", desk_default(0)).expect("wild line parses");
        assert_eq!((s.opacity, s.scale, s.shape, s.accent), (30, 150, 3, 6));
        assert!(parse_desk("1,1,0", desk_default(0)).is_none());
    }

    #[test]
    fn customize_target_names_a_real_card() {
        let mut cfg = PersonalConfig::default();
        assert_eq!(DESK_NAMES[target_index(&cfg)], "clock");
        cfg.widget_customize_target = "aquarium".into();
        assert_eq!(DESK_NAMES[target_index(&cfg)], "aquarium");
        cfg.widget_customize_target = "nope".into();
        assert_eq!(target_index(&cfg), 0);
        // every card's switch has a label, so the target list is complete
        assert!(DESK_SWITCH_IDS.iter().all(|&id| !switch_label(id).is_empty()));
    }
}
