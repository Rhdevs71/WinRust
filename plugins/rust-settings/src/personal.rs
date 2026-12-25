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
use winrust_common::personal::{BarEffect, HotCornerAction, PersonalConfig, TaskbarType};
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

// ---------------------------------------------------------------- island tabs
//
// The open island's tab frame (common::island_tabs): its switches are plain
// personal.txt keys, all off by default, so a fresh desktop runs no timer
// or polling for them. These rows are the discoverable way to turn them
// on; nothing here needs a hand edit, and every save is the same
// line-editing write that keeps unknown keys in the file.

fn tab_cfg() -> winrust_common::island_tabs::TabConfig {
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    winrust_common::island_tabs::parse_tab_config(&text)
}

/// The ready tab orders the row offers; a hand-written order that matches
/// none of them shows as no preset picked, and the per-tab switches below
/// still describe it exactly.
const TAB_ORDER_PRESETS: [&str; 5] = [
    "music,prayer,today,timer,tools,control,system",
    "prayer,today,music,timer,tools,control,system",
    "music,today,timer",
    "today,timer,tools,control,system,music",
    "music,today,timer,tools,control,system",
];

fn tab_order_names() -> [&'static str; 5] {
    [
        t!("Все вкладки", "All tabs", ja: "すべてのタブ", pt: "Todas as abas", zh: "全部标签", cs: "Všechny karty", es: "Todas las pestañas", de: "Alle Tabs", fr: "Tous les onglets", tr: "Tüm sekmeler", tw: "全部分頁", ko: "모든 탭"),
        t!("Сначала молитва", "Prayer first", ja: "祈りを先に", pt: "Oração primeiro", zh: "祈祷优先", cs: "Modlitba první", es: "Oración primero", de: "Gebet zuerst", fr: "Prière d'abord", tr: "Önce namaz", tw: "祈禱優先", ko: "기도 먼저"),
        t!("Минимум: музыка, сегодня, таймер", "Minimal: music, today, timer", ja: "最小: 音楽・今日・タイマー", pt: "Mínimo: música, hoje, temporizador", zh: "极简：音乐、今天、计时器", cs: "Minimum: hudba, dnes, časovač", es: "Mínimo: música, hoy, temporizador", de: "Minimal: Musik, heute, Timer", fr: "Minimal : musique, aujourd'hui, minuteur", tr: "En az: müzik, bugün, zamanlayıcı", tw: "極簡：音樂、今天、計時器", ko: "최소: 음악, 오늘, 타이머"),
        t!("Работа", "Work", ja: "仕事", pt: "Trabalho", zh: "工作", cs: "Práce", es: "Trabajo", de: "Arbeit", fr: "Travail", tr: "İş", tw: "工作", ko: "업무"),
        t!("Без вкладки молитвы", "Without the prayer tab", ja: "祈りタブなし", pt: "Sem a aba de oração", zh: "不含祈祷标签", cs: "Bez karty modlitby", es: "Sin la pestaña de oración", de: "Ohne Gebets-Tab", fr: "Sans l'onglet prière", tr: "Namaz sekmesi olmadan", tw: "不含祈禱分頁", ko: "기도 탭 없이"),
    ]
}

fn tab_name(tab: winrust_common::island_tabs::Tab) -> &'static str {
    use winrust_common::island_tabs::Tab;
    match tab {
        Tab::Music => t!("Вкладка «Музыка»", "Music tab", ja: "音楽タブ", pt: "Aba de música", zh: "音乐标签", cs: "Karta Hudba", es: "Pestaña de música", de: "Musik-Tab", fr: "Onglet musique", tr: "Müzik sekmesi", tw: "音樂分頁", ko: "음악 탭"),
        Tab::Prayer => t!("Вкладка «Молитва»", "Prayer tab", ja: "祈りタブ", pt: "Aba de oração", zh: "祈祷标签", cs: "Karta Modlitba", es: "Pestaña de oración", de: "Gebets-Tab", fr: "Onglet prière", tr: "Namaz sekmesi", tw: "祈禱分頁", ko: "기도 탭"),
        Tab::Today => t!("Вкладка «Сегодня»", "Today tab", ja: "今日タブ", pt: "Aba de hoje", zh: "今天标签", cs: "Karta Dnes", es: "Pestaña de hoy", de: "Heute-Tab", fr: "Onglet aujourd'hui", tr: "Bugün sekmesi", tw: "今天分頁", ko: "오늘 탭"),
        Tab::Timer => t!("Вкладка «Таймер»", "Timer tab", ja: "タイマータブ", pt: "Aba do temporizador", zh: "计时器标签", cs: "Karta Časovač", es: "Pestaña del temporizador", de: "Timer-Tab", fr: "Onglet minuteur", tr: "Zamanlayıcı sekmesi", tw: "計時器分頁", ko: "타이머 탭"),
        Tab::Tools => t!("Вкладка «Инструменты»", "Tools tab", ja: "ツールタブ", pt: "Aba de ferramentas", zh: "工具标签", cs: "Karta Nástroje", es: "Pestaña de herramientas", de: "Werkzeuge-Tab", fr: "Onglet outils", tr: "Araçlar sekmesi", tw: "工具分頁", ko: "도구 탭"),
        Tab::Control => t!("Вкладка «Управление»", "Control tab", ja: "コントロールタブ", pt: "Aba de controle", zh: "控制标签", cs: "Karta Ovládání", es: "Pestaña de control", de: "Steuerungs-Tab", fr: "Onglet contrôle", tr: "Kontrol sekmesi", tw: "控制分頁", ko: "제어 탭"),
        Tab::System => t!("Вкладка «Система»", "System tab", ja: "システムタブ", pt: "Aba do sistema", zh: "系统标签", cs: "Karta Systém", es: "Pestaña del sistema", de: "System-Tab", fr: "Onglet système", tr: "Sistem sekmesi", tw: "系統分頁", ko: "시스템 탭"),
    }
}

/// The order as the file stores it, from the enabled tabs in their order.
fn tab_order_text(order: &[winrust_common::island_tabs::Tab]) -> String {
    order.iter().map(|t| t.key()).collect::<Vec<_>>().join(",")
}

/// One tab switched on (at the end of the order) or off. The last tab
/// cannot go: an empty order in the file means "not set", which the
/// island reads as every tab, so removing it would switch everything on.
fn tab_order_toggled(order: &[winrust_common::island_tabs::Tab], tab: winrust_common::island_tabs::Tab) -> Vec<winrust_common::island_tabs::Tab> {
    if order.contains(&tab) {
        if order.len() <= 1 {
            order.to_vec()
        } else {
            order.iter().copied().filter(|t| *t != tab).collect()
        }
    } else {
        let mut out = order.to_vec();
        out.push(tab);
        out
    }
}

fn tab_toggle(id: u8) {
    let cfg = tab_cfg();
    let flag = |on: bool| if on { "0".to_string() } else { "1".to_string() };
    match id {
        150 => {
            write_personal(&[("island-tabs", flag(cfg.tabs_on))]);
        }
        151 => {
            write_personal(&[("island-prayer-notify", flag(cfg.prayer_notify))]);
        }
        152 => {
            write_personal(&[("island-meeting", flag(cfg.meeting_mode))]);
        }
        153 => {
            write_personal(&[("island-otp", flag(cfg.otp_copy))]);
        }
        154 => {
            write_personal(&[("island-update-check", flag(cfg.update_check))]);
        }
        160..=166 => {
            let tab = winrust_common::island_tabs::Tab::ALL[(id - 160) as usize];
            let order = tab_order_toggled(&cfg.order, tab);
            write_personal(&[("island-tab-order", tab_order_text(&order))]);
        }
        _ => {}
    }
}

/// The island-tab rows, under the Dynamic Island group: the frame itself,
/// its order (ready orders plus one switch per tab), and the quiet-by-
/// default extras. Every row writes the key the island reads.
fn tab_rows() -> Vec<Row> {
    let cfg = tab_cfg();
    let order = tab_order_text(&cfg.order);
    let preset = TAB_ORDER_PRESETS.iter().position(|p| *p == order);
    let mut rows = vec![
        Row::Header(t!("Вкладки острова", "Island tabs", ja: "アイランドのタブ", pt: "Abas da ilha", zh: "灵动岛标签", cs: "Karty ostrova", es: "Pestañas de la isla", de: "Insel-Tabs", fr: "Onglets de l'île", tr: "Ada sekmeleri", tw: "靈動島分頁", ko: "아일랜드 탭").into()),
        Row::Switch(
            t!("Вкладки в открытом острове", "Tabs in the open island", ja: "開いたアイランドのタブ", pt: "Abas na ilha aberta", zh: "展开灵动岛中的标签", cs: "Karty v otevřeném ostrově", es: "Pestañas en la isla abierta", de: "Tabs in der offenen Insel", fr: "Onglets dans l'île ouverte", tr: "Açık adada sekmeler", tw: "展開靈動島中的分頁", ko: "펼친 아일랜드의 탭").into(),
            Some(cfg.tabs_on),
            Op::Personal(150),
        ),
        Row::Cycle(
            t!("Порядок вкладок", "Tab order", ja: "タブの順序", pt: "Ordem das abas", zh: "标签顺序", cs: "Pořadí karet", es: "Orden de las pestañas", de: "Tab-Reihenfolge", fr: "Ordre des onglets", tr: "Sekme sırası", tw: "分頁順序", ko: "탭 순서").into(),
            preset.map(|i| tab_order_names()[i].to_string()).unwrap_or_default(),
            Op::Personal(155),
        ),
    ];
    for (i, tab) in winrust_common::island_tabs::Tab::ALL.iter().enumerate() {
        rows.push(Row::Switch(tab_name(*tab).into(), Some(cfg.order.contains(tab)), Op::Personal(160 + i as u8)));
    }
    rows.extend([
        Row::Switch(
            t!("Напоминание о молитве", "Prayer reminder", ja: "祈りのリマインダー", pt: "Lembrete de oração", zh: "祈祷提醒", cs: "Připomínka modlitby", es: "Recordatorio de oración", de: "Gebetserinnerung", fr: "Rappel de prière", tr: "Namaz hatırlatıcısı", tw: "祈禱提醒", ko: "기도 알림").into(),
            Some(cfg.prayer_notify),
            Op::Personal(151),
        ),
        Row::Switch(
            t!("Режим встречи", "Meeting mode", ja: "会議モード", pt: "Modo de reunião", zh: "会议模式", cs: "Režim schůzky", es: "Modo de reunión", de: "Besprechungsmodus", fr: "Mode réunion", tr: "Toplantı modu", tw: "會議模式", ko: "회의 모드").into(),
            Some(cfg.meeting_mode),
            Op::Personal(152),
        ),
        Row::Switch(
            t!("Код из уведомления одним нажатием", "One-tap code from a notification", ja: "通知のコードをワンタップで", pt: "Código da notificação com um toque", zh: "一键复制通知中的验证码", cs: "Kód z oznámení jedním klepnutím", es: "Código de la notificación con un toque", de: "Code aus der Mitteilung mit einem Tipp", fr: "Code de la notification en un toucher", tr: "Bildirimdeki kod tek dokunuşla", tw: "一鍵複製通知中的驗證碼", ko: "알림의 코드를 한 번의 탭으로").into(),
            Some(cfg.otp_copy),
            Op::Personal(153),
        ),
        Row::Switch(
            t!("Проверка обновлений на острове", "Update check on the island", ja: "アイランドで更新確認", pt: "Verificação de atualizações na ilha", zh: "在灵动岛上检查更新", cs: "Kontrola aktualizací na ostrově", es: "Comprobación de actualizaciones en la isla", de: "Update-Prüfung auf der Insel", fr: "Vérification des mises à jour sur l'île", tr: "Adada güncelleme denetimi", tw: "在靈動島上檢查更新", ko: "아일랜드에서 업데이트 확인").into(),
            Some(cfg.update_check),
            Op::Personal(154),
        ),
    ]);
    rows
}


// ---------------------------------------------------------------- dictation
//
// Live dictation (common::dictation): off by default, and off means
// the topbar opens no microphone and runs no recogniser — the island
// button only points here. The language follows the UI language
// until one of the 13 is picked; whether Windows can dictate in it
// is the topbar's honest check at start, not a promise made here.
// Templates never control these keys: a look must not switch a
// microphone on.

fn dictation_cfg() -> winrust_common::dictation::DictationConfig {
    winrust_common::dictation::parse_dictation_config(&personal_text())
}

fn dictation_lang_names() -> Vec<String> {
    let mut names = vec![t!("Как язык интерфейса", "Same as the interface", ja: "インターフェースと同じ", pt: "Igual à interface", zh: "与界面语言相同", cs: "Jako jazyk rozhraní", es: "Como la interfaz", de: "Wie die Oberfläche", fr: "Comme l'interface", tr: "Arayüzle aynı", tw: "與介面語言相同", ko: "인터페이스와 동일", id: "Sama seperti antarmuka").to_string()];
    names.extend(winrust_common::dictation::ALL_LANGS.iter().map(|l| {
        format!("{} ({})", l.name(), winrust_common::dictation::bcp47(*l))
    }));
    names
}

