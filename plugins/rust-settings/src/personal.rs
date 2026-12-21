//! Personalization beyond the look: desktop widgets, the taskbar material
//! and the macOS surfaces. Every switch writes the file the topbar actually
//! reads — `%ProgramData%\WinRust\personal.txt` for the switches and
//! `%APPDATA%\topbar-widgets.txt` for card placement — line by line, so
//! unknown keys and other choices in those files survive, and the result is
//! read back before the row is allowed to flip. The topbar reloads
//! personal.txt on the style broadcast (and by mtime every 5 s) and the
//! widget file once a second, so a change lands without a restart.
use super::*;
use winrust_common::personal::{BarEffect, HotCornerAction, PersonalConfig};

const DESK_NAMES: [&str; 12] = ["clock", "calendar", "weather", "note", "system", "photo", "agenda", "network", "analog-clock", "disk", "music", "countdown"];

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
        _ => "",
    }
}

pub(super) fn toggle(id: u8) {
    if id == 60 || id == 61 {
        toggle_desk_flag(id == 60);
        return;
    }
    let Some(key) = switch_key(id) else { return };
    let on = !switch_on(&cfg(), id);
    write_personal(&[(key, if on { "1".into() } else { "0".into() })]);
}

// ---------------------------------------------------------------- desk cards

#[derive(Clone, Copy)]
struct DeskState {
    on: bool,
    locked: bool,
    click_through: bool,
    monitor: usize,
    rx: i32,
    ry: i32,
    opacity: u8,
}

fn desk_default(i: usize) -> DeskState {
    let (rx, ry) = if i < 8 { (1000, (40 + i as i32 * 150).min(900)) } else { (0, 40 + (i as i32 - 8) * 220) };
    DeskState { on: false, locked: true, click_through: false, monitor: 0, rx, ry, opacity: 92 }
}

fn desk_states() -> [DeskState; 12] {
    let mut states: [DeskState; 12] = std::array::from_fn(desk_default);
    let text = widgets_path().map(|p| read_bounded(&p)).unwrap_or_default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let Some(name) = k.trim().strip_prefix("desk.") else { continue };
        let Some(i) = DESK_NAMES.iter().position(|n| *n == name) else { continue };
        let f: Vec<&str> = v.split(',').map(str::trim).collect();
        if f.len() < 7 {
            continue;
        }
        let n = |j: usize| f[j].parse::<i32>().unwrap_or(0);
        states[i] = DeskState {
            on: f[0] == "1",
            locked: f[1] == "1",
            click_through: f[2] == "1",
            monitor: n(3).clamp(0, 15) as usize,
            rx: n(4).clamp(0, 1000),
            ry: n(5).clamp(0, 1000),
            opacity: n(6).clamp(30, 100) as u8,
        };
    }
    states
}

fn desk_pairs(states: &[DeskState; 12]) -> Vec<(String, String)> {
    DESK_NAMES
        .iter()
        .zip(states)
        .map(|(name, s)| (format!("desk.{name}"), format!("{},{},{},{},{},{},{}", s.on as u8, s.locked as u8, s.click_through as u8, s.monitor, s.rx, s.ry, s.opacity)))
        .collect()
}

fn write_desk(states: &[DeskState; 12]) -> bool {
    let pairs = desk_pairs(states);
    let refs: Vec<(&str, String)> = pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    write_widgets(&refs)
}

