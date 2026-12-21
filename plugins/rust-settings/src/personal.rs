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
use winrust_common::personal::{classify_preset, macos_preset_pairs, windows_preset_pairs, BarEffect, HotCornerAction, PersonalConfig, ShellPreset};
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

/// Writes personal.txt in place (users hold write-only access to the shared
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

/// Which preset the desktop honestly is right now: the config package, the
/// current style, the bar's edge and the island together.
fn current_preset(cfg: &PersonalConfig) -> ShellPreset {
    classify_preset(cfg, st::style() == Style::Mac, st::side() == Side::Bottom, island_on())
}

/// The package cards' own switches. A card shows while either its desk
/// switch or its widget switch is on, so a preset has to move both or the
/// Windows preset would leave the glass cards floating.
fn set_package_desk(on: bool) -> bool {
    let mut states = desk_states();
    for name in ["clock", "calendar", "weather", "system", "music"] {
        if let Some(i) = DESK_NAMES.iter().position(|n| *n == name) {
            states[i].on = on;
        }
    }
    write_desk(&states)
}

/// The whole macOS package in one click. The config pairs go first: when
/// they cannot be written nothing else moves, so the desktop never ends up
/// half-switched behind a note. Every later step is read back, and a step
/// that did not keep is reported instead of letting the row flip.
fn apply_macos_preset() {
    if !write_personal(&macos_preset_pairs()) {
        return;
    }
    let mut ok = st::try_set_style(Style::Mac).is_ok() && st::style() == Style::Mac;
    ok = st::try_set_side(Side::Bottom).is_ok() && st::side() == Side::Bottom && ok;
    ok = write_island_file(0, 1) && ok; // island on
    ok = write_island_file(1, 0) && ok; // floating, not a notch
    ok = write_island_file(2, 2) && ok; // the clock pill at rest
    ok = write_island_file(3, 0) && ok; // changes are shown
    ok = set_package_desk(true) && ok;
    if ok {
        look::refresh_snapshot();
        st::broadcast();
    } else {
        look::write_denied_note();
    }
}

/// Back to the plain Windows look in one click: the package switches, the
/// material and the package widgets and cards off, the normal style, the
/// island off.
/// The bar's edge, the corner assignments and the island's shape stay as
/// they are, so switching back loses nothing.
fn apply_windows_preset() {
    if !write_personal(&windows_preset_pairs()) {
        return;
    }
    let mut ok = st::try_set_style(Style::Normal).is_ok() && st::style() == Style::Normal;
    ok = write_island_file(0, 0) && ok;
    ok = set_package_desk(false) && ok;
    if ok {
        look::refresh_snapshot();
        st::broadcast();
    } else {
        look::write_denied_note();
    }
}

pub(super) fn toggle(id: u8) {
    match id {
        60 | 61 => {
            toggle_desk_flag(id == 60);
            return;
        }
        // the preset rows apply their whole package; clicking the one that
        // is already on re-applies it and repairs any drift
        70 => {
            apply_macos_preset();
            return;
        }
        71 => {
            apply_windows_preset();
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
        _ => return None,
    })
}