fn dictation_rows() -> Vec<Row> {
    let cfg = dictation_cfg();
    vec![
        Row::Header(t!("Диктовка", "Dictation", ja: "音声入力", pt: "Ditado", zh: "听写", cs: "Diktování", es: "Dictado", de: "Diktat", fr: "Dictée", tr: "Dikte", tw: "聽寫", ko: "받아쓰기", id: "Dikte").into()),
        Row::Switch(
            t!("Диктовка с острова", "Dictation from the island", ja: "アイランドから音声入力", pt: "Ditado pela ilha", zh: "从灵动岛听写", cs: "Diktování z ostrova", es: "Dictado desde la isla", de: "Diktat von der Insel", fr: "Dictée depuis l'île", tr: "Adadan dikte", tw: "從靈動島聽寫", ko: "아일랜드에서 받아쓰기", id: "Dikte dari island").into(),
            Some(cfg.enabled),
            Op::Personal(158),
        ),
        Row::Cycle(
            t!("Язык диктовки", "Dictation language", ja: "音声入力の言語", pt: "Idioma do ditado", zh: "听写语言", cs: "Jazyk diktování", es: "Idioma del dictado", de: "Diktatsprache", fr: "Langue de dictée", tr: "Dikte dili", tw: "聽寫語言", ko: "받아쓰기 언어", id: "Bahasa dikte").into(),
            value(159),
            Op::Personal(159),
        ),
        Row::Info(
            t!("Микрофон только по нажатию", "Microphone only on press", ja: "マイクは押したときだけ", pt: "Microfone só ao pressionar", zh: "仅按下时使用麦克风", cs: "Mikrofon jen po stisknutí", es: "Micrófono solo al pulsar", de: "Mikrofon nur auf Druck", fr: "Micro uniquement sur pression", tr: "Mikrofon yalnızca basınca", tw: "僅按下時使用麥克風", ko: "누를 때만 마이크", id: "Mikrofon hanya saat ditekan").into(),
            t!("выкл — микрофона нет", "off means no microphone", ja: "オフではマイクなし", pt: "desligado, sem microfone", zh: "关闭即不用麦克风", cs: "vypnuto znamená bez mikrofonu", es: "apagado, sin micrófono", de: "aus heißt kein Mikrofon", fr: "désactivé, pas de micro", tr: "kapalıysa mikrofon yok", tw: "關閉即不用麥克風", ko: "꺼짐이면 마이크 없음", id: "mati berarti tanpa mikrofon").into(),
        ),
    ]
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

/// Whether a desktop card is really on screen: the topbar shows it when
/// either switch is on — the personal.txt `widget-*` key these rows write,
/// or the card's own `desk.<name>` on flag (the bar settings and templates
/// write that one). A row that read only its own key showed off for a card
/// standing on the desktop, and toggling it then flipped the key without
/// hiding the card. The row state and the toggle both use this, and the
/// toggle writes both switches to the same value.
fn widget_visible(cfg: &PersonalConfig, states: &[DeskState; 20], id: u8) -> bool {
    switch_on(cfg, id)
        || DESK_SWITCH_IDS.iter().position(|&s| s == id).is_some_and(|i| states[i].on)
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

/// A switch click. Manual edits are reported to the ownership ledger
/// (a key edited by hand during a theme/profile becomes user-owned);
/// mood clicks are layer applies, not manual edits; a dock preset is a
/// manual choice and pins the keys it sets.
pub(super) fn toggle(id: u8) {
    if matches!(id, 124..=127) {
        // a ready-made dock is the user's own choice, not a layer: pin
        // every key it sets (menu bar and taskbar type included, or a
        // later theme's observe would pin them as a stray edit), so a
        // strip theme/profile switch or profile-off does not overwrite
        // or restore it away. A dock-carrying template still wins its
        // dock identity over these pins. Clicking the active preset
        // rolls back to the manual dock from before it, and that
        // restored dock is pinned the same way. The marker itself is
        // derived state: a stale pin on it is released, never kept.
        toggle_inner(id);
        release_derived_pins();
        pin_keys(&[
            "@style", "@side", "@bar-size", "@icon-size", "@align-left",
            "@start-left", "@autohide", "@floating", "@indicator",
            "macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar",
            "taskbar-type", "dock-max-scale", "dock-radius",
        ]);
        return;
    }
    if matches!(id, 217..=224 | 230..=234) {
        toggle_inner(id);
        return;
    }
    let before = current_values();
    toggle_inner(id);
    note_manual_diff(&before);
}

fn toggle_inner(id: u8) {
    if matches!(id, 212 | 215) {
        free_toggle(id);
        return;
    }
    if matches!(id, 130 | 135 | 140 | 144 | 146 | 147 | 148) {
        pet_toggle(id);
        return;
    }
    if matches!(id, 150..=154 | 160..=166) {
        tab_toggle(id);
        return;
    }
    if id == 158 {
        // the dictation toggle the island reads: off stops a live
        // session too (the engine re-reads this key while running)
        let cfg = dictation_cfg();
        write_personal(&[("dictation", if cfg.enabled { "0".into() } else { "1".into() })]);
        return;
    }
    if matches!(id, 170 | 175 | 179 | 184) {
        dock_widget_toggle(id);
        return;
    }
    if matches!(id, 217..=224) {
        pick_pet_wallpaper((id - 217) as usize);
        return;
    }
    if matches!(id, 230..=234) {
        // a mood applies whole; clicking the mood that is on (or the Off
        // row) turns it off again and restores the manual state from
        // before the profile, keeping manual edits made during it
        if id == MOOD_OFF_ID || cfg().mood_profile == Some(MoodProfile::ALL[(id - 230) as usize]) {
            mood_off();
        } else {
            apply_mood(MoodProfile::ALL[(id - 230) as usize]);
        }
        return;
    }
    if matches!(id, 240..=249) {
        dock_tile_toggle(id);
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
        // the ready-made docks; clicking the active one turns it off
        // and rolls back to the manual dock from before it
        124..=127 => {
            toggle_dock_preset(&dock_presets()[(id - 124) as usize]);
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
    // a desktop card has two switches (this key and its desk.<name> flag)
    // and the topbar honours either: flip from the visible state and write
    // both, or the row and the desktop disagree about the same card
    if let Some(i) = DESK_SWITCH_IDS.iter().position(|&s| s == id) {
        let on = !widget_visible(&cfg(), &desk_states(), id);
        let mut states = desk_states();
        states[i].on = on;
        if write_desk(&states) {
            write_personal(&[(key, if on { "1".into() } else { "0".into() })]);
        }
        return;
    }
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

// Row ids 250..=253 are the island HUD and recorder rows: who shows the
// volume/brightness HUD (`island-hud`, common::hud) and the shape of a
// recording (`island-record-*`, common::record). Both live in
// personal.txt, where the topbar reads them; the choice lists stay inside
// the clamps the topbar's parsers apply, and each list carries the
// parser's default, so an untouched desktop reads back exactly.
const HUD_VALUES: [&str; 3] = ["auto", "island", "system"];
const RECORD_FPS: [u32; 6] = [5, 10, 15, 20, 24, 30];
const RECORD_WIDTHS: [u32; 7] = [640, 854, 1280, 1600, 1920, 2560, 3840];
const RECORD_QUALITIES: [u32; 6] = [40, 55, 70, 80, 90, 95];

fn personal_text() -> String {
    personal_path().map(|p| read_bounded(&p)).unwrap_or_default()
}

fn hud_mode() -> winrust_common::hud::HudMode {
    winrust_common::hud::parse_hud_mode(&personal_text())
}

fn record_cfg() -> winrust_common::record::RecordConfig {
    winrust_common::record::parse_record_config(&personal_text())
}

/// Who shows the volume/brightness HUD (`island-hud` auto/island/system,
/// in `HUD_VALUES` order).
fn island_hud_names() -> [&'static str; 3] {
    [
        t!("Авто (без двойного HUD)", "Auto (no double HUD)", ja: "自動（二重表示なし）", pt: "Automático (sem HUD duplo)", zh: "自动（避免双重提示）", cs: "Automaticky (bez dvojího HUD)", es: "Automático (sin HUD doble)", de: "Automatisch (kein doppeltes HUD)", fr: "Automatique (pas de double HUD)", tr: "Otomatik (çift HUD yok)", tw: "自動（避免雙重提示）", ko: "자동(중복 HUD 없음)", id: "Otomatis (tanpa HUD ganda)"),
        t!("Всегда остров", "Island always", ja: "常にアイランド", pt: "Sempre a ilha", zh: "始终灵动岛", cs: "Vždy ostrov", es: "Siempre la isla", de: "Immer die Insel", fr: "Toujours l'île", tr: "Her zaman ada", tw: "始終靈動島", ko: "항상 아일랜드", id: "Selalu island"),
        t!("Всегда Windows", "Windows always", ja: "常に Windows", pt: "Sempre o Windows", zh: "始终 Windows", cs: "Vždy Windows", es: "Siempre Windows", de: "Immer Windows", fr: "Toujours Windows", tr: "Her zaman Windows", tw: "始終 Windows", ko: "항상 Windows", id: "Selalu Windows"),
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
    if matches!(id, 196..=198 | 225..=229 | 235..=239 | 254 | 255) {
        return tepi_choices(id);
    }
    if matches!(id, 210..=216) {
        return free_choices(id);
    }
    if matches!(id, 131..=134 | 141..=143 | 145 | 149 | 156 | 157) {
        return pet_choices(id);
    }
    if matches!(id, 171..=174 | 176..=178 | 180..=195) {
        return dock_widget_choices(id);
    }
    if id == 159 {
        let cfg = dictation_cfg();
        let cur = cfg.lang.map(|l| {
            1 + winrust_common::dictation::ALL_LANGS.iter().position(|x| *x == l).unwrap_or(0)
        }).unwrap_or(0);
        return Some((dictation_lang_names(), Some(cur)));
    }
    if id == 155 {
        let order = tab_order_text(&tab_cfg().order);
        return Some((
            tab_order_names().iter().map(|s| s.to_string()).collect(),
            TAB_ORDER_PRESETS.iter().position(|p| *p == order),
        ));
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
        250 => (
            island_hud_names().iter().map(|s| s.to_string()).collect(),
            Some(match hud_mode() {
                winrust_common::hud::HudMode::Auto => 0,
                winrust_common::hud::HudMode::Island => 1,
                winrust_common::hud::HudMode::System => 2,
            }),
        ),
        251 => (RECORD_FPS.iter().map(|v| format!("{v} fps")).collect(), RECORD_FPS.iter().position(|v| *v == record_cfg().fps)),
        252 => (RECORD_WIDTHS.iter().map(|v| format!("{v} px")).collect(), RECORD_WIDTHS.iter().position(|v| *v == record_cfg().max_width)),
        253 => (RECORD_QUALITIES.iter().map(|v| format!("{v} %")).collect(), RECORD_QUALITIES.iter().position(|v| *v == record_cfg().quality)),
        120 => (DOCK_SCALES.iter().map(|v| format!("{v} %")).collect(), DOCK_SCALES.iter().position(|v| *v == cfg.dock_max_scale_pct)),
        121 => (DOCK_RADII.iter().map(|v| format!("{v} px")).collect(), DOCK_RADII.iter().position(|v| *v == cfg.dock_radius_px)),
        122 => (indicator_names().iter().map(|s| s.to_string()).collect(), Some(indicator_value().min(3) as usize)),
        123 => (vec![
            t!("Волна — соседи сдвигаются", "Wave — neighbours move", ja: "波 — 隣が動く", pt: "Onda — vizinhos se movem", zh: "波浪 — 邻居移动", cs: "Vlna — sousedé se posouvají", es: "Onda — los vecinos se mueven", de: "Welle — Nachbarn bewegen sich", fr: "Vague — les voisins bougent", tr: "Dalga — komşular kayar", tw: "波浪 — 鄰居移動", ko: "파도 — 이웃이 움직임", id: "Gelombang — tetangga bergeser").into(),
            t!("На месте — соседи стоят", "In place — neighbours stay", ja: "その場 — 隣は止まる", pt: "No lugar — vizinhos ficam", zh: "原地 — 邻居不动", cs: "Na místě — sousedé stojí", es: "En el sitio — los vecinos quedan", de: "An Ort — Nachbarn bleiben", fr: "Sur place — les voisins restent", tr: "Yerinde — komşular durur", tw: "原地 — 鄰居不動", ko: "제자리 — 이웃은 그대로", id: "Di tempat — tetangga diam").into(),
        ], Some(usize::from(cfg.dock_magnification_inplace))),
        129 => (taskbar_type_names().iter().map(|s| s.to_string()).collect(), TaskbarType::ALL.iter().position(|t| *t == cfg.taskbar_type)),
        _ => return None,
    })
}

/// A picker choice, reported to the ownership ledger like `toggle`.
pub(super) fn choose(id: u8, i: usize) {
    let before = current_values();
    choose_inner(id, i);
    note_manual_diff(&before);
}

fn choose_inner(id: u8, i: usize) {
    if matches!(id, 196..=198 | 225..=229 | 235..=239 | 254 | 255) {
        tepi_choose(id, i);
        return;
    }
    if matches!(id, 210..=216) {
        free_choose(id, i);
        return;
    }
    if matches!(id, 131..=134 | 141..=143 | 145 | 149 | 156 | 157) {
        pet_choose(id, i);
        return;
    }
    if matches!(id, 171..=174 | 176..=178 | 180..=195) {
        dock_widget_choose(id, i);
        return;
    }
    if id == 159 {
        let value = if i == 0 {
            "auto".to_string()
        } else {
            match winrust_common::dictation::ALL_LANGS.get(i - 1) {
                Some(l) => winrust_common::dictation::lang_code(*l).to_string(),
                None => return,
            }
        };
        write_personal(&[("dictation-lang", value)]);
        return;
    }
    if id == 155 {
        if let Some(preset) = TAB_ORDER_PRESETS.get(i) {
            write_personal(&[("island-tab-order", preset.to_string())]);
        }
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
        250 => {
            if let Some(v) = HUD_VALUES.get(i) {
                write_personal(&[("island-hud", v.to_string())]);
            }
        }
        251 => {
            if let Some(v) = RECORD_FPS.get(i) {
                write_personal(&[("island-record-fps", v.to_string())]);
            }
        }
        252 => {
            if let Some(v) = RECORD_WIDTHS.get(i) {
                write_personal(&[("island-record-width", v.to_string())]);
            }
        }
        253 => {
            if let Some(v) = RECORD_QUALITIES.get(i) {
                write_personal(&[("island-record-quality", v.to_string())]);
            }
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
        123 => {
            write_personal(&[("dock-magnification-mode", if i == 1 { "inplace".into() } else { "wave".into() })]);
        }
        129 => {
            if let Some(pairs) = taskbar_type_pairs(i) {
                write_personal(&pairs);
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
        156 | 157 => (
            vec![t!("Изменить…", "Edit…", ja: "編集…", pt: "Editar…", zh: "编辑…", cs: "Upravit…", es: "Editar…", de: "Bearbeiten…", fr: "Modifier…", tr: "Düzenle…", tw: "編輯…", ko: "편집…").to_string()],
            Some(0),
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
        156 => {
            let title = t!("Имя питомца", "Pet name", ja: "ペットの名前", pt: "Nome do animal", zh: "宠物名字", cs: "Jméno mazlíčka", es: "Nombre de la mascota", de: "Name des Haustiers", fr: "Nom de l'animal", tr: "Evcil hayvanın adı", tw: "寵物名字", ko: "반려동물 이름");
            if let Some(name) = ask_text(title, &cfg.name) {
                set_pet_name(&name);
                ping();
            }
        }
        157 => {
            let title = t!("Разрешённые программы, через запятую", "Allowed programs, comma separated", ja: "許可するプログラム（カンマ区切り）", pt: "Programas permitidos, separados por vírgula", zh: "允许的程序，用逗号分隔", cs: "Povolené programy, oddělené čárkou", es: "Programas permitidos, separados por comas", de: "Erlaubte Programme, durch Kommas getrennt", fr: "Programmes autorisés, séparés par des virgules", tr: "İzin verilen programlar, virgülle ayrılmış", tw: "允許的程式，以逗號分隔", ko: "허용된 프로그램, 쉼표로 구분");
            if let Some(list) = ask_text(title, &focus.allow) {
                set_focus_allow(&list);
                ping();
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

/// A pet name as it may be stored: trimmed, no control characters, one
/// card line long. Empty is honest — the island then shows the species
/// word instead of an invented name.
fn clean_pet_name(v: &str) -> String {
    v.trim().chars().filter(|c| !c.is_control()).take(24).collect::<String>().trim().to_string()
}

/// The allowed-program list as it may be stored: comma-separated file-name
/// or title fragments, each trimmed and bounded, duplicates dropped, the
/// whole list inside the 300 characters the reader keeps. Empty means
/// everything is allowed except the block list.
fn clean_allow_list(v: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for part in v.split([',', ';', '\n']) {
        let part: String = part.trim().chars().filter(|c| !c.is_control() && *c != '=').take(64).collect();
        let part = part.trim().to_string();
        if !part.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&part)) {
            out.push(part);
        }
    }
    out.join(",").chars().take(300).collect()
}

pub(super) fn set_pet_name(name: &str) -> bool {
    let mut cfg = pet_cfg();
    cfg.name = clean_pet_name(name);
    write_pet(&cfg)
}

pub(super) fn set_focus_allow(list: &str) -> bool {
    let mut focus = pet_focus_cfg();
    focus.allow = clean_allow_list(list);
    write_pet_focus(&focus)
}

// A small modal text dialog for the two free-text rows (the pet's name and
// the allowed-program list), built from the same EDIT control the prompt
// bar uses. It lives here because the prompt bar's kinds are fixed in
// prompts.rs; the dialog is modal to the Settings window, Enter saves,
// Esc cancels, and nothing is written until Save.
thread_local! {
    static TEXT_EDIT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn text_dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                match wp & 0xFFFF {
                    1 => {
                        // IDOK: keep the field's text, then close
                        let ed = GetDlgItem(hwnd, 100);
                        if !ed.is_null() {
                            let mut buf = vec![0u16; 320];
                            let n = GetWindowTextW(ed, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                            TEXT_EDIT.with_borrow_mut(|r| *r = Some(String::from_utf16_lossy(&buf[..n])));
                        }
                        DestroyWindow(hwnd);
                        0
                    }
                    2 => {
                        DestroyWindow(hwnd); // IDCANCEL: nothing kept
                        0
                    }
                    _ => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Asks for one line of text, prefilled with `initial`; None when the
/// dialog is cancelled or cannot open.
fn ask_text(title: &str, initial: &str) -> Option<String> {
    unsafe {
        let owner = MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
        let inst = GetModuleHandleW(null());
        let class = wide("WinRustPersonalText");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(text_dialog_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as isize as _,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc); // already registered after the first dialog: fine
        let (dpi, font) = APP.with_borrow(|a| (a.dpi, a.fonts[0]));
        let p = |n: i32| n * dpi.max(96) / 96;
        let (w, h) = (p(420), p(150));
        let mut rc: RECT = std::mem::zeroed();
        if !owner.is_null() {
            GetWindowRect(owner, &mut rc);
        }
        let (x, y) = ((rc.left + rc.right - w) / 2, (rc.top + rc.bottom - h) / 2);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            x.max(0),
            y.max(0),
            w,
            h,
            owner,
            null_mut(),
            inst,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let edit = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            wide("EDIT").as_ptr(),
            wide(initial).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            p(16),
            p(20),
            w - p(32),
            p(32),
            hwnd,
            100 as HMENU,
            inst,
            null(),
        );
        let save = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(t!("Сохранить", "Save", ja: "保存", pt: "Salvar", zh: "保存", cs: "Uložit", es: "Guardar", de: "Speichern", fr: "Enregistrer", tr: "Kaydet", tw: "儲存", ko: "저장")).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            w - p(208),
            p(72),
            p(88),
            p(32),
            hwnd,
            1 as HMENU,
            inst,
            null(),
        );
        let cancel = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소")).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            w - p(104),
            p(72),
            p(88),
            p(32),
            hwnd,
            2 as HMENU,
            inst,
            null(),
        );
        for child in [edit, save, cancel] {
            if !child.is_null() {
                SendMessageW(child, WM_SETFONT, font as usize, 0);
            }
        }
        if !edit.is_null() {
            SendMessageW(edit, EM_LIMITTEXT, 300, 0);
            SendMessageW(edit, EM_SETSEL, 0, -1);
        }
        TEXT_EDIT.with_borrow_mut(|r| *r = None);
        if !owner.is_null() {
            EnableWindow(owner, 0);
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if !edit.is_null() {
            SetFocus(edit);
        }
        let mut msg: MSG = std::mem::zeroed();
        while IsWindow(hwnd) != 0 && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !owner.is_null() {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
            SetFocus(owner);
        }
        TEXT_EDIT.with_borrow_mut(|r| r.take())
    }
}


// ---------------------------------------------------------------- dock widgets

fn dock_cfg() -> winrust_common::dock_widgets::DockWidgets {
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    winrust_common::dock_widgets::DockWidgets::from_personal_text(&text)
}

fn write_dock(cfg: &winrust_common::dock_widgets::DockWidgets) {
    write_personal(&cfg.to_pairs());
}

fn today_days() -> i64 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    secs.div_euclid(86400)
}

fn dock_widget_toggle(id: u8) {
    let mut cfg = dock_cfg();
    match id {
        170 => {
            cfg.countdown_on = !cfg.countdown_on;
            if cfg.countdown_on && cfg.countdowns.is_empty() {
                cfg.countdowns.push(winrust_common::dock_widgets::Countdown {
                    label: t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").into(),
                    target: today_days() + 30,
                    start: today_days(),
                });
            }
        }
        175 => {
            cfg.habit_on = !cfg.habit_on;
            if cfg.habit_on && cfg.habit_names.is_empty() {
                cfg.habit_names.push(t!("Читать", "Read", ja: "読書", pt: "Ler", zh: "阅读", cs: "Číst", es: "Leer", de: "Lesen", fr: "Lire", tr: "Oku", tw: "閱讀", ko: "읽기").into());
            }
        }
        184 => cfg.morph_on = !cfg.morph_on,
        _ => cfg.glow_on = !cfg.glow_on,
    }
    write_dock(&cfg);
}

fn glow_style_names() -> [&'static str; 3] {
    [
        t!("Ореол", "Halo", ja: "ハロー", pt: "Halo", zh: "光晕", cs: "Záře", es: "Halo", de: "Halo", fr: "Halo", tr: "Hale", tw: "光暈", ko: "헤일로"),
        t!("Линия по краю", "Edge line", ja: "エッジライン", pt: "Linha na borda", zh: "边缘线", cs: "Linka na okraji", es: "Línea en el borde", de: "Randlinie", fr: "Ligne de bord", tr: "Kenar çizgisi", tw: "邊緣線", ko: "가장자리 선"),
        t!("Оттенок плашек", "Pill tint", ja: "ピルの色合い", pt: "Tom das pílulas", zh: "胶囊色调", cs: "Odstín pilulek", es: "Tono de las píldoras", de: "Pillen-Tönung", fr: "Teinte des pilules", tr: "Hap tonu", tw: "膠囊色調", ko: "알약 색조"),
    ]
}

const GLOW_INTENSITIES: [u8; 5] = [25, 40, 55, 75, 100];

fn pill_size_names() -> [&'static str; 3] {
    [
        t!("Маленькие", "Small", ja: "小", pt: "Pequeno", zh: "小", cs: "Malé", es: "Pequeño", de: "Klein", fr: "Petit", tr: "Küçük", tw: "小", ko: "작게"),
        t!("Средние", "Medium", ja: "中", pt: "Médio", zh: "中", cs: "Střední", es: "Mediano", de: "Mittel", fr: "Moyen", tr: "Orta", tw: "中", ko: "보통"),
        t!("Большие", "Large", ja: "大", pt: "Grande", zh: "大", cs: "Velké", es: "Grande", de: "Groß", fr: "Grand", tr: "Büyük", tw: "大", ko: "크게"),
    ]
}

fn display_mode_names() -> [&'static str; 3] {
    [
        t!("Все экраны", "All displays", ja: "すべての画面", pt: "Todas as telas", zh: "所有显示器", cs: "Všechny obrazovky", es: "Todas las pantallas", de: "Alle Bildschirme", fr: "Tous les écrans", tr: "Tüm ekranlar", tw: "所有顯示器", ko: "모든 디스플레이"),
        t!("Только основной", "Primary only", ja: "メインのみ", pt: "Só a principal", zh: "仅主显示器", cs: "Jen hlavní", es: "Solo la principal", de: "Nur Hauptbildschirm", fr: "Écran principal seulement", tr: "Yalnızca ana ekran", tw: "僅主顯示器", ko: "주 디스플레이만"),
        t!("Только остальные", "Other displays only", ja: "他の画面のみ", pt: "Só as outras", zh: "仅其他显示器", cs: "Jen ostatní", es: "Solo las demás", de: "Nur andere Bildschirme", fr: "Autres écrans seulement", tr: "Yalnızca diğer ekranlar", tw: "僅其他顯示器", ko: "다른 디스플레이만"),
    ]
}

fn edit_choice() -> (Vec<String>, Option<usize>) {
    (vec![t!("Изменить…", "Edit…", ja: "編集…", pt: "Editar…", zh: "编辑…", cs: "Upravit…", es: "Editar…", de: "Bearbeiten…", fr: "Modifier…", tr: "Düzenle…", tw: "編輯…", ko: "편집…").to_string()], Some(0))
}

const DRINK_MINS: [u32; 6] = [10, 15, 20, 30, 45, 60];

fn corner_names() -> [&'static str; 4] {
    [
        t!("Снизу справа", "Bottom right", ja: "右下", pt: "Inferior direito", zh: "右下", cs: "Vpravo dole", es: "Abajo a la derecha", de: "Unten rechts", fr: "En bas à droite", tr: "Sağ alt", tw: "右下", ko: "오른쪽 아래"),
        t!("Снизу слева", "Bottom left", ja: "左下", pt: "Inferior esquerdo", zh: "左下", cs: "Vlevo dole", es: "Abajo a la izquierda", de: "Unten links", fr: "En bas à gauche", tr: "Sol alt", tw: "左下", ko: "왼쪽 아래"),
        t!("Сверху справа", "Top right", ja: "右上", pt: "Superior direito", zh: "右上", cs: "Vpravo nahoře", es: "Arriba a la derecha", de: "Oben rechts", fr: "En haut à droite", tr: "Sağ üst", tw: "右上", ko: "오른쪽 위"),
        t!("Сверху слева", "Top left", ja: "左上", pt: "Superior esquerdo", zh: "左上", cs: "Vlevo nahoře", es: "Arriba a la izquierda", de: "Oben links", fr: "En haut à gauche", tr: "Sol üst", tw: "左上", ko: "왼쪽 위"),
    ]
}

fn morph_toggle_names() -> [&'static str; 2] {
    [
        t!("По клику", "On click", ja: "クリックで", pt: "Ao clicar", zh: "点击展开", cs: "Kliknutím", es: "Al hacer clic", de: "Beim Klicken", fr: "Au clic", tr: "Tıklayınca", tw: "點擊展開", ko: "클릭 시"),
        t!("При наведении", "On hover", ja: "ホバーで", pt: "Ao passar o mouse", zh: "悬停展开", cs: "Najetím", es: "Al pasar el ratón", de: "Beim Darüberfahren", fr: "Au survol", tr: "Üzerine gelince", tw: "懸停展開", ko: "호버 시"),
    ]
}

fn dock_widget_choices(id: u8) -> Option<(Vec<String>, Option<usize>)> {
    let cfg = dock_cfg();
    Some(match id {
        171 => (cfg.countdowns.iter().map(|c| c.label.clone()).collect(), Some(cfg.countdown_sel)),
        176 => (cfg.habit_names.clone(), Some(cfg.habit_sel)),
        174 | 178 => (
            vec![
                t!("Добавить", "Add", ja: "追加", pt: "Adicionar", zh: "添加", cs: "Přidat", es: "Añadir", de: "Hinzufügen", fr: "Ajouter", tr: "Ekle", tw: "新增", ko: "추가").to_string(),
                t!("Убрать выбранное", "Remove selected", ja: "選択を削除", pt: "Remover selecionado", zh: "删除所选", cs: "Odebrat vybrané", es: "Quitar seleccionado", de: "Ausgewähltes entfernen", fr: "Retirer la sélection", tr: "Seçiliyi kaldır", tw: "刪除所選", ko: "선택 삭제").to_string(),
            ],
            None,
        ),
        180 => (glow_style_names().iter().map(|s| s.to_string()).collect(),
            winrust_common::dock_widgets::GlowStyle::ALL.iter().position(|g| *g == cfg.glow_style)),
        181 => (GLOW_INTENSITIES.iter().map(|v| format!("{v} %")).collect(),
            GLOW_INTENSITIES.iter().position(|v| *v == cfg.glow_intensity)),
        182 => (pill_size_names().iter().map(|v| v.to_string()).collect(),
            winrust_common::dock_widgets::PillSize::ALL.iter().position(|v| *v == cfg.pill_size)),
        183 => (display_mode_names().iter().map(|v| v.to_string()).collect(),
            winrust_common::dock_widgets::DisplayMode::ALL.iter().position(|v| *v == cfg.display)),
        185 => (corner_names().iter().map(|v| v.to_string()).collect(),
            winrust_common::dock_widgets::Corner::ALL.iter().position(|v| *v == cfg.morph_corner)),
        186 => (morph_toggle_names().iter().map(|v| v.to_string()).collect(),
            winrust_common::dock_widgets::MorphToggle::ALL.iter().position(|v| *v == cfg.morph_toggle)),
        187 => (cfg.profiles.iter().map(|p| p.name.clone()).collect(), Some(cfg.profile_sel)),
        189 => (DRINK_MINS.iter().map(|v| format!("{v}")).collect(),
            DRINK_MINS.iter().position(|v| *v == cfg.drink_mins)),
        192 => (vec![
            t!("Точки", "Dot-matrix", ja: "ドット", pt: "Pontos", zh: "点阵", cs: "Tečky", es: "Puntos", de: "Punkte", fr: "Points", tr: "Noktalar", tw: "點陣", ko: "도트").to_string(),
            t!("Цифры", "Digits", ja: "数字", pt: "Dígitos", zh: "数字", cs: "Číslice", es: "Dígitos", de: "Ziffern", fr: "Chiffres", tr: "Rakamlar", tw: "數字", ko: "숫자").to_string(),
        ], Some(if cfg.clock_dot { 0 } else { 1 })),
        _ => edit_choice(),
    })
}

fn dock_widget_choose(id: u8, i: usize) {
    use winrust_common::dock_widgets as dw;
    let mut cfg = dock_cfg();
    match id {
        171 => cfg.countdown_sel = i.min(cfg.countdowns.len().saturating_sub(1)),
        176 => cfg.habit_sel = i.min(cfg.habit_names.len().saturating_sub(1)),
        172 => {
            if let Some(cd) = cfg.countdowns.get(cfg.countdown_sel).cloned() {
                let title = t!("Название события", "Event name", ja: "イベント名", pt: "Nome do evento", zh: "事件名称", cs: "Název události", es: "Nombre del evento", de: "Ereignisname", fr: "Nom de l'événement", tr: "Etkinlik adı", tw: "事件名稱", ko: "이벤트 이름");
                if let Some(v) = ask_text(title, &cd.label) {
                    let v = dw::sanitize(&v);
                    if !v.is_empty() {
                        cfg.countdowns[cfg.countdown_sel].label = v;
                    }
                }
            }
        }
        173 => {
            if let Some(cd) = cfg.countdowns.get(cfg.countdown_sel).cloned() {
                let title = t!("Дата, ГГГГ-ММ-ДД", "Date, YYYY-MM-DD", ja: "日付 YYYY-MM-DD", pt: "Data, AAAA-MM-DD", zh: "日期 YYYY-MM-DD", cs: "Datum RRRR-MM-DD", es: "Fecha, AAAA-MM-DD", de: "Datum, JJJJ-MM-TT", fr: "Date, AAAA-MM-JJ", tr: "Tarih, YYYY-AA-GG", tw: "日期 YYYY-MM-DD", ko: "날짜 YYYY-MM-DD");
                if let Some(v) = ask_text(title, &dw::format_date(cd.target)) {
                    if let Some(days) = dw::parse_date(&v) {
                        cfg.countdowns[cfg.countdown_sel].target = days;
                        cfg.countdowns[cfg.countdown_sel].start = today_days().min(days);
                    }
                }
            }
        }
        174 => {
            if i == 0 && cfg.countdowns.len() < 12 {
                cfg.countdowns.push(dw::Countdown {
                    label: t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").into(),
                    target: today_days() + 30,
                    start: today_days(),
                });
                cfg.countdown_sel = cfg.countdowns.len() - 1;
                cfg.countdown_on = true;
            } else if i == 1 && cfg.countdown_sel < cfg.countdowns.len() {
                cfg.countdowns.remove(cfg.countdown_sel);
                cfg.countdown_sel = 0;
            }
        }
        177 => {
            if let Some(name) = cfg.habit_names.get(cfg.habit_sel).cloned() {
                let title = t!("Название привычки", "Habit name", ja: "習慣の名前", pt: "Nome do hábito", zh: "习惯名称", cs: "Název návyku", es: "Nombre del hábito", de: "Name der Gewohnheit", fr: "Nom de l'habitude", tr: "Alışkanlık adı", tw: "習慣名稱", ko: "습관 이름");
                if let Some(v) = ask_text(title, &name) {
                    let v = dw::sanitize(&v);
                    if !v.is_empty() {
                        cfg.habit_names[cfg.habit_sel] = v;
                    }
                }
            }
        }
        178 => {
            if i == 0 && cfg.habit_names.len() < 12 {
                cfg.habit_names.push(t!("Новая привычка", "New habit", ja: "新しい習慣", pt: "Novo hábito", zh: "新习惯", cs: "Nový návyk", es: "Nuevo hábito", de: "Neue Gewohnheit", fr: "Nouvelle habitude", tr: "Yeni alışkanlık", tw: "新習慣", ko: "새 습관").into());
                cfg.habit_sel = cfg.habit_names.len() - 1;
                cfg.habit_on = true;
            } else if i == 1 && cfg.habit_sel < cfg.habit_names.len() {
                cfg.habit_names.remove(cfg.habit_sel);
                cfg.habit_sel = 0;
            }
        }
        180 => {
            if let Some(g) = dw::GlowStyle::ALL.get(i) {
                cfg.glow_style = *g;
                cfg.glow_on = true;
            }
        }
        181 => {
            if let Some(v) = GLOW_INTENSITIES.get(i) {
                cfg.glow_intensity = *v;
                cfg.glow_on = true;
            }
        }
        182 => {
            if let Some(v) = dw::PillSize::ALL.get(i) {
                cfg.pill_size = *v;
            }
        }
        183 => {
            if let Some(v) = dw::DisplayMode::ALL.get(i) {
                cfg.display = *v;
            }
        }
        185 => {
            if let Some(v) = dw::Corner::ALL.get(i) {
                cfg.morph_corner = *v;
                cfg.morph_on = true;
            }
        }
        186 => {
            if let Some(v) = dw::MorphToggle::ALL.get(i) {
                cfg.morph_toggle = *v;
                cfg.morph_on = true;
            }
        }
        187 => cfg.profile_sel = i.min(cfg.profiles.len().saturating_sub(1)),
        188 => {
            let title = t!("Название профиля", "Profile name", ja: "プロファイル名", pt: "Nome do perfil", zh: "配置文件名称", cs: "Název profilu", es: "Nombre del perfil", de: "Profilname", fr: "Nom du profil", tr: "Profil adı", tw: "設定檔名稱", ko: "프로필 이름");
            let cur = cfg.profiles.get(cfg.profile_sel).map(|p| p.name.clone()).unwrap_or_default();
            if let Some(v) = ask_text(title, &cur) {
                let v = dw::sanitize(&v);
                if !v.is_empty() {
                    if let Some(p) = cfg.profiles.get_mut(cfg.profile_sel) { p.name = v; }
                }
            }
        }
        189 => {
            if let Some(v) = DRINK_MINS.get(i) {
                cfg.drink_mins = *v;
            }
        }
        190 => {
            let title = t!("Название счётчика", "Counter name", ja: "カウンター名", pt: "Nome do contador", zh: "计数器名称", cs: "Název počítadla", es: "Nombre del contador", de: "Zählername", fr: "Nom du compteur", tr: "Sayaç adı", tw: "計數器名稱", ko: "카운터 이름");
            if let Some(v) = ask_text(title, &cfg.counter_label) {
                cfg.counter_label = dw::sanitize(&v);
            }
        }
        191 => {
            let title = t!("Значение счётчика", "Counter value", ja: "カウンターの値", pt: "Valor do contador", zh: "计数器值", cs: "Hodnota počítadla", es: "Valor del contador", de: "Zählerwert", fr: "Valeur du compteur", tr: "Sayaç değeri", tw: "計數器值", ko: "카운터 값");
            if let Some(v) = ask_text(title, &cfg.counter_value.to_string()) {
                if let Ok(n) = v.trim().parse::<i64>() {
                    cfg.counter_value = n.clamp(-999_999, 999_999);
                }
            }
        }
        192 => cfg.clock_dot = i == 0,
        193 => {
            let title = t!("Папка с обоями", "Wallpapers folder", ja: "壁紙フォルダー", pt: "Pasta de papéis de parede", zh: "壁纸文件夹", cs: "Složka tapet", es: "Carpeta de fondos", de: "Hintergrundordner", fr: "Dossier de fonds d'écran", tr: "Duvar kağıdı klasörü", tw: "桌布資料夾", ko: "배경화면 폴더");
            if let Some(v) = ask_text(title, &cfg.wallpaper_dir) {
                cfg.wallpaper_dir = v.trim().chars().take(260).collect();
            }
        }
        _ => return,
    }
    write_dock(&cfg);
    ping();
}

// ---------------------------------------------------------------- free widgets
//
// The free-form desktop widgets (`winrust_common::widgetfree::Layout`):
// any kind, anywhere, any tilt. Their lines live in topbar-widgets.txt
// beside the fixed cards' choices — the file the topbar re-reads once a
// second — so adding, listing and removing one here is writing those
// `free=` lines and nothing else. Row ids 210..=216 are this section's.

use winrust_common::widgetfree::{ClockStyle as FreeClock, Kind as FreeKind, Layout as FreeLayout, CLOCK_STYLES as FREE_CLOCKS, KINDS as FREE_KINDS};

/// The arrangement as saved, from the whole widgets file (the parser
/// ignores every line that is not a free widget's).
fn free_layout() -> FreeLayout {
    widgets_path().map(|p| FreeLayout::parse(&read_bounded(&p))).unwrap_or_default()
}

/// The widgets file with its free-widget lines replaced by `layout`'s,
/// every other line — fixed cards, choices, unknown keys — untouched.
fn merge_free_lines(text: &str, layout: &FreeLayout) -> String {
    let mut out: Vec<&str> = text
        .lines()
        .filter(|l| {
            let key = l.split_once('=').map(|(k, _)| k.trim());
            !matches!(key, Some("free" | "free-look" | "free-photo" | "free-snap" | "free-grid" | "free-arrange"))
        })
        .collect();
    let free = layout.text();
    out.extend(free.lines());
    out.join("\n") + "\n"
}

/// Writes the arrangement atomically and reads it back: success means
/// the topbar will parse exactly this layout from the file.
fn write_free_layout(layout: &FreeLayout) -> bool {
    use std::io::Write;
    let Some(path) = widgets_path() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = merge_free_lines(&read_bounded(&path), layout);
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&tmp, &path).is_err() || FreeLayout::parse(&read_bounded(&path)) != *layout {
        let _ = std::fs::remove_file(&tmp);
        look::write_denied_note();
        return false;
    }
    winrust_common::style::broadcast(); // the topbar syncs the windows at once
    true
}

/// Which free widget the rows below act on (`free-widget-sel` in
/// personal.txt; the first widget when the saved one is gone).
fn free_selected(layout: &FreeLayout) -> Option<u32> {
    let saved = personal_path()
        .map(|p| read_bounded(&p))
        .and_then(|text| {
            text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "free-widget-sel").and_then(|(_, v)| v.trim().parse::<u32>().ok())
        })
        .filter(|id| layout.widgets.iter().any(|w| w.id == *id));
    saved.or_else(|| layout.widgets.first().map(|w| w.id))
}

fn free_select(id: u32) {
    write_personal(&[("free-widget-sel", id.to_string())]);
}

fn free_kind_name(kind: FreeKind) -> &'static str {
    match kind {
        FreeKind::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계", id: "Jam"),
        FreeKind::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력", id: "Kalender"),
        FreeKind::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨", id: "Cuaca"),
        FreeKind::Note => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모", id: "Catatan"),
        FreeKind::System => t!("Процессор и память", "CPU and memory", ja: "CPU とメモリ", pt: "CPU e memória", zh: "CPU 与内存", cs: "CPU a paměť", es: "CPU y memoria", de: "CPU und Speicher", fr: "CPU et mémoire", tr: "CPU ve bellek", tw: "CPU 與記憶體", ko: "CPU와 메모리", id: "CPU dan memori"),
        FreeKind::Disk => t!("Диск", "Disk", ja: "ディスク", pt: "Disco", zh: "磁盘", cs: "Disk", es: "Disco", de: "Datenträger", fr: "Disque", tr: "Disk", tw: "磁碟", ko: "디스크", id: "Disk"),
        FreeKind::Network => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크", id: "Jaringan"),
        FreeKind::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악", id: "Musik"),
        FreeKind::Lyrics => t!("Текст песни", "Lyrics", ja: "歌詞", pt: "Letra", zh: "歌词", cs: "Text písně", es: "Letra", de: "Liedtext", fr: "Paroles", tr: "Şarkı sözü", tw: "歌詞", ko: "가사", id: "Lirik"),
        FreeKind::Photo => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진", id: "Foto"),
        FreeKind::Agenda => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정", id: "Agenda"),
        FreeKind::Countdown => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운", id: "Hitung mundur"),
    }
}

fn free_clock_name(style: FreeClock) -> &'static str {
    match style {
        FreeClock::AnalogClassic => t!("Аналоговые, классика", "Analog, classic", ja: "アナログ、クラシック", pt: "Analógico, clássico", zh: "模拟，经典", cs: "Analogové, klasické", es: "Analógico, clásico", de: "Analog, klassisch", fr: "Analogique, classique", tr: "Analog, klasik", tw: "類比，經典", ko: "아날로그, 클래식", id: "Analog, klasik"),
        FreeClock::AnalogMinimal => t!("Аналоговые, минимум", "Analog, minimal", ja: "アナログ、ミニマル", pt: "Analógico, mínimo", zh: "模拟，极简", cs: "Analogové, minimální", es: "Analógico, mínimo", de: "Analog, minimal", fr: "Analogique, minimal", tr: "Analog, minimal", tw: "類比，極簡", ko: "아날로그, 미니멀", id: "Analog, minimal"),
        FreeClock::AnalogDots => t!("Аналоговые, точки", "Analog, dots", ja: "アナログ、ドット", pt: "Analógico, pontos", zh: "模拟，圆点", cs: "Analogové, tečky", es: "Analógico, puntos", de: "Analog, Punkte", fr: "Analogique, points", tr: "Analog, noktalar", tw: "類比，圓點", ko: "아날로그, 점", id: "Analog, titik"),
        FreeClock::AnalogRoman => t!("Аналоговые, римские", "Analog, Roman", ja: "アナログ、ローマ数字", pt: "Analógico, romano", zh: "模拟，罗马数字", cs: "Analogové, římské", es: "Analógico, romano", de: "Analog, römisch", fr: "Analogique, romain", tr: "Analog, Roma", tw: "類比，羅馬數字", ko: "아날로그, 로마 숫자", id: "Analog, Romawi"),
        FreeClock::Digital => t!("Цифровые", "Digital", ja: "デジタル", pt: "Digital", zh: "数字", cs: "Digitální", es: "Digital", de: "Digital", fr: "Numérique", tr: "Dijital", tw: "數位", ko: "디지털", id: "Digital"),
        FreeClock::DigitalSeconds => t!("Цифровые с секундами", "Digital with seconds", ja: "秒付きデジタル", pt: "Digital com segundos", zh: "带秒数字", cs: "Digitální se sekundami", es: "Digital con segundos", de: "Digital mit Sekunden", fr: "Numérique avec secondes", tr: "Saniyeli dijital", tw: "帶秒數位", ko: "초 표시 디지털", id: "Digital dengan detik"),
        FreeClock::Word => t!("Словами", "In words", ja: "言葉で", pt: "Por extenso", zh: "文字时钟", cs: "Slovy", es: "En palabras", de: "In Worten", fr: "En toutes lettres", tr: "Yazıyla", tw: "文字時鐘", ko: "말로", id: "Dengan kata"),
        FreeClock::Flip => t!("Перекидные", "Flip", ja: "フリップ", pt: "Flip", zh: "翻页", cs: "Překlápěcí", es: "Flip", de: "Flip", fr: "Flip", tr: "Flip", tw: "翻頁", ko: "플립", id: "Flip"),
        FreeClock::Minimal => t!("Минимум", "Minimal", ja: "ミニマル", pt: "Mínimo", zh: "极简", cs: "Minimální", es: "Mínimo", de: "Minimal", fr: "Minimal", tr: "Minimal", tw: "極簡", ko: "미니멀", id: "Minimal"),
        FreeClock::Retro => t!("Ретро", "Retro", ja: "レトロ", pt: "Retrô", zh: "复古", cs: "Retro", es: "Retro", de: "Retro", fr: "Rétro", tr: "Retro", tw: "復古", ko: "레트로", id: "Retro"),
    }
}

/// "Clock #3" — the list entry of one widget, numbered so two of a kind
/// stay tellable apart.
fn free_widget_label(w: &winrust_common::widgetfree::Free) -> String {
    format!("{} #{}", free_kind_name(w.kind), w.id)
}

const FREE_PHOTO_MINS: [u16; 6] = [0, 1, 5, 15, 30, 60];

fn free_photo_name(mins: u16) -> String {
    if mins == 0 {
        t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "关", cs: "Vypnuto", es: "Apagado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關", ko: "끔", id: "Mati").to_string()
    } else {
        tf!("Каждые {} мин", "Every {} min", ja: "{}分ごと", pt: "A cada {} min", zh: "每 {} 分钟", cs: "Každých {} min", es: "Cada {} min", de: "Alle {} Min.", fr: "Toutes les {} min", tr: "{} dakikada bir", tw: "每 {} 分鐘", ko: "{}분마다", id: "Setiap {} menit", mins)
    }
}

/// Add / list / remove rows for the Widgets page, plus the picked
/// widget's switch, clock face, photo timer and the snap switch.
fn free_rows() -> Vec<Row> {
    let layout = free_layout();
    let sel = free_selected(&layout);
    let picked = sel.and_then(|id| layout.widgets.iter().find(|w| w.id == id));
    let count = tf!("Всего: {}", "{} in all", ja: "全部で{}", pt: "{} no total", zh: "共 {} 个", cs: "Celkem {}", es: "{} en total", de: "{} insgesamt", fr: "{} en tout", tr: "Toplam {}", tw: "共 {} 個", ko: "모두 {}", id: "{} semuanya", layout.widgets.len());
    vec![
        Row::Header(t!("Свободные виджеты", "Free widgets", ja: "フリーウィジェット", pt: "Widgets livres", zh: "自由小组件", cs: "Volné widgety", es: "Widgets libres", de: "Freie Widgets", fr: "Widgets libres", tr: "Serbest widget'lar", tw: "自由小工具", ko: "자유 위젯", id: "Widget bebas").into()),
        Row::Note(t!("Любой виджет в любом месте рабочего стола: добавьте, затем перетащите его (сначала снимите закрепление в его меню).", "Any widget anywhere on the desktop: add one, then drag it (unlock it in its own menu first).", ja: "デスクトップのどこにでも置けるウィジェットです。追加してからドラッグしてください（先にメニューで固定を外します）。", pt: "Qualquer widget em qualquer lugar da área de trabalho: adicione e arraste (desbloqueie no menu dele primeiro).", zh: "桌面任意位置的小组件：添加后拖动它（先在它的菜单中解锁）。", cs: "Jakýkoli widget kdekoli na ploše: přidejte ho a přetáhněte (nejdřív ho odemkněte v jeho nabídce).", es: "Cualquier widget en cualquier lugar del escritorio: añádelo y arrástralo (desbloquéalo antes en su menú).", de: "Jedes Widget überall auf dem Desktop: hinzufügen, dann ziehen (zuerst in seinem Menü entsperren).", fr: "N'importe quel widget n'importe où sur le bureau : ajoutez-le, puis déplacez-le (déverrouillez-le d'abord dans son menu).", tr: "Masaüstünde her yerde her widget: ekleyin, sonra sürükleyin (önce kendi menüsünden kilidini açın).", tw: "桌面任意位置的小工具：加入後拖曳它（先在它的選單中解鎖）。", ko: "바탕 화면 어디에나 위젯을 둘 수 있습니다. 추가한 뒤 끌어 옮기세요(먼저 해당 메뉴에서 잠금을 해제하세요).", id: "Widget apa pun di mana pun di desktop: tambahkan, lalu seret (buka kuncinya dulu di menunya).").into()),
        Row::Cycle(
            t!("Добавить виджет", "Add a widget", ja: "ウィジェットを追加", pt: "Adicionar um widget", zh: "添加小组件", cs: "Přidat widget", es: "Añadir un widget", de: "Widget hinzufügen", fr: "Ajouter un widget", tr: "Widget ekle", tw: "加入小工具", ko: "위젯 추가", id: "Tambah widget").into(),
            count,
            Op::Personal(210),
        ),
        Row::Cycle(
            t!("Виджет", "Widget", ja: "ウィジェット", pt: "Widget", zh: "小组件", cs: "Widget", es: "Widget", de: "Widget", fr: "Widget", tr: "Widget", tw: "小工具", ko: "위젯", id: "Widget").into(),
            picked.map(free_widget_label).unwrap_or_default(),
            Op::Personal(211),
        ),
        Row::Switch(
            t!("Показывать этот виджет", "Show this widget", ja: "このウィジェットを表示", pt: "Mostrar este widget", zh: "显示此小组件", cs: "Zobrazit tento widget", es: "Mostrar este widget", de: "Dieses Widget zeigen", fr: "Afficher ce widget", tr: "Bu widget'ı göster", tw: "顯示此小工具", ko: "이 위젯 표시", id: "Tampilkan widget ini").into(),
            picked.map(|w| w.on),
            Op::Personal(212),
        ),
        Row::Cycle(
            t!("Убрать этот виджет", "Remove this widget", ja: "このウィジェットを削除", pt: "Remover este widget", zh: "移除此小组件", cs: "Odebrat tento widget", es: "Quitar este widget", de: "Dieses Widget entfernen", fr: "Retirer ce widget", tr: "Bu widget'ı kaldır", tw: "移除此小工具", ko: "이 위젯 제거", id: "Hapus widget ini").into(),
            String::new(),
            Op::Personal(213),
        ),
        Row::Cycle(
            t!("Циферблат часов", "Clock face", ja: "時計の文字盤", pt: "Mostrador do relógio", zh: "时钟表盘", cs: "Ciferník hodin", es: "Esfera del reloj", de: "Zifferblatt", fr: "Cadran de l'horloge", tr: "Saat kadranı", tw: "時鐘錶盤", ko: "시계 문자판", id: "Tampilan jam").into(),
            picked.filter(|w| w.kind == FreeKind::Clock).map(|w| free_clock_name(w.clock).to_string()).unwrap_or_default(),
            Op::Personal(214),
        ),
        Row::Switch(
            t!("Прилипание к сетке при перетаскивании", "Snap to a grid while dragging", ja: "ドラッグ時にグリッドへ吸着", pt: "Encaixar na grelha ao arrastar", zh: "拖动时吸附到网格", cs: "Přichytávat k mřížce při tažení", es: "Ajustar a la cuadrícula al arrastrar", de: "Beim Ziehen am Raster einrasten", fr: "Aligner sur la grille en déplaçant", tr: "Sürüklerken ızgaraya yapış", tw: "拖曳時吸附到格線", ko: "끌 때 격자에 맞추기", id: "Menempel ke kisi saat diseret").into(),
            Some(layout.snap),
            Op::Personal(215),
        ),
        Row::Cycle(
            t!("Смена фото по таймеру", "Change photo on a timer", ja: "タイマーで写真を切り替え", pt: "Trocar a foto por temporizador", zh: "定时更换照片", cs: "Měnit fotku podle časovače", es: "Cambiar la foto con temporizador", de: "Foto per Timer wechseln", fr: "Changer de photo sur minuterie", tr: "Fotoğrafı zamanlayıcıyla değiştir", tw: "定時更換照片", ko: "타이머로 사진 바꾸기", id: "Ganti foto dengan pengatur waktu").into(),
            picked.filter(|w| w.kind == FreeKind::Photo).map(|w| free_photo_name(w.photo_mins)).unwrap_or_default(),
            Op::Personal(216),
        ),
    ]
}

fn free_choices(id: u8) -> Option<(Vec<String>, Option<usize>)> {
    let layout = free_layout();
    let sel = free_selected(&layout);
    let picked = sel.and_then(|id| layout.widgets.iter().find(|w| w.id == id));
    Some(match id {
        210 => (FREE_KINDS.iter().map(|k| free_kind_name(*k).to_string()).collect(), None),
        211 => (
            layout.widgets.iter().map(free_widget_label).collect(),
            sel.and_then(|id| layout.widgets.iter().position(|w| w.id == id)),
        ),
        213 => (
            vec![
                t!("Оставить", "Keep it", ja: "残す", pt: "Manter", zh: "保留", cs: "Ponechat", es: "Conservar", de: "Behalten", fr: "Le garder", tr: "Kalsın", tw: "保留", ko: "유지", id: "Biarkan").to_string(),
                t!("Убрать", "Remove", ja: "削除", pt: "Remover", zh: "移除", cs: "Odebrat", es: "Quitar", de: "Entfernen", fr: "Retirer", tr: "Kaldır", tw: "移除", ko: "제거", id: "Hapus").to_string(),
            ],
            Some(0),
        ),
        214 => (
            FREE_CLOCKS.iter().map(|c| free_clock_name(*c).to_string()).collect(),
            picked.map(|w| FREE_CLOCKS.iter().position(|c| *c == w.clock).unwrap_or(0)),
        ),
        216 => (
            FREE_PHOTO_MINS.iter().map(|m| free_photo_name(*m)).collect(),
            picked.and_then(|w| FREE_PHOTO_MINS.iter().position(|m| *m == w.photo_mins)),
        ),
        _ => return None,
    })
}

fn free_choose(id: u8, i: usize) {
    let mut layout = free_layout();
    match id {
        210 => {
            // the kind picker adds at once and picks the new widget, so
            // the rows below already act on it
            let Some(kind) = FREE_KINDS.get(i).copied() else { return };
            let Some(new_id) = layout.add(kind) else { return }; // at the cap: nothing added, nothing promised
            if write_free_layout(&layout) {
                free_select(new_id);
            }
        }
        211 => {
            if let Some(w) = layout.widgets.get(i) {
                free_select(w.id);
            }
        }
        213 => {
            if i == 1 {
                if let Some(sel) = free_selected(&layout) {
                    layout.remove(sel);
                    if write_free_layout(&layout) {
                        if let Some(first) = layout.widgets.first() {
                            free_select(first.id);
                        }
                    }
                }
            }
        }
        214 => {
            let Some(style) = FREE_CLOCKS.get(i).copied() else { return };
            if let Some(sel) = free_selected(&layout) {
                if let Some(w) = layout.widgets.iter_mut().find(|w| w.id == sel && w.kind == FreeKind::Clock) {
                    w.clock = style;
                    write_free_layout(&layout);
                }
            }
        }
        216 => {
            let Some(mins) = FREE_PHOTO_MINS.get(i).copied() else { return };
            if let Some(sel) = free_selected(&layout) {
                if let Some(w) = layout.widgets.iter_mut().find(|w| w.id == sel && w.kind == FreeKind::Photo) {
                    w.photo_mins = mins; // 0 = off, the still card it was
                    write_free_layout(&layout);
                }
            }
        }
        _ => {}
    }
}

fn free_toggle(id: u8) {
    let mut layout = free_layout();
    match id {
        212 => {
            if let Some(sel) = free_selected(&layout) {
                if let Some(w) = layout.widgets.iter_mut().find(|w| w.id == sel) {
                    w.on = !w.on;
                    write_free_layout(&layout);
                }
            }
        }
        215 => {
            layout.snap = !layout.snap;
            write_free_layout(&layout);
        }
        _ => {}
    }
}

/// Countdown, habit and wallpaper-glow rows for the Widgets page.
fn dock_widget_rows() -> Vec<Row> {
    let cfg = dock_cfg();
    let cd = cfg.countdowns.get(cfg.countdown_sel);
    let mut rows = vec![
        Row::Header(t!("Виджеты дока", "Dock widgets", ja: "Dock ウィジェット", pt: "Widgets do dock", zh: "Dock 小组件", cs: "Widgety docku", es: "Widgets del dock", de: "Dock-Widgets", fr: "Widgets du dock", tr: "Dock widget'ları", tw: "Dock 小工具", ko: "Dock 위젯").into()),
        Row::Switch(
            t!("Обратный отсчёт в доке", "Countdown in the dock", ja: "Dock のカウントダウン", pt: "Contagem no dock", zh: "Dock 中的倒计时", cs: "Odpočet v docku", es: "Cuenta atrás en el dock", de: "Countdown im Dock", fr: "Compte à rebours dans le dock", tr: "Dock'ta geri sayım", tw: "Dock 中的倒數", ko: "Dock 카운트다운").into(),
            Some(cfg.countdown_on),
            Op::Personal(170),
        ),
        Row::Cycle(
            t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").into(),
            cd.map(|c| c.label.clone()).unwrap_or_default(),
            Op::Personal(171),
        ),
        Row::Cycle(
            t!("Название события…", "Event name…", ja: "イベント名…", pt: "Nome do evento…", zh: "事件名称…", cs: "Název události…", es: "Nombre del evento…", de: "Ereignisname…", fr: "Nom de l'événement…", tr: "Etkinlik adı…", tw: "事件名稱…", ko: "이벤트 이름…").into(),
            cd.map(|c| c.label.clone()).unwrap_or_default(),
            Op::Personal(172),
        ),
        Row::Cycle(
            t!("Дата события…", "Event date…", ja: "イベントの日付…", pt: "Data do evento…", zh: "事件日期…", cs: "Datum události…", es: "Fecha del evento…", de: "Ereignisdatum…", fr: "Date de l'événement…", tr: "Etkinlik tarihi…", tw: "事件日期…", ko: "이벤트 날짜…").into(),
            cd.map(|c| winrust_common::dock_widgets::format_date(c.target)).unwrap_or_default(),
            Op::Personal(173),
        ),
        Row::Cycle(
            t!("События", "Events", ja: "イベント一覧", pt: "Eventos", zh: "事件列表", cs: "Události", es: "Eventos", de: "Ereignisse", fr: "Événements", tr: "Etkinlikler", tw: "事件列表", ko: "이벤트 목록").into(),
            String::new(),
            Op::Personal(174),
        ),
        Row::Switch(
            t!("Привычка в доке", "Habit in the dock", ja: "Dock の習慣", pt: "Hábito no dock", zh: "Dock 中的习惯", cs: "Návyk v docku", es: "Hábito en el dock", de: "Gewohnheit im Dock", fr: "Habitude dans le dock", tr: "Dock'ta alışkanlık", tw: "Dock 中的習慣", ko: "Dock 습관").into(),
            Some(cfg.habit_on),
            Op::Personal(175),
        ),
        Row::Cycle(
            t!("Привычка", "Habit", ja: "習慣", pt: "Hábito", zh: "习惯", cs: "Návyk", es: "Hábito", de: "Gewohnheit", fr: "Habitude", tr: "Alışkanlık", tw: "習慣", ko: "습관").into(),
            cfg.habit_names.get(cfg.habit_sel).cloned().unwrap_or_default(),
            Op::Personal(176),
        ),
        Row::Cycle(
            t!("Название привычки…", "Habit name…", ja: "習慣の名前…", pt: "Nome do hábito…", zh: "习惯名称…", cs: "Název návyku…", es: "Nombre del hábito…", de: "Name der Gewohnheit…", fr: "Nom de l'habitude…", tr: "Alışkanlık adı…", tw: "習慣名稱…", ko: "습관 이름…").into(),
            cfg.habit_names.get(cfg.habit_sel).cloned().unwrap_or_default(),
            Op::Personal(177),
        ),
        Row::Cycle(
            t!("Привычки", "Habits", ja: "習慣一覧", pt: "Hábitos", zh: "习惯列表", cs: "Návyky", es: "Hábitos", de: "Gewohnheiten", fr: "Habitudes", tr: "Alışkanlıklar", tw: "習慣列表", ko: "습관 목록").into(),
            String::new(),
            Op::Personal(178),
        ),
        Row::Switch(
            t!("Свечение от обоев", "Glow from the wallpaper", ja: "壁紙のグロー", pt: "Brilho do papel de parede", zh: "壁纸辉光", cs: "Záře z tapety", es: "Brillo del fondo", de: "Leuchten vom Hintergrund", fr: "Lueur du fond d'écran", tr: "Duvar kağıdı parıltısı", tw: "桌布輝光", ko: "배경화면 글로우").into(),
            Some(cfg.glow_on),
            Op::Personal(179),
        ),
        Row::Cycle(
            t!("Стиль свечения", "Glow style", ja: "グロースタイル", pt: "Estilo do brilho", zh: "辉光样式", cs: "Styl záře", es: "Estilo del brillo", de: "Leuchtstil", fr: "Style de lueur", tr: "Parıltı stili", tw: "輝光樣式", ko: "글로우 스타일").into(),
            glow_style_names()[winrust_common::dock_widgets::GlowStyle::ALL.iter().position(|g| *g == cfg.glow_style).unwrap_or(0)].into(),
            Op::Personal(180),
        ),
        Row::Cycle(
            t!("Сила свечения", "Glow strength", ja: "グローの強さ", pt: "Força do brilho", zh: "辉光强度", cs: "Síla záře", es: "Fuerza del brillo", de: "Leuchtstärke", fr: "Force de la lueur", tr: "Parıltı gücü", tw: "輝光強度", ko: "글로우 강도").into(),
            format!("{} %", cfg.glow_intensity),
            Op::Personal(181),
        ),
        Row::Cycle(
            t!("Размер плашек", "Pill size", ja: "ピルのサイズ", pt: "Tamanho das pílulas", zh: "胶囊大小", cs: "Velikost pilulek", es: "Tamaño de las píldoras", de: "Pillengröße", fr: "Taille des pilules", tr: "Hap boyutu", tw: "膠囊大小", ko: "알약 크기").into(),
            pill_size_names()[winrust_common::dock_widgets::PillSize::ALL.iter().position(|v| *v == cfg.pill_size).unwrap_or(1)].into(),
            Op::Personal(182),
        ),
        Row::Cycle(
            t!("На каких экранах", "On which displays", ja: "表示する画面", pt: "Em quais telas", zh: "在哪些显示器上", cs: "Na kterých obrazovkách", es: "En qué pantallas", de: "Auf welchen Bildschirmen", fr: "Sur quels écrans", tr: "Hangi ekranlarda", tw: "在哪個顯示器上", ko: "어느 디스플레이에").into(),
            display_mode_names()[winrust_common::dock_widgets::DisplayMode::ALL.iter().position(|v| *v == cfg.display).unwrap_or(0)].into(),
            Op::Personal(183),
        ),
        Row::Header(t!("Раскрывающаяся панель", "Morphing widget bar", ja: "モーフィングバー", pt: "Barra expansível", zh: "展开式小组件栏", cs: "Rozbalovací panel", es: "Barra expansible", de: "Aufklappbare Leiste", fr: "Barre dépliante", tr: "Açılır çubuk", tw: "展開式小工具列", ko: "펼쳐지는 위젯 바").into()),
        Row::Switch(
            t!("Панель виджетов в углу", "Widget bar in the corner", ja: "隅のウィジェットバー", pt: "Barra de widgets no canto", zh: "角落小组件栏", cs: "Panel widgetů v rohu", es: "Barra de widgets en la esquina", de: "Widget-Leiste in der Ecke", fr: "Barre de widgets dans le coin", tr: "Köşede widget çubuğu", tw: "角落小工具列", ko: "모서리 위젯 바").into(),
            Some(cfg.morph_on),
            Op::Personal(184),
        ),
        Row::Cycle(
            t!("Угол", "Corner", ja: "隅", pt: "Canto", zh: "角落", cs: "Roh", es: "Esquina", de: "Ecke", fr: "Coin", tr: "Köşe", tw: "角落", ko: "모서리").into(),
            corner_names()[winrust_common::dock_widgets::Corner::ALL.iter().position(|v| *v == cfg.morph_corner).unwrap_or(0)].into(),
            Op::Personal(185),
        ),
        Row::Cycle(
            t!("Раскрывать", "Expand", ja: "展開", pt: "Expandir", zh: "展开方式", cs: "Rozbalit", es: "Expandir", de: "Aufklappen", fr: "Déplier", tr: "Açma", tw: "展開方式", ko: "펼치기").into(),
            morph_toggle_names()[winrust_common::dock_widgets::MorphToggle::ALL.iter().position(|v| *v == cfg.morph_toggle).unwrap_or(0)].into(),
            Op::Personal(186),
        ),
        Row::Cycle(
            t!("Профиль", "Profile", ja: "プロファイル", pt: "Perfil", zh: "配置文件", cs: "Profil", es: "Perfil", de: "Profil", fr: "Profil", tr: "Profil", tw: "設定檔", ko: "프로필").into(),
            cfg.profiles.get(cfg.profile_sel).map(|p| p.name.clone()).unwrap_or_default(),
            Op::Personal(187),
        ),
        Row::Cycle(
            t!("Название профиля…", "Profile name…", ja: "プロファイル名…", pt: "Nome do perfil…", zh: "配置文件名称…", cs: "Název profilu…", es: "Nombre del perfil…", de: "Profilname…", fr: "Nom du profil…", tr: "Profil adı…", tw: "設定檔名稱…", ko: "프로필 이름…").into(),
            cfg.profiles.get(cfg.profile_sel).map(|p| p.name.clone()).unwrap_or_default(),
            Op::Personal(188),
        ),
        Row::Cycle(
            t!("Напоминание о воде, мин", "Drink reminder, minutes", ja: "水のリマインダー（分）", pt: "Lembrete de água, minutos", zh: "喝水提醒（分钟）", cs: "Připomínka pití, minuty", es: "Recordatorio de agua, minutos", de: "Wasser-Erinnerung, Minuten", fr: "Rappel d'eau, minutes", tr: "Su hatırlatma, dakika", tw: "喝水提醒（分鐘）", ko: "물 알림, 분").into(),
            format!("{}", cfg.drink_mins),
            Op::Personal(189),
        ),
        Row::Cycle(
            t!("Название счётчика…", "Counter name…", ja: "カウンター名…", pt: "Nome do contador…", zh: "计数器名称…", cs: "Název počítadla…", es: "Nombre del contador…", de: "Zählername…", fr: "Nom du compteur…", tr: "Sayaç adı…", tw: "計數器名稱…", ko: "카운터 이름…").into(),
            cfg.counter_label.clone(),
            Op::Personal(190),
        ),
        Row::Cycle(
            t!("Значение счётчика…", "Counter value…", ja: "カウンターの値…", pt: "Valor do contador…", zh: "计数器值…", cs: "Hodnota počítadla…", es: "Valor del contador…", de: "Zählerwert…", fr: "Valeur du compteur…", tr: "Sayaç değeri…", tw: "計數器值…", ko: "카운터 값…").into(),
            cfg.counter_value.to_string(),
            Op::Personal(191),
        ),
        Row::Cycle(
            t!("Часы на панели", "Bar clock style", ja: "バーの時計", pt: "Relógio da barra", zh: "栏时钟样式", cs: "Hodiny na panelu", es: "Reloj de la barra", de: "Uhr in der Leiste", fr: "Horloge de la barre", tr: "Çubuk saati", tw: "列時鐘樣式", ko: "바 시계 스타일").into(),
            if cfg.clock_dot { t!("Точки", "Dot-matrix", ja: "ドット", pt: "Pontos", zh: "点阵", cs: "Tečky", es: "Puntos", de: "Punkte", fr: "Points", tr: "Noktalar", tw: "點陣", ko: "도트").into() } else { t!("Цифры", "Digits", ja: "数字", pt: "Dígitos", zh: "数字", cs: "Číslice", es: "Dígitos", de: "Ziffern", fr: "Chiffres", tr: "Rakamlar", tw: "數字", ko: "숫자").into() },
            Op::Personal(192),
        ),
        Row::Cycle(
            t!("Папка с обоями…", "Wallpapers folder…", ja: "壁紙フォルダー…", pt: "Pasta de papéis de parede…", zh: "壁纸文件夹…", cs: "Složka tapet…", es: "Carpeta de fondos…", de: "Hintergrundordner…", fr: "Dossier de fonds d'écran…", tr: "Duvar kağıdı klasörü…", tw: "桌布資料夾…", ko: "배경화면 폴더…").into(),
            cfg.wallpaper_dir.clone(),
            Op::Personal(193),
        ),
    ];
    rows.extend(tile_picker_rows(&cfg));
    rows
}

// ---------------------------------------------------------------- morph tile picker
//
// Row ids 240..=249 are this section's: one switch per morph tile, for
// the profile picked above (row 187). Toggling writes `dock-profiles`
// through the same dock config the morph bar reads; the last tile of a
// profile stays on, so a profile never paints an empty bar.

fn tile_name(tile: winrust_common::dock_widgets::Tile) -> &'static str {
    use winrust_common::dock_widgets::Tile;
    match tile {
        Tile::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악", id: "Musik"),
        Tile::Drink => t!("Вода", "Drink water", ja: "水を飲む", pt: "Beber água", zh: "喝水", cs: "Napít se", es: "Beber agua", de: "Wasser trinken", fr: "Boire de l'eau", tr: "Su iç", tw: "喝水", ko: "물 마시기", id: "Minum air"),
        Tile::Ring => t!("Кольцо дня", "Day ring", ja: "1日のリング", pt: "Anel do dia", zh: "今日圆环", cs: "Kruh dne", es: "Anillo del día", de: "Tagesring", fr: "Anneau du jour", tr: "Gün halkası", tw: "今日圓環", ko: "하루 링", id: "Cincin hari"),
        Tile::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨", id: "Cuaca"),
        Tile::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계", id: "Jam"),
        Tile::Volume => t!("Громкость", "Volume", ja: "音量", pt: "Volume", zh: "音量", cs: "Hlasitost", es: "Volumen", de: "Lautstärke", fr: "Volume", tr: "Ses", tw: "音量", ko: "볼륨", id: "Volume"),
        Tile::Counter => t!("Счётчик", "Counter", ja: "カウンター", pt: "Contador", zh: "计数器", cs: "Počítadlo", es: "Contador", de: "Zähler", fr: "Compteur", tr: "Sayaç", tw: "計數器", ko: "카운터", id: "Penghitung"),
        Tile::Countdown => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운", id: "Hitung mundur"),
        Tile::Habit => t!("Привычка", "Habit", ja: "習慣", pt: "Hábito", zh: "习惯", cs: "Návyk", es: "Hábito", de: "Gewohnheit", fr: "Habitude", tr: "Alışkanlık", tw: "習慣", ko: "습관", id: "Kebiasaan"),
        Tile::Wallpapers => t!("Обои", "Wallpapers", ja: "壁紙", pt: "Papéis de parede", zh: "壁纸", cs: "Tapety", es: "Fondos", de: "Hintergründe", fr: "Fonds d'écran", tr: "Duvar kağıtları", tw: "桌布", ko: "배경화면", id: "Wallpaper"),
    }
}

fn tile_picker_rows(cfg: &winrust_common::dock_widgets::DockWidgets) -> Vec<Row> {
    let profile = cfg.profile();
    let mut rows = vec![
        Row::Header(format!("{} · {}", t!("Плитки профиля", "Tiles in profile", ja: "プロファイルのタイル", pt: "Blocos do perfil", zh: "配置文件的磁贴", cs: "Dlaždice profilu", es: "Mosaicos del perfil", de: "Kacheln im Profil", fr: "Tuiles du profil", tr: "Profil kutucukları", tw: "設定檔的磚塊", ko: "프로필 타일", id: "Tile profil"), profile.name)),
        Row::Note(t!("Плитки выбранного профиля выше; последняя плитка остаётся включённой.", "Tiles of the profile picked above; the last tile stays on.", ja: "上で選んだプロファイルのタイル。最後のタイルはオンのままです。", pt: "Blocos do perfil escolhido acima; o último bloco fica ligado.", zh: "上方所选配置文件的磁贴；最后一个磁贴保持开启。", cs: "Dlaždice profilu vybraného výše; poslední dlaždice zůstává zapnutá.", es: "Mosaicos del perfil elegido arriba; el último mosaico queda activado.", de: "Kacheln des oben gewählten Profils; die letzte Kachel bleibt an.", fr: "Tuiles du profil choisi ci-dessus ; la dernière tuile reste activée.", tr: "Yukarıda seçilen profilin kutucukları; son kutucuk açık kalır.", tw: "上方所選設定檔的磚塊；最後一個磚塊保持開啟。", ko: "위에서 고른 프로필의 타일; 마지막 타일은 켜진 채로 남습니다.", id: "Tile profil yang dipilih di atas; tile terakhir tetap menyala.").into()),
    ];
    for (i, tile) in winrust_common::dock_widgets::Tile::ALL.iter().enumerate() {
        rows.push(Row::Switch(tile_name(*tile).into(), Some(profile.tiles.contains(tile)), Op::Personal(240 + i as u8)));
    }
    rows
}

fn dock_tile_toggle(id: u8) {
    let mut cfg = dock_cfg();
    let tile = winrust_common::dock_widgets::Tile::ALL[(id - 240) as usize];
    let sel = cfg.profile_sel.min(cfg.profiles.len().saturating_sub(1));
    if cfg.profiles.get_mut(sel).is_some_and(|p| p.toggle_tile(tile)) {
        write_dock(&cfg);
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
        Row::Cycle(
            t!("Своё имя…", "A name of your own…", ja: "自分の名前…", pt: "Um nome próprio…", zh: "自定义名字…", cs: "Vlastní jméno…", es: "Un nombre propio…", de: "Ein eigener Name…", fr: "Un nom à vous…", tr: "Kendi adınız…", tw: "自訂名字…", ko: "직접 지은 이름…").into(),
            cfg.name.clone(),
            Op::Personal(156),
        ),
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
        Row::Cycle(
            t!("Свой список программ…", "Your own program list…", ja: "自分のプログラム一覧…", pt: "Sua própria lista de programas…", zh: "自定义程序列表…", cs: "Vlastní seznam programů…", es: "Tu propia lista de programas…", de: "Eigene Programmliste…", fr: "Votre propre liste de programmes…", tr: "Kendi program listeniz…", tw: "自訂程式清單…", ko: "직접 만든 프로그램 목록…").into(),
            focus.allow.clone(),
            Op::Personal(157),
        ),
        Row::Switch(
            t!("Голос питомца", "Pet voice", ja: "ペットの声", pt: "Voz do animal", zh: "宠物声音", cs: "Hlas mazlíčka", es: "Voz de la mascota", de: "Stimme des Haustiers", fr: "Voix de l'animal", tr: "Evcil hayvan sesi", tw: "寵物聲音", ko: "반려동물 소리").into(),
            Some(focus.sound),
            Op::Personal(144),
        ),
    ]
}

// ---------------------------------------------------------------- rows

/// The rows this module owns, split by the page each belongs on:
/// Sample content for a desk card's Settings preview: the canonical
/// common copy (21 cards), shared with the topbar.
fn desk_preview_sample(name: &str) -> (&'static str, &'static str) {
    winrust_common::widgetfree::desk_preview_sample(name)
}

/// The widget preview on the Widgets page: every desk card (and the pet)
/// and every free-widget kind with its sample content, so Calendar,
/// Weather, Network and the rest read nicely before live data exists.
/// The live card replaces the sample the moment real data is there.
fn widget_preview_rows() -> Vec<Row> {
    let mut rows = vec![
        Row::Header(t!("Предпросмотр виджетов", "Widget preview", ja: "ウィジェットのプレビュー", pt: "Pré-visualização dos widgets", zh: "小组件预览", cs: "Náhled widgetů", es: "Vista previa de widgets", de: "Widget-Vorschau", fr: "Aperçu des widgets", tr: "Widget önizlemesi", tw: "小工具預覽", ko: "위젯 미리보기", id: "Pratinjau widget").into()),
        Row::Note(t!("Пример содержимого каждой карточки: живые данные заменят его, как только появятся.", "Sample content for every card: live data replaces it the moment it exists.", ja: "各カードのサンプル内容です。ライブデータがあればそちらに置き換わります。", pt: "Conteúdo de exemplo de cada cartão: os dados ao vivo o substituem assim que existirem.", zh: "每张卡片的示例内容：有实时数据时会自动替换。", cs: "Ukázkový obsah každé karty: živá data ho nahradí, jakmile budou k dispozici.", es: "Contenido de ejemplo de cada tarjeta: los datos en vivo lo reemplazan en cuanto existan.", de: "Beispielinhalt für jede Karte: Live-Daten ersetzen ihn, sobald sie vorhanden sind.", fr: "Contenu d'exemple pour chaque carte : les données en direct le remplacent dès qu'elles existent.", tr: "Her kart için örnek içerik: canlı veriler var olduğunda yerini alır.", tw: "每張卡片的範例內容：有即時資料時會自動取代。", ko: "각 카드의 샘플 내용입니다. 실시간 데이터가 있으면 바로 교체됩니다.", id: "Contoh isi setiap kartu: data langsung menggantikannya begitu tersedia.").into()),
    ];
    for (i, name) in DESK_NAMES.iter().enumerate() {
        let (head, sub) = desk_preview_sample(name);
        rows.push(Row::Info(switch_label(DESK_SWITCH_IDS[i]).into(), format!("{head} \u{00B7} {sub}")));
    }
    let (head, sub) = desk_preview_sample("pet");
    rows.push(Row::Info(
        t!("Питомец", "Pet", ja: "ペット", pt: "Animal", zh: "宠物", cs: "Mazlíček", es: "Mascota", de: "Haustier", fr: "Animal", tr: "Evcil hayvan", tw: "寵物", ko: "반려동물", id: "Peliharaan").into(),
        format!("{head} \u{00B7} {sub}"),
    ));
    for kind in FREE_KINDS {
        let (head, sub) = winrust_common::widgetfree::preview_sample(kind);
        rows.push(Row::Info(free_kind_name(kind).into(), format!("{head} \u{00B7} {sub}")));
    }
    rows
}

/// (Taskbar & dock, Widgets, the Theme page's taskbar material). One read of
/// the config files builds all three, in the background stage. No config key
/// changed in the split: every switch and choice keeps its id, so choices
/// made before it read back exactly.
pub(super) fn pages() -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let cfg = cfg();
    let states = desk_states();
    let targets = layout_targets(&cfg, &states);
    let head = |s: &str| Row::Header(s.into());
    // widget rows read the visible state (either switch), the rest their key
    let switch = |id: u8| Row::Switch(switch_label(id).into(), Some(widget_visible(&cfg, &states, id)), Op::Personal(id));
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
    widgets.extend(dock_widget_rows());
    widgets.extend(free_rows());
    widgets.extend(widget_preview_rows());
    widgets.extend(tepi_rows());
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
        cycle(t!("HUD громкости и яркости", "Volume & brightness HUD", ja: "音量と明るさのHUD", pt: "HUD de volume e brilho", zh: "音量与亮度提示", cs: "HUD hlasitosti a jasu", es: "HUD de volumen y brillo", de: "HUD für Lautstärke und Helligkeit", fr: "HUD du volume et de la luminosité", tr: "Ses ve parlaklık HUD'ı", tw: "音量與亮度提示", ko: "볼륨·밝기 HUD", id: "HUD volume & kecerahan"), 250),
        cycle(t!("Частота кадров записи", "Recording frame rate", ja: "録画のフレームレート", pt: "Taxa de quadros da gravação", zh: "录制帧率", cs: "Snímková frekvence záznamu", es: "Frecuencia de fotogramas de grabación", de: "Bildrate der Aufnahme", fr: "Fréquence d'images de l'enregistrement", tr: "Kayıt kare hızı", tw: "錄製幀率", ko: "녹화 프레임 속도", id: "Frame rate rekaman"), 251),
        cycle(t!("Макс. ширина записи", "Recording max width", ja: "録画の最大幅", pt: "Largura máxima da gravação", zh: "录制最大宽度", cs: "Max. šířka záznamu", es: "Ancho máximo de grabación", de: "Max. Breite der Aufnahme", fr: "Largeur max. de l'enregistrement", tr: "Kayıt maks. genişliği", tw: "錄製最大寬度", ko: "녹화 최대 너비", id: "Lebar maks. rekaman"), 252),
        cycle(t!("Качество записи", "Recording quality", ja: "録画の画質", pt: "Qualidade da gravação", zh: "录制质量", cs: "Kvalita záznamu", es: "Calidad de grabación", de: "Qualität der Aufnahme", fr: "Qualité de l'enregistrement", tr: "Kayıt kalitesi", tw: "錄製品質", ko: "녹화 품질", id: "Kualitas rekaman"), 253),
    ]);
    widgets.extend(tab_rows());
    widgets.extend(dictation_rows());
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
    /// Which of the twenty desk cards are on (both switches together).
    desk_on: [bool; 20],
    /// The user's own colours: all unset for a built-in template.
    colors: [u32; 7],
    /// The pet glass themes' mascot: applying one brings that species to
    /// the dock, the desktop and its home corner. Other templates leave
    /// the pet exactly as the user keeps it.
    pet: Option<winrust_common::pet::Species>,
    /// The free-widget layout switches (topbar-widgets.txt `free-snap` /
    /// `free-grid`). The widgets themselves are the user's own placement
    /// and stay; a template only settles how they snap.
    free_snap: bool,
    free_grid: i32,
    /// The wallpaper maker's switches (wallpaper-maker.txt). Its scene
    /// assignment is the user's own content and stays in the file; a
    /// template settles on/pause/fps/budget, so no maker from the
    /// previous template keeps painting (off = no timer at all).
    maker: winrust_common::live_wallpaper::Maker,
}

/// The personal.txt keys a template controls, with the plain-desktop
/// values. A template that wants something else overrides its keys, so
/// applying one never leaves half of the previous template behind.
fn tpl_pairs() -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = [
        "macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar", "macos-frosted-glass",
        "macos-mission-control", "macos-launchpad", "macos-spotlight", "macos-stage-manager",
        "macos-genie", "macos-rounded-icons", "hot-corners",
        // every desktop card, not only the five package ones: a template
        // that settled five left the other fifteen standing from the
        // previous look, so the visible set was never the template's set
        "widget-clock", "widget-calendar", "widget-weather", "widget-note",
        "widget-system", "widget-photo", "widget-agenda", "widget-network",
        "widget-analog-clock", "widget-disk", "widget-music", "widget-countdown",
        "widget-sun-moon", "widget-vinyl", "widget-orbit", "widget-polaroid",
        "widget-plant", "widget-aquarium", "widget-rocket", "widget-living-weather",
        "island-expression",
    ].iter().map(|k| (k.to_string(), "0".to_string())).collect();
    for (k, v) in [
        ("hot-corner-top-left", "desktop"), ("hot-corner-top-right", "settings"),
        ("hot-corner-bottom-left", "start"), ("hot-corner-bottom-right", "desktop"),
        ("bar-effect-desktop", "off"), ("bar-effect-window", "off"), ("bar-effect-start", "off"),
        ("bar-effect-opacity", "55"), ("bar-tint", "35"),
        ("dock-max-scale", "160"), ("dock-radius", "90"), ("dock-magnification-mode", "wave"),
        // the plain desktop is the full-width strip; only the macOS
        // template (and a hand-picked type A) carries the dock + menu
        ("taskbar-type", "c"),
        // the wide search field: off on the plain desktop, Glass carries it
        ("search-pill", "0"),
        // the ready-made dock in force (empty = manual) and the one
        // active look: plain, retro:<variant> or cartoon:<theme>. Both
        // are derived state a template/preset writes, never a manual
        // pin, so a stale value cannot keep a hybrid look standing
        ("dock-preset", ""), ("look", "plain"),
        ("island-position", "0"), ("island-size-pct", "100"), ("island-material", "0"),
        ("island-color", "0"), ("island-animation", "0"),
        ("island-show-transfer", "1"), ("island-show-music", "1"), ("island-show-timer", "1"),
        ("island-show-notes", "1"), ("island-show-system", "1"),
        ("island-priority", "0"), ("island-fullscreen", "0"), ("island-maximized", "0"), ("island-click", "0"),
        // the HUD owner and the recorder's shape: the parsers' own
        // defaults, so a template settles them like every island key
        ("island-hud", "auto"), ("island-record-fps", "15"),
        ("island-record-width", "1280"), ("island-record-quality", "80"),
        // the tab frame and its quiet extras: off until a template (or the
        // user, after it) turns them on; the order is the full default
        ("island-tabs", "0"), ("island-tab-order", TAB_ORDER_PRESETS[0]),
        ("island-prayer-notify", "0"), ("island-meeting", "0"),
        ("island-otp", "0"), ("island-update-check", "0"),
        // the pet: absent unless the template is a pet glass theme. The
        // name, fur and accessory are the user's own and are not template
        // keys, so switching templates never renames their pet.
        ("pet-enabled", "0"), ("pet-species", "cat"), ("pet-fur", "ginger"), ("pet-dock", "0"),
        ("pet-roam", "0"), ("pet-home", "0"), ("pet-weather", "off"),
        // dock widgets: switches and glow look are template keys; the
        // countdowns and habits themselves are the user's own content
        ("dock-countdown", "0"), ("dock-habit", "0"),
        ("dock-glow", "0"), ("dock-glow-style", "halo"), ("dock-glow-intensity", "55"),
        ("dock-pill-size", "m"), ("dock-display", "all"),
        ("dock-morph", "0"), ("dock-morph-corner", "br"), ("dock-morph-toggle", "click"),
        ("dock-profile-sel", "0"), ("dock-clock-dot", "1"),
        // the mood surface: a plain template clears the mood, its focus
        // and its wallpaper playlist, so no half of a mood is left
        // standing behind a template (the playlist items themselves and
        // the pet's name/fur/accessory are the user's own and stay)
        ("mood-profile", ""), ("focus-mode", "0"), ("focus-minutes", "50"),
        ("game-mode", "0"), ("playlist", "0"), ("playlist-rotation", "30"),
        ("pet-focus-enabled", "0"), ("pet-focus-sound", "1"),
        // the two switches that would otherwise fight a template on the
        // next tick (the clock flipping the theme at sunset, the
        // wallpaper repainting the accent): a template settles them off
        // like a mood does, and `pair_value` reads exactly this key set
        // back — no controlled key lives outside `tpl_pairs`
        ("scheduled-theme", "0"), ("accent-from-wallpaper", "0"),
        // cartoon asset packs: neutral = none, so leaving a cartoon theme
        // clears its cursor/wallpaper/sound pack names (manual pins win)
        ("sound-cursor-per-theme", "0"), ("cursor-pack", ""), ("sound-pack", ""),
        ("wallpaper-pack", ""), ("wallpaper-variant", ""),
        ("night-warm", "0"), ("night-warm-kelvin", "2700"),
        // the retro look: empty means no retro template is applied
        ("retro", ""), ("retro-sky-top", ""), ("retro-sky-bottom", ""),
        ("retro-hill", ""), ("retro-bar-top", ""), ("retro-bar-bottom", ""),
        ("retro-bar-height", ""), ("retro-bar-radius", ""), ("retro-bevel", ""),
        ("retro-start-top", ""), ("retro-start-bottom", ""),
        ("retro-start-radius", ""), ("retro-start-label", ""),
        ("retro-accent", ""), ("retro-text", ""), ("retro-clock-plate", ""),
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

/// The material keys: bar effect per shell state, its opacity/tint, the
/// macOS frosted surface and the island's material. A pet theme or a mood
/// profile never sets them — not to acrylic/glass, and not to off either —
/// so the material stays whatever the user chose by hand, before, during
/// and after the theme/profile. Only a template whose whole point is a
/// material (Glass, macOS) still carries them.
const MATERIAL_KEYS: [&str; 7] = [
    "bar-effect-desktop", "bar-effect-window", "bar-effect-start",
    "bar-effect-opacity", "bar-tint", "macos-frosted-glass", "island-material",
];

fn drop_material_pairs(tpl: &mut Tpl) {
    tpl.pairs.retain(|(k, _)| !MATERIAL_KEYS.contains(&k.as_str()));
}

// ---------------------------------------------------------------- look + dock preset state
//
// One active look, by construction: `look` is plain, retro:<variant> or
// cartoon:<theme>, derived from the template being applied and written
// with it. A template never carries both sides: normalising clears the
// retro numbers on a cartoon/plain look and the cartoon packs on a
// retro look, and every gallery click releases stale pins on the look
// keys (see `tpl_identity_keys`), so a blue retro bar under a paw
// pattern cannot be assembled from leftovers. The paw pattern itself is
// painted from the cartoon palette (common::style::active_cartoon) and
// the retro bar from the retro keys; both follow the same single
// template, whose palette is one or the other, never both.
//
// The ready-made dock in force is named by `dock-preset`
// (classic|macos|minimal|floating, empty = manual). The row is on only
// when the marker names it (or no marker names another) AND the dock
// fields still match the preset exactly, so a hand edit — which clears
// the marker — or an outside edit that moved a field reads honestly
// off instead of every row off under a dock shaped like a preset.
// `dock-preset-before` holds the manual dock fields from before the
// preset, so clicking the active preset again rolls back to them.

/// The retro look's keys, as one family.
const RETRO_KEYS: [&str; 16] = [
    "retro", "retro-sky-top", "retro-sky-bottom", "retro-hill",
    "retro-bar-top", "retro-bar-bottom", "retro-bar-height",
    "retro-bar-radius", "retro-bevel", "retro-start-top",
    "retro-start-bottom", "retro-start-radius", "retro-start-label",
    "retro-accent", "retro-text", "retro-clock-plate",
];

/// Every field a ready-made dock sets, in ledger key form. A manual
/// edit to any of them ends the preset; a dock-carrying template
/// releases stale pins on all of them.
const DOCK_FIELD_KEYS: [&str; 16] = [
    "@style", "@side", "@bar-size", "@icon-size", "@align-left",
    "@start-left", "@autohide", "@floating", "@indicator",
    "macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar",
    "taskbar-type", "dock-max-scale", "dock-radius",
    "dock-magnification-mode",
];

/// Derived state, never a manual pin: the look and the preset marker
/// describe what is applied, they are not a choice to preserve.
const DERIVED_KEYS: [&str; 2] = ["look", "dock-preset"];

/// The fifteen dock fields a preset controls, as one comparable value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct DockFields {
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
    taskbar_type: TaskbarType,
    menu_bar: bool,
}

impl DockFields {
    /// The plain strip a preset rolls back to when no manual snapshot
    /// was recorded (a legacy config, a migrated marker): turning a
    /// preset off always has a visible effect.
    fn plain() -> DockFields {
        DockFields {
            style: Style::Normal, side: Side::Bottom, bar_size: 1,
            icon_size: 60, align_left: false, start_left: false,
            autohide: st::AutoHide::Off, floating: false,
            magnification: false, stacks: false, scale: 160, radius: 90,
            indicator: 0, taskbar_type: TaskbarType::Strip, menu_bar: false,
        }
    }

    fn encode(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        [
            self.style.name().to_string(), self.side.name().to_string(),
            self.bar_size.to_string(), self.icon_size.to_string(),
            b(self.align_left).into(), b(self.start_left).into(),
            (self.autohide as u8).to_string(), b(self.floating).into(),
            b(self.magnification).into(), b(self.stacks).into(),
            self.scale.to_string(), self.radius.to_string(),
            self.indicator.to_string(), self.taskbar_type.as_str().into(),
            b(self.menu_bar).into(),
        ].join(",")
    }

    fn parse(text: &str) -> Option<DockFields> {
        let f: Vec<&str> = text.trim().split(',').collect();
        if f.len() != 15 {
            return None;
        }
        let flag = |v: &str| match v { "1" => Some(true), "0" => Some(false), _ => None };
        Some(DockFields {
            style: Style::parse(f[0]),
            side: Side::parse(f[1]),
            bar_size: f[2].parse().ok()?,
            icon_size: f[3].parse().ok()?,
            align_left: flag(f[4])?,
            start_left: flag(f[5])?,
            autohide: match f[6] { "1" => st::AutoHide::Always, "2" => st::AutoHide::Smart, "0" => st::AutoHide::Off, _ => return None },
            floating: flag(f[7])?,
            magnification: flag(f[8])?,
            stacks: flag(f[9])?,
            scale: f[10].parse().ok()?,
            radius: f[11].parse().ok()?,
            indicator: f[12].parse().ok()?,
            taskbar_type: TaskbarType::parse(f[13])?,
            menu_bar: flag(f[14])?,
        })
    }
}

fn tpl_pair<'a>(tpl: &'a Tpl, key: &str) -> Option<&'a str> {
    tpl.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn tpl_dock_fields(tpl: &Tpl) -> DockFields {
    let flag = |key: &str| tpl_pair(tpl, key) == Some("1");
    DockFields {
        style: tpl.style,
        side: tpl.side,
        bar_size: tpl.bar_size,
        icon_size: tpl.icon_size,
        align_left: tpl.align_left,
        start_left: tpl.start_left,
        autohide: tpl.autohide,
        floating: tpl.floating,
        magnification: flag("macos-dock-magnification"),
        stacks: flag("macos-dock-stacks"),
        scale: tpl_pair(tpl, "dock-max-scale").and_then(|v| v.parse().ok()).unwrap_or(160),
        radius: tpl_pair(tpl, "dock-radius").and_then(|v| v.parse().ok()).unwrap_or(90),
        indicator: tpl.indicator,
        taskbar_type: tpl_pair(tpl, "taskbar-type").and_then(TaskbarType::parse).unwrap_or(TaskbarType::Strip),
        menu_bar: flag("macos-menu-bar"),
    }
}

fn current_dock_fields(cfg: &PersonalConfig) -> DockFields {
    DockFields {
        style: st::style(),
        side: st::side(),
        bar_size: st::bar_size(),
        icon_size: st::icon_size(),
        align_left: st::align_left(),
        start_left: st::start_left(),
        autohide: st::autohide_mode(),
        floating: st::floating(),
        magnification: cfg.macos_dock_magnification,
        stacks: cfg.macos_dock_stacks,
        scale: cfg.dock_max_scale_pct,
        radius: cfg.dock_radius_px,
        indicator: indicator_value(),
        taskbar_type: cfg.taskbar_type,
        menu_bar: cfg.macos_menu_bar,
    }
}

/// The one look a template is: a valid retro variant wins over cartoon
/// packs a hand-edited saved template also carries (normalising then
/// clears the packs), a cartoon mascot/pack next, plain otherwise.
fn tpl_look(tpl: &Tpl) -> String {
    if let Some(key) = tpl_pair(tpl, "retro").filter(|v| !v.is_empty()) {
        if let Some(retro) = winrust_common::widgetfree::retro_of(key) {
            return format!("retro:{}", retro.key);
        }
    }
    if let Some(species) = tpl.pet {
        if let Some(theme) = st::CARTOON_THEMES.iter().find(|t| t.species == species) {
            return format!("cartoon:{}", theme.id);
        }
    }
    for key in ["cursor-pack", "wallpaper-pack"] {
        if let Some(theme) = tpl_pair(tpl, key).and_then(st::cartoon_theme) {
            return format!("cartoon:{}", theme.id);
        }
    }
    "plain".into()
}

/// Whether a template brings its own dock shape (a dock style, a dock
/// taskbar type, or a cartoon mascot pill): its dock fields are its
/// identity, so an explicit click releases stale dock pins. A strip
/// template (Glass, Meadow, Kopi) does not: a magnification or menu
/// bar the user set by hand after the previous theme stays theirs.
fn tpl_carries_dock(tpl: &Tpl) -> bool {
    tpl.pet.is_some()
        || matches!(tpl.style, Style::Mac | Style::Dock)
        || matches!(tpl_pair(tpl, "taskbar-type"), Some("a" | "b"))
}

fn tpl_set_if_present(tpl: &mut Tpl, key: &str, value: &str) {
    if let Some(pair) = tpl.pairs.iter_mut().find(|(k, _)| k == key) {
        pair.1 = value.to_string();
    }
}

/// Settles a template's derived state: the single look (clearing the
/// other side's keys, so retro and cartoon can never both stand) and
/// the ready-made dock it exactly matches, if any. Keys a mood
/// deliberately does not carry stay absent.
fn tpl_normalize(tpl: &mut Tpl) {
    let look = tpl_look(tpl);
    if look.starts_with("retro:") {
        for key in ["cursor-pack", "sound-pack", "wallpaper-pack", "wallpaper-variant"] {
            tpl_set_if_present(tpl, key, "");
        }
        tpl_set_if_present(tpl, "sound-cursor-per-theme", "0");
    } else {
        for key in RETRO_KEYS {
            tpl_set_if_present(tpl, key, "");
        }
    }
    tpl_set_if_present(tpl, "look", &look);
    let fields = tpl_dock_fields(tpl);
    let marker = dock_presets().iter()
        .find(|p| p.fields() == fields)
        .map_or("", |p| p.name);
    tpl_set_if_present(tpl, "dock-preset", marker);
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
        colors: [u32::MAX; 7],
        pet: None,
        free_snap: false,
        free_grid: 25,
        maker: winrust_common::live_wallpaper::Maker::default(),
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

/// The built-in templates. A template with a colour theme carries
/// that theme's own style, radius, opacity and icons, so what the gallery
/// shows is exactly what applying it leaves behind.
fn builtin_templates() -> Vec<Tpl> {
    let mut out = Vec::new();
    // Windows: the plain taskbar, centred, nothing floating
    out.push(tpl_base("Windows".into()));
    // macOS: the whole package, dock and menu bar and island together.
    // Stage Manager is the one surface left off by default: it rearranges
    // every window, so the template settles it 0 and the user opts in.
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
        "macos-mission-control", "macos-launchpad", "macos-spotlight",
        "macos-genie", "macos-rounded-icons", "hot-corners", "island-expression",
    ]);
    tpl_set(&mut t, "hot-corner-top-left", "mission-control");
    tpl_set(&mut t, "hot-corner-top-right", "spotlight");
    tpl_set(&mut t, "hot-corner-bottom-left", "launchpad");
    tpl_set(&mut t, "taskbar-type", "a");
    // the dock wave: neighbours move aside, capsule radius, dot mark
    tpl_set(&mut t, "dock-magnification-mode", "wave");
    tpl_set(&mut t, "dock-max-scale", "160");
    tpl_set(&mut t, "dock-radius", "90");
    tpl_set(&mut t, "bar-effect-desktop", "acrylic");
    tpl_set(&mut t, "bar-effect-window", "blur");
    tpl_set(&mut t, "bar-effect-start", "acrylic");
    tpl_set(&mut t, "island-material", "1");
    tpl_set(&mut t, "island-tabs", "1");
    tpl_widgets(&mut t, &["clock", "calendar", "weather", "system", "music"]);
    out.push(t);
    // Aurora Malam: a deep night sky with an aurora-green accent, the
    // island and the night widgets. Its numbers come from the one token
    // definition in common::style and it carries that palette as its own
    // colours, so the gallery card and the applied desktop agree exactly.
    let mut t = tpl_base("Aurora Malam".into());
    t.style = Style::Dock;
    t.radius = st::AURORA_MALAM_TOKENS.radius as u8;
    t.opacity = st::AURORA_MALAM_TOKENS.opacity;
    t.icon_variant = st::AURORA_MALAM_TOKENS.icon_variant;
    t.icon_size = 70;
    t.indicator = st::AURORA_MALAM_TOKENS.indicator;
    t.colors = st::AURORA_MALAM_TOKENS.pal.colors();
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &["macos-dock-magnification", "island-expression"]);
    tpl_set(&mut t, "dock-magnification-mode", "inplace");
    tpl_set(&mut t, "dock-max-scale", "140");
    tpl_set(&mut t, "island-tabs", "1");
    tpl_widgets(&mut t, &["clock", "sun-moon", "music"]);
    out.push(t);
    // Kopi: warm and calm, the island and the everyday widgets
    let mut t = tpl_base(t!("Кофе", "Coffee", ja: "コーヒー", pt: "Café", zh: "咖啡", cs: "Káva", es: "Café", de: "Kaffee", fr: "Café", tr: "Kahve", tw: "咖啡", ko: "커피", id: "Kopi").into());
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
    // strong enough that the cream is the bar's colour, not the
    // wallpaper's: at the plain 55/35 the bar went tan over brown and
    // the Start mark and date washed out (run169)
    tpl_set(&mut t, "bar-effect-opacity", "88");
    tpl_set(&mut t, "bar-tint", "80");
    tpl_set(&mut t, "island-tabs", "1");
    tpl_set(&mut t, "island-tab-order", TAB_ORDER_PRESETS[1]);
    tpl_widgets(&mut t, &["clock", "calendar", "weather"]);
    out.push(t);
    // Glass: a material, not a shell. Where macOS above is the whole
    // package (menu bar, stacks, Mission Control, Launchpad, Spotlight,
    // genie, hot corners, wave magnification, dot
    // indicator, five widgets, appearance following Windows), Glass is
    // only light frosted surfaces on the plain full-width strip
    // (Style::Normal, taskbar type C, not floating): no menu bar and
    // none of the macOS surfaces, magnification in place under a pill
    // indicator, the bar stays put (autohide off), the island and bar
    // states are acrylic, and three quiet widgets stand on the desktop.
    let mut t = tpl_base(t!("Стекло", "Glass", ja: "ガラス", pt: "Vidro", zh: "玻璃", cs: "Sklo", es: "Cristal", de: "Glas", fr: "Verre", tr: "Cam", tw: "玻璃", ko: "유리").into());
    t.theme = Some("builtin:glass-terang".into());
    t.style = Style::Normal;
    t.floating = false;
    tpl_set(&mut t, "taskbar-type", "c");
    tpl_set(&mut t, "search-pill", "1"); // the wide search field, as a glass strip carries it
    t.radius = 16; // the theme file's own radius, as corner_radius reads it
    t.opacity = 80; // and its opacity, so card and desktop agree
    t.icon_variant = 1;
    t.icon_size = 70;
    t.indicator = 0;
    t.autohide = st::AutoHide::Off;
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &["macos-dock-magnification", "macos-frosted-glass", "macos-rounded-icons", "island-expression"]);
    tpl_set(&mut t, "dock-magnification-mode", "inplace");
    tpl_set(&mut t, "dock-max-scale", "140");
    tpl_set(&mut t, "dock-radius", "50");
    tpl_set(&mut t, "bar-effect-desktop", "acrylic");
    tpl_set(&mut t, "bar-effect-window", "acrylic");
    tpl_set(&mut t, "bar-effect-start", "acrylic");
    tpl_set(&mut t, "bar-effect-opacity", "30");
    tpl_set(&mut t, "bar-tint", "15");
    tpl_set(&mut t, "island-material", "1");
    tpl_set(&mut t, "island-tabs", "1");
    tpl_widgets(&mut t, &["clock", "weather", "music"]);
    out.push(t);
    // Minimal: small, quiet, almost nothing on screen — but a real
    // palette of its own (MINIMAL_TOKENS, carried as its colours like
    // Aurora Malam), tinted strongly enough to read on any wallpaper.
    // It used to carry no colours and a transparent bar at 15%: over a
    // brown wallpaper there was effectively no bar, and the black
    // gallery card promised a look applying never left (run169).
    let mut t = tpl_base(t!("Минимализм", "Minimal", ja: "ミニマル", pt: "Mínimo", zh: "极简", cs: "Minimalistický", es: "Mínimo", de: "Minimal", fr: "Minimal", tr: "Sade", tw: "極簡", ko: "미니멀").into());
    t.bar_size = 0;
    t.icon_size = 50;
    t.autohide = st::AutoHide::Smart;
    t.radius = st::MINIMAL_TOKENS.radius as u8;
    t.opacity = st::MINIMAL_TOKENS.opacity;
    t.icon_variant = st::MINIMAL_TOKENS.icon_variant;
    t.indicator = st::MINIMAL_TOKENS.indicator;
    t.colors = st::MINIMAL_TOKENS.pal.colors();
    tpl_set(&mut t, "bar-effect-desktop", "tinted");
    tpl_set(&mut t, "bar-effect-window", "tinted");
    tpl_set(&mut t, "bar-effect-start", "tinted");
    tpl_set(&mut t, "bar-effect-opacity", "82");
    tpl_set(&mut t, "bar-tint", "80");
    out.push(t);
    // Sakura: soft pink and calm, the island and the everyday widgets;
    // radius/opacity/icons are the builtin:sakura theme file's own, like
    // Kopi Susu above, so card and desktop agree
    let mut t = tpl_base("Sakura".into());
    t.theme = Some("builtin:sakura".into());
    t.radius = 14;
    t.opacity = 92;
    t.icon_variant = 0;
    t.indicator = 1;
    t.island = [1, 0, 2, 0];
    tpl_on(&mut t, &["island-expression"]);
    tpl_set(&mut t, "island-tabs", "1");
    tpl_widgets(&mut t, &["clock", "calendar", "weather"]);
    out.push(t);
    // Senja Oren / Gerimis Cokelat (additional opt-in templates after the
    // existing looks): the pet is the mascot, Style::Dock cream pill
    // per mockup, full CartoonTheme::pairs() as the theme layer
    for (theme, name) in [
        (st::CARTOON_THEMES[0], t!("Senja Oren", "Senja Oren", ja: "Senja Oren", pt: "Senja Oren", zh: "Senja Oren", cs: "Senja Oren", es: "Senja Oren", de: "Senja Oren", fr: "Senja Oren", tr: "Senja Oren", tw: "Senja Oren", ko: "Senja Oren", id: "Senja Oren")),
        (st::CARTOON_THEMES[1], t!("Gerimis Cokelat", "Gerimis Cokelat", ja: "Gerimis Cokelat", pt: "Gerimis Cokelat", zh: "Gerimis Cokelat", cs: "Gerimis Cokelat", es: "Gerimis Cokelat", de: "Gerimis Cokelat", fr: "Gerimis Cokelat", tr: "Gerimis Cokelat", tw: "Gerimis Cokelat", ko: "Gerimis Cokelat", id: "Gerimis Cokelat")),
    ] {
        let mut t = tpl_base(name.into());
        // Style::Dock cream pill (mockup slides 2/5); pairs() is the whole
        // theme layer (solid dock and island, cursor/wallpaper packs,
        // inplace magnification) and ownership restores the pre-theme
        // values on leave while manual edits during the theme stay pinned.
        // Material keys are not the theme's (see MATERIAL_KEYS): the
        // painters draw the solid cartoon surface over whatever material
        // the user chose by hand, before, during and after the theme.
        t.style = theme.style;
        t.radius = theme.radius;
        t.opacity = theme.opacity;
        t.icon_variant = theme.icon_variant;
        t.icon_size = 70;
        t.indicator = 1;
        t.island = [1, 0, 2, 0];
        t.colors = theme.colors();
        t.pet = Some(theme.species);
        tpl_on(&mut t, &["macos-dock-magnification", "macos-rounded-icons", "island-expression"]);
        tpl_set(&mut t, "island-tabs", "1");
        for (k, v) in theme.pairs() {
            tpl_set(&mut t, k, &v);
        }
        drop_material_pairs(&mut t);
        tpl_widgets(&mut t, &["clock", "calendar", "weather", "system", "music"]);
        out.push(t);
    }
    // Retro: three own-drawn nostalgia looks, applied from the same gallery
    for key in ["meadow", "teal", "sunset"] {
        let Some(retro) = winrust_common::widgetfree::retro_of(key) else { continue };
        let name = match key {
            "meadow" => t!("Луг", "Meadow", ja: "草原", pt: "Prado", zh: "草原", cs: "Louka", es: "Pradera", de: "Wiese", fr: "Prairie", tr: "Çayır", tw: "草原", ko: "초원"),
            "teal" => t!("Бирюза", "Teal", ja: "ティール", pt: "Verde-azulado", zh: "蓝绿", cs: "Tyrkys", es: "Verde azulado", de: "Petrol", fr: "Sarcelle", tr: "Turkuaz", tw: "藍綠", ko: "청록"),
            _ => t!("Закат", "Sunset", ja: "夕日", pt: "Pôr do sol", zh: "日落", cs: "Západ slunce", es: "Atardecer", de: "Sonnenuntergang", fr: "Coucher de soleil", tr: "Gün batımı", tw: "日落", ko: "노을"),
        };
        let mut t = tpl_base(name.into());
        t.style = retro.style();
        t.radius = retro.bar_radius.clamp(0, 24) as u8;
        t.opacity = 100;
        t.colors = retro.colors();
        for (k, v) in retro.pairs() {
            tpl_set(&mut t, k, &v);
        }
        out.push(t);
    }
    for tpl in &mut out {
        tpl_normalize(tpl);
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
            "tpl-free-snap" => tpl.free_snap = v == "1",
            "tpl-free-grid" => tpl.free_grid = v.parse().unwrap_or(25).clamp(5, 100),
            "tpl-maker-on" => tpl.maker.on = v == "1",
            "tpl-maker-pause-fullscreen" => tpl.maker.pause_fullscreen = v == "1",
            "tpl-maker-pause-lock" => tpl.maker.pause_lock = v == "1",
            "tpl-maker-pause-battery" => tpl.maker.pause_battery = v == "1",
            "tpl-maker-battery-below" => tpl.maker.battery_below = v.parse().unwrap_or(20).clamp(5, 90),
            "tpl-maker-fps" => tpl.maker.fps_cap = v.parse().unwrap_or(30).clamp(5, 60),
            "tpl-maker-accent-follow" => tpl.maker.accent_follow = v == "1",
            "tpl-maker-budget-cpu" => tpl.maker.budget.cpu_pct_x10 = v.parse().unwrap_or(50).clamp(5, 500),
            "tpl-maker-budget-mem" => tpl.maker.budget.mem_mb = v.parse().unwrap_or(256).clamp(32, 2048),
            "tpl-maker-budget-paint" => tpl.maker.budget.paint_us = v.parse().unwrap_or(4000).clamp(500, 50_000),
            "tpl-colors" => {
                for (i, part) in v.split(',').take(7).enumerate() {
                    if let Ok(n) = u32::from_str_radix(part.trim(), 16) {
                        tpl.colors[i] = n;
                    }
                }
            }
            // only the keys a template controls: an unknown line in a
            // saved file (a newer build's key, a hand-added automation
            // switch) is ignored, never carried into the desktop by
            // applying the template
            _ if tpl.pairs.iter().any(|(pk, _)| pk == k) => tpl_set(&mut tpl, k, v),
            _ => {}
        }
    }
    if tpl.name.is_empty() {
        tpl.name = stem.to_string();
    }
    // an older saved template may carry only one of a card's two switches;
    // either one meant the card was up, so both settle on together
    for (i, name) in DESK_NAMES.iter().enumerate() {
        let key = format!("widget-{name}");
        let pair_on = tpl.pairs.iter().any(|(k, v)| *k == key && v == "1");
        tpl.desk_on[i] = tpl.desk_on[i] || pair_on;
        let on = tpl.desk_on[i];
        tpl_set(&mut tpl, &key, if on { "1" } else { "0" });
    }
    // a saved file cannot smuggle a hybrid look or a preset marker its
    // own fields do not match: both are re-derived, never trusted
    tpl_normalize(&mut tpl);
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
    put("tpl-free-snap", (tpl.free_snap as u8).to_string());
    put("tpl-free-grid", tpl.free_grid.to_string());
    for (k, v) in maker_pairs(&tpl.maker) {
        put(&format!("tpl-maker-{k}"), v);
    }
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