/// Cards the layout rows act on: the ones switched on (either switch), or
/// every card when none is on yet, so the choice is ready when one appears.
fn layout_targets(cfg: &PersonalConfig, states: &[DeskState; 12]) -> Vec<usize> {
    let widget_ids = [21u8, 22, 23, 31, 24, 29, 28, 26, 20, 25, 27, 30]; // DESK_NAMES order
    let on: Vec<usize> = (0..12).filter(|&i| states[i].on || switch_on(cfg, widget_ids[i])).collect();
    if on.is_empty() { (0..12).collect() } else { on }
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
    let mut rows = vec![head(t!("Виджеты рабочего стола", "Desktop widgets", ja: "デスクトップ ウィジェット", pt: "Widgets da área de trabalho", zh: "桌面小组件", cs: "Widgety plochy", es: "Widgets del escritorio", de: "Desktop-Widgets", fr: "Widgets du bureau", tr: "Masaüstü widget'ları", tw: "桌面小工具", ko: "바탕 화면 위젯"))];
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
        head(t!("Материал панели задач", "Taskbar material", ja: "タスクバーの素材", pt: "Material da barra de tarefas", zh: "任务栏材质", cs: "Materiál hlavního panelu", es: "Material de la barra de tareas", de: "Taskleisten-Material", fr: "Matériau de la barre des tâches", tr: "Görev çubuğu malzemesi", tw: "工作列材質", ko: "작업 표시줄 재질")),
        cycle(t!("На рабочем столе", "On the desktop", ja: "デスクトップでは", pt: "Na área de trabalho", zh: "在桌面时", cs: "Na ploše", es: "En el escritorio", de: "Auf dem Desktop", fr: "Sur le bureau", tr: "Masaüstünde", tw: "在桌面時", ko: "바탕 화면에서"), 40),
        cycle(t!("С открытым окном", "With a window open", ja: "ウィンドウが開いている時", pt: "Com uma janela aberta", zh: "有窗口打开时", cs: "S otevřeným oknem", es: "Con una ventana abierta", de: "Mit offenem Fenster", fr: "Avec une fenêtre ouverte", tr: "Pencere açıkken", tw: "有視窗開啟時", ko: "창이 열려 있을 때"), 41),
        cycle(t!("С открытым Пуском", "With Start open", ja: "スタートが開いている時", pt: "Com o Iniciar aberto", zh: "开始菜单打开时", cs: "S otevřeným Startem", es: "Con Inicio abierto", de: "Mit offenem Start", fr: "Avec Démarrer ouvert", tr: "Başlat açıkken", tw: "開始功能表開啟時", ko: "시작이 열려 있을 때"), 42),
        cycle(t!("Непрозрачность эффекта", "Effect opacity", ja: "効果の不透明度", pt: "Opacidade do efeito", zh: "效果不透明度", cs: "Neprůhlednost efektu", es: "Opacidad del efecto", de: "Effekt-Deckkraft", fr: "Opacité de l'effet", tr: "Efekt opaklığı", tw: "效果不透明度", ko: "효과 불투명도"), 43),
        cycle(t!("Сила оттенка", "Tint strength", ja: "色の強さ", pt: "Intensidade da cor", zh: "着色强度", cs: "Síla tónu", es: "Intensidad del tinte", de: "Tönungsstärke", fr: "Force de la teinte", tr: "Renk gücü", tw: "著色強度", ko: "틴트 강도"), 44),
        head(t!("Стиль macOS", "macOS style", ja: "macOS スタイル", pt: "Estilo macOS", zh: "macOS 风格", cs: "Styl macOS", es: "Estilo macOS", de: "macOS-Stil", fr: "Style macOS", tr: "macOS stili", tw: "macOS 風格", ko: "macOS 스타일")),
    ]);
    rows.extend((0..=10).map(switch));
    rows.extend([
        cycle(t!("Левый верхний угол", "Top-left corner", ja: "左上の角", pt: "Canto superior esquerdo", zh: "左上角", cs: "Levý horní roh", es: "Esquina superior izquierda", de: "Ecke oben links", fr: "Coin supérieur gauche", tr: "Sol üst köşe", tw: "左上角", ko: "왼쪽 위 모서리"), 50),
        cycle(t!("Правый верхний угол", "Top-right corner", ja: "右上の角", pt: "Canto superior direito", zh: "右上角", cs: "Pravý horní roh", es: "Esquina superior derecha", de: "Ecke oben rechts", fr: "Coin supérieur droit", tr: "Sağ üst köşe", tw: "右上角", ko: "오른쪽 위 모서리"), 51),
        cycle(t!("Левый нижний угол", "Bottom-left corner", ja: "左下の角", pt: "Canto inferior esquerdo", zh: "左下角", cs: "Levý dolní roh", es: "Esquina inferior izquierda", de: "Ecke unten links", fr: "Coin inférieur gauche", tr: "Sol alt köşe", tw: "左下角", ko: "왼쪽 아래 모서리"), 52),
        cycle(t!("Правый нижний угол", "Bottom-right corner", ja: "右下の角", pt: "Canto inferior direito", zh: "右下角", cs: "Pravý dolní roh", es: "Esquina inferior derecha", de: "Ecke unten rechts", fr: "Coin inférieur droit", tr: "Sağ alt köşe", tw: "右下角", ko: "오른쪽 아래 모서리"), 53),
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
        let mut states: [DeskState; 12] = std::array::from_fn(desk_default);
        states[10].on = true;
        states[10].opacity = 70;
        let pairs = desk_pairs(&states);
        assert_eq!(pairs.len(), 12);
        assert_eq!(pairs[10].0, "desk.music");
        assert!(pairs[10].1.starts_with("1,1,0,"));
        assert!(pairs[10].1.ends_with(",70"));
    }
}