pub(super) fn choose(id: u8, i: usize) {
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

// ---------------------------------------------------------------- rows

pub(super) fn rows() -> Vec<Row> {
    let cfg = cfg();
    let states = desk_states();
    let targets = layout_targets(&cfg, &states);
    let head = |s: &str| Row::Header(s.into());
    let switch = |id: u8| Row::Switch(switch_label(id).into(), Some(switch_on(&cfg, id)), Op::Personal(id));
    let cycle = |label: &str, id: u8| Row::Cycle(label.into(), value(id), Op::Personal(id));
    let preset = current_preset(&cfg);
    let mut rows = vec![
        head(t!("Стиль macOS", "macOS style", ja: "macOS スタイル", pt: "Estilo macOS", zh: "macOS 风格", cs: "Styl macOS", es: "Estilo macOS", de: "macOS-Stil", fr: "Style macOS", tr: "macOS stili", tw: "macOS 風格", ko: "macOS 스타일")),
        Row::Switch(
            t!("Стиль macOS", "macOS style", ja: "macOS スタイル", pt: "Estilo macOS", zh: "macOS 风格", cs: "Styl macOS", es: "Estilo macOS", de: "macOS-Stil", fr: "Style macOS", tr: "macOS stili", tw: "macOS 風格", ko: "macOS 스타일").into(),
            Some(preset == ShellPreset::MacOs),
            Op::Personal(70),
        ),
        Row::Switch(
            t!("Стиль Windows", "Windows style", ja: "Windows スタイル", pt: "Estilo Windows", zh: "Windows 风格", cs: "Styl Windows", es: "Estilo Windows", de: "Windows-Stil", fr: "Style Windows", tr: "Windows stili", tw: "Windows 風格", ko: "Windows 스타일").into(),
            Some(preset == ShellPreset::Windows),
            Op::Personal(71),
        ),
    ];
    if preset == ShellPreset::Mixed {
        rows.push(Row::Info(
            t!("Текущий стиль", "Current style", ja: "現在のスタイル", pt: "Estilo atual", zh: "当前风格", cs: "Aktuální styl", es: "Estilo actual", de: "Aktueller Stil", fr: "Style actuel", tr: "Geçerli stil", tw: "目前風格", ko: "현재 스타일").into(),
            t!("Смешанный — части обоих", "Mixed — parts of both", ja: "混合 — 両方の要素", pt: "Misto — partes de ambos", zh: "混合 — 两者都有", cs: "Smíšený — části obou", es: "Mixto — partes de ambos", de: "Gemischt — Teile von beiden", fr: "Mixte — un peu des deux", tr: "Karışık — ikisinden de parçalar", tw: "混合 — 兩者都有", ko: "혼합 — 둘 다 일부").into(),
        ));
    }
    rows.push(head("Dynamic Island"));
    rows.extend([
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
    rows.extend((0..=10).map(switch));
    rows.extend([
        cycle(t!("Левый верхний угол", "Top-left corner", ja: "左上の角", pt: "Canto superior esquerdo", zh: "左上角", cs: "Levý horní roh", es: "Esquina superior izquierda", de: "Ecke oben links", fr: "Coin supérieur gauche", tr: "Sol üst köşe", tw: "左上角", ko: "왼쪽 위 모서리"), 50),
        cycle(t!("Правый верхний угол", "Top-right corner", ja: "右上の角", pt: "Canto superior direito", zh: "右上角", cs: "Pravý horní roh", es: "Esquina superior derecha", de: "Ecke oben rechts", fr: "Coin supérieur droit", tr: "Sağ üst köşe", tw: "右上角", ko: "오른쪽 위 모서리"), 51),
        cycle(t!("Левый нижний угол", "Bottom-left corner", ja: "左下の角", pt: "Canto inferior esquerdo", zh: "左下角", cs: "Levý dolní roh", es: "Esquina inferior izquierda", de: "Ecke unten links", fr: "Coin inférieur gauche", tr: "Sol alt köşe", tw: "左下角", ko: "왼쪽 아래 모서리"), 52),
        cycle(t!("Правый нижний угол", "Bottom-right corner", ja: "右下の角", pt: "Canto inferior direito", zh: "右下角", cs: "Pravý dolní roh", es: "Esquina inferior derecha", de: "Ecke unten rechts", fr: "Coin inférieur droit", tr: "Sağ alt köşe", tw: "右下角", ko: "오른쪽 아래 모서리"), 53),
        head(t!("Виджеты рабочего стола", "Desktop widgets", ja: "デスクトップ ウィジェット", pt: "Widgets da área de trabalho", zh: "桌面小组件", cs: "Widgety plochy", es: "Widgets del escritorio", de: "Desktop-Widgets", fr: "Widgets du bureau", tr: "Masaüstü widget'ları", tw: "桌面小工具", ko: "바탕 화면 위젯")),
    ]);
    rows.extend((20..=31).map(switch));
    rows.extend([
        Row::Item(
            t!("Город для погоды…", "Weather city…", ja: "天気の都市…", pt: "Cidade do tempo…", zh: "天气城市…", cs: "Město pro počasí…", es: "Ciudad del tiempo…", de: "Stadt für Wetter…", fr: "Ville météo…", tr: "Hava durumu şehri…", tw: "天氣城市…", ko: "날씨 도시…").into(),
            cfg.weather_place.clone(),
            Cmd::WeatherPlace,
        ),
        Row::Item(
            t!("Папка фото…", "Photo folder…", ja: "写真フォルダー…", pt: "Pasta de fotos…", zh: "照片文件夹…", cs: "Složka fotek…", es: "Carpeta de fotos…", de: "Fotoordner…", fr: "Dossier photos…", tr: "Fotoğraf klasörü…", tw: "照片資料夾…", ko: "사진 폴더…").into(),
            widgets_path().map(|p| read_bounded(&p)).and_then(|text| text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "photos").map(|(_, v)| v.trim().to_string())).unwrap_or_default(),
            Cmd::PhotoFolder,
        ),
        Row::Item(
            t!("Дата обратного отсчёта…", "Countdown date…", ja: "カウントダウンの日付…", pt: "Data da contagem…", zh: "倒计时日期…", cs: "Datum odpočtu…", es: "Fecha de la cuenta atrás…", de: "Countdown-Datum…", fr: "Date du compte à rebours…", tr: "Geri sayım tarihi…", tw: "倒數日期…", ko: "카운트다운 날짜…").into(),
            cfg.countdown_date.clone(),
            Cmd::CountdownDate,
        ),
        Row::Item(
            t!("Название события…", "Event name…", ja: "イベント名…", pt: "Nome do evento…", zh: "事件名称…", cs: "Název události…", es: "Nombre del evento…", de: "Ereignisname…", fr: "Nom de l'événement…", tr: "Etkinlik adı…", tw: "事件名稱…", ko: "이벤트 이름…").into(),
            cfg.countdown_label.clone(),
            Cmd::CountdownLabel,
        ),
        cycle(t!("Непрозрачность виджетов", "Widget opacity", ja: "ウィジェットの不透明度", pt: "Opacidade dos widgets", zh: "小组件不透明度", cs: "Neprůhlednost widgetů", es: "Opacidad de los widgets", de: "Widget-Deckkraft", fr: "Opacité des widgets", tr: "Widget opaklığı", tw: "小工具不透明度", ko: "위젯 불투명도"), 45),
        Row::Cycle(t!("Расположение виджетов", "Widget placement", ja: "ウィジェットの配置", pt: "Posição dos widgets", zh: "小组件位置", cs: "Umístění widgetů", es: "Posición de los widgets", de: "Widget-Platzierung", fr: "Placement des widgets", tr: "Widget yerleşimi", tw: "小工具位置", ko: "위젯 배치").into(), String::new(), Op::Personal(46)),
        Row::Switch(
            t!("Закрепить за значками", "Lock behind the icons", ja: "アイコンの後ろに固定", pt: "Bloquear atrás dos ícones", zh: "锁定在图标后面", cs: "Zamknout za ikonami", es: "Bloquear tras los iconos", de: "Hinter den Symbolen sperren", fr: "Verrouiller derrière les icônes", tr: "Simgelerin arkasına kilitle", tw: "鎖定在圖示後面", ko: "아이콘 뒤에 잠금").into(),
            Some(targets.iter().all(|&i| states[i].locked)),
            Op::Personal(60),
        ),
        Row::Switch(
            t!("Пропускать клики", "Click through", ja: "クリックを透過", pt: "Cliques atravessam", zh: "点击穿透", cs: "Kliknutí procházejí", es: "Los clics atraviesan", de: "Klicks durchlassen", fr: "Les clics traversent", tr: "Tıklamalar geçer", tw: "點擊穿透", ko: "클릭 통과").into(),
            Some(targets.iter().all(|&i| states[i].click_through)),
            Op::Personal(61),
        ),
        head(t!("Творческие виджеты", "Creative widgets", ja: "クリエイティブ ウィジェット", pt: "Widgets criativos", zh: "创意小组件", cs: "Kreativní widgety", es: "Widgets creativos", de: "Kreative Widgets", fr: "Widgets créatifs", tr: "Yaratıcı widget'lar", tw: "創意小工具", ko: "크리에이티브 위젯")),
    ]);
    rows.extend((80..=87).map(switch));
    rows.extend([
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
        head(t!("Материал панели задач", "Taskbar material", ja: "タスクバーの素材", pt: "Material da barra de tarefas", zh: "任务栏材质", cs: "Materiál hlavního panelu", es: "Material de la barra de tareas", de: "Taskleisten-Material", fr: "Matériau de la barre des tâches", tr: "Görev çubuğu malzemesi", tw: "工作列材質", ko: "작업 표시줄 재질")),
        cycle(t!("На рабочем столе", "On the desktop", ja: "デスクトップでは", pt: "Na área de trabalho", zh: "在桌面时", cs: "Na ploše", es: "En el escritorio", de: "Auf dem Desktop", fr: "Sur le bureau", tr: "Masaüstünde", tw: "在桌面時", ko: "바탕 화면에서"), 40),
        cycle(t!("С открытым окном", "With a window open", ja: "ウィンドウが開いている時", pt: "Com uma janela aberta", zh: "有窗口打开时", cs: "S otevřeným oknem", es: "Con una ventana abierta", de: "Mit offenem Fenster", fr: "Avec une fenêtre ouverte", tr: "Pencere açıkken", tw: "有視窗開啟時", ko: "창이 열려 있을 때"), 41),
        cycle(t!("С открытым Пуском", "With Start open", ja: "スタートが開いている時", pt: "Com o Iniciar aberto", zh: "开始菜单打开时", cs: "S otevřeným Startem", es: "Con Inicio abierto", de: "Mit offenem Start", fr: "Avec Démarrer ouvert", tr: "Başlat açıkken", tw: "開始功能表開啟時", ko: "시작이 열려 있을 때"), 42),
        cycle(t!("Непрозрачность эффекта", "Effect opacity", ja: "効果の不透明度", pt: "Opacidade do efeito", zh: "效果不透明度", cs: "Neprůhlednost efektu", es: "Opacidad del efecto", de: "Effekt-Deckkraft", fr: "Opacité de l'effet", tr: "Efekt opaklığı", tw: "效果不透明度", ko: "효과 불투명도"), 43),
        cycle(t!("Сила оттенка", "Tint strength", ja: "色の強さ", pt: "Intensidade da cor", zh: "着色强度", cs: "Síla tónu", es: "Intensidad del tinte", de: "Tönungsstärke", fr: "Force de la teinte", tr: "Renk gücü", tw: "著色強度", ko: "틴트 강도"), 44),
    ]);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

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