/// The wallpaper-maker keys a template controls, with their values. The
/// scene assignment (`base` / `monitor`) is deliberately not among them.
fn maker_pairs(m: &winrust_common::live_wallpaper::Maker) -> Vec<(&'static str, String)> {
    vec![
        ("on", (m.on as u8).to_string()),
        ("pause-fullscreen", (m.pause_fullscreen as u8).to_string()),
        ("pause-lock", (m.pause_lock as u8).to_string()),
        ("pause-battery", (m.pause_battery as u8).to_string()),
        ("battery-below", m.battery_below.clamp(5, 90).to_string()),
        ("fps", m.fps_cap.clamp(5, 60).to_string()),
        ("accent-follow", (m.accent_follow as u8).to_string()),
        ("budget-cpu", m.budget.cpu_pct_x10.to_string()),
        ("budget-mem", m.budget.mem_mb.to_string()),
        ("budget-paint", m.budget.paint_us.to_string()),
    ]
}

/// Whether two makers agree on every key a template controls.
fn maker_same(a: &winrust_common::live_wallpaper::Maker, b: &winrust_common::live_wallpaper::Maker) -> bool {
    maker_pairs(a) == maker_pairs(b)
}

/// Writes the maker's controlled keys into wallpaper-maker.txt line by
/// line (the scene assignment and unknown keys survive) and reads back.
fn write_maker(m: &winrust_common::live_wallpaper::Maker) -> bool {
    use std::io::Write;
    let Some(path) = winrust_common::live_wallpaper::maker_file() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let pairs = maker_pairs(m);
    let text = edit_lines(&read_bounded(&path), &pairs);
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    maker_same(&winrust_common::live_wallpaper::Maker::parse(&read_bounded(&path)), m)
}

fn maker_now() -> winrust_common::live_wallpaper::Maker {
    winrust_common::live_wallpaper::maker_file()
        .map(|p| winrust_common::live_wallpaper::Maker::parse(&read_bounded(&p)))
        .unwrap_or_default()
}

fn free_now() -> (bool, i32) {
    let text = widgets_path().map(|p| read_bounded(&p)).unwrap_or_default();
    let layout = winrust_common::widgetfree::Layout::parse(&text);
    (layout.snap, layout.grid)
}

/// The current value of a controlled personal.txt key, as the text a
/// template stores for it. `text` is the whole personal.txt, for the keys
/// the personalisation model does not carry (island tabs, pet, retro).
/// None for a key no template controls.
fn pair_value(cfg: &PersonalConfig, text: &str, key: &str) -> Option<String> {
    let flag = |on: bool| if on { "1".to_string() } else { "0".to_string() };
    Some(match key {
        "macos-dock-magnification" => flag(cfg.macos_dock_magnification),
        "taskbar-type" => cfg.taskbar_type.as_str().to_string(),
        "search-pill" => flag(cfg.search_pill),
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
        "dock-magnification-mode" => if cfg.dock_magnification_inplace { "inplace".into() } else { "wave".into() },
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
        "island-hud" => match winrust_common::hud::parse_hud_mode(text) {
            winrust_common::hud::HudMode::Auto => "auto".to_string(),
            winrust_common::hud::HudMode::Island => "island".to_string(),
            winrust_common::hud::HudMode::System => "system".to_string(),
        },
        "island-record-fps" => winrust_common::record::parse_record_config(text).fps.to_string(),
        "island-record-width" => winrust_common::record::parse_record_config(text).max_width.to_string(),
        "island-record-quality" => winrust_common::record::parse_record_config(text).quality.to_string(),
        "island-tabs" => flag(winrust_common::island_tabs::parse_tab_config(text).tabs_on),
        "island-tab-order" => tab_order_text(&winrust_common::island_tabs::parse_tab_config(text).order),
        "island-prayer-notify" => flag(winrust_common::island_tabs::parse_tab_config(text).prayer_notify),
        "island-meeting" => flag(winrust_common::island_tabs::parse_tab_config(text).meeting_mode),
        "island-otp" => flag(winrust_common::island_tabs::parse_tab_config(text).otp_copy),
        "island-update-check" => flag(winrust_common::island_tabs::parse_tab_config(text).update_check),
        "pet-enabled" => flag(winrust_common::pet::PetConfig::from_personal_text(text).enabled),
        "pet-species" => winrust_common::pet::PetConfig::from_personal_text(text).species.as_str().to_string(),
        "pet-fur" => winrust_common::pet::PetConfig::from_personal_text(text).fur.as_str().to_string(),
        "pet-dock" => flag(winrust_common::pet::PetConfig::from_personal_text(text).dock),
        "pet-roam" => flag(winrust_common::pet::PetConfig::from_personal_text(text).roam),
        "pet-home" => flag(winrust_common::pet::PetConfig::from_personal_text(text).home),
        "pet-weather" => winrust_common::pet::PetConfig::from_personal_text(text).weather.as_str().to_string(),
        "dock-countdown" => flag(winrust_common::dock_widgets::DockWidgets::from_personal_text(text).countdown_on),
        "dock-habit" => flag(winrust_common::dock_widgets::DockWidgets::from_personal_text(text).habit_on),
        "dock-glow" => flag(winrust_common::dock_widgets::DockWidgets::from_personal_text(text).glow_on),
        "dock-glow-style" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).glow_style.as_str().to_string(),
        "dock-glow-intensity" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).glow_intensity.to_string(),
        "dock-pill-size" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).pill_size.as_str().to_string(),
        "dock-display" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).display.as_str().to_string(),
        "dock-morph" => flag(winrust_common::dock_widgets::DockWidgets::from_personal_text(text).morph_on),
        "dock-morph-corner" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).morph_corner.as_str().to_string(),
        "dock-morph-toggle" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).morph_toggle.as_str().to_string(),
        "dock-profile-sel" => winrust_common::dock_widgets::DockWidgets::from_personal_text(text).profile_sel.to_string(),
        "dock-clock-dot" => flag(winrust_common::dock_widgets::DockWidgets::from_personal_text(text).clock_dot),
        "mood-profile" => cfg.mood_profile.map(|m| m.as_str().to_string()).unwrap_or_default(),
        "focus-mode" => flag(cfg.focus_mode),
        "focus-minutes" => cfg.focus_minutes.to_string(),
        "game-mode" => flag(cfg.game_mode),
        "playlist" => flag(cfg.playlist),
        "playlist-rotation" => cfg.playlist_rotation_minutes.to_string(),
        "pet-focus-enabled" => flag(winrust_common::pet::FocusConfig::from_personal_text(text).enabled),
        "pet-focus-sound" => flag(winrust_common::pet::FocusConfig::from_personal_text(text).sound),
        "night-warm" => flag(cfg.night_warm),
        "night-warm-kelvin" => cfg.night_warm_kelvin.to_string(),
        "scheduled-theme" => flag(cfg.scheduled_theme),
        "accent-from-wallpaper" => flag(cfg.accent_from_wallpaper),
        "sound-cursor-per-theme" => flag(cfg.sound_cursor_per_theme),
        "cursor-pack" => cfg.assets.cursor_pack.clone(),
        "sound-pack" => cfg.assets.sound_pack.clone(),
        "wallpaper-pack" | "wallpaper-variant" | "dock-preset" | "look" => text
            .lines()
            .filter_map(|l| l.split_once('='))
            .rfind(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default(),
        _ if key == "retro" || key.starts_with("retro-") => text
            .lines()
            .filter_map(|l| l.split_once('='))
            .rfind(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default(),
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
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    // every card: a template controls all twenty switches now, so the
    // active mark is honest about the whole visible set, not five of it
    let desk_ok = (0..20).all(|i| desk[i].on == tpl.desk_on[i]);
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
        && tpl.pairs.iter().all(|(k, v)| pair_value(cfg, &text, k).as_deref() == Some(v.as_str()))
        && free_now() == (tpl.free_snap, tpl.free_grid)
        && maker_same(&maker_now(), &tpl.maker)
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
    widgets: String,
    maker: String,
    island: [u32; 4],
    indicator: u32,
    desk: [DeskState; 20],
    wallpaper: Option<std::path::PathBuf>, // restored if a retro apply rolls back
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
        widgets: widgets_path().map(|p| read_bounded(&p)).unwrap_or_default(),
        maker: winrust_common::live_wallpaper::maker_file().map(|p| read_bounded(&p)).unwrap_or_default(),
        island: [island_value(0), island_value(1), island_rest(), island_value(3)],
        indicator: indicator_value(),
        desk: desk_states(),
        wallpaper: winrust_common::wallpaper::stamp().0,
    }
}

fn restore_file(path: Option<std::path::PathBuf>, text: &str) -> bool {
    use std::io::Write;
    let Some(path) = path else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    written.is_ok() && read_bounded(&path) == text
}

fn look_rollback(before: &LookBefore) {
    if let Some(wp) = &before.wallpaper {
        // a retro apply may already have painted its sky/hill wallpaper
        if winrust_common::wallpaper::stamp().0.as_deref() != Some(wp.as_path()) {
            winrust_common::wallpaper::set_for_monitor(None, wp);
        }
    }
    let _ = restore_personal(&before.personal);
    let _ = restore_file(widgets_path(), &before.widgets);
    let _ = restore_file(winrust_common::live_wallpaper::maker_file(), &before.maker);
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
fn apply_template(tpl: &Tpl, wallpaper_pinned: bool) -> bool {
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
        // every controlled key in one line-editing write: island tabs and
        // order, the pet, retro, widgets, material — no residue of the
        // previous template, and unknown keys in the file survive
        let pairs: Vec<(&str, String)> = tpl.pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        ok = write_personal(&pairs);
        // a retro template is not applied until the desktop wears it: its
        // sky/hill wallpaper is generated and set with the bar's bevel and
        // Start word; a refusal rolls the whole look back, wallpaper too.
        // A wallpaper the user pinned by hand is never overwritten — not
        // by Meadow, Teal or Sunset (run169) — the bar still changes.
        if ok && !wallpaper_pinned && winrust_common::cartoon_wallpaper::manual_pin().is_none() {
            if let Some((_, key)) = tpl.pairs.iter().find(|(k, v)| k == "retro" && !v.is_empty()) {
                ok = winrust_common::widgetfree::apply_retro_wallpaper(key).unwrap_or(false);
            }
        }
    }
    if ok {
        ok = write_widgets(&[
            ("free-snap", (tpl.free_snap as u8).to_string()),
            ("free-grid", tpl.free_grid.clamp(5, 100).to_string()),
        ]) && write_maker(&tpl.maker);
    }
    if ok {
        for (i, v) in tpl.island.into_iter().enumerate() {
            ok = ok && write_island_file(i, v);
        }
    }
    if ok {
        // both switches of every card settle together (the widget-* keys
        // above, the desk.<name> flags here), so the set the template
        // enables is the set on the desktop — and a card it does not
        // enable cannot stay up on the other switch
        let mut states = desk_states();
        for i in 0..20 {
            states[i].on = tpl.desk_on[i];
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

// ---------------------------------------------------------------- ownership
//
// The bookkeeping is `winrust_common::ownership` (theme and profile are
// separate layers, PROFILE_LAYER over THEME_LAYER); this section is the
// caller wiring: snapshot every tracked key, write the returned changes,
// persist the ledger in %APPDATA%\WinRust\look-ownership.txt. From then on:
//   * a key whose current value differs from the applied one was edited
//     by hand — it is user-owned, and switching theme/profile (or turning
//     the profile off) preserves it instead of overwriting/restoring it;
//   * a key still at its applied value is profile-owned — switching
//     settles it to the next look, and profile-off restores exactly its
//     pre-profile value;
//   * keys the look never set (material keys for pet themes and moods,
//     the pet's name, unknown personal.txt keys) are never written.
// A look with a user-owned key is shown as Mixed, never as exact.

type Values = Vec<(String, String)>;

fn values_get<'a>(values: &'a Values, key: &str) -> Option<&'a str> {
    values.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn values_set(values: &mut Values, key: &str, value: String) {
    if let Some(pair) = values.iter_mut().find(|(k, _)| k == key) {
        pair.1 = value;
    } else {
        values.push((key.to_string(), value));
    }
}

/// Every value a template controls, as one flat key=value list: its
/// personal.txt pairs plus the shared-file scalars (prefixed `@`), the
/// desk cards' on flags, the island files, the indicator, the free-widget
/// layout and the wallpaper maker's keys.
fn tpl_values(tpl: &Tpl) -> Values {
    let mut out: Values = tpl.pairs.clone();
    let mut put = |k: &str, v: String| values_set(&mut out, k, v);
    put("@style", tpl.style.name().into());
    put("@side", tpl.side.name().into());
    put("@bar-size", tpl.bar_size.to_string());
    put("@icon-size", tpl.icon_size.to_string());
    put("@align-left", (tpl.align_left as u8).to_string());
    put("@start-left", (tpl.start_left as u8).to_string());
    put("@autohide", (tpl.autohide as u8).to_string());
    put("@floating", (tpl.floating as u8).to_string());
    put("@radius", tpl.radius.to_string());
    put("@opacity", tpl.opacity.to_string());
    put("@icons", tpl.icon_variant.to_string());
    put("@theme", tpl.theme.clone().unwrap_or_default());
    put("@colors", tpl.colors.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    put("@island", tpl.island.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    put("@indicator", tpl.indicator.to_string());
    put("@free-snap", (tpl.free_snap as u8).to_string());
    put("@free-grid", tpl.free_grid.to_string());
    for (i, name) in DESK_NAMES.iter().enumerate() {
        put(&format!("@desk-{name}"), (tpl.desk_on[i] as u8).to_string());
    }
    for (k, v) in maker_pairs(&tpl.maker) {
        put(&format!("@maker-{k}"), v);
    }
    // a pet theme brings its species' wallpaper; every other look leaves
    // the wallpaper to whoever owns it (the user, or the theme below)
    if let Some(species) = tpl.pet {
        if let Some(theme) = st::CARTOON_THEMES.iter().find(|t| t.species == species) {
            let variant = winrust_common::cartoon_wallpaper::variants(theme)[0];
            if let Some(path) = winrust_common::cartoon_wallpaper::variant_path(theme, variant) {
                put("@wallpaper", path.to_string_lossy().into_owned());
            }
        }
    }
    // a retro template brings its sky/hill wallpaper the same way, so
    // the ledger records it, a manual pin wins over it, and leaving the
    // template restores the picture that was there before (run169:
    // Meadow overwrote the pin because retro lived outside the ledger)
    if let Some((_, key)) = tpl.pairs.iter().find(|(k, v)| k == "retro" && !v.is_empty()) {
        if let Some(path) = winrust_common::widgetfree::retro_wallpaper_file(key) {
            put("@wallpaper", path.to_string_lossy().into_owned());
        }
    }
    out
}

/// The keys that ARE the clicked template: its palette, style and
/// shape, the one active look with the retro numbers and cartoon packs
/// that paint it, and — for a template that brings its own dock — the
/// dock fields. An explicit gallery click releases stale pins on
/// exactly these (see `Ownership::apply_releasing`), so the bar that
/// appears is the card that was clicked — Meadow blue with no paw
/// pattern left standing, Gerimis dog, the macOS dock magnifying —
/// while manual pins on everything else (material, island colour, the
/// wallpaper itself, and the dock fields of a strip template) keep
/// winning. The menu bar a macOS theme brought is theme-owned, so a
/// non-mac template settles it off; a menu bar pinned by hand after
/// that theme is the user's and a strip template respects it.
fn tpl_identity_keys(tpl: &Tpl) -> Vec<&'static str> {
    let mut keys = vec![
        "@style", "@theme", "@colors", "@radius", "@opacity", "@icons",
        "look", "dock-preset",
        "cursor-pack", "sound-pack", "sound-cursor-per-theme",
    ];
    keys.extend(RETRO_KEYS);
    if tpl_carries_dock(tpl) {
        keys.extend(DOCK_FIELD_KEYS);
    }
    if tpl.pet.is_some() {
        keys.extend([
            "pet-enabled", "pet-species", "pet-fur", "pet-dock", "pet-roam",
            "pet-home", "wallpaper-pack", "wallpaper-variant",
        ]);
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The same list read from the desktop as it is right now, plus the
/// wallpaper-playlist fields a mood controls (`@live-*`).
fn current_values() -> Values {
    let cfg = cfg();
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    let mut out: Values = Vec::new();
    // exactly the controlled set: `tpl_pairs` keys, read back through
    // `pair_value` — a key outside it is never a template's to move
    for (key, _) in tpl_pairs() {
        if let Some(v) = pair_value(&cfg, &text, &key) {
            values_set(&mut out, &key, v);
        }
    }
    let mut put = |k: &str, v: String| values_set(&mut out, k, v);
    put("@style", st::style().name().into());
    put("@side", st::side().name().into());
    put("@bar-size", st::bar_size().to_string());
    put("@icon-size", st::icon_size().to_string());
    put("@align-left", (st::align_left() as u8).to_string());
    put("@start-left", (st::start_left() as u8).to_string());
    put("@autohide", (st::autohide_mode() as u8).to_string());
    put("@floating", (st::floating() as u8).to_string());
    put("@radius", st::corner_radius().to_string());
    put("@opacity", st::bar_opacity().to_string());
    put("@icons", winrust_common::icons::variant().to_string());
    put("@theme", winrust_common::theme_file::active_id().unwrap_or_default());
    put("@colors", st::custom_colors().unwrap_or([u32::MAX; 7]).iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    put("@island", [island_value(0), island_value(1), island_rest(), island_value(3)].iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    put("@indicator", indicator_value().to_string());
    let (snap, grid) = free_now();
    put("@free-snap", (snap as u8).to_string());
    put("@free-grid", grid.to_string());
    for (i, state) in desk_states().iter().enumerate() {
        put(&format!("@desk-{}", DESK_NAMES[i]), (state.on as u8).to_string());
    }
    for (k, v) in maker_pairs(&maker_now()) {
        put(&format!("@maker-{k}"), v);
    }
    let live = winrust_common::live_wallpaper::Live::load();
    put("@live-playlist", (live.playlist as u8).to_string());
    put("@live-interval", live.interval_min.to_string());
    put("@live-shuffle", (live.shuffle as u8).to_string());
    put("@live-fav-only", (live.fav_only as u8).to_string());
    put("@wallpaper", wallpaper_now());
    out
}

/// Writes a subset of controlled values back to the desktop (the
/// user-owned keys after a switch, or the profile-owned keys on
/// profile-off). Only the keys named are touched.
fn apply_values(values: &Values) -> bool {
    let mut ok = true;
    let get = |k: &str| values_get(values, k);
    // the theme first: it carries its own style/radius/opacity/icons, and
    // the scalar writes below settle them to the recorded values
    if let Some(theme) = get("@theme") {
        ok = ok && if theme.is_empty() {
            winrust_common::theme_file::clear_active().is_ok()
        } else {
            winrust_common::theme_file::by_id(theme).is_some_and(|t| winrust_common::theme_file::apply(theme, &t).is_ok())
        };
    }
    if let Some(v) = get("@style") {
        ok = ok && st::try_set_style(Style::parse(v)).is_ok();
    }
    if let Some(v) = get("@side") {
        ok = ok && st::try_set_side(Side::parse(v)).is_ok();
    }
    if let Some(v) = get("@bar-size").and_then(|v| v.parse().ok()) {
        ok = ok && st::try_set_bar_size(v).is_ok();
    }
    if let Some(v) = get("@icon-size").and_then(|v| v.parse().ok()) {
        ok = ok && st::try_set_icon_size(v).is_ok();
    }
    if let Some(v) = get("@align-left") {
        ok = ok && st::try_set_align_left(v == "1").is_ok();
    }
    if let Some(v) = get("@start-left") {
        ok = ok && st::try_set_start_left(v == "1").is_ok();
    }
    if let Some(v) = get("@autohide") {
        let mode = match v { "1" => st::AutoHide::Always, "2" => st::AutoHide::Smart, _ => st::AutoHide::Off };
        ok = ok && st::try_set_autohide_mode(mode).is_ok();
    }
    if let Some(v) = get("@floating") {
        ok = ok && st::try_set_floating(v == "1").is_ok();
    }
    if let Some(v) = get("@icons").and_then(|v| v.parse().ok()) {
        ok = ok && winrust_common::icons::try_set_variant(v).is_ok();
    }
    if let Some(v) = get("@colors") {
        for (i, part) in v.split(',').take(7).enumerate() {
            if let Ok(n) = part.trim().parse::<u32>() {
                ok = ok && st::try_set_custom_color(i, (n != u32::MAX).then_some(n)).is_ok();
            }
        }
    }
    if let Some(v) = get("@radius").and_then(|v| v.parse().ok()) {
        ok = ok && st::try_set_corner_radius(v).is_ok();
    }
    if let Some(v) = get("@opacity").and_then(|v| v.parse().ok()) {
        ok = ok && st::try_set_bar_opacity(v).is_ok();
    }
    let pairs: Vec<(&str, String)> = values.iter().filter(|(k, _)| !k.starts_with('@')).map(|(k, v)| (k.as_str(), v.clone())).collect();
    if !pairs.is_empty() {
        ok = write_personal(&pairs) && ok;
    }
    if let Some(v) = get("@island") {
        for (i, part) in v.split(',').take(4).enumerate() {
            if let Ok(n) = part.trim().parse::<u32>() {
                ok = write_island_file(i, n) && ok;
            }
        }
    }
    if let Some(v) = get("@indicator").and_then(|v| v.parse().ok()) {
        ok = write_indicator(v) && ok;
    }
    if values.iter().any(|(k, _)| k.starts_with("@desk-")) {
        let mut states = desk_states();
        for (i, name) in DESK_NAMES.iter().enumerate() {
            if let Some(v) = get(&format!("@desk-{name}")) {
                states[i].on = v == "1";
            }
        }
        ok = write_desk(&states) && ok;
    }
    if get("@free-snap").is_some() || get("@free-grid").is_some() {
        let (snap, grid) = free_now();
        ok = write_widgets(&[
            ("free-snap", get("@free-snap").map_or((snap as u8).to_string(), str::to_string)),
            ("free-grid", get("@free-grid").map_or(grid.to_string(), str::to_string)),
        ]) && ok;
    }
    if values.iter().any(|(k, _)| k.starts_with("@maker-")) {
        let mut maker = maker_now();
        for (k, v) in values {
            match k.as_str() {
                "@maker-on" => maker.on = v == "1",
                "@maker-pause-fullscreen" => maker.pause_fullscreen = v == "1",
                "@maker-pause-lock" => maker.pause_lock = v == "1",
                "@maker-pause-battery" => maker.pause_battery = v == "1",
                "@maker-battery-below" => maker.battery_below = v.parse().unwrap_or(maker.battery_below),
                "@maker-fps" => maker.fps_cap = v.parse().unwrap_or(maker.fps_cap),
                "@maker-accent-follow" => maker.accent_follow = v == "1",
                "@maker-budget-cpu" => maker.budget.cpu_pct_x10 = v.parse().unwrap_or(maker.budget.cpu_pct_x10),
                "@maker-budget-mem" => maker.budget.mem_mb = v.parse().unwrap_or(maker.budget.mem_mb),
                "@maker-budget-paint" => maker.budget.paint_us = v.parse().unwrap_or(maker.budget.paint_us),
                _ => {}
            }
        }
        ok = write_maker(&maker) && ok;
    }
    if let Some(path) = get("@wallpaper") {
        if !path.is_empty() && !path.eq_ignore_ascii_case(&wallpaper_now()) {
            // a pet variant generates its file first; any other recorded
            // path is set as it stands
            let rich = st::CARTOON_THEMES.iter().find_map(|theme| {
                winrust_common::cartoon_wallpaper::variants(theme).into_iter()
                    .find(|v| winrust_common::cartoon_wallpaper::variant_path(theme, v).is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(path)))
                    .map(|v| (theme, v))
            });
            ok = match rich {
                Some((theme, v)) => {
                    let p = std::path::Path::new(path);
                    if p.is_file() {
                        winrust_common::wallpaper::set_for_monitor(None, p) || winrust_common::wallpaper::set_system(p)
                    } else {
                        winrust_common::cartoon_wallpaper::apply(theme, v.id).is_ok()
                    }
                }
                None => {
                    let path = std::path::Path::new(path);
                    path.is_file()
                        && (winrust_common::wallpaper::set_for_monitor(None, path)
                            || winrust_common::wallpaper::set_system(path))
                }
            } && ok;
        }
    }
    if values.iter().any(|(k, _)| k.starts_with("@live-")) {
        let mut live = winrust_common::live_wallpaper::Live::load();
        if let Some(v) = get("@live-playlist") {
            live.playlist = v == "1";
        }
        if let Some(v) = get("@live-interval").and_then(|v| v.parse().ok()) {
            live.interval_min = v;
        }
        if let Some(v) = get("@live-shuffle") {
            live.shuffle = v == "1";
        }
        if let Some(v) = get("@live-fav-only") {
            live.fav_only = v == "1";
        }
        ok = live.save().is_ok() && ok;
    }
    ok
}

use winrust_common::ownership::{Ownership, PROFILE_LAYER, THEME_LAYER};

fn ownership_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\look-ownership.txt"))
}

fn ledger_load() -> Ownership {
    ownership_path().map(|p| Ownership::from_text(&read_bounded(&p))).unwrap_or_default()
}

fn ledger_save(ledger: &Ownership) -> bool {
    use std::io::Write;
    let Some(path) = ownership_path() else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = ledger.to_text();
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    written.is_ok() && std::fs::rename(&tmp, &path).is_ok() && read_bounded(&path) == text
}

/// The snapshot the ledger contract asks for: every tracked key's live
/// value (a missing key would read as deleted by hand, so the snapshot
/// always covers the full controlled set plus the playlist fields).
fn snapshot() -> winrust_common::ownership::Values {
    current_values().into_iter().collect()
}

/// Ledger changes as values to write; a deletion restores the key's
/// plain empty/default form in its file.
fn changes_values(changes: &[winrust_common::ownership::Change]) -> Values {
    changes.iter().map(|c| (c.key.clone(), c.value.clone().unwrap_or_default())).collect()
}

// Applies a template as one ownership layer (`THEME_LAYER` from the
// gallery, `PROFILE_LAYER` for a mood, plus its `@live-*` playlist
// values). The ledger decides first, from the live snapshot: manual
// edits since the last apply become user-owned pins, keys this layer no
// longer sets revert, and a layer underneath (theme under profile)
// keeps governing the keys it owns. `apply_template` then writes the
// whole surface with its read-back/rollback, and the ledger's changes
// plus any pinned values are written back over it, so a pin is never
// stomped by the surface write. The result may honestly be Mixed when
// a user-owned key differs — that is the user's choice standing.

/// Cursor + wallpaper for a theme-layer apply: cartoon template applies
/// its paw cursor and rich wallpaper variant; any other template restores
/// the pre-cartoon scheme/wallpaper. A user-owned pin on the pack keys or
/// `@wallpaper` is manual and is never overwritten or restored away.
fn sync_cartoon_assets(tpl: &Tpl, ledger: &Ownership, desired: &Values) -> bool {
    let pinned = |k: &str| ledger.is_user_owned(k);
    match tpl.pet.and_then(|sp| st::CARTOON_THEMES.iter().find(|t| t.species == sp)) {
        Some(theme) => {
            let mut ok = true;
            if !pinned("cursor-pack") {
                ok &= winrust_common::cursor::apply(theme).is_ok();
            }
            if !pinned("@wallpaper") && !pinned("wallpaper-pack") && !pinned("wallpaper-variant") {
                let variant = values_get(desired, "wallpaper-variant").unwrap_or("");
                ok &= winrust_common::cartoon_wallpaper::apply(theme, variant).is_ok();
            }
            ok
        }
        None => {
            let mut ok = true;
            if !pinned("cursor-pack") {
                ok &= winrust_common::cursor::restore().is_ok();
            }
            // a retro template brings its own wallpaper (or respects the
            // manual pin): restoring the pre-cartoon picture here would
            // stomp the sky/hill apply_template just set
            let retro = tpl.pairs.iter().any(|(k, v)| k == "retro" && !v.is_empty());
            if !retro && !pinned("@wallpaper") && !pinned("wallpaper-pack") {
                ok &= winrust_common::cartoon_wallpaper::restore().is_ok();
            }
            ok
        }
    }
}

/// Puts the pre-cartoon cursor scheme and wallpaper back after a
/// failed theme-layer apply — only the parts no manual pin owns. A
/// pinned cursor pack or wallpaper is the user's own choice; a
/// rollback must not restore it away while undoing the theme's.
fn restore_cartoon_assets_unpinned(ledger: &Ownership) {
    if !ledger.is_user_owned("cursor-pack") {
        let _ = winrust_common::cursor::restore();
    }
    if !ledger.is_user_owned("@wallpaper") && !ledger.is_user_owned("wallpaper-pack") {
        let _ = winrust_common::cartoon_wallpaper::restore();
    }
}

fn apply_owned(tpl: &Tpl, layer: &str, extra_applied: &Values) -> bool {
    let snap = snapshot();
    let mut desired = tpl_values(tpl);
    for (k, v) in extra_applied {
        values_set(&mut desired, k, v.clone());
    }
    let mut ledger = ledger_load();
    let desired_refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    // an explicit template click wins its own identity keys over stale
    // pins (the clicked card is the look that appears); a mood profile
    // over the theme, and every non-identity pin, keep the usual rule.
    // The derived look/marker are never a manual choice, so even a
    // profile click releases a stale pin on exactly those two.
    let identity = if layer == THEME_LAYER {
        tpl_identity_keys(tpl)
    } else {
        DERIVED_KEYS.to_vec()
    };
    // a theme that brings a ready-made dock records the manual dock it
    // replaced, so the preset row can roll back to it; a theme whose
    // dock is no preset clears the snapshot instead of leaving a stale
    // one behind. A mood leaves the snapshot alone: profile-off
    // restores the marker, and the rollback target must survive it.
    let preset_snapshot = (layer == THEME_LAYER).then(|| dock_snapshot_for_template(tpl));
    let changes = ledger.apply_releasing(layer, &snap, &desired_refs, &identity);
    let before = look_before();
    let live_before = winrust_common::live_wallpaper::Live::load();
    if !apply_template(tpl, ledger.is_user_owned("@wallpaper")) {
        return false; // already rolled back; the ledger is not persisted
    }
    let live_applied: Values = extra_applied.iter().filter(|(k, _)| k.starts_with("@live-")).cloned().collect();
    if !live_applied.is_empty() && !apply_values(&live_applied) {
        let _ = live_before.save();
        look_rollback(&before);
        look::write_denied_note();
        return false;
    }
    // the ledger's word over the surface write: residue reverts, the
    // layer underneath reasserts its keys, pins stay pinned
    let mut write_back = changes_values(&changes);
    for (k, _) in &desired {
        if let Some(pinned) = ledger.user_owned_value(k) {
            values_set(&mut write_back, k, pinned.unwrap_or_default().to_string());
        } else if let Some(effective) = ledger.effective(k, &snap) {
            // a key an upper layer still owns keeps that layer's value
            if ledger.owner(k) != winrust_common::ownership::Owner::Layer(layer.to_string()) {
                values_set(&mut write_back, k, effective);
            }
        }
    }
    if !write_back.is_empty() && !apply_values(&write_back) {
        // the surface write may already have stomped a pinned manual
        // value that this write-back failed to restore: put the whole
        // desktop back rather than leave it half in the new look with
        // the ledger unpersisted
        let _ = live_before.save();
        look_rollback(&before);
        look::write_denied_note();
        return false;
    }
    // cartoon cursor/wallpaper follow the theme layer only (a mood over
    // the theme never restores them); manual pins win
    if layer == THEME_LAYER && !sync_cartoon_assets(tpl, &ledger, &desired) {
        look_rollback(&before);
        restore_cartoon_assets_unpinned(&ledger);
        look::write_denied_note();
        return false;
    }
    if let Some(snapshot_text) = &preset_snapshot {
        if !write_personal(&[("dock-preset-before", snapshot_text.clone())]) {
            let _ = live_before.save();
            look_rollback(&before);
            restore_cartoon_assets_unpinned(&ledger);
            return false;
        }
    }
    if !ledger_save(&ledger) {
        // the look changed but its ownership record did not: leaving
        // both standing would let the next apply read the template's
        // own values as manual edits and pin them. Roll the desktop
        // back to the look the saved ledger still describes.
        let _ = live_before.save();
        look_rollback(&before);
        if layer == THEME_LAYER {
            restore_cartoon_assets_unpinned(&ledger);
        }
        look::write_denied_note();
        return false;
    }
    look::refresh_snapshot();
    st::broadcast();
    true
}

/// Whether a manual edit touched a dock field: the ready-made dock
/// it belonged to is then no longer in force, honestly.
fn manual_change_clears_marker<'a>(changed: impl Iterator<Item = &'a str>) -> bool {
    changed.into_iter().any(|k| DOCK_FIELD_KEYS.contains(&k))
}

/// A dock field moved by hand: the preset marker and its rollback
/// snapshot go, so no row claims a preset the dock no longer is and
/// no stale snapshot waits behind a manual dock.
fn clear_dock_preset_marker() {
    if dock_preset_marker().is_some_and(|m| !m.is_empty()) {
        write_personal(&[
            ("dock-preset", String::new()),
            ("dock-preset-before", String::new()),
        ]);
    }
}

/// Reports a manual Settings edit to the ledger: every controlled key
/// whose live value moved during `before`..now is noted, so an edit that
/// lands exactly on the applied value pins too (detection from the
/// snapshot at the next apply/off covers edits made anywhere else).
/// The derived look/marker are never pinned, and a dock field edit
/// clears the preset marker first.
fn note_manual_diff(before: &Values) {
    let mut after = current_values();
    let changed: Vec<&str> = after.iter()
        .filter(|(k, v)| values_get(before, k) != Some(v.as_str()))
        .map(|(k, _)| k.as_str())
        .collect();
    if manual_change_clears_marker(changed.into_iter()) {
        clear_dock_preset_marker();
        after = current_values();
    }
    let mut ledger = ledger_load();
    let mut pinned = false;
    for (k, v) in &after {
        if DERIVED_KEYS.contains(&k.as_str()) {
            continue;
        }
        if values_get(before, k) != Some(v.as_str()) {
            pinned = ledger.note_manual_edit(k, Some(v)) || pinned;
        }
    }
    if pinned && !ledger_save(&ledger) {
        // the edit stands but its pin did not persist: say so instead
        // of letting a later template switch quietly overwrite it
        look::write_denied_note();
    }
}

/// Pins exactly these controlled keys at their live values. With no
/// layer on a key this is a no-op, so the edit stays the baseline the
/// next layer records and restores.
fn pin_keys(keys: &[&str]) {
    let after = current_values();
    let mut ledger = ledger_load();
    let mut pinned = false;
    for k in keys {
        if DERIVED_KEYS.contains(k) {
            continue;
        }
        if let Some(v) = values_get(&after, k) {
            pinned = ledger.note_manual_edit(k, Some(v)) || pinned;
        }
    }
    if pinned && !ledger_save(&ledger) {
        look::write_denied_note();
    }
}

/// Drops any stale pin on the derived look/marker (an older build, or
/// an observe that read a cleared marker as a manual edit): they
/// describe what is applied, so no pin may hold them against the next
/// explicit preset/template/mood click.
fn release_derived_pins() {
    let mut ledger = ledger_load();
    let snap = snapshot();
    let mut released = false;
    for key in DERIVED_KEYS {
        if ledger.is_user_owned(key) {
            let _ = ledger.release_user_owned(key, &snap);
            released = true;
        }
    }
    if released && !ledger_save(&ledger) {
        look::write_denied_note();
    }
}

/// Reports a manual edit of exactly these controlled keys (the Look
/// page's style/theme/colour controls): each key is pinned at its live
/// value even when the edit landed on the value a layer had applied,
/// which snapshot detection alone cannot see. A dock field among them
/// clears the preset marker: the dock is manual now.
pub(super) fn note_manual_keys(keys: &[&str]) {
    if manual_change_clears_marker(keys.iter().copied()) {
        clear_dock_preset_marker();
    }
    pin_keys(keys);
}

/// A click on the Template Style gallery's row `slot`.
pub(super) fn pick_template(x: i32, left: i32, right: i32, slot: u8) {
    let card = look::column(x, left, right, look::GALLERY_COLS).map(|c| slot as usize / 2 * look::GALLERY_COLS + c);
    if let Some(tpl) = card.and_then(|i| all_templates().into_iter().nth(i)) {
        apply_owned(&tpl, THEME_LAYER, &Vec::new());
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
    for i in 0..20 {
        // the visible set, whichever switch put each card there
        let on = widget_visible(&cfg, &desk, DESK_SWITCH_IDS[i]);
        tpl.desk_on[i] = on;
        tpl_set(&mut tpl, &format!("widget-{}", DESK_NAMES[i]), if on { "1" } else { "0" });
    }
    let (snap, grid) = free_now();
    tpl.free_snap = snap;
    tpl.free_grid = grid;
    tpl.maker = maker_now();
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    let keys: Vec<String> = tpl.pairs.iter().map(|(k, _)| k.clone()).collect();
    for key in keys {
        if let Some(v) = pair_value(&cfg, &text, &key) {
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
    pub pet: Option<winrust_common::pet::Species>,
    /// The mascot's coat, so the card's pet is the theme's own animal.
    pub pet_fur: Option<winrust_common::pet::Fur>,
    /// A retro template: paint its bar in the bar colour with the Start
    /// block in the Start colour, as applying leaves it.
    pub retro: bool,
}

pub(super) fn template_cards() -> Vec<TemplateCard> {
    let cfg = cfg();
    let desk = desk_states();
    all_templates().iter().map(|tpl| {
        let base = st::PALS[st::ALL.iter().position(|s| *s == tpl.style).unwrap_or(0)];
        // the card shows the look applying leaves behind: theme over
        // style, then the template's own colours over both (the cartoon
        // themes carry theirs there — without this their cards painted
        // the Dock style's midnight instead of Senja/Gerimis cream)
        let pal = tpl.theme.as_deref().and_then(winrust_common::theme_file::by_id)
            .map_or(base, |t| t.pal(&base))
            .with_colors(tpl.colors);
        TemplateCard {
            name: tpl.name.clone(),
            pal,
            square: tpl.style.square_corners(),
            active: tpl_active(tpl, &cfg, &desk),
            dock: matches!(tpl.style, Style::Mac | Style::Dock) || tpl.floating,
            menu_bar: tpl.pairs.iter().any(|(k, v)| k == "macos-menu-bar" && v == "1"),
            island: tpl.island[0] != 0,
            pet: tpl.pet,
            pet_fur: tpl.pet.and_then(|sp| st::CARTOON_THEMES.iter().find(|t| t.species == sp)).map(|t| t.fur),
            retro: tpl.pairs.iter().any(|(k, v)| k == "retro" && !v.is_empty()),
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
    rows.extend(mood_rows());
    rows
}

// ---------------------------------------------------------------- pet wallpapers
//
// Four rich variants per species from common cartoon_wallpaper (mockup
// slides 3/6), vector-drawn PNGs, no emoji. The theme carries its first
// variant as `@wallpaper` + wallpaper-pack/variant theme keys; picking a
// variant (or any other picture) by hand pins them user-owned.

/// (theme, variant) picker entries in mockup order: cat 4, dog 4.
fn pet_wallpaper_entries() -> Vec<(&'static st::CartoonTheme, &'static winrust_common::cartoon_wallpaper::Variant)> {
    st::CARTOON_THEMES.iter().flat_map(|t| winrust_common::cartoon_wallpaper::variants(t).into_iter().map(move |v| (t, v))).collect()
}

/// Row ids 217..=224, clear of free widgets (210-216), moods (230-234),
/// morph tiles (240-249).
const PET_WALLPAPER_IDS: [u8; 8] = [217, 218, 219, 220, 221, 222, 223, 224];

fn wallpaper_now() -> String {
    winrust_common::wallpaper::stamp().0.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Marks the wallpaper as the user's own choice in the ledger: from
/// here no theme/profile on, off or switch overwrites it.
pub(super) fn note_manual_wallpaper() {
    let path = wallpaper_now();
    if path.is_empty() {
        return;
    }
    let mut ledger = ledger_load();
    if ledger.mark_user_owned("@wallpaper", Some(&path)) {
        let _ = ledger_save(&ledger);
    }
    let _ = winrust_common::cartoon_wallpaper::note_manual_pick(Some(&path));
}

/// A picker click: apply the rich variant as a manual pick and pin
/// `@wallpaper` + pack/variant user-owned in the settings ledger.
fn pick_pet_wallpaper(index: usize) {
    let entries = pet_wallpaper_entries();
    let Some((theme, variant)) = entries.get(index) else { return };
    match winrust_common::cartoon_wallpaper::apply_manual(theme, variant.id) {
        Ok(path) => {
            let mut sh = winrust_common::live_wallpaper::Slideshow::load();
            if sh.active() {
                sh.folder.clear();
                let _ = sh.save();
            }
            winrust_common::live_wallpaper::off();
            write_personal(&[("wallpaper-pack", theme.id.into()), ("wallpaper-variant", variant.id.into())]);
            let mut ledger = ledger_load();
            let p = path.to_string_lossy();
            ledger.mark_user_owned("@wallpaper", Some(&p));
            ledger.mark_user_owned("wallpaper-pack", Some(theme.id));
            ledger.mark_user_owned("wallpaper-variant", Some(variant.id));
            let _ = ledger_save(&ledger);
            look::refresh_snapshot();
            st::broadcast();
        }
        Err(_) => look::write_denied_note(),
    }
}

/// The picker on the Wallpaper page: both species' variants with their
/// honest state — on only when that exact picture is on the desktop.
pub(super) fn pet_wallpaper_rows() -> Vec<Row> {
    let now = wallpaper_now();
    let entries = pet_wallpaper_entries();
    let active = entries.iter().position(|(t, v)| {
        winrust_common::cartoon_wallpaper::variant_path(t, v).is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&now))
    });
    let mut rows = vec![
        Row::Header(t!("Обои с питомцем", "Pet wallpapers", ja: "ペットの壁紙", pt: "Papéis de parede do animal", zh: "宠物壁纸", cs: "Tapety s mazlíčkem", es: "Fondos con mascota", de: "Haustier-Hintergründe", fr: "Fonds avec animal", tr: "Evcil hayvan duvar kağıtları", tw: "寵物桌布", ko: "반려동물 배경화면", id: "Wallpaper peliharaan").into()),
        Row::Note(t!("Тема Senja Oren / Gerimis Cokelat приносит обои своего питомца. Выбор вручную остаётся вашим: тема и профиль его не перезапишут.", "The Senja Oren / Gerimis Cokelat themes bring their pet's wallpaper. A wallpaper you pick by hand stays yours: no theme or profile will overwrite it.", ja: "Senja Oren / Gerimis Cokelat テーマはペットの壁紙を持ってきます。手動で選んだ壁紙はあなたのもので、テーマやプロファイルに上書きされません。", pt: "Os temas Senja Oren / Gerimis Cokelat trazem o papel de parede do seu animal. Um papel de parede escolhido à mão continua seu: nenhum tema ou perfil o sobrescreve.", zh: "Senja Oren / Gerimis Cokelat 主题会带来其宠物的壁纸。手动选择的壁纸属于你，主题或模式不会覆盖它。", cs: "Témata Senja Oren / Gerimis Cokelat přinášejí tapetu svého mazlíčka. Ručně vybraná tapeta zůstává vaše: žádné téma ani profil ji nepřepíše.", es: "Los temas Senja Oren / Gerimis Cokelat traen el fondo de su mascota. Un fondo elegido a mano sigue siendo tuyo: ningún tema o perfil lo sobrescribirá.", de: "Die Themen Senja Oren / Gerimis Cokelat bringen den Hintergrund ihres Haustiers mit. Ein von Hand gewählter Hintergrund bleibt Ihrer: Kein Thema oder Profil überschreibt ihn.", fr: "Les thèmes Senja Oren / Gerimis Cokelat apportent le fond de leur animal. Un fond choisi à la main reste le vôtre : aucun thème ni profil ne l'écrasera.", tr: "Senja Oren / Gerimis Cokelat temaları evcil hayvanının duvar kağıdını getirir. Elle seçtiğiniz duvar kağıdı sizin kalır: hiçbir tema veya profil üzerine yazmaz.", tw: "Senja Oren / Gerimis Cokelat 主題會帶來其寵物的桌布。手動選擇的桌布屬於你，主題或模式不會覆蓋它。", ko: "Senja Oren / Gerimis Cokelat 테마는 반려동물의 배경화면을 가져옵니다. 직접 고른 배경화면은 당신의 것으로, 테마나 프로필이 덮어쓰지 않습니다.", id: "Tema Senja Oren / Gerimis Cokelat membawa wallpaper peliharaannya. Wallpaper pilihan manual tetap milikmu: tema dan profil tidak akan menimpanya.").into()),
    ];
    for (i, (_, v)) in entries.iter().enumerate() {
        rows.push(Row::Switch(v.title.into(), Some(active == Some(i)), Op::Personal(PET_WALLPAPER_IDS[i])));
    }
    let current = match active {
        Some(i) => entries[i].1.title.to_string(),
        None if ledger_load().is_user_owned("@wallpaper") => t!("Своя картинка — выбор вручную", "Your own picture — chosen by hand", ja: "自分の画像 — 手動で選択", pt: "Sua própria imagem — escolhida à mão", zh: "自己的图片 — 手动选择", cs: "Váš vlastní obrázek — vybráno ručně", es: "Tu propia imagen — elegida a mano", de: "Ihr eigenes Bild — von Hand gewählt", fr: "Votre propre image — choisie à la main", tr: "Kendi resminiz — elle seçildi", tw: "自己的圖片 — 手動選擇", ko: "내 그림 — 직접 선택", id: "Gambar sendiri — pilihan manual").into(),
        None => t!("Другая картинка", "Another picture", ja: "別の画像", pt: "Outra imagem", zh: "其他图片", cs: "Jiný obrázek", es: "Otra imagen", de: "Ein anderes Bild", fr: "Une autre image", tr: "Başka bir resim", tw: "其他圖片", ko: "다른 그림", id: "Gambar lain").into(),
    };
    rows.push(Row::Info(
        t!("Текущие обои", "Current wallpaper", ja: "現在の壁紙", pt: "Papel de parede atual", zh: "当前壁纸", cs: "Aktuální tapeta", es: "Fondo actual", de: "Aktueller Hintergrund", fr: "Fond actuel", tr: "Geçerli duvar kağıdı", tw: "目前桌布", ko: "현재 배경화면", id: "Wallpaper saat ini").into(),
        current,
    ));
    rows
}


// ---------------------------------------------------------------- Tepi surfaces
// City picker / guide / compress / reminders / sleep / agent / QR receive /
// dictation / tiling / capsule: rows write personal.txt keys the topbar and
// island read; defaults are off/safe, nothing runs until picked.

fn tepi_key(key: &str) -> String {
    personal_text().lines().filter_map(|l| l.split_once('='))
        .rfind(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string()).unwrap_or_default()
}

/// The help-guide switch (row 239), read for real: off hides the demo
/// row and the guide's search hits, on shows them. Cached on the
/// file's mtime so search keystrokes do not re-read personal.txt.
pub(super) fn guide_on() -> bool {
    static CACHE: std::sync::Mutex<Option<(Option<std::time::SystemTime>, bool)>> = std::sync::Mutex::new(None);
    let mtime = personal_path().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    if let Ok(cache) = CACHE.lock() {
        if let Some((at, on)) = *cache {
            if at == mtime {
                return on;
            }
        }
    }
    let on = tepi_key("help-guide") == "1";
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((mtime, on));
    }
    on
}

/// Sleep-timer action names, in `SleepAction` order.
fn sleep_action_names() -> [String; 3] {
    [
        t!("Пауза музыки", "Pause music", ja: "音楽を一時停止", pt: "Pausar a música", zh: "暂停音乐", cs: "Pozastavit hudbu", es: "Pausar la música", de: "Musik pausieren", fr: "Mettre la musique en pause", tr: "Müziği duraklat", tw: "暫停音樂", ko: "음악 일시정지", id: "Jeda musik").into(),
        t!("Блокировка экрана", "Lock the screen", ja: "画面をロック", pt: "Bloquear a tela", zh: "锁定屏幕", cs: "Zamknout obrazovku", es: "Bloquear la pantalla", de: "Bildschirm sperren", fr: "Verrouiller l'écran", tr: "Ekranı kilitle", tw: "鎖定螢幕", ko: "화면 잠금", id: "Kunci layar").into(),
        t!("Пауза и блокировка", "Pause and lock", ja: "止めてロック", pt: "Pausar e bloquear", zh: "暂停并锁定", cs: "Pozastavit a zamknout", es: "Pausar y bloquear", de: "Pausieren und sperren", fr: "Pause et verrouillage", tr: "Duraklat ve kilitle", tw: "暫停並鎖定", ko: "일시정지 후 잠금", id: "Jeda lalu kunci").into(),
    ]
}

/// The last measured window as one row value: average/worst frame per
/// surface and process CPU, or the honest "nothing measured yet".
fn perf_summary_value() -> String {
    use winrust_common::perf::Surface;
    let Some(sum) = winrust_common::perf::read_summary() else {
        return t!("пока нет данных: включите и подождите минуту", "no data yet: switch on and wait a minute", ja: "データなし: オンにして1分待ってください", pt: "sem dados ainda: ligue e espere um minuto", zh: "暂无数据：开启后等待一分钟", cs: "zatím žádná data: zapněte a počkejte minutu", es: "sin datos aún: actívalo y espera un minuto", de: "noch keine Daten: einschalten und eine Minute warten", fr: "pas encore de données : activez et attendez une minute", tr: "henüz veri yok: açıp bir dakika bekleyin", tw: "尚無資料：開啟後等待一分鐘", ko: "아직 데이터 없음: 켜고 1분 기다리세요", id: "belum ada data: nyalakan lalu tunggu semenit").into();
    };
    let ms = |us: u64| format!("{:.1}", us as f64 / 1000.0);
    let mut parts: Vec<String> = Vec::new();
    for (surface, name) in [(Surface::Bar, "bar"), (Surface::Island, "island"), (Surface::Dock, "dock")] {
        let s = sum.get(surface);
        if s.frames > 0 {
            parts.push(format!("{name} {}/{} ms", ms(s.avg_us()), ms(s.worst_us)));
        }
    }
    if let Some(cpu) = sum.cpu_pct_x10 {
        parts.push(format!("CPU {:.1}%", cpu as f64 / 10.0));
    }
    if parts.is_empty() {
        perf_summary_value_empty()
    } else {
        parts.join(" · ")
    }
}

fn perf_summary_value_empty() -> String {
    t!("пока нет данных", "no data yet", ja: "データなし", pt: "sem dados ainda", zh: "暂无数据", cs: "zatím žádná data", es: "sin datos aún", de: "noch keine Daten", fr: "pas encore de données", tr: "henüz veri yok", tw: "尚無資料", ko: "아직 데이터 없음", id: "belum ada data").into()
}

// ---------------------------------------------------------------- place picker
//
// Row 254 picks the country (all 246), row 255 the city inside it (the
// country's full list, up to China's 930). The drop-down list has no
// type-ahead (arrows and wheel only, eight rows shown), so a country
// with many cities opens on letter buckets first and the bucket opens
// the cities under that letter, largest first; small countries list
// their cities directly. Browsing state lives in memory only: the
// saved place (`place-*`) changes when a city is picked, never when a
// country or a letter is merely looked at. The catalog parses once
// (common::cities OnceLock); row values are built without building a
// choice list, so rebuilding the page stays cheap.
// Ids 254/255, not 250: 250 is the island HUD row, and the city row
// squatting on it made the HUD row open the city list.

/// Above this many cities the city row opens on letter buckets.
const PLACE_BUCKET_OVER: usize = 80;

struct PlaceBrowse {
    cc: String,             // empty = follow the saved place (or ID)
    letter: Option<char>,   // the open letter bucket, if any
}

static PLACE_BROWSE: std::sync::Mutex<PlaceBrowse> = std::sync::Mutex::new(PlaceBrowse { cc: String::new(), letter: None });

/// The country the picker is browsing: the browsed one, else the saved
/// place's, else Indonesia.
fn place_browse_cc() -> String {
    let cc = PLACE_BROWSE.lock().map(|b| b.cc.clone()).unwrap_or_default();
    if !cc.is_empty() {
        return cc;
    }
    let saved = tepi_key("place-cc");
    if saved.is_empty() { "ID".to_string() } else { saved }
}

fn place_browse_letter() -> Option<char> {
    PLACE_BROWSE.lock().ok().and_then(|b| b.letter)
}

/// The bucket a city files under: its normalized first letter, '#'
/// when the name starts with anything else.
fn place_initial(name: &str) -> char {
    winrust_common::cities::normalize(name).chars().next()
        .filter(|c| c.is_ascii_alphabetic()).map_or('#', |c| c.to_ascii_uppercase())
}

/// (letter, count) buckets of a country's cities, A-Z then '#'.
fn place_buckets(cities: &[&winrust_common::cities::City]) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = Vec::new();
    for c in cities {
        let at = place_initial(&c.name);
        match out.iter_mut().find(|(l, _)| *l == at) {
            Some((_, n)) => *n += 1,
            None => out.push((at, 1)),
        }
    }
    out.sort_by_key(|(l, _)| (*l == '#', *l));
    out
}

/// Where the saved place sits in a city list (by coordinates when they
/// were saved, so same-name cities do not steal the check), if it is
/// in this list at all.
fn place_current_at(cities: &[&winrust_common::cities::City]) -> Option<usize> {
    let (name, lat, lon) = (tepi_key("place-name"), tepi_key("place-lat-e5"), tepi_key("place-lon-e5"));
    if name.is_empty() {
        return None;
    }
    let (lat, lon) = (lat.parse::<i32>().ok(), lon.parse::<i32>().ok());
    cities.iter().position(|c| c.name == name && lat.is_none_or(|v| v == c.lat_e5) && lon.is_none_or(|v| v == c.lon_e5))
}

fn place_city_label(c: &winrust_common::cities::City) -> String {
    format!("{} · {}", c.name, c.subtitle())
}

/// The city row's list: letter buckets, one bucket's cities (behind a
/// back entry), or a small country's cities directly.
fn place_city_choices() -> (Vec<String>, Option<usize>) {
    let cat = winrust_common::cities::catalog();
    let cities = cat.cities_in_country(&place_browse_cc());
    if cities.len() <= PLACE_BUCKET_OVER {
        let at = place_current_at(&cities);
        return (cities.iter().map(|c| place_city_label(c)).collect(), at);
    }
    match place_browse_letter() {
        None => {
            let buckets = place_buckets(&cities);
            let saved = place_current_at(&cities).map(|i| place_initial(&cities[i].name));
            let at = saved.and_then(|l| buckets.iter().position(|(b, _)| *b == l));
            (buckets.iter().map(|(l, n)| format!("{l} · {n} {}", t!("городов", "cities", ja: "都市", pt: "cidades", zh: "个城市", cs: "měst", es: "ciudades", de: "Städte", fr: "villes", tr: "şehir", tw: "個城市", ko: "개 도시", id: "kota"))).collect(), at)
        }
        Some(letter) => {
            let in_bucket: Vec<_> = cities.iter().filter(|c| place_initial(&c.name) == letter).copied().collect();
            let at = place_current_at(&in_bucket).map(|i| i + 1);
            let mut list = vec![t!("← Все буквы", "← All letters", ja: "← すべての文字", pt: "← Todas as letras", zh: "← 全部字母", cs: "← Všechna písmena", es: "← Todas las letras", de: "← Alle Buchstaben", fr: "← Toutes les lettres", tr: "← Tüm harfler", tw: "← 全部字母", ko: "← 모든 글자", id: "← Semua huruf").to_string()];
            list.extend(in_bucket.iter().map(|c| place_city_label(c)));
            (list, at)
        }
    }
}

/// A pick on the city row: a bucket opens, the back entry closes it, a
/// city is saved as the place (weather + prayer follow).
fn place_city_choose(i: usize) {
    let cat = winrust_common::cities::catalog();
    let cities = cat.cities_in_country(&place_browse_cc());
    if cities.len() > PLACE_BUCKET_OVER {
        match place_browse_letter() {
            None => {
                if let Some((letter, _)) = place_buckets(&cities).get(i) {
                    if let Ok(mut b) = PLACE_BROWSE.lock() {
                        b.letter = Some(*letter);
                    }
                }
                return;
            }
            Some(letter) => {
                if i == 0 {
                    if let Ok(mut b) = PLACE_BROWSE.lock() {
                        b.letter = None;
                    }
                    return;
                }
                let in_bucket: Vec<_> = cities.iter().filter(|c| place_initial(&c.name) == letter).copied().collect();
                if let Some(city) = in_bucket.get(i - 1) {
                    place_save(city);
                }
                return;
            }
        }
    }
    if let Some(city) = cities.get(i) {
        place_save(city);
    }
}

fn place_save(city: &winrust_common::cities::City) {
    let sel = city.selection();
    write_personal(&[
        ("place-name", sel.name.clone()),
        ("place-cc", sel.country_code.clone()),
        ("place-country", sel.country.clone()),
        ("place-region", sel.region.clone()),
        ("place-lat-e5", sel.lat_e5.to_string()),
        ("place-lon-e5", sel.lon_e5.to_string()),
        ("place-tz", sel.timezone.clone()),
        ("island-prayer-city", sel.name.clone()),
        ("island-prayer-lat", sel.lat().to_string()),
        ("island-prayer-lon", sel.lon().to_string()),
        // the picked city is the weather place too: desk/pet/free
        // widgets read weather-place, the bar/island read the widgets
        // file below — both must move or a stale typed place wins
        ("weather-place", sel.name.clone()),
    ]);
    write_widgets(&[("weather", format!("{:.5},{:.5}", sel.lat(), sel.lon()))]);
    if let Ok(mut b) = PLACE_BROWSE.lock() {
        b.cc = sel.country_code.clone();
    }
}

fn tepi_choices(id: u8) -> Option<(Vec<String>, Option<usize>)> {
    let cur = |key: &str, vals: &[&str]| vals.iter().position(|v| *v == tepi_key(key));
    Some(match id {
        // measurement logging (frame/CPU), off records nothing
        196 => (vec!["Off".into(), "On".into()], cur("perf-log", &["0", "1"])),
        // guided demo: pick a feature, the overlay walks it on the real UI
        197 => {
            let id_lang = winrust_common::lang!() == winrust_common::Lang::Id;
            (winrust_common::help_guide::FEATURES.iter().map(|f| if id_lang { f.title_id } else { f.title_en }.to_string()).collect(), None)
        }
        // sleep timer action at zero
        198 => (sleep_action_names().into_iter().collect(), cur("sleep-timer-action", &["pause", "lock", "pause-lock"])),
        // sleep timer minutes (0 = off)
        225 => (vec!["0".into(), "15".into(), "30".into(), "60".into(), "90".into()], cur("sleep-timer-min", &["0", "15", "30", "60", "90"])),
        // compress target KB
        226 => (vec!["200 KB".into(), "500 KB".into(), "1 MB".into(), "2 MB".into()],
                cur("compress-target-kb", &["200", "500", "1000", "2000"])),
        // QR receive from phone
        227 => (vec!["Off".into(), "On".into()], cur("qr-receive", &["0", "1"])),
        // dictation (Windows speech recognition; honest state in the row)
        228 => (vec!["Off".into(), "On".into()], cur("dictation", &["0", "1"])),
        // tiling zones
        229 => (vec!["Halves".into(), "Thirds".into(), "Quarters".into()], cur("tiling-zones", &["halves", "thirds", "quarters"])),
        // capsule profile
        235 => {
            let names: Vec<String> = winrust_common::capsule::builtin_profiles().iter().map(|p| p.name.clone()).collect();
            let now = tepi_key("capsule-profile");
            let at = names.iter().position(|n| *n == now);
            (names, at)
        }
        // dock groups view
        236 => (vec!["Grid".into(), "List".into()], cur("dock-group-view", &["grid", "list"])),
        // reminder lead minutes
        237 => (vec!["0".into(), "5".into(), "15".into(), "60".into()], cur("reminder-lead-min", &["0", "5", "15", "60"])),
        // agent activity island card
        238 => (vec!["Off".into(), "On".into()], cur("agent-activity", &["0", "1"])),
        // help guide demo
        239 => (vec!["Off".into(), "On".into()], cur("help-guide", &["0", "1"])),
        // place picker, step one: every country in the GeoNames
        // catalog (246), name order, with its city count
        254 => {
            let cat = winrust_common::cities::catalog();
            let cc = place_browse_cc();
            let at = cat.countries().iter().position(|c| c.code.eq_ignore_ascii_case(&cc));
            (cat.countries().iter().map(|c| format!("{} ({}) · {}", c.name, c.code, c.city_count)).collect(), at)
        }
        // place picker, step two: the browsed country's full city list
        // (letter buckets first when it is large)
        255 => place_city_choices(),
        _ => return None,
    })
}

fn tepi_choose(id: u8, i: usize) {
    let pair: (&str, String) = match (id, i) {
        (196, i) => ("perf-log", i.min(1).to_string()),
        (197, i) => {
            // the demo only runs while the guide switch is on
            if guide_on() {
                if let Some(f) = winrust_common::help_guide::FEATURES.get(i) {
                    crate::guide_ui::start(f.id);
                }
            }
            return;
        }
        (198, i) => ("sleep-timer-action", ["pause", "lock", "pause-lock"].get(i).unwrap_or(&"pause").to_string()),
        (225, i) => ("sleep-timer-min", ["0", "15", "30", "60", "90"].get(i).unwrap_or(&"0").to_string()),
        (226, i) => ("compress-target-kb", ["200", "500", "1000", "2000"].get(i).unwrap_or(&"500").to_string()),
        (227, i) => ("qr-receive", i.min(1).to_string()),
        (228, i) => ("dictation", i.min(1).to_string()),
        (229, i) => ("tiling-zones", ["halves", "thirds", "quarters"].get(i).unwrap_or(&"halves").to_string()),
        (235, i) => ("capsule-profile", winrust_common::capsule::builtin_profiles().get(i).map(|p| p.name.clone()).unwrap_or_default()),
        (236, i) => ("dock-group-view", ["grid", "list"].get(i).unwrap_or(&"grid").to_string()),
        (237, i) => ("reminder-lead-min", ["0", "5", "15", "60"].get(i).unwrap_or(&"5").to_string()),
        (238, i) => ("agent-activity", i.min(1).to_string()),
        (239, i) => ("help-guide", i.min(1).to_string()),
        (254, i) => {
            // browsing a country saves nothing yet: the place changes
            // only when a city under it is picked
            if let Some(country) = winrust_common::cities::catalog().countries().get(i) {
                if let Ok(mut b) = PLACE_BROWSE.lock() {
                    b.cc = country.code.clone();
                    b.letter = None;
                }
            }
            return;
        }
        (255, i) => {
            place_city_choose(i);
            return;
        }
        _ => return,
    };
    write_personal(&[(pair.0, pair.1)]);
}

fn tepi_rows() -> Vec<Row> {
    let cycle = |label: &str, id: u8| Row::Cycle(label.into(), value(id), Op::Personal(id));
    let city = {
        let place = tepi_key("place-name");
        if place.is_empty() { "Jakarta".to_string() } else { place }
    };
    // country row value without building the 246-entry list: one
    // catalog lookup (the catalog itself parses once, then is cached)
    let cat = winrust_common::cities::catalog();
    let cc = place_browse_cc();
    let country = cat.country(&cc).map_or_else(|| cc.clone(), |c| format!("{} ({})", c.name, c.code));
    let city_value = if cat.is_empty() {
        t!("Данные городов не прочитались", "City data could not be read", ja: "都市データを読み取れませんでした", pt: "Não foi possível ler os dados de cidades", zh: "无法读取城市数据", cs: "Data měst se nepodařilo načíst", es: "No se pudieron leer los datos de ciudades", de: "Stadtdaten konnten nicht gelesen werden", fr: "Impossible de lire les données des villes", tr: "Şehir verileri okunamadı", tw: "無法讀取城市資料", ko: "도시 데이터를 읽을 수 없습니다", id: "Data kota tidak terbaca").to_string()
    } else {
        format!("{city} \u{b7} {}", winrust_common::cities::ATTRIBUTION)
    };
    let guide_hits = winrust_common::help_guide::search("azan", 8).len();
    let mut rows = vec![
        Row::Header(t!("Помощники", "Helpers", ja: "ヘルパー", pt: "Ajudantes", zh: "助手", cs: "Pomocníci", es: "Ayudantes", de: "Helfer", fr: "Assistants", tr: "Yardımcılar", tw: "助手", ko: "도우미", id: "Pembantu").into()),
        Row::Cycle(t!("Страна (погода и молитва)", "Country (weather and prayer)", ja: "国（天気と祈り）", pt: "País (clima e oração)", zh: "国家（天气和祈祷）", cs: "Země (počasí a modlitba)", es: "País (clima y oración)", de: "Land (Wetter und Gebet)", fr: "Pays (météo et prière)", tr: "Ülke (hava ve namaz)", tw: "國家（天氣和祈禱）", ko: "국가(날씨와 기도)", id: "Negara (cuaca dan salat)").into(),
                  country, Op::Personal(254)),
        Row::Cycle(t!("Город (погода и молитва)", "City (weather and prayer)", ja: "都市（天気と祈り）", pt: "Cidade (clima e oração)", zh: "城市（天气和祈祷）", cs: "Město (počasí a modlitba)", es: "Ciudad (clima y oración)", de: "Stadt (Wetter und Gebet)", fr: "Ville (météo et prière)", tr: "Şehir (hava ve namaz)", tw: "城市（天氣和祈禱）", ko: "도시(날씨와 기도)", id: "Kota (cuaca dan salat)").into(),
                  city_value, Op::Personal(255)),
        Row::Info(t!("Справка по функциям", "Feature guide", ja: "機能ガイド", pt: "Guia de recursos", zh: "功能指南", cs: "Průvodce funkcemi", es: "Guía de funciones", de: "Funktionsführer", fr: "Guide des fonctions", tr: "Özellik kılavuzu", tw: "功能指南", ko: "기능 가이드", id: "Panduan fitur").into(),
                  format!("{} · azan: {guide_hits}", winrust_common::help_guide::FEATURES.len())),
        cycle(t!("Таймер сна (мин)", "Sleep timer (min)", ja: "スリープタイマー（分）", pt: "Timer de sono (min)", zh: "睡眠定时（分钟）", cs: "Časovač spánku (min)", es: "Temporizador de sueño (min)", de: "Schlaf-Timer (Min.)", fr: "Minuterie de sommeil (min)", tr: "Uyku zamanlayıcı (dk)", tw: "睡眠定時（分鐘）", ko: "수면 타이머(분)", id: "Timer tidur (menit)"), 225),
        cycle(t!("Таймер сна: действие", "Sleep timer action", ja: "スリープタイマーの動作", pt: "Ação do timer de sono", zh: "睡眠定时动作", cs: "Akce časovače spánku", es: "Acción del temporizador de sueño", de: "Schlaf-Timer-Aktion", fr: "Action de la minuterie de sommeil", tr: "Uyku zamanlayıcı eylemi", tw: "睡眠定時動作", ko: "수면 타이머 동작", id: "Aksi timer tidur"), 198),
        cycle(t!("Сжатие фото/PDF до", "Compress photo/PDF to", ja: "写真/PDFを圧縮", pt: "Comprimir foto/PDF para", zh: "压缩照片/PDF到", cs: "Komprimovat foto/PDF na", es: "Comprimir foto/PDF a", de: "Foto/PDF komprimieren auf", fr: "Compresser photo/PDF à", tr: "Fotoğraf/PDF sıkıştır", tw: "壓縮照片/PDF到", ko: "사진/PDF 압축", id: "Kompres foto/PDF ke"), 226),
        cycle(t!("Приём с телефона по QR", "Receive from phone by QR", ja: "QRでスマホから受信", pt: "Receber do celular por QR", zh: "通过二维码从手机接收", cs: "Příjem z telefonu přes QR", es: "Recibir del teléfono por QR", de: "Vom Handy per QR empfangen", fr: "Recevoir du téléphone par QR", tr: "Telefondan QR ile al", tw: "透過 QR 從手機接收", ko: "QR로 휴대폰에서 받기", id: "Terima dari HP via QR"), 227),
        cycle(t!("Диктовка (распознавание Windows)", "Dictation (Windows speech)", ja: "音声入力（Windows）", pt: "Ditado (voz do Windows)", zh: "听写（Windows语音）", cs: "Diktování (řeč Windows)", es: "Dictado (voz de Windows)", de: "Diktat (Windows-Sprache)", fr: "Dictée (voix Windows)", tr: "Dikte (Windows konuşma)", tw: "聽寫（Windows語音）", ko: "받아쓰기(Windows 음성)", id: "Dikte (suara Windows)"), 228),
        cycle(t!("Зоны окон", "Window zones", ja: "ウィンドウゾーン", pt: "Zonas de janela", zh: "窗口区域", cs: "Zóny oken", es: "Zonas de ventana", de: "Fensterzonen", fr: "Zones de fenêtre", tr: "Pencere bölgeleri", tw: "視窗區域", ko: "창 영역", id: "Zona jendela"), 229),
        cycle(t!("Профиль поиска", "Search profile", ja: "検索プロファイル", pt: "Perfil de busca", zh: "搜索配置", cs: "Profil hledání", es: "Perfil de búsqueda", de: "Suchprofil", fr: "Profil de recherche", tr: "Arama profili", tw: "搜尋設定檔", ko: "검색 프로필", id: "Profil pencarian"), 235),
        cycle(t!("Папки дока", "Dock folders", ja: "Dockフォルダ", pt: "Pastas do dock", zh: "Dock文件夹", cs: "Složky docku", es: "Carpetas del dock", de: "Dock-Ordner", fr: "Dossiers du dock", tr: "Dock klasörleri", tw: "Dock資料夾", ko: "Dock 폴더", id: "Folder dock"), 236),
        cycle(t!("Напоминать за (мин)", "Remind before (min)", ja: "リマインド（分前）", pt: "Lembrar antes (min)", zh: "提前提醒（分钟）", cs: "Připomenout před (min)", es: "Recordar antes (min)", de: "Erinnern vor (Min.)", fr: "Rappeler avant (min)", tr: "Önce hatırlat (dk)", tw: "提前提醒（分鐘）", ko: "미리 알림(분)", id: "Ingatkan sebelum (menit)"), 237),
        cycle(t!("Активность агентов в острове", "Agent activity in island", ja: "島のエージェント活動", pt: "Atividade de agentes na ilha", zh: "岛上的代理活动", cs: "Aktivita agentů v ostrově", es: "Actividad de agentes en la isla", de: "Agentenaktivität in der Insel", fr: "Activité des agents dans l'île", tr: "Adada ajan etkinliği", tw: "島上的代理活動", ko: "섬의 에이전트 활동", id: "Aktivitas agen di island"), 238),
        cycle(t!("Гид по функциям", "Feature guide demo", ja: "機能ガイドデモ", pt: "Demo do guia", zh: "功能指南演示", cs: "Demo průvodce", es: "Demo de la guía", de: "Führer-Demo", fr: "Démo du guide", tr: "Kılavuz demosu", tw: "指南演示", ko: "가이드 데모", id: "Demo panduan fitur"), 239),
    ];
    // the guided demo itself, only while the switch above is on: pick
    // a feature and the overlay highlights the real UI step by step
    if guide_on() {
        rows.push(Row::Cycle(
            t!("Начать демо с подсказками", "Start a guided demo", ja: "ガイド付きデモを開始", pt: "Iniciar demo guiada", zh: "开始引导演示", cs: "Spustit průvodce demem", es: "Iniciar demo guiada", de: "Geführte Demo starten", fr: "Lancer une démo guidée", tr: "Rehberli demoyu başlat", tw: "開始引導演示", ko: "가이드 데모 시작", id: "Mulai demo terpandu").into(),
            t!("выбрать функцию", "pick a feature", ja: "機能を選択", pt: "escolher um recurso", zh: "选择功能", cs: "vybrat funkci", es: "elegir una función", de: "Funktion wählen", fr: "choisir une fonction", tr: "bir özellik seç", tw: "選擇功能", ko: "기능 선택", id: "pilih fitur").into(),
            Op::Personal(197),
        ));
    }
    rows.push(cycle(t!("Журнал измерений (кадры/CPU)", "Measurement log (frame/CPU)", ja: "測定ログ（フレーム/CPU）", pt: "Log de medição (quadro/CPU)", zh: "测量日志（帧/CPU）", cs: "Protokol měření (snímky/CPU)", es: "Registro de medición (cuadro/CPU)", de: "Messprotokoll (Frame/CPU)", fr: "Journal de mesure (image/CPU)", tr: "Ölçüm günlüğü (kare/CPU)", tw: "測量日誌（幀/CPU）", ko: "측정 로그(프레임/CPU)", id: "Log pengukuran (frame/CPU)"), 196));
    rows.push(Row::Info(
        t!("Последнее измерение (сред./худш.)", "Last measurement (avg/worst)", ja: "最後の測定（平均/最悪）", pt: "Última medição (média/pior)", zh: "上次测量（平均/最差）", cs: "Poslední měření (prům./nejhorší)", es: "Última medición (media/peor)", de: "Letzte Messung (Ø/schlimmster)", fr: "Dernière mesure (moy./pire)", tr: "Son ölçüm (ort./en kötü)", tw: "上次測量（平均/最差）", ko: "마지막 측정(평균/최악)", id: "Pengukuran terakhir (rata-rata/terburuk)").into(),
        perf_summary_value(),
    ));
    rows
}

// ---------------------------------------------------------------- mood profiles
//
// Row ids 230..=233 are this section's (210..=216 belong to the free
// widgets, 240..=249 to the morph tile picker below). One click applies
// the whole surface together: a template (colours, bar, dock, material),
// the desktop widgets, the Dynamic Island, the pet, focus and the
// wallpaper playlist keys, through the same apply/rollback path as a
// template. A mood is shown on only when every field it controls still
// matches exactly; anything else is the honest mixed state.

use winrust_common::personal::MoodProfile;

const MOOD_IDS: [u8; 4] = [230, 231, 232, 233];
/// The explicit Off row under the four moods.
const MOOD_OFF_ID: u8 = 234;

fn mood_name(mood: MoodProfile) -> &'static str {
    match mood {
        MoodProfile::Kerja => t!("Работа", "Kerja · Work", ja: "Kerja · 仕事", pt: "Kerja · Trabalho", zh: "Kerja · 工作", cs: "Kerja · Práce", es: "Kerja · Trabajo", de: "Kerja · Arbeit", fr: "Kerja · Travail", tr: "Kerja · İş", tw: "Kerja · 工作", ko: "Kerja · 업무", id: "Kerja"),
        MoodProfile::Game => t!("Игра", "Game", ja: "Game · ゲーム", pt: "Game · Jogo", zh: "Game · 游戏", cs: "Game · Hra", es: "Game · Juego", de: "Game · Spiel", fr: "Game · Jeu", tr: "Game · Oyun", tw: "Game · 遊戲", ko: "Game · 게임", id: "Game"),
        MoodProfile::Santai => t!("Отдых", "Santai · Relax", ja: "Santai · リラックス", pt: "Santai · Relaxar", zh: "Santai · 放松", cs: "Santai · Odpočinek", es: "Santai · Relax", de: "Santai · Entspannen", fr: "Santai · Détente", tr: "Santai · Rahatlama", tw: "Santai · 放鬆", ko: "Santai · 휴식", id: "Santai"),
        MoodProfile::Malam => t!("Ночь", "Malam · Night", ja: "Malam · 夜", pt: "Malam · Noite", zh: "Malam · 夜晚", cs: "Malam · Noc", es: "Malam · Noche", de: "Malam · Nacht", fr: "Malam · Nuit", tr: "Malam · Gece", tw: "Malam · 夜晚", ko: "Malam · 밤", id: "Malam"),
    }
}

/// Exactly these desk cards on, every other card off (both switches).
fn tpl_widgets_only(tpl: &mut Tpl, names: &[&str]) {
    tpl.desk_on = [false; 20];
    for name in DESK_NAMES {
        tpl_set(tpl, &format!("widget-{name}"), "0");
    }
    tpl_widgets(tpl, names);
}

/// The wallpaper-playlist half of a mood, in the live-wallpaper file
/// rs-wallpaper actually reads: (rotate, minutes, shuffle, favourites).
fn mood_playlist(mood: MoodProfile) -> (bool, u32, bool, bool) {
    match mood {
        MoodProfile::Kerja => (true, 60, false, false),
        MoodProfile::Game => (false, 15, false, false),
        MoodProfile::Santai => (true, 30, true, false),
        MoodProfile::Malam => (true, 45, false, true),
    }
}

/// One mood as a whole template. The theme, style, opacity, icons and
/// accent follow the mood preset's light/dark and accent (light moods on
/// the solid mint-segar, dark moods hutan-lumut): a mood must not force
/// glass, so no glass theme, glass style, glass icons or material keys
/// (see `drop_material_pairs`) — the bar/island material stays the
/// user's own choice. The pet's species is not a mood key — applying a
/// mood never swaps the user's cat for a dog; name, fur and accessory
/// stay theirs too.
fn mood_template(mood: MoodProfile) -> Tpl {
    let preset = winrust_common::personal::profile_preset(mood);
    // start from the built-in look each mood is a mood of
    // indices into builtin_templates(); there is no Focus/Game card
    // any more (deleted as themes), so the Game mood starts from the
    // plain desktop and settles its own keys in its arm below — the
    // mood and focus mode themselves are untouched
    let base = match mood {
        MoodProfile::Kerja => Some(4),  // Glass
        MoodProfile::Game => None,
        MoodProfile::Santai => Some(3), // Coffee
        MoodProfile::Malam => Some(5),  // Minimal
    };
    let mut t = base
        .and_then(|i| builtin_templates().into_iter().nth(i))
        .unwrap_or_else(|| tpl_base(mood_name(mood).into()));
    t.name = mood_name(mood).into();
    if preset.dark {
        t.theme = Some("builtin:hutan-lumut".into());
        t.style = Style::Normal;
        t.radius = 10;
        t.opacity = 94;
    } else {
        t.theme = Some("builtin:mint-segar".into());
        t.style = Style::Normal;
        t.radius = 14;
        t.opacity = 94;
    }
    t.side = Side::Bottom;
    t.icon_variant = 0; // flat icons, never the glass set
    t.colors = [u32::MAX; 7];
    t.colors[4] = preset.accent.to_colorref();
    t.pet = None;
    // a mood over a cartoon theme must not clear its cursor/wallpaper
    // packs, fur or dock mode: those belong to the theme layer below
    t.pairs.retain(|(k, _)| !matches!(k.as_str(), "pet-species" | "pet-fur" | "dock-magnification-mode" | "sound-cursor-per-theme" | "cursor-pack" | "sound-pack" | "wallpaper-pack" | "wallpaper-variant"));
    // the mood itself, and the two switches that would otherwise fight
    // it on the next tick (the clock flipping the theme, the wallpaper
    // repainting the accent)
    tpl_set(&mut t, "mood-profile", mood.as_str());
    tpl_set(&mut t, "scheduled-theme", "0");
    tpl_set(&mut t, "accent-from-wallpaper", "0");
    let (rotate, minutes, _, _) = mood_playlist(mood);
    tpl_set(&mut t, "playlist", if rotate { "1" } else { "0" });
    tpl_set(&mut t, "playlist-rotation", &minutes.to_string());
    // whatever material the base look carried (Glass acrylic, Coffee
    // tint, Minimal tint) is not the mood's to force: the material
    // keys leave the template, so the user's own material is preserved
    // before, during and after the profile
    drop_material_pairs(&mut t);
    match mood {
        MoodProfile::Kerja => {
            t.autohide = st::AutoHide::Smart;
            t.floating = false;
            t.indicator = 1;
            t.island = [1, 0, 1, 1]; // on, floating, thin line at rest, quiet
            tpl_widgets_only(&mut t, &["clock", "calendar", "agenda", "countdown"]);
            tpl_set(&mut t, "island-show-notes", "0");
            tpl_set(&mut t, "island-show-music", "0");
            tpl_set(&mut t, "island-expression", "0");
            tpl_set(&mut t, "island-tabs", "1");
            tpl_set(&mut t, "island-tab-order", TAB_ORDER_PRESETS[2]);
            tpl_on(&mut t, &["pet-enabled", "pet-dock", "focus-mode", "pet-focus-enabled",
                "dock-countdown", "dock-habit", "dock-morph"]);
            // Kerja rides its Glass base as it is: the full-width strip
            // (taskbar type C) with no menu bar forced on. The dock
            // magnification mode stays the theme layer's (retained out
            // above), so a mood never clears e.g. Senja Oren's
            // in-place mode.
            tpl_set(&mut t, "focus-minutes", "50");
            tpl_set(&mut t, "pet-focus-sound", "0");
        }
        MoodProfile::Game => {
            t.autohide = st::AutoHide::Always;
            t.floating = true;
            t.indicator = 1;
            t.island = [1, 0, 0, 1];
            tpl_widgets_only(&mut t, &["system", "music"]);
            tpl_set(&mut t, "island-show-notes", "0");
            tpl_set(&mut t, "island-show-transfer", "0");
            tpl_set(&mut t, "island-tabs", "1");
            tpl_set(&mut t, "island-tab-order", TAB_ORDER_PRESETS[4]);
            tpl_on(&mut t, &["game-mode", "dock-glow",
                "macos-dock-magnification", "island-expression"]);
            tpl_set(&mut t, "dock-max-scale", "140");
            tpl_set(&mut t, "island-color", "2");
            tpl_set(&mut t, "dock-glow-style", "edge");
            tpl_set(&mut t, "dock-glow-intensity", "75");
        }
        MoodProfile::Santai => {
            t.autohide = st::AutoHide::Off;
            t.floating = false;
            t.indicator = 1;
            t.island = [1, 0, 2, 0]; // clock at rest, changes shown
            tpl_widgets_only(&mut t, &["clock", "weather", "music", "photo"]);
            tpl_set(&mut t, "island-tabs", "1");
            tpl_set(&mut t, "island-tab-order", TAB_ORDER_PRESETS[1]);
            tpl_on(&mut t, &["pet-enabled", "pet-dock", "pet-roam", "pet-home",
                "dock-habit", "dock-glow", "dock-morph", "night-warm"]);
            tpl_set(&mut t, "pet-weather", "auto");
            tpl_set(&mut t, "dock-morph-corner", "bl");
            tpl_set(&mut t, "dock-morph-toggle", "hover");
            tpl_set(&mut t, "night-warm-kelvin", "4500");
        }
        MoodProfile::Malam => {
            t.autohide = st::AutoHide::Smart;
            t.floating = false;
            t.bar_size = 0;
            t.icon_size = 50;
            t.indicator = 3;
            t.island = [1, 0, 1, 1];
            tpl_widgets_only(&mut t, &["clock", "sun-moon"]);
            tpl_set(&mut t, "island-show-notes", "0");
            tpl_set(&mut t, "island-show-music", "0");
            tpl_set(&mut t, "island-expression", "0");
            tpl_on(&mut t, &["pet-enabled", "pet-home", "dock-glow", "night-warm"]);
            tpl_set(&mut t, "dock-glow-style", "pill");
            tpl_set(&mut t, "dock-glow-intensity", "40");
            tpl_set(&mut t, "pet-focus-sound", "0");
            tpl_set(&mut t, "night-warm-kelvin", "2700");
        }
    }
    tpl_normalize(&mut t);
    t
}

fn mood_live_matches(mood: MoodProfile) -> bool {
    let live = winrust_common::live_wallpaper::Live::load();
    let (rotate, minutes, shuffle, fav_only) = mood_playlist(mood);
    live.playlist == rotate && live.interval_min == minutes && live.shuffle == shuffle && live.fav_only == fav_only
}

/// Whether the desktop is exactly this mood right now, playlist file
/// included; anything else is mixed, however close it looks.
fn mood_active(mood: MoodProfile) -> bool {
    tpl_active(&mood_template(mood), &cfg(), &desk_states()) && mood_live_matches(mood)
}

/// Applies a mood in one click, under the ownership model: the manual
/// state from before the profile is recorded, manual edits made during a
/// previous look are preserved over this one, and the wallpaper playlist
/// lands with the template. Switching mood-to-mood keeps the original
/// pre-profile state as the restore target.
fn apply_mood(mood: MoodProfile) -> bool {
    let (rotate, minutes, shuffle, fav_only) = mood_playlist(mood);
    let extra: Values = vec![
        ("@live-playlist".into(), (rotate as u8).to_string()),
        ("@live-interval".into(), minutes.to_string()),
        ("@live-shuffle".into(), (shuffle as u8).to_string()),
        ("@live-fav-only".into(), (fav_only as u8).to_string()),
    ];
    apply_owned(&mood_template(mood), PROFILE_LAYER, &extra)
        && cfg().mood_profile == Some(mood)
}

/// Turns the mood profile off: only the profile-owned keys (still at the
/// values the profile applied) return to the manual state from before
/// the profile, exactly. A key the user edited by hand during the
/// profile is user-owned and stays; material keys were never the
/// profile's, so no glass is left stuck by turning it off — and none is
/// taken away either.
fn mood_off() -> bool {
    if cfg().mood_profile.is_none() {
        return true; // already off: the Off row is a state, not an action
    }
    let snap = snapshot();
    let mut ledger = ledger_load();
    let ok = if ledger.has_layer(PROFILE_LAYER) {
        // only the profile-owned unchanged keys restore; manual edits
        // during the profile were pinned by observe() inside remove_layer.
        // The profile's own name key always clears: Off is the instruction.
        // The ledger without the profile layer is saved *before* the
        // desktop moves: a refused save then leaves both standing and
        // Off can be clicked again, instead of a restored desktop under
        // a stale record whose next observe pins the restored values
        // as if they were manual edits. A refused desktop write puts
        // the original record back.
        let original = ledger.clone();
        let _ = ledger.release_user_owned("mood-profile", &snap);
        let changes = ledger.remove_layer(PROFILE_LAYER, &snap);
        let mut write_back = changes_values(&changes);
        values_set(&mut write_back, "mood-profile", String::new());
        if !ledger_save(&ledger) {
            false
        } else if apply_values(&write_back) {
            true
        } else {
            let _ = ledger_save(&original);
            false
        }
    } else {
        // a mood applied before ownership records existed: clear the
        // keys a mood sets to their plain values, material included,
        // so no glass from that mood stays stuck
        let pairs: Vec<(&str, String)> = [
            ("mood-profile", ""), ("focus-mode", "0"), ("focus-minutes", "50"),
            ("game-mode", "0"), ("playlist", "0"), ("playlist-rotation", "30"),
            ("pet-focus-enabled", "0"), ("night-warm", "0"),
            ("bar-effect-desktop", "off"), ("bar-effect-window", "off"),
            ("bar-effect-start", "off"), ("macos-frosted-glass", "0"),
            ("island-material", "0"),
        ].iter().map(|(k, v)| (*k, v.to_string())).collect();
        let mut live = winrust_common::live_wallpaper::Live::load();
        live.playlist = false;
        write_personal(&pairs) && live.save().is_ok()
    };
    if ok && cfg().mood_profile.is_none() {
        // the profile layer is gone (its record was saved before the
        // desktop moved); user-owned pins and any theme layer
        // underneath stay in the ledger
        look::refresh_snapshot();
        st::broadcast();
        true
    } else {
        // keep the ownership record: Off can be clicked again to retry
        look::write_denied_note();
        false
    }
}

/// The mood group under the Template Style gallery: four one-click
/// moods with their exact state, and the honest current state.
fn mood_rows() -> Vec<Row> {
    // the switch shows the profile that is on; whether the desktop is
    // exactly that mood or Mixed by manual edits is the current row below
    let on = cfg().mood_profile;
    let exact = MoodProfile::ALL.iter().copied().find(|m| mood_active(*m));
    let mut rows = vec![
        Row::Header(t!("Настроение", "Mood profile", ja: "ムード プロファイル", pt: "Perfil de humor", zh: "心情模式", cs: "Profil nálady", es: "Perfil de ánimo", de: "Stimmungsprofil", fr: "Profil d'ambiance", tr: "Ruh hali profili", tw: "心情模式", ko: "무드 프로필", id: "Profil mood").into()),
        Row::Note(t!("Один клик: шаблон, виджеты, остров, питомец, фокус и плейлист обоев вместе. Повторный клик по включённому профилю или «Выкл» возвращает прежний ручной вид; ручные изменения во время профиля сохраняются.", "One click: template, widgets, island, pet, focus and the wallpaper playlist together. Click the active profile again, or Off, to restore your previous manual look; changes you make by hand during a profile stay yours.", ja: "ワンクリックでテンプレート、ウィジェット、アイランド、ペット、集中、壁紙プレイリストをまとめて。有効なプロファイルをもう一度クリックするか「オフ」で以前の手動の見た目に戻ります。プロファイル中の手動変更は保持されます。", pt: "Um clique: modelo, widgets, ilha, animal, foco e playlist de papéis de parede juntos. Clique no perfil ativo de novo, ou em Desligado, para voltar ao seu visual manual anterior; mudanças manuais durante o perfil são mantidas.", zh: "一键同时应用模板、小组件、灵动岛、宠物、专注和壁纸播放列表。再次点击已启用的模式或“关”可恢复之前的手动外观；模式期间的手动更改会保留。", cs: "Jedno kliknutí: šablona, widgety, ostrov, mazlíček, soustředění a playlist tapet najednou. Dalším kliknutím na aktivní profil nebo na Vypnuto se vrátí váš předchozí ruční vzhled; ruční změny během profilu zůstanou vaše.", es: "Un clic: plantilla, widgets, isla, mascota, foco y lista de fondos a la vez. Haz clic de nuevo en el perfil activo, o en Desactivado, para volver a tu aspecto manual anterior; los cambios manuales durante el perfil se conservan.", de: "Ein Klick: Vorlage, Widgets, Insel, Haustier, Fokus und Hintergrund-Playlist zusammen. Erneutes Klicken auf das aktive Profil oder Aus stellt Ihr vorheriges manuelles Aussehen wieder her; manuelle Änderungen während eines Profils bleiben Ihre.", fr: "Un clic : modèle, widgets, île, animal, focus et playlist de fonds ensemble. Cliquez à nouveau sur le profil actif, ou sur Désactivé, pour retrouver votre apparence manuelle précédente ; vos changements manuels pendant un profil sont conservés.", tr: "Tek tık: şablon, widget'lar, ada, evcil hayvan, odak ve duvar kağıdı listesi birlikte. Etkin profile tekrar tıklamak veya Kapalı, önceki manuel görünümünüzü geri getirir; profil sırasındaki manuel değişiklikleriniz korunur.", tw: "一鍵同時套用範本、小工具、靈動島、寵物、專注與桌布播放清單。再次點擊已啟用的模式或「關」可恢復之前的手動外觀；模式期間的手動變更會保留。", ko: "한 번의 클릭으로 템플릿, 위젯, 아일랜드, 반려동물, 집중, 배경화면 재생목록을 함께. 활성 프로필을 다시 클릭하거나 끄기를 누르면 이전 수동 모양으로 돌아갑니다. 프로필 중 수동 변경은 유지됩니다.", id: "Satu klik: template, widget, island, peliharaan, fokus, dan playlist wallpaper sekaligus. Klik profil aktif lagi, atau Mati, untuk kembali ke tampilan manual sebelumnya; perubahan manual selama profil tetap milikmu.").into()),
    ];
    for (i, mood) in MoodProfile::ALL.iter().enumerate() {
        rows.push(Row::Switch(mood_name(*mood).into(), Some(on == Some(*mood)), Op::Personal(MOOD_IDS[i])));
    }
    rows.push(Row::Switch(
        t!("Выкл", "Off", ja: "オフ", pt: "Desligado", zh: "关", cs: "Vypnuto", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關", ko: "끄기", id: "Mati").into(),
        Some(on.is_none()),
        Op::Personal(MOOD_OFF_ID),
    ));
    let current = match (on, exact) {
        (Some(mood), Some(exact_mood)) if mood == exact_mood => mood_name(mood).to_string(),
        (Some(mood), _) => format!("{} \u{00B7} {}", mood_name(mood), t!("Смешанное — ручные изменения сохранены", "Mixed — your manual changes are kept", ja: "混合 — 手動変更は保持されます", pt: "Misto — suas mudanças manuais são mantidas", zh: "混合 — 手动更改已保留", cs: "Smíšený — vaše ruční změny zůstávají", es: "Mixto — tus cambios manuales se conservan", de: "Gemischt — Ihre manuellen Änderungen bleiben", fr: "Mixte — vos changements manuels sont conservés", tr: "Karışık — manuel değişiklikleriniz korunur", tw: "混合 — 手動變更已保留", ko: "혼합 — 수동 변경이 유지됩니다", id: "Campuran — perubahan manualmu dipertahankan")),
        (None, _) => t!("Выкл", "Off", ja: "オフ", pt: "Desligado", zh: "关", cs: "Vypnuto", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關", ko: "끄기", id: "Mati").into(),
    };
    rows.push(Row::Info(
        t!("Текущее настроение", "Current mood", ja: "現在のムード", pt: "Humor atual", zh: "当前心情", cs: "Aktuální nálada", es: "Ánimo actual", de: "Aktuelle Stimmung", fr: "Ambiance actuelle", tr: "Geçerli ruh hali", tw: "目前心情", ko: "현재 무드", id: "Mood saat ini").into(),
        current,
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
    name: &'static str,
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
    taskbar_type: TaskbarType,
}

impl DockPreset {
    fn fields(&self) -> DockFields {
        DockFields {
            style: self.style,
            side: self.side,
            bar_size: self.bar_size,
            icon_size: self.icon_size,
            align_left: self.align_left,
            start_left: self.start_left,
            autohide: self.autohide,
            floating: self.floating,
            magnification: self.magnification,
            stacks: self.stacks,
            scale: self.scale,
            radius: self.radius,
            indicator: self.indicator,
            taskbar_type: self.taskbar_type,
            menu_bar: self.taskbar_type == TaskbarType::DockMenu,
        }
    }
}

fn dock_presets() -> [DockPreset; 4] {
    [
        // Classic: the plain taskbar, buttons at the left
        DockPreset { name: "classic", style: Style::Normal, side: Side::Bottom, bar_size: 1, icon_size: 60, align_left: true, start_left: true, autohide: st::AutoHide::Off, floating: false, magnification: false, stacks: false, scale: 160, radius: 90, indicator: 0, taskbar_type: TaskbarType::Strip },
        // macOS: the glass dock, magnifying, with folder stacks and dots,
        // type A with its menu bar (the other surfaces stay the user's)
        DockPreset { name: "macos", style: Style::Mac, side: Side::Bottom, bar_size: 1, icon_size: 70, align_left: false, start_left: false, autohide: st::AutoHide::Off, floating: false, magnification: true, stacks: true, scale: 160, radius: 90, indicator: 1, taskbar_type: TaskbarType::DockMenu },
        // Minimal: small and quiet, hides until needed
        DockPreset { name: "minimal", style: Style::Normal, side: Side::Bottom, bar_size: 0, icon_size: 50, align_left: false, start_left: false, autohide: st::AutoHide::Smart, floating: false, magnification: false, stacks: false, scale: 140, radius: 70, indicator: 3, taskbar_type: TaskbarType::Strip },
        // Floating: a wide pill above the bottom edge that hides away,
        // type B, its indicators in the dock and no menu bar
        DockPreset { name: "floating", style: Style::Dock, side: Side::Bottom, bar_size: 1, icon_size: 70, align_left: false, start_left: false, autohide: st::AutoHide::Always, floating: true, magnification: true, stacks: false, scale: 140, radius: 90, indicator: 1, taskbar_type: TaskbarType::WideDock },
    ]
}

/// A personal.txt value the personalisation model does not carry:
/// None when the key is absent (a legacy config), Some("") when it is
/// present and empty.
fn personal_value(key: &str) -> Option<String> {
    let text = personal_path().map(|p| read_bounded(&p)).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .rfind(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
}

fn dock_preset_marker() -> Option<String> {
    personal_value("dock-preset")
}

fn dock_preset_snapshot() -> Option<String> {
    personal_value("dock-preset-before")
}

/// The row state, pure: on only when the fields still match the
/// preset exactly and no marker names a different preset. A marker
/// naming this preset under diverged fields (an outside edit) reads
/// off; an empty/absent marker over an exact dock (legacy config, a
/// hand-built dock) reads on, because that is the dock on screen.
fn dock_preset_active_state(p: &DockPreset, marker: Option<&str>, fields: &DockFields) -> bool {
    *fields == p.fields()
        && marker.is_none_or(|m| m.is_empty() || m == p.name)
}

fn dock_preset_active(p: &DockPreset, cfg: &PersonalConfig) -> bool {
    dock_preset_active_state(p, dock_preset_marker().as_deref(), &current_dock_fields(cfg))
}

/// One-time migration for a config from before the marker: a dock
/// that exactly matches a preset gets its marker written, so the row
/// state stops depending on the exact-match fallback.
fn migrate_dock_preset_marker(cfg: &PersonalConfig) {
    if dock_preset_marker().is_none() {
        let fields = current_dock_fields(cfg);
        if let Some(p) = dock_presets().iter().find(|p| p.fields() == fields) {
            write_personal(&[("dock-preset", p.name.into())]);
        }
    }
}

/// The snapshot a preset apply records: switching preset to preset
/// keeps the original manual dock; from a manual (or diverged) dock
/// the current fields are the manual state to roll back to.
fn dock_snapshot_for_preset(current: &DockFields, marker: Option<&str>, snapshot: Option<&str>) -> String {
    let in_preset = marker.is_some_and(|m| {
        dock_presets().iter().any(|p| p.name == m && p.fields() == *current)
    });
    match (in_preset, snapshot.and_then(DockFields::parse)) {
        (true, Some(before)) => before.encode(),
        _ => current.encode(),
    }
}

/// The snapshot a template apply records (see `apply_owned`).
fn dock_snapshot_for_template(tpl: &Tpl) -> String {
    if tpl_pair(tpl, "dock-preset").is_none_or(|m| m.is_empty()) {
        return String::new();
    }
    dock_snapshot_for_preset(
        &current_dock_fields(&cfg()),
        dock_preset_marker().as_deref(),
        dock_preset_snapshot().as_deref(),
    )
}

/// What turning a preset off restores: the recorded manual dock, or
/// the plain strip when none was recorded.
fn dock_preset_off_fields(snapshot: Option<&str>) -> DockFields {
    snapshot.and_then(DockFields::parse).unwrap_or_else(DockFields::plain)
}

/// Writes one whole dock (preset, or the manual dock a preset rolls
/// back to) with its marker and snapshot, read back field by field;
/// any refusal rolls the whole look back instead of leaving half a
/// dock behind a note.
fn apply_dock_fields(fields: &DockFields, marker: &str, snapshot: &str) {
    let before = look_before();
    let mut ok = st::try_set_style(fields.style).is_ok() && st::style() == fields.style;
    ok = ok && st::try_set_side(fields.side).is_ok() && st::side() == fields.side;
    ok = ok && st::try_set_bar_size(fields.bar_size).is_ok() && st::bar_size() == fields.bar_size;
    ok = ok && st::try_set_icon_size(fields.icon_size).is_ok() && st::icon_size() == fields.icon_size;
    ok = ok && st::try_set_align_left(fields.align_left).is_ok() && st::align_left() == fields.align_left;
    ok = ok && st::try_set_start_left(fields.start_left).is_ok() && st::start_left() == fields.start_left;
    ok = ok && st::try_set_autohide_mode(fields.autohide).is_ok() && st::autohide_mode() == fields.autohide;
    ok = ok && st::try_set_floating(fields.floating).is_ok() && st::floating() == fields.floating;
    if ok {
        ok = write_personal(&[
            ("macos-dock-magnification", if fields.magnification { "1".into() } else { "0".into() }),
            ("macos-dock-stacks", if fields.stacks { "1".into() } else { "0".into() }),
            ("dock-max-scale", fields.scale.to_string()),
            ("dock-radius", fields.radius.to_string()),
            ("taskbar-type", fields.taskbar_type.as_str().into()),
            ("macos-menu-bar", if fields.menu_bar { "1".into() } else { "0".into() }),
            ("dock-preset", marker.into()),
            ("dock-preset-before", snapshot.into()),
        ]);
    }
    ok = ok && write_indicator(fields.indicator);
    if ok && current_dock_fields(&cfg()) == *fields && dock_preset_marker().as_deref() == Some(marker) {
        look::refresh_snapshot();
        st::broadcast();
    } else {
        look_rollback(&before);
        look::write_denied_note();
    }
}

fn apply_dock_preset(p: &DockPreset) {
    let snapshot = dock_snapshot_for_preset(
        &current_dock_fields(&cfg()),
        dock_preset_marker().as_deref(),
        dock_preset_snapshot().as_deref(),
    );
    apply_dock_fields(&p.fields(), p.name, &snapshot);
}

/// Clicking the active preset turns it off: the manual dock from
/// before it comes back whole — magnification, stacks and menu bar
/// included — and the marker clears. Clicking another preset moves.
fn toggle_dock_preset(p: &DockPreset) {
    if dock_preset_active(p, &cfg()) {
        let fields = dock_preset_off_fields(dock_preset_snapshot().as_deref());
        apply_dock_fields(&fields, "", "");
    } else {
        apply_dock_preset(p);
    }
}

const DOCK_SCALES: [u32; 5] = [120, 140, 160, 185, 210];
const DOCK_RADII: [i32; 5] = [50, 70, 90, 120, 160];

fn taskbar_type_names() -> [&'static str; 3] {
    [
        t!("A — Док значков по центру + меню сверху", "A — Centred icon dock + menu bar", ja: "A — 中央のアイコン Dock + メニューバー", pt: "A — Dock de ícones centrado + barra de menus", zh: "A — 居中图标 Dock + 菜单栏", cs: "A — Dock ikon uprostřed + nabídka nahoře", es: "A — Dock de iconos centrado + barra de menús", de: "A — Zentriertes Symbol-Dock + Menüleiste", fr: "A — Dock d’icônes centré + barre de menus", tr: "A — Ortada simge dock'u + menü çubuğu", tw: "A — 置中圖示 Dock + 選單列", ko: "A — 가운데 아이콘 Dock + 메뉴 막대", id: "A — Dock ikon tengah + menu atas"),
        t!("B — Широкий парящий док, индикаторы в доке", "B — Wide floating dock, indicators in the dock", ja: "B — 幅広フローティング Dock、表示は Dock 内", pt: "B — Dock largo flutuante, indicadores no dock", zh: "B — 宽幅悬浮 Dock，指示器在 Dock 内", cs: "B — Široký plovoucí dock, indikátory v docku", es: "B — Dock ancho flotante, indicadores en el dock", de: "B — Breites schwebendes Dock, Anzeigen im Dock", fr: "B — Dock large flottant, indicateurs dans le dock", tr: "B — Geniş yüzen dock, göstergeler dock'ta", tw: "B — 寬幅懸浮 Dock，指示器在 Dock 內", ko: "B — 넓은 플로팅 Dock, 표시는 Dock 안에", id: "B — Dock lebar melayang, indikator di dock"),
        t!("C — Полоса во всю ширину в стиле Windows", "C — Full-width Windows-style strip", ja: "C — Windows 式の全幅バー", pt: "C — Barra de largura total estilo Windows", zh: "C — Windows 风格全宽任务栏", cs: "C — Pruh přes celou šířku ve stylu Windows", es: "C — Barra completa estilo Windows", de: "C — Leiste in voller Breite im Windows-Stil", fr: "C — Barre pleine largeur style Windows", tr: "C — Windows tarzı tam genişlikte çubuk", tw: "C — Windows 風格全寬工作列", ko: "C — Windows 스타일 전체 너비 바", id: "C — Strip penuh gaya Windows"),
    ]
}

/// Picking a taskbar type writes exactly these two keys: the shape and
/// the menu bar that belongs to type A alone. Theme, pins and style are
/// not the type row's to move.
fn taskbar_type_pairs(i: usize) -> Option<[(&'static str, String); 2]> {
    let t = *TaskbarType::ALL.get(i)?;
    Some([
        ("taskbar-type", t.as_str().to_string()),
        ("macos-menu-bar", if t == TaskbarType::DockMenu { "1".into() } else { "0".into() }),
    ])
}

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
    migrate_dock_preset_marker(cfg);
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
        Row::Cycle(t!("Тип панели задач", "Taskbar type", ja: "タスクバーの種類", pt: "Tipo de barra de tarefas", zh: "任务栏类型", cs: "Typ hlavního panelu", es: "Tipo de barra de tareas", de: "Taskleisten-Typ", fr: "Type de barre des tâches", tr: "Görev çubuğu türü", tw: "工作列類型", ko: "작업 표시줄 종류", id: "Tipe taskbar").into(), value(129), Op::Personal(129)),
        note(t!("Меняется только форма панели и меню сверху; тема и закрепления остаются.", "Only the taskbar shape and menu bar change; theme and pins stay.", ja: "変わるのはタスクバーの形とメニューバーだけです。テーマとピンはそのままです。", pt: "Só mudam o formato da barra e a barra de menus; tema e fixados ficam.", zh: "只改变任务栏形状和菜单栏；主题和固定项保持不变。", cs: "Mění se jen tvar panelu a nabídka nahoře; motiv a připnutí zůstávají.", es: "Solo cambian la forma de la barra y la barra de menús; el tema y los anclados quedan.", de: "Nur Form der Leiste und Menüleiste ändern sich; Design und Anheftungen bleiben.", fr: "Seules la forme de la barre et la barre de menus changent ; thème et épinglés restent.", tr: "Yalnızca çubuğun biçimi ve menü çubuğu değişir; tema ve sabitlenenler kalır.", tw: "只改變工作列形狀和選單列；主題和釘選保持不變。", ko: "작업 표시줄 모양과 메뉴 막대만 바뀌고 테마와 고정은 그대로입니다.", id: "Hanya bentuk taskbar dan menu atas yang berubah; tema dan pin tetap.")),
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
        Row::Cycle(t!("Увеличение дока", "Dock magnification", ja: "Dock の拡大", pt: "Ampliação do dock", zh: "Dock 放大", cs: "Zvětšení docku", es: "Ampliación del dock", de: "Dock-Vergrößerung", fr: "Grossissement du dock", tr: "Dock büyütme", tw: "Dock 放大", ko: "Dock 확대", id: "Pembesaran dock").into(), value(123), Op::Personal(123)),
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
    fn builtin_templates_are_twelve_whole_looks() {
        let all = builtin_templates();
        assert_eq!(all.len(), 12); // seven looks incl. Sakura, Senja Oren + Gerimis Cokelat, three retro; no Focus/Game card
        let mut names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 12);
        // Focus/Game are not themes any more: no card carries their
        // colour themes (the mood/focus modes live on, tested below)
        assert!(all.iter().all(|t| !matches!(t.theme.as_deref(),
            Some("builtin:grafit-biru" | "builtin:cyberpunk-neon"))));
        // Senja Oren + Gerimis Cokelat carry their mascot and its colours
        assert_eq!(all[7].pet, Some(winrust_common::pet::Species::Cat));
        assert_eq!(all[8].pet, Some(winrust_common::pet::Species::Dog));
        assert_eq!(all[7].colors, st::PET_GLASS_THEMES[0].colors());
        assert!(all[..7].iter().all(|t| t.pet.is_none()));
        // macOS is the whole package, not a lone switch
        let mac = &all[1];
        assert_eq!(mac.style, Style::Mac);
        assert_eq!(mac.side, Side::Bottom);
        assert_eq!(mac.island[0], 1);
        for key in ["macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar"] {
            assert!(mac.pairs.iter().any(|(k, v)| k == key && v == "1"), "{key}");
        }
        // every template controls the same keys, with one exception: the
        // cartoon themes never set a material key (not to glass, not to
        // off), so the user's manual material stands before, during and
        // after them; every other key is settled and restored on leave
        let keys: Vec<&str> = all[0].pairs.iter().map(|(k, _)| k.as_str()).collect();
        for (i, tpl) in all.iter().enumerate() {
            let want: Vec<&str> = if (7..9).contains(&i) {
                keys.iter().copied().filter(|k| !MATERIAL_KEYS.contains(k)).collect()
            } else {
                keys.clone()
            };
            assert_eq!(tpl.pairs.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), want, "{}", tpl.name);
        }
        for tpl in &all[7..9] {
            assert!(tpl.pairs.iter().all(|(k, _)| !MATERIAL_KEYS.contains(&k.as_str())), "{}", tpl.name);
        }
        for (tpl, theme) in [(&all[7], &st::CARTOON_THEMES[0]), (&all[8], &st::CARTOON_THEMES[1])] {
            assert_eq!(tpl.style, Style::Dock, "{}", tpl.name);
            assert_eq!(tpl.opacity, theme.opacity, "{}", tpl.name);
            for (k, v) in theme.pairs() {
                assert!(tpl.pairs.iter().any(|(tk, tv)| tk == k && tv == &v), "{} {k}", tpl.name);
            }
        }
    }

    #[test]
    fn template_widget_set_is_one_visible_set() {
        // both switches of every card agree in every template, so applying
        // one enables exactly its set — no card left up on the other switch,
        // none enabled in one file and off in the other
        for tpl in builtin_templates() {
            for (i, name) in DESK_NAMES.iter().enumerate() {
                let key = format!("widget-{name}");
                let pair = tpl.pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
                assert_eq!(pair, Some(if tpl.desk_on[i] { "1" } else { "0" }), "{} {key}", tpl.name);
            }
        }
        // the templates that promise widgets really enable a set
        let all = builtin_templates();
        let enabled = |tpl: &Tpl| tpl.desk_on.iter().filter(|on| **on).count();
        assert_eq!(enabled(&all[1]), 5); // macOS package
        assert_eq!(enabled(&all[3]), 3); // Coffee
        assert_eq!(enabled(&all[4]), 3); // Glass: three quiet widgets, not the macOS five
        assert_eq!(enabled(&all[2]), 3); // Aurora Malam: clock, sun-moon, music
        assert_eq!(enabled(&all[6]), 3); // Sakura: clock, calendar, weather
        // and the quiet ones enable none, on either switch
        for tpl in [&all[0], &all[5]] {
            assert_eq!(enabled(tpl), 0, "{}", tpl.name);
        }
    }

    #[test]
    fn widget_row_state_is_the_visible_state() {
        let mut cfg = PersonalConfig::default();
        let mut states: [DeskState; 20] = std::array::from_fn(desk_default);
        // neither switch: off; the desk flag alone (template/bar settings): on
        assert!(!widget_visible(&cfg, &states, 21));
        states[0].on = true;
        assert!(widget_visible(&cfg, &states, 21));
        // the personal key alone: on
        states[0].on = false;
        cfg.widget_clock = true;
        assert!(widget_visible(&cfg, &states, 21));
        // a non-widget switch still reads its own key only
        assert!(!widget_visible(&cfg, &states, 2));
        cfg.macos_menu_bar = true;
        assert!(widget_visible(&cfg, &states, 2));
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
        assert!(back.desk_on[0]);
        assert!(back.pairs.iter().any(|(k, v)| k == "macos-menu-bar" && v == "1"));
        assert!(back.pairs.iter().any(|(k, v)| k == "widget-vinyl" && v == "1"));
        // an unknown line in a saved file is ignored, never carried into
        // the desktop by applying the template: the key set stays exactly
        // the controlled set (tpl_pairs, which pair_value reads back).
        // scheduled-theme is a controlled key now, so its saved value
        // is carried like any other template value.
        let back = tpl_parse("tpl-name=X\nscheduled-theme=1\nfuture-key=keep\npet-name=Mochi\nmacos-menu-bar=1\n", "x");
        let keys: Vec<&str> = back.pairs.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, tpl_pairs().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>());
        assert!(back.pairs.iter().any(|(k, v)| k == "macos-menu-bar" && v == "1"));
        assert!(back.pairs.iter().any(|(k, v)| k == "scheduled-theme" && v == "1"));
    }

    #[test]
    fn template_pair_values_match_the_plain_desktop() {
        // the base template's pairs are the config defaults, so a desktop
        // that never touched them still counts as exactly Windows — with
        // one deliberate exception: a file from before `taskbar-type`
        // existed reads as type A (the legacy Mac shape), while every
        // plain template settles it to the strip, C
        let cfg = PersonalConfig::default();
        for (k, v) in tpl_pairs() {
            if k == "taskbar-type" {
                assert_eq!(v, "c");
                assert_eq!(pair_value(&cfg, "", &k).as_deref(), Some("a"));
            } else if k == "look" {
                assert_eq!(v, "plain");
                assert_eq!(pair_value(&cfg, "", &k).as_deref(), Some(""));
            } else {
                assert_eq!(pair_value(&cfg, "", &k).as_deref(), Some(v.as_str()), "{k}");
            }
        }
    }

    #[test]
    fn macos_and_glass_differ_in_structure_not_only_colour() {
        let all = builtin_templates();
        let (mac, glass) = (&all[1], &all[4]);
        fn pair<'a>(tpl: &'a Tpl, key: &str) -> Option<&'a str> {
            tpl.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
        }
        // macOS is the dock-plus-menu shape, Glass the plain strip:
        // different style, different taskbar type, Glass not floating
        assert_eq!((mac.style, glass.style), (Style::Mac, Style::Normal));
        assert_eq!(pair(mac, "taskbar-type"), Some("a"));
        assert_eq!(pair(glass, "taskbar-type"), Some("c"));
        assert!(!glass.floating);
        // Glass carries the wide search pill on its strip; the dock
        // shape has no search cell to widen
        assert_eq!(pair(glass, "search-pill"), Some("1"));
        assert_eq!(pair(mac, "search-pill"), Some("0"));
        // macOS is the whole shell package, Glass carries none of it
        for key in ["macos-dock-stacks", "macos-menu-bar", "macos-mission-control", "macos-launchpad",
                    "macos-spotlight", "macos-genie", "macos-rounded-icons", "hot-corners"] {
            assert_eq!(pair(mac, key), Some("1"), "macOS {key}");
        }
        // Stage Manager is opt-in: the macOS template leaves it off
        assert_eq!(pair(mac, "macos-stage-manager"), Some("0"));
        for key in ["macos-dock-stacks", "macos-menu-bar", "macos-mission-control", "macos-launchpad",
                    "macos-spotlight", "macos-stage-manager", "macos-genie", "hot-corners"] {
            assert_eq!(pair(glass, key), Some("0"), "Glass {key}");
        }
        // dock behaviour, indicator, hiding, widgets, material, theme
        assert_eq!(pair(mac, "dock-magnification-mode"), Some("wave"));
        assert_eq!(pair(glass, "dock-magnification-mode"), Some("inplace"));
        assert_ne!(pair(mac, "dock-max-scale"), pair(glass, "dock-max-scale"));
        assert_ne!(pair(mac, "dock-radius"), pair(glass, "dock-radius"));
        assert_eq!((mac.indicator, glass.indicator), (1, 0)); // dot vs pill
        assert_eq!((mac.autohide, glass.autohide), (st::AutoHide::Off, st::AutoHide::Off)); // neither hides its bar
        // Glass keeps its material: acrylic bar states, frosted surface
        for key in ["bar-effect-desktop", "bar-effect-window", "bar-effect-start"] {
            assert_eq!(pair(glass, key), Some("acrylic"), "Glass {key}");
        }
        assert_eq!(pair(glass, "macos-frosted-glass"), Some("1"));
        assert_ne!(mac.desk_on, glass.desk_on);
        assert_eq!(pair(mac, "bar-effect-window"), Some("blur"));
        assert_eq!(pair(glass, "bar-effect-window"), Some("acrylic"));
        assert_ne!(pair(mac, "bar-effect-opacity"), pair(glass, "bar-effect-opacity"));
        assert_eq!(mac.theme, None); // follows the Windows appearance
        assert_eq!(glass.theme.as_deref(), Some("builtin:glass-terang")); // light frosted, always
        assert_ne!(mac.opacity, glass.opacity);
        // and their preview cards read as those two looks
        let cards = template_cards();
        assert!(cards[1].menu_bar && !cards[4].menu_bar);
        assert_ne!(cards[1].pal.bg, cards[4].pal.bg);
    }

    #[test]
    fn tpl_pairs_and_pair_value_are_the_same_key_set() {
        // every controlled key reads back through pair_value at its
        // plain value (asserted above), and the two switches that used
        // to live outside tpl_pairs are inside it now
        let keys: Vec<String> = tpl_pairs().into_iter().map(|(k, _)| k).collect();
        for key in ["scheduled-theme", "accent-from-wallpaper"] {
            assert!(keys.iter().any(|k| k == key), "{key}");
        }
        // no template — built-in, cartoon, retro or mood — sets a
        // personal.txt key outside the controlled set, so applying one
        // can never leave a key the next template does not settle
        let mut templates = builtin_templates();
        templates.extend(MoodProfile::ALL.iter().map(|m| mood_template(*m)));
        for tpl in &templates {
            for (k, _) in &tpl.pairs {
                assert!(keys.iter().any(|key| key == k), "{} sets uncontrolled {k}", tpl.name);
            }
        }
        // and every value a template writes is the value pair_value
        // reads back from a desktop wearing exactly those pairs
        for tpl in &templates {
            let text = tpl.pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n");
            let cfg = PersonalConfig::from_text(&text);
            for (k, v) in &tpl.pairs {
                assert_eq!(pair_value(&cfg, &text, k).as_deref(), Some(v.as_str()), "{} {k}", tpl.name);
            }
        }
        // an uncontrolled key is honestly not pair_value's to read
        let cfg = PersonalConfig::default();
        assert_eq!(pair_value(&cfg, "future-key=1\n", "future-key"), None);
        assert_eq!(pair_value(&cfg, "", "pet-name"), None);
    }

    #[test]
    fn manual_pins_survive_switching_the_whole_gallery() {
        use winrust_common::ownership::{apply_changes, Owner};
        // a manual material and island colour, pinned before any layer:
        // macOS and Glass want acrylic, Aurora wants off, Senja and
        // Gerimis set no material at all — none of them may move the pin
        let mut desktop = current_seed();
        desktop.insert("bar-effect-desktop".into(), "tinted".into());
        desktop.insert("island-color".into(), "5".into());
        let mut ledger = Ownership::new();
        assert!(ledger.mark_user_owned("bar-effect-desktop", Some("tinted")));
        assert!(ledger.mark_user_owned("island-color", Some("5")));
        let all = builtin_templates();
        for tpl in [&all[1], &all[4], &all[2], &all[7], &all[8], &all[0]] {
            let desired = tpl_values(tpl);
            let refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let changes = ledger.apply(THEME_LAYER, &desktop, &refs);
            apply_changes(&mut desktop, &changes);
            assert_eq!(desktop["bar-effect-desktop"], "tinted", "{}", tpl.name);
            assert_eq!(desktop["island-color"], "5", "{}", tpl.name);
            assert_eq!(ledger.owner("bar-effect-desktop"), Owner::User, "{}", tpl.name);
        }
        // layer off: the pins stay, theme-owned keys restore to the seed
        let changes = ledger.remove_layer(THEME_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["bar-effect-desktop"], "tinted");
        assert_eq!(desktop["island-color"], "5");
        assert_eq!(desktop["pet-enabled"], "0");
        assert_eq!(desktop["scheduled-theme"], "0");
    }

    #[test]
    fn template_cards_show_the_look_applying_leaves() {
        let cards = template_cards();
        // Senja/Gerimis cards are their cream, not the Dock midnight
        assert_eq!(cards[7].pal, st::CARTOON_THEMES[0].pal);
        assert_eq!(cards[8].pal, st::CARTOON_THEMES[1].pal);
        assert!(cards[7].pet == Some(winrust_common::pet::Species::Cat));
        assert!(cards[8].pet == Some(winrust_common::pet::Species::Dog));
        // Aurora Malam card is its real token palette, rounded
        assert_eq!(cards[2].pal, st::AURORA_MALAM_TOKENS.pal);
        assert!(!cards[2].square);
        assert_eq!(cards[2].name, "Aurora Malam");
        assert!(!cards[7].square && !cards[8].square);
        // Minimal's card is its token palette too — not the black the
        // transparent bar never left behind (run169)
        assert_eq!(cards[5].pal, st::MINIMAL_TOKENS.pal);
        // the mascots carry their coats, and only the retro cards are retro
        assert_eq!(cards[7].pet_fur, Some(winrust_common::pet::Fur::Ginger));
        assert_eq!(cards[8].pet_fur, Some(winrust_common::pet::Fur::Brown));
        assert!(cards[9].retro && cards[10].retro && cards[11].retro);
        assert!(cards[..9].iter().all(|c| !c.retro));
        // Teal's card is teal, Meadow's is the XP blue with a green Start
        let meadow = winrust_common::widgetfree::retro_of("meadow").unwrap();
        assert_eq!(cards[9].pal.bg, meadow.colors()[0]);
        assert_eq!(cards[9].pal.active, meadow.colors()[3]);
        let teal = winrust_common::widgetfree::retro_of("teal").unwrap();
        assert_eq!(cards[10].pal.bg, teal.colors()[0]);
        assert_ne!(cards[10].pal.bg, cards[9].pal.bg);
    }

    #[test]
    fn readable_templates_carry_their_contrast() {
        // run169 on a brown wallpaper: Kopi cream and Minimal washed
        // out because the material diluted the
        // palette (or there was no palette). The template values now
        // carry the contrast, and the keys stay in the controlled set.
        let all = builtin_templates();
        fn pair<'a>(tpl: &'a Tpl, key: &str) -> Option<&'a str> {
            tpl.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
        }
        // Kopi (3): strong tint/opacity over its theme
        assert_eq!(pair(&all[3], "bar-effect-opacity"), Some("88"), "{}", all[3].name);
        assert_eq!(pair(&all[3], "bar-tint"), Some("80"), "{}", all[3].name);
        // Minimal (5): its own colours, a dot indicator, tinted not transparent
        assert_eq!(all[5].colors, st::MINIMAL_TOKENS.pal.colors());
        assert_eq!(all[5].indicator, 1);
        assert_eq!(pair(&all[5], "bar-effect-desktop"), Some("tinted"));
        assert_eq!(pair(&all[5], "bar-effect-opacity"), Some("82"));
        // Kopi's quiet text is a named token that reads on the cream
        let kopi = winrust_common::theme_file::builtin("kopi-susu").unwrap();
        assert!(kopi.dim.is_some() && kopi.hover.is_some() && kopi.active.is_some());
    }

    #[test]
    fn clicked_template_identity_and_retro_wallpaper_are_ledger_keys() {
        let all = builtin_templates();
        // Meadow: identity is its palette and retro numbers; the manual
        // wallpaper and material are never identity, so their pins win
        let meadow = &all[9];
        let identity = tpl_identity_keys(meadow);
        for key in ["@colors", "@style", "retro", "retro-bar-top", "retro-start-bottom"] {
            assert!(identity.contains(&key), "{key}");
        }
        for key in ["@wallpaper", "bar-effect-desktop", "bar-tint", "island-color"] {
            assert!(!identity.contains(&key), "{key} must stay pinnable");
        }
        // and its wallpaper is a ledger value, like a cartoon theme's,
        // so a pin is respected and leaving restores the old picture
        let values = tpl_values(meadow);
        let wallpaper = values_get(&values, "@wallpaper").expect("retro wallpaper is controlled");
        assert!(wallpaper.ends_with("retro-meadow.bmp"), "{wallpaper}");
        // Gerimis: the mascot is identity, so a stale cat pin cannot
        // keep the dog off the desktop when its card is clicked
        let gerimis = tpl_identity_keys(&all[8]);
        for key in ["pet-enabled", "pet-species", "pet-fur", "pet-dock", "pet-roam", "pet-home"] {
            assert!(gerimis.contains(&key), "{key}");
        }
        assert!(!gerimis.contains(&"@wallpaper"));
        // a plain strip template releases the look scalars and the
        // look family (so no retro/cartoon residue stands), never the
        // dock fields a hand edit may own
        let plain = tpl_identity_keys(&all[0]);
        for key in ["@style", "@theme", "@colors", "look", "dock-preset", "retro", "cursor-pack"] {
            assert!(plain.contains(&key), "{key}");
        }
        for key in ["macos-dock-magnification", "macos-menu-bar", "taskbar-type", "@icon-size"] {
            assert!(!plain.contains(&key), "{key} must stay pinnable");
        }
    }

    #[test]
    fn sakura_kopi_match_their_theme_files() {
        // each carries its theme file's own radius, opacity
        // and icons, and its card previews that theme's palette exactly
        let all = builtin_templates();
        let cards = template_cards();
        for (i, id) in [(3, "kopi-susu"), (6, "sakura")] {
            let theme = winrust_common::theme_file::builtin(id).unwrap();
            assert_eq!(all[i].theme.as_deref(), Some(format!("builtin:{id}").as_str()), "{id}");
            assert_eq!((all[i].radius, all[i].opacity, all[i].icon_variant),
                       (theme.radius, theme.opacity, theme.icon_variant), "{id}");
            let base = st::PALS[st::ALL.iter().position(|s| *s == all[i].style).unwrap()];
            assert_eq!(cards[i].pal, theme.pal(&base), "{id}");
        }
        assert_eq!(all[6].name, "Sakura");
        // Aurora Malam applies exactly the colours its card previews
        assert_eq!(all[2].colors, st::AURORA_MALAM_TOKENS.pal.colors());
        assert_eq!((all[2].radius as i32, all[2].opacity, all[2].icon_variant, all[2].indicator),
                   (st::AURORA_MALAM_TOKENS.radius, st::AURORA_MALAM_TOKENS.opacity,
                    st::AURORA_MALAM_TOKENS.icon_variant, st::AURORA_MALAM_TOKENS.indicator));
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
        // the presets and the type row agree on the shape: only the
        // macOS preset is type A, the floating pill is B, strips are C
        let types: Vec<TaskbarType> = presets.iter().map(|p| p.taskbar_type).collect();
        assert_eq!(types, [TaskbarType::Strip, TaskbarType::DockMenu, TaskbarType::Strip, TaskbarType::WideDock]);
    }

    #[test]
    fn dock_preset_marker_snapshot_and_manual_clear() {
        let presets = dock_presets();
        let macos = &presets[1];
        let fields = macos.fields();
        // the marker names it and the fields match: on
        assert!(dock_preset_active_state(macos, Some("macos"), &fields));
        // one field moved by hand (the marker is cleared with it): off
        let mut moved = fields;
        moved.magnification = false;
        assert!(!dock_preset_active_state(macos, Some(""), &moved));
        assert!(!dock_preset_active_state(macos, Some("macos"), &moved), "diverged fields read off even under the marker");
        // legacy config without a marker, or a hand-built exact dock: on
        assert!(dock_preset_active_state(macos, None, &fields));
        assert!(dock_preset_active_state(macos, Some(""), &fields));
        // a marker naming another preset never lights this row
        assert!(!dock_preset_active_state(macos, Some("classic"), &fields));
        assert!(!dock_preset_active_state(&presets[0], Some("macos"), &fields));
        // snapshot round-trips every preset and the plain fallback
        for p in &presets {
            assert_eq!(DockFields::parse(&p.fields().encode()), Some(p.fields()), "{}", p.name);
        }
        assert_eq!(DockFields::parse(&DockFields::plain().encode()), Some(DockFields::plain()));
        assert_eq!(DockFields::parse("junk"), None);
        assert_eq!(DockFields::parse(""), None);
        // toggle off restores the recorded manual dock, else plain
        let manual = DockFields::plain();
        assert_eq!(dock_preset_off_fields(Some(&manual.encode())), manual);
        assert_eq!(dock_preset_off_fields(None), DockFields::plain());
        assert_eq!(dock_preset_off_fields(Some("")), DockFields::plain());
        assert!(!dock_preset_off_fields(None).magnification);
        assert!(!dock_preset_off_fields(None).menu_bar);
        // preset to preset keeps the original manual snapshot; from a
        // manual or diverged dock the current fields become it
        let classic = presets[0].fields();
        assert_eq!(
            dock_snapshot_for_preset(&classic, Some("classic"), Some(&manual.encode())),
            manual.encode(),
        );
        assert_eq!(
            dock_snapshot_for_preset(&manual, Some(""), Some(&classic.encode())),
            manual.encode(),
        );
        assert_eq!(
            dock_snapshot_for_preset(&moved, Some("macos"), Some(&manual.encode())),
            moved.encode(),
            "a diverged dock is manual state, not the old snapshot",
        );
        // every dock field edit clears the marker; other edits do not
        for key in DOCK_FIELD_KEYS {
            assert!(manual_change_clears_marker([key].into_iter()), "{key}");
        }
        for key in ["island-color", "@colors", "@theme", "widget-clock", "look", "dock-preset"] {
            assert!(!manual_change_clears_marker([key].into_iter()), "{key}");
        }
    }

    #[test]
    fn one_look_per_template_and_no_hybrid_pairs() {
        let all = builtin_templates();
        let expect = [
            "plain", "plain", "plain", "plain", "plain", "plain", "plain",
            "cartoon:senja-oren", "cartoon:gerimis-cokelat",
            "retro:meadow", "retro:teal", "retro:sunset",
        ];
        for (tpl, look) in all.iter().zip(expect) {
            assert_eq!(tpl_pair(tpl, "look"), Some(look), "{}", tpl.name);
            let retro_on = tpl_pair(tpl, "retro").is_some_and(|v| !v.is_empty());
            let pack_on = ["cursor-pack", "wallpaper-pack"].iter()
                .any(|k| tpl_pair(tpl, k).and_then(st::cartoon_theme).is_some());
            assert!(!(retro_on && pack_on), "{} carries retro and cartoon together", tpl.name);
            assert_eq!(retro_on, look.starts_with("retro:"), "{}", tpl.name);
            assert_eq!(pack_on, look.starts_with("cartoon:"), "{}", tpl.name);
            // every gallery click releases the look family, so no pair
            // of templates in sequence can leave a hybrid standing
            let identity = tpl_identity_keys(tpl);
            for key in ["look", "dock-preset", "retro", "retro-bar-top", "cursor-pack", "sound-pack"] {
                assert!(identity.contains(&key), "{} {key}", tpl.name);
            }
        }
        // only the macOS template is exactly a ready-made dock
        for (i, tpl) in all.iter().enumerate() {
            assert_eq!(tpl_pair(tpl, "dock-preset"), Some(if i == 1 { "macos" } else { "" }), "{}", tpl.name);
        }
        // moods are a plain look over whatever theme, no preset dock,
        // and still carry no cartoon pack keys of their own
        for mood in MoodProfile::ALL {
            let tpl = mood_template(mood);
            assert_eq!(tpl_pair(&tpl, "look"), Some("plain"), "{mood:?}");
            assert_eq!(tpl_pair(&tpl, "dock-preset"), Some(""), "{mood:?}");
            assert!(tpl_pair(&tpl, "cursor-pack").is_none(), "{mood:?}");
        }
        // a hand-edited saved template cannot smuggle both sides in
        let hybrid = tpl_parse(
            "tpl-name=Hybrid\nretro=meadow\nretro-bar-top=4A7FD4\ncursor-pack=senja-oren\nwallpaper-pack=senja-oren\nlook=cartoon:senja-oren\ndock-preset=macos\n",
            "hybrid",
        );
        assert_eq!(tpl_pair(&hybrid, "look"), Some("retro:meadow"));
        assert_eq!(tpl_pair(&hybrid, "cursor-pack"), Some(""));
        assert_eq!(tpl_pair(&hybrid, "wallpaper-pack"), Some(""));
        assert_eq!(tpl_pair(&hybrid, "dock-preset"), Some(""), "marker re-derived from fields");
        let paw = tpl_parse(
            "tpl-name=Paw\ncursor-pack=gerimis-cokelat\nretro-bar-top=4A7FD4\nretro-start-bottom=3E8A34\n",
            "paw",
        );
        assert_eq!(tpl_pair(&paw, "look"), Some("cartoon:gerimis-cokelat"));
        assert_eq!(tpl_pair(&paw, "retro-bar-top"), Some(""));
        assert_eq!(tpl_pair(&paw, "retro"), Some(""));
    }

    #[test]
    fn dock_identity_releases_stale_pins_only_for_dock_templates() {
        use winrust_common::ownership::apply_changes;
        let all = builtin_templates();
        // dock-carrying templates own their dock fields; strip
        // templates (Glass, Meadow, Windows) leave hand edits alone
        for i in [1, 2, 7, 8] {
            let identity = tpl_identity_keys(&all[i]);
            for key in DOCK_FIELD_KEYS {
                assert!(identity.contains(&key), "{} {key}", all[i].name);
            }
        }
        for i in [0, 3, 4, 9] {
            let identity = tpl_identity_keys(&all[i]);
            for key in ["macos-dock-magnification", "macos-dock-stacks", "macos-menu-bar", "taskbar-type", "dock-max-scale", "dock-radius"] {
                assert!(!identity.contains(&key), "{} {key}", all[i].name);
            }
        }
        let apply = |ledger: &mut Ownership, desktop: &mut winrust_common::ownership::Values, tpl: &Tpl| {
            let desired = tpl_values(tpl);
            let refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let identity = tpl_identity_keys(tpl);
            let changes = ledger.apply_releasing(THEME_LAYER, desktop, &refs, &identity);
            apply_changes(desktop, &changes);
            // the write-back apply_owned performs: pins stand
            for (k, _) in &desired {
                if let Some(pinned) = ledger.user_owned_value(k) {
                    desktop.insert(k.clone(), pinned.unwrap_or_default().to_string());
                }
            }
        };
        // Senja, then magnification off by hand, then Glass: the hand
        // edit stays; Senja again brings its dock back whole
        let mut desktop = current_seed();
        let mut ledger = Ownership::new();
        apply(&mut ledger, &mut desktop, &all[7]);
        assert_eq!(desktop["look"], "cartoon:senja-oren");
        assert_eq!(desktop["macos-dock-magnification"], "1");
        desktop.insert("macos-dock-magnification".into(), "0".into());
        assert!(ledger.note_manual_edit("macos-dock-magnification", Some("0")));
        apply(&mut ledger, &mut desktop, &all[4]); // Glass
        assert_eq!(desktop["macos-dock-magnification"], "0", "manual magnification survives Glass");
        assert_eq!(desktop["look"], "plain");
        apply(&mut ledger, &mut desktop, &all[7]); // Senja again
        assert_eq!(desktop["macos-dock-magnification"], "1", "dock template wins its dock");
        // Senja to Meadow: no paw pack or cartoon look under the blue bar
        apply(&mut ledger, &mut desktop, &all[9]);
        assert_eq!(desktop["look"], "retro:meadow");
        assert_eq!(desktop["retro"], "meadow");
        assert_eq!(desktop["cursor-pack"], "");
        assert_eq!(desktop["dock-preset"], "");
        // and back: no retro numbers under the cartoon dock
        apply(&mut ledger, &mut desktop, &all[8]);
        assert_eq!(desktop["look"], "cartoon:gerimis-cokelat");
        assert_eq!(desktop["retro"], "");
        assert_eq!(desktop["retro-bar-top"], "");
        // macOS menu bar is the theme's: a non-mac theme drops it,
        // unless the user pinned it by hand after the macOS theme
        let mut desktop = current_seed();
        let mut ledger = Ownership::new();
        apply(&mut ledger, &mut desktop, &all[1]); // macOS
        assert_eq!(desktop["macos-menu-bar"], "1");
        assert_eq!(desktop["dock-preset"], "macos");
        apply(&mut ledger, &mut desktop, &all[4]); // Glass
        assert_eq!(desktop["macos-menu-bar"], "0", "inherited menu bar drops with the non-mac theme");
        assert_eq!(desktop["taskbar-type"], "c");
        assert_eq!(desktop["dock-preset"], "");
        let mut desktop = current_seed();
        let mut ledger = Ownership::new();
        apply(&mut ledger, &mut desktop, &all[1]);
        desktop.insert("macos-menu-bar".into(), "1".into());
        assert!(ledger.note_manual_edit("macos-menu-bar", Some("1")));
        apply(&mut ledger, &mut desktop, &all[4]);
        assert_eq!(desktop["macos-menu-bar"], "1", "manual menu pin after the theme is respected");
        // a stale magnification pin from before the macOS theme does
        // not keep its dock from magnifying
        let mut desktop = current_seed();
        let mut ledger = Ownership::new();
        assert!(ledger.mark_user_owned("macos-dock-magnification", Some("0")));
        desktop.insert("macos-dock-magnification".into(), "0".into());
        apply(&mut ledger, &mut desktop, &all[1]);
        assert_eq!(desktop["macos-dock-magnification"], "1");
        assert_eq!(desktop["macos-dock-stacks"], "1");
    }

    #[test]
    fn taskbar_type_cycle_writes_shape_and_menu_only() {
        // A/B/C map to exactly two keys; the menu bar is A's alone, and
        // no theme/pin/style key rides along
        let expect = [("a", "1"), ("b", "0"), ("c", "0")];
        for (i, (ty, menu)) in expect.iter().enumerate() {
            let pairs = taskbar_type_pairs(i).unwrap();
            assert_eq!(pairs.len(), 2);
            assert_eq!(pairs[0], ("taskbar-type", ty.to_string()));
            assert_eq!(pairs[1], ("macos-menu-bar", menu.to_string()));
        }
        assert!(taskbar_type_pairs(3).is_none());
        assert!(taskbar_type_names().iter().all(|n| !n.is_empty()));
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

    #[test]
    fn every_template_controls_tabs_pet_and_retro_keys() {
        // the same key set for every template (asserted above) must
        // actually cover the families that used to leak between templates
        let keys: Vec<String> = tpl_pairs().into_iter().map(|(k, _)| k).collect();
        for key in [
            "island-tabs", "island-tab-order", "island-prayer-notify", "island-meeting",
            "island-otp", "island-update-check", "pet-enabled", "pet-species", "pet-dock",
            "pet-roam", "pet-home", "pet-weather", "retro", "retro-bar-top", "retro-clock-plate",
        ] {
            assert!(keys.iter().any(|k| k == key), "{key}");
        }
        let all = builtin_templates();
        // quiet extras stay off in every template; tabs follow the island
        for tpl in &all {
            for key in ["island-prayer-notify", "island-meeting", "island-otp", "island-update-check"] {
                assert!(tpl.pairs.iter().any(|(k, v)| k == key && v == "0"), "{} {key}", tpl.name);
            }
            let tabs = tpl.pairs.iter().find(|(k, _)| k == "island-tabs").map(|(_, v)| v.as_str());
            assert_eq!(tabs, Some(if tpl.island[0] != 0 { "1" } else { "0" }), "{}", tpl.name);
            assert_eq!((tpl.free_snap, tpl.free_grid), (false, 25), "{}", tpl.name);
            assert!(!tpl.maker.on, "{}", tpl.name);
        }
        // pet glass keeps the pet present; every other template settles it off
        for tpl in &all[7..9] {
            for (k, v) in [("pet-enabled", "1"), ("pet-dock", "1"), ("pet-roam", "1"), ("pet-home", "1")] {
                assert!(tpl.pairs.iter().any(|(pk, pv)| pk == k && pv == v), "{} {k}", tpl.name);
            }
        }
        assert!(all[7].pairs.iter().any(|(k, v)| k == "pet-species" && v == "cat"));
        assert!(all[8].pairs.iter().any(|(k, v)| k == "pet-species" && v == "dog"));
        for tpl in all[..7].iter().chain(&all[9..]) {
            assert!(tpl.pairs.iter().any(|(k, v)| k == "pet-enabled" && v == "0"), "{}", tpl.name);
        }
        // a saved template round-trips the free-widget and maker switches
        let mut tpl = tpl_base("Mine".into());
        tpl.free_snap = true;
        tpl.free_grid = 50;
        tpl.maker.on = true;
        tpl.maker.fps_cap = 24;
        tpl_set(&mut tpl, "island-tabs", "1");
        tpl_set(&mut tpl, "pet-enabled", "1");
        let back = tpl_parse(&tpl_text(&tpl), "mine");
        assert!(back.free_snap && back.free_grid == 50);
        assert!(back.maker.on && back.maker.fps_cap == 24);
        assert!(back.pairs.iter().any(|(k, v)| k == "island-tabs" && v == "1"));
        assert!(back.pairs.iter().any(|(k, v)| k == "pet-enabled" && v == "1"));
        // the maker write keeps the scene assignment it does not control
        let old = "on=1\nbase=gradient\t1\tC:\\pics\\a.png\nmonitor=DISPLAY1\tscene\t0\t\n";
        let edited = edit_lines(old, &maker_pairs(&winrust_common::live_wallpaper::Maker::default()));
        assert!(edited.contains("on=0\n") && edited.contains("base=gradient\t1\tC:\\pics\\a.png\n"));
        assert!(edited.contains("monitor=DISPLAY1\tscene\t0\t\n"));
    }

    #[test]
    fn hud_and_record_rows_write_the_keys_the_topbar_reads() {
        use winrust_common::hud::{HudMode, parse_hud_mode};
        use winrust_common::record::parse_record_config;
        // every HUD choice is a value the topbar parser reads back as itself
        for (i, v) in HUD_VALUES.iter().enumerate() {
            let want = [HudMode::Auto, HudMode::Island, HudMode::System][i];
            assert_eq!(parse_hud_mode(&format!("island-hud={v}")), want, "{v}");
        }
        // every recorder choice survives the topbar parser's clamps, and
        // each list carries the parser default an untouched desktop shows
        for v in RECORD_FPS {
            assert_eq!(parse_record_config(&format!("island-record-fps={v}")).fps, v);
        }
        for v in RECORD_WIDTHS {
            assert_eq!(parse_record_config(&format!("island-record-width={v}")).max_width, v);
        }
        for v in RECORD_QUALITIES {
            assert_eq!(parse_record_config(&format!("island-record-quality={v}")).quality, v);
        }
        let d = parse_record_config("");
        assert!(RECORD_FPS.contains(&d.fps) && RECORD_WIDTHS.contains(&d.max_width) && RECORD_QUALITIES.contains(&d.quality));
        // templates control all four keys, at the parser defaults, and
        // pair_value reads a hand-edited file the way the topbar does
        let pairs = tpl_pairs();
        for (k, v) in [("island-hud", "auto"), ("island-record-fps", "15"), ("island-record-width", "1280"), ("island-record-quality", "80")] {
            assert!(pairs.iter().any(|(pk, pv)| pk == k && pv == v), "{k}");
        }
        let cfg = PersonalConfig::default();
        let text = "island-hud=SYSTEM\nisland-record-fps=999\nisland-record-width=1920\nisland-record-quality=abc\n";
        assert_eq!(pair_value(&cfg, text, "island-hud").as_deref(), Some("system"));
        assert_eq!(pair_value(&cfg, text, "island-record-fps").as_deref(), Some("30")); // clamped, as the topbar sees it
        assert_eq!(pair_value(&cfg, text, "island-record-width").as_deref(), Some("1920"));
        assert_eq!(pair_value(&cfg, text, "island-record-quality").as_deref(), Some("80")); // bad value: the default
        // the rows' writes keep the rest of personal.txt standing
        let new = edit_lines("future-key=keep\nisland-hud=island\n", &[("island-hud", "auto".into()), ("island-record-fps", "24".into())]);
        assert_eq!(new, "future-key=keep\nisland-hud=auto\nisland-record-fps=24\n");
    }

    #[test]
    fn island_tab_rows_write_the_keys_the_island_reads() {
        use winrust_common::island_tabs::{Tab, parse_tab_config};
        // presets are real orders the parser reads back unchanged
        for preset in TAB_ORDER_PRESETS {
            assert_eq!(tab_order_text(&parse_tab_config(&format!("island-tab-order={preset}")).order), preset);
        }
        // per-tab toggles add at the end, remove in place, never empty
        let order = vec![Tab::Music, Tab::Today];
        assert_eq!(tab_order_toggled(&order, Tab::Prayer), [Tab::Music, Tab::Today, Tab::Prayer]);
        assert_eq!(tab_order_toggled(&order, Tab::Music), [Tab::Today]);
        assert_eq!(tab_order_toggled(&[Tab::Music], Tab::Music), [Tab::Music]);
        // a Settings save keeps these keys and unknown ones alike
        let old = "island-tabs=1\nisland-tab-order=timer,music\npet-name=Mochi\nfuture-key=keep\n";
        let new = edit_lines(old, &[("island-otp", "1".into())]);
        assert!(new.contains("island-tabs=1\nisland-tab-order=timer,music\npet-name=Mochi\nfuture-key=keep\n"));
        assert!(new.ends_with("island-otp=1\n"));
        assert!(parse_tab_config(&new).otp_copy);
    }

    #[test]
    fn free_widget_lines_merge_without_touching_the_rest() {
        // the fixed cards and unknown keys survive; old free lines go
        let old = "desk.clock=1,1,0,0,1000,40,92\nphotos=C:\\pics\nfree-snap=1\nfree-arrange=2\nfree=9\tnote\tanalog\t1,1,0,0,0,0,100,0,92,0\told\nfuture=keep\n";
        let mut layout = FreeLayout::default();
        let clock = layout.add(FreeKind::Clock).unwrap();
        let photo = layout.add(FreeKind::Photo).unwrap();
        layout.widgets.iter_mut().find(|w| w.id == clock).unwrap().clock = FreeClock::Word;
        layout.widgets.iter_mut().find(|w| w.id == photo).unwrap().photo_mins = 15;
        let merged = merge_free_lines(old, &layout);
        assert!(merged.contains("desk.clock=1,1,0,0,1000,40,92\n"));
        assert!(merged.contains("photos=C:\\pics\n"));
        assert!(merged.contains("future=keep\n"));
        assert!(!merged.contains("old"), "the replaced widget is gone: {merged}");
        // the arrange marker is written by the layout itself, once: an old
        // marker line never accumulates beside the new one
        assert_eq!(merged.matches("free-arrange=").count(), merged.matches("free-arrange=2").count(), "{merged}");
        assert!(merged.matches("free-arrange=").count() <= 1, "{merged}");
        // what Settings wrote is exactly what the topbar parses back
        assert_eq!(FreeLayout::parse(&merged), layout);
        // every kind and clock face has a name in the row language
        assert!(FREE_KINDS.iter().all(|k| !free_kind_name(*k).is_empty()));
        assert!(FREE_CLOCKS.iter().all(|c| !free_clock_name(*c).is_empty()));
        assert_eq!(free_widget_label(&layout.widgets[0]), format!("{} #{}", free_kind_name(FreeKind::Clock), clock));
        // photo timer names: off is a word, minutes are counted
        assert!(!free_photo_name(0).contains('0'));
        assert!(free_photo_name(15).contains("15"));
    }

    #[test]
    fn mood_templates_are_whole_surfaces() {
        let pair = |tpl: &Tpl, key: &str| tpl.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        for mood in MoodProfile::ALL {
            let tpl = mood_template(mood);
            let preset = winrust_common::personal::profile_preset(mood);
            // template half: the preset's own theme/style/accent, so the
            // topbar laying the preset over it changes nothing
            assert_eq!(tpl.theme.as_deref(), Some(if preset.dark { "builtin:hutan-lumut" } else { "builtin:mint-segar" }), "{}", tpl.name);
            // a mood never forces glass: solid style/icons and no material
            // key set at all, whatever base look it started from
            assert_eq!(tpl.style, Style::Normal, "{}", tpl.name);
            assert_eq!(tpl.icon_variant, 0, "{}", tpl.name);
            assert!(tpl.pairs.iter().all(|(k, v)| !MATERIAL_KEYS.contains(&k.as_str()) && v != "acrylic"), "{}", tpl.name);
            assert_eq!(tpl.colors[4], preset.accent.to_colorref(), "{}", tpl.name);
            assert_eq!(pair(&tpl, "mood-profile").as_deref(), Some(mood.as_str()));
            assert_eq!(pair(&tpl, "scheduled-theme").as_deref(), Some("0"));
            assert_eq!(pair(&tpl, "accent-from-wallpaper").as_deref(), Some("0"));
            // island, pet, focus and playlist keys are all settled
            for key in ["island-tabs", "island-show-notes", "pet-enabled", "pet-dock", "pet-roam", "pet-home",
                "focus-mode", "game-mode", "pet-focus-enabled", "playlist", "playlist-rotation", "night-warm"] {
                assert!(pair(&tpl, key).is_some(), "{} {key}", tpl.name);
            }
            // the pet's species is the user's own, never a mood key
            assert!(pair(&tpl, "pet-species").is_none(), "{}", tpl.name);
            // widgets: the desk set and the widget-* keys agree, and a
            // mood is never the empty desktop
            let on = tpl.desk_on.iter().filter(|v| **v).count();
            assert!(on >= 2, "{}", tpl.name);
            for (i, name) in DESK_NAMES.iter().enumerate() {
                assert_eq!(pair(&tpl, &format!("widget-{name}")).as_deref(), Some(if tpl.desk_on[i] { "1" } else { "0" }), "{} {name}", tpl.name);
            }
            // the personal playlist keys mirror the live-wallpaper file
            let (rotate, minutes, _, _) = mood_playlist(mood);
            assert_eq!(pair(&tpl, "playlist").as_deref(), Some(if rotate { "1" } else { "0" }));
            assert_eq!(pair(&tpl, "playlist-rotation"), Some(minutes.to_string()));
            assert_eq!(tpl.island[0], 1, "{} island on", tpl.name);
        }
        // the four moods are four different desktops, not one renamed
        let kerja = mood_template(MoodProfile::Kerja);
        let game = mood_template(MoodProfile::Game);
        let santai = mood_template(MoodProfile::Santai);
        let malam = mood_template(MoodProfile::Malam);
        assert_eq!(pair(&kerja, "focus-mode").as_deref(), Some("1"));
        assert_eq!(pair(&kerja, "pet-focus-enabled").as_deref(), Some("1"));
        // Kerja rides the Glass strip: type C, no menu bar forced on
        assert_eq!(pair(&kerja, "taskbar-type").as_deref(), Some("c"));
        assert_eq!(pair(&kerja, "macos-menu-bar").as_deref(), Some("0"));
        assert_eq!(pair(&game, "game-mode").as_deref(), Some("1"));
        assert_eq!(pair(&game, "pet-enabled").as_deref(), Some("0"));
        assert_eq!(pair(&game, "playlist").as_deref(), Some("0"));
        assert_eq!(pair(&santai, "pet-roam").as_deref(), Some("1"));
        assert_eq!(pair(&malam, "night-warm-kelvin").as_deref(), Some("2700"));
        assert_ne!(kerja.desk_on, game.desk_on);
        assert_ne!(santai.desk_on, malam.desk_on);
        // mood row ids are this section's own, clear of the free widgets
        assert!(MOOD_IDS.iter().all(|id| !(210..=216).contains(id)));
        assert_eq!(MOOD_OFF_ID, 234); // clear of the moods and the tile picker
    }

    #[test]
    fn tile_picker_rows_mirror_the_picked_profile() {
        let mut cfg = winrust_common::dock_widgets::DockWidgets::default();
        cfg.profile_sel = 1; // Work: clock, drink, ring, countdown, habit, music
        let rows = tile_picker_rows(&cfg);
        let switches: Vec<(u8, bool)> = rows.iter().filter_map(|r| match r {
            Row::Switch(_, Some(on), Op::Personal(id)) => Some((*id, *on)),
            _ => None,
        }).collect();
        assert_eq!(switches.len(), 10);
        assert_eq!(switches.iter().map(|(id, _)| *id).collect::<Vec<_>>(), (240..=249).collect::<Vec<_>>());
        let on: Vec<bool> = switches.iter().map(|(_, on)| *on).collect();
        // Tile::ALL order: music, drink, ring, weather, clock, volume, counter, countdown, habit, wallpapers
        assert_eq!(on, vec![true, true, true, false, true, false, false, true, true, false]);
        assert!(winrust_common::dock_widgets::Tile::ALL.iter().all(|t| !tile_name(*t).is_empty()));
    }

    #[test]
    fn ledger_wiring_manual_before_during_after_theme_and_profile() {
        use winrust_common::ownership::{apply_changes, Owner};
        // the desktop as a snapshot map, seeded with manual choices made
        // before any theme/profile: a tinted material and a pink island
        let mut desktop: winrust_common::ownership::Values = current_seed();
        desktop.insert("bar-effect-desktop".into(), "tinted".into());
        desktop.insert("island-color".into(), "2".into());
        let mut ledger = Ownership::new();

        // theme on (Senja Oren): no material key is the theme's, so the
        // pre-theme manual tint stands during the theme (the painters
        // draw the solid cartoon surface over it) and after it
        let senja = builtin_templates().into_iter().nth(7).unwrap();
        let desired = tpl_values(&senja);
        for k in MATERIAL_KEYS {
            assert_eq!(values_get(&desired, k), None, "{k}");
        }
        assert_eq!(values_get(&desired, "cursor-pack"), Some("senja-oren"));
        assert_eq!(values_get(&desired, "dock-magnification-mode"), Some("inplace"));
        let refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let changes = ledger.apply(THEME_LAYER, &desktop, &refs);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["bar-effect-desktop"], "tinted", "manual material is not overwritten by the animal theme");

        // profile on over the theme, then a manual edit during it
        let kerja = tpl_values(&mood_template(MoodProfile::Kerja));
        let refs: Vec<(&str, &str)> = kerja.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let changes = ledger.apply(PROFILE_LAYER, &desktop, &refs);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["mood-profile"], "kerja");
        assert_eq!(desktop["bar-effect-desktop"], "tinted", "a mood never forces material; the manual value stays");
        desktop.insert("island-color".into(), "5".into());
        assert!(ledger.note_manual_edit("island-color", Some("5")));

        // profile switch: the manual island colour stays, the rest follows
        let malam = tpl_values(&mood_template(MoodProfile::Malam));
        let refs: Vec<(&str, &str)> = malam.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let changes = ledger.apply(PROFILE_LAYER, &desktop, &refs);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["mood-profile"], "malam");
        assert_eq!(desktop["island-color"], "5");
        assert_eq!(ledger.owner("island-color"), Owner::User);

        // profile off: profile-owned keys restore to the theme/manual
        // state underneath, the manual edit and material stay
        let changes = ledger.remove_layer(PROFILE_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["mood-profile"], "");
        assert_eq!(desktop["island-color"], "5");
        assert_eq!(desktop["bar-effect-desktop"], "tinted", "profile-off restores exactly; manual material untouched");
        assert_eq!(desktop["pet-enabled"], "1", "back to the Senja theme underneath");

        // theme off: back to the manual state from before both layers,
        // except the pinned manual edit, which is the user's to keep
        let changes = ledger.remove_layer(THEME_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["pet-enabled"], "0");
        assert_eq!(desktop["island-color"], "5");
        assert_eq!(desktop["bar-effect-desktop"], "tinted");

        // manual after: a new baseline edit is covered by the next
        // profile and restored exactly when it goes off
        desktop.insert("@opacity".into(), "66".into());
        assert!(!ledger.note_manual_edit("@opacity", Some("66")));
        let refs: Vec<(&str, &str)> = kerja.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let changes = ledger.apply(PROFILE_LAYER, &desktop, &refs);
        apply_changes(&mut desktop, &changes);
        assert_ne!(desktop["@opacity"], "66");
        let changes = ledger.remove_layer(PROFILE_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["@opacity"], "66");
        assert_eq!(desktop["island-color"], "5", "the pin outlives every layer");
    }

    /// A snapshot-shaped seed: every controlled key at its plain value,
    /// without reading the real desktop (tests must not depend on it).
    fn current_seed() -> winrust_common::ownership::Values {
        let mut out: winrust_common::ownership::Values = tpl_pairs().into_iter().collect();
        for (k, v) in tpl_values(&tpl_base("seed".into())) {
            out.entry(k).or_insert(v);
        }
        out
    }

    #[test]
    fn pet_wallpaper_variants_per_species_and_manual_pin_survives_theme() {
        use winrust_common::ownership::{apply_changes, Owner};
        let entries = pet_wallpaper_entries();
        assert_eq!(entries.len(), 8);
        let titles: Vec<&str> = entries.iter().map(|(_, v)| v.title).collect();
        assert_eq!(titles, ["Senja di Bukit", "Sakura Sore", "Pagi Cerah", "Ungu Senja", "Gerimis di Teras", "Sore Cokelat", "Taman Basah", "Senja Kelabu"]);
        assert!(PET_WALLPAPER_IDS.iter().all(|id| !(210..=216).contains(id) && !(230..=234).contains(id) && !(240..=249).contains(id)));
        let all = builtin_templates();
        for (tpl, first) in [(&all[7], "senja-bukit"), (&all[8], "gerimis-teras")] {
            let values = tpl_values(tpl);
            let path = values_get(&values, "@wallpaper").expect("pet theme carries a wallpaper");
            assert!(path.contains(first), "{path}");
            assert_eq!(values_get(&values, "wallpaper-variant"), Some(first));
        }
        assert!(values_get(&tpl_values(&all[0]), "@wallpaper").is_none());
        let mood = tpl_values(&mood_template(MoodProfile::Kerja));
        assert!(values_get(&mood, "@wallpaper").is_none());
        for k in ["cursor-pack", "wallpaper-pack", "wallpaper-variant", "pet-fur", "dock-magnification-mode"] {
            assert!(values_get(&mood, k).is_none(), "mood must not clear {k}");
        }
        let mut desktop = current_seed();
        desktop.insert("@wallpaper".into(), "C:\\mine\\photo.jpg".into());
        let mut ledger = Ownership::new();
        assert!(ledger.mark_user_owned("@wallpaper", Some("C:\\mine\\photo.jpg")));
        for tpl in [&all[7], &all[8], &all[0]] {
            let desired = tpl_values(tpl);
            let refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let changes = ledger.apply(THEME_LAYER, &desktop, &refs);
            apply_changes(&mut desktop, &changes);
            assert_eq!(desktop["@wallpaper"], "C:\\mine\\photo.jpg", "{}", tpl.name);
            assert_eq!(ledger.owner("@wallpaper"), Owner::User);
        }
        let changes = ledger.remove_layer(THEME_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["@wallpaper"], "C:\\mine\\photo.jpg");
        let mut desktop = current_seed();
        desktop.insert("@wallpaper".into(), "C:\\mine\\photo.jpg".into());
        let mut ledger = Ownership::new();
        let desired = tpl_values(&all[7]);
        let refs: Vec<(&str, &str)> = desired.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let changes = ledger.apply(THEME_LAYER, &desktop, &refs);
        apply_changes(&mut desktop, &changes);
        assert!(desktop["@wallpaper"].contains("senja-bukit"), "{}", desktop["@wallpaper"]);
        let changes = ledger.remove_layer(THEME_LAYER, &desktop);
        apply_changes(&mut desktop, &changes);
        assert_eq!(desktop["@wallpaper"], "C:\\mine\\photo.jpg");
    }

    #[test]
    fn widget_preview_samples_cover_every_card_and_kind() {
        // 21 desk cards (twenty plus the pet), none blank
        for name in DESK_NAMES.iter().copied().chain(["pet"]) {
            let (head, sub) = desk_preview_sample(name);
            assert!(!head.is_empty() && !sub.is_empty(), "{name}");
        }
        assert_eq!(desk_preview_sample("calendar"), ("23", "December 2026"));
        assert_eq!(desk_preview_sample("weather").0, "28\u{b0}");
        assert!(desk_preview_sample("network").1.contains("Wi-Fi"));
        // 12 free kinds from the common preview, none blank
        assert_eq!(FREE_KINDS.len(), 12);
        for kind in FREE_KINDS {
            let (head, sub) = winrust_common::widgetfree::preview_sample(kind);
            assert!(!head.is_empty() && !sub.is_empty(), "{kind:?}");
        }
        // the rows themselves: header, note, 21 desk, 12 free
        let rows = widget_preview_rows();
        assert_eq!(rows.len(), 2 + 21 + 12);
        assert!(rows.iter().all(|r| !matches!(r, Row::Info(_, v) if v.trim().is_empty() || v.trim() == "\u{00B7}")));
    }

    #[test]
    fn free_text_rows_sanitize_what_they_store() {
        assert_eq!(clean_pet_name("  Mochi\u{7}  "), "Mochi");
        assert_eq!(clean_pet_name(&"x".repeat(40)).len(), 24);
        assert_eq!(clean_pet_name("   "), "");
        assert_eq!(
            clean_allow_list(" code.exe, WinWord.exe;code.exe, ,notes=bad, a\u{1}b.exe "),
            "code.exe,WinWord.exe,notesbad,ab.exe"
        );
        assert_eq!(clean_allow_list(""), "");
        assert!(clean_allow_list(&"a.exe,".repeat(100)).len() <= 300);
    }

    #[test]
    fn place_picker_buckets_cover_a_whole_country() {
        let cat = winrust_common::cities::catalog();
        // country step: all 246, each with its real city count
        let (countries, _) = tepi_choices(254).unwrap();
        assert_eq!(countries.len(), 246);
        assert!(countries.iter().any(|c| c == "Indonesia (ID) \u{b7} 306"));
        assert!(countries.iter().any(|c| c.starts_with("Japan (JP)")));
        // city step buckets: every Indonesian city files somewhere,
        // Bandung under B, and no bucket is the whole country
        let id = cat.cities_in_country("ID");
        let buckets = place_buckets(&id);
        assert_eq!(buckets.iter().map(|(_, n)| n).sum::<usize>(), 306);
        assert!(buckets.iter().all(|(_, n)| *n < 306));
        assert_eq!(place_initial("Bandung"), 'B');
        assert_eq!(place_initial("São Paulo"), 'S');
        assert_eq!(place_initial(""), '#');
        let b: Vec<_> = id.iter().filter(|c| place_initial(&c.name) == 'B').collect();
        assert!(b.iter().any(|c| c.name == "Bandung"));
        // the largest country still buckets into bounded lists
        let cn = cat.cities_in_country("CN");
        assert_eq!(place_buckets(&cn).iter().map(|(_, n)| n).sum::<usize>(), 930);
    }
}
