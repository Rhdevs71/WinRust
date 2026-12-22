//! Settings navigation model: nine top categories over the nineteen legacy
//! rust-settings pages plus newer sub-pages, two-level navigation state,
//! global label search, a dashboard summary, favorites/recents, row-kind
//! consistency, a pure UserChoice (default apps) write *plan*, and sticky
//! header offsets.
//!
//! Pure logic only: nothing here reads or writes the registry, files, or
//! windows. The rust-settings UI feeds live values in and renders what this
//! module returns; wiring it into that UI is a separate step (this module is
//! used by `plugins/rust-settings`).
//!
//! Texts follow the repo pattern: `t!("русский", "english", ja: .., ..)`
//! (Russian first, English fallback for a language without its arm).
//! Category labels carry all twelve languages; page titles carry Russian and
//! English, so other languages show English until translated, exactly like
//! several existing `t!` call sites. Inside `winrust-common` the macro is
//! the `#[macro_export]` one from `lib.rs`. For a standalone
//! `rustc --test --cfg settings_nav_standalone` run (no crate around this
//! file) the shim below stands in and returns the Russian text, matching
//! what `lang!()` does under `cargo test`.

use crate::t;

// ---------------------------------------------------------------------------
// Categories: the nine parents. Order is the order a sidebar shows them.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Category {
    System,
    Devices,
    Network,
    Personalization,
    Apps,
    AccountsTime,
    PrivacySecurity,
    Updates,
    About,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::System,
        Category::Devices,
        Category::Network,
        Category::Personalization,
        Category::Apps,
        Category::AccountsTime,
        Category::PrivacySecurity,
        Category::Updates,
        Category::About,
    ];

    /// Stable slug for routes, persistence and search keywords. Never shown.
    pub fn slug(self) -> &'static str {
        match self {
            Category::System => "system",
            Category::Devices => "devices",
            Category::Network => "network",
            Category::Personalization => "personalization",
            Category::Apps => "apps",
            Category::AccountsTime => "accounts-time",
            Category::PrivacySecurity => "privacy-security",
            Category::Updates => "updates",
            Category::About => "about",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Category> {
        Category::ALL.iter().copied().find(|c| c.slug() == slug)
    }

    /// Segoe MDL2 glyph for the sidebar tile (the UI may substitute its own).
    pub fn glyph(self) -> &'static str {
        match self {
            Category::System => "\u{E770}",
            Category::Devices => "\u{E772}",
            Category::Network => "\u{E774}",
            Category::Personalization => "\u{E771}",
            Category::Apps => "\u{E71D}",
            Category::AccountsTime => "\u{E77B}",
            Category::PrivacySecurity => "\u{E72E}",
            Category::Updates => "\u{E895}",
            Category::About => "\u{E946}",
        }
    }

    /// Label in all twelve UI languages (ru, en, ja, pt, zh, cs, es, de, fr,
    /// tr, tw, ko), Russian first per the repo `t!` pattern.
    pub fn label(self) -> &'static str {
        match self {
            Category::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
            Category::Devices => t!("Устройства", "Devices", ja: "デバイス", pt: "Dispositivos", zh: "设备", cs: "Zařízení", es: "Dispositivos", de: "Geräte", fr: "Appareils", tr: "Cihazlar", tw: "裝置", ko: "장치"),
            Category::Network => t!("Сеть и интернет", "Network & internet", ja: "ネットワークとインターネット", pt: "Rede e internet", zh: "网络和 Internet", cs: "Síť a internet", es: "Red e internet", de: "Netzwerk und Internet", fr: "Réseau et Internet", tr: "Ağ ve internet", tw: "網路與網際網路", ko: "네트워크 및 인터넷"),
            Category::Personalization => t!("Персонализация", "Personalization", ja: "個人用設定", pt: "Personalização", zh: "个性化", cs: "Přizpůsobení", es: "Personalización", de: "Personalisierung", fr: "Personnalisation", tr: "Kişiselleştirme", tw: "個人化", ko: "개인 설정"),
            Category::Apps => t!("Приложения", "Apps", ja: "アプリ", pt: "Apps", zh: "应用", cs: "Aplikace", es: "Aplicaciones", de: "Apps", fr: "Applications", tr: "Uygulamalar", tw: "應用程式", ko: "앱"),
            Category::AccountsTime => t!("Учётные записи и время", "Accounts & time", ja: "アカウントと時刻", pt: "Contas e hora", zh: "帐户和时间", cs: "Účty a čas", es: "Cuentas y hora", de: "Konten und Zeit", fr: "Comptes et heure", tr: "Hesaplar ve saat", tw: "帳戶與時間", ko: "계정 및 시간"),
            Category::PrivacySecurity => t!("Конфиденциальность и безопасность", "Privacy & security", ja: "プライバシーとセキュリティ", pt: "Privacidade e segurança", zh: "隐私和安全", cs: "Soukromí a zabezpečení", es: "Privacidad y seguridad", de: "Datenschutz und Sicherheit", fr: "Confidentialité et sécurité", tr: "Gizlilik ve güvenlik", tw: "隱私權與安全性", ko: "개인 정보 및 보안"),
            Category::Updates => t!("Обновления", "Updates", ja: "更新", pt: "Atualizações", zh: "更新", cs: "Aktualizace", es: "Actualizaciones", de: "Updates", fr: "Mises à jour", tr: "Güncellemeler", tw: "更新", ko: "업데이트"),
            Category::About => t!("О системе", "About", ja: "バージョン情報", pt: "Sobre", zh: "关于", cs: "O systému", es: "Acerca de", de: "Info", fr: "À propos", tr: "Hakkında", tw: "關於", ko: "정보"),
        }
    }

    /// English name, always English: search index and diagnostics only.
    pub fn label_en(self) -> &'static str {
        match self {
            Category::System => "System",
            Category::Devices => "Devices",
            Category::Network => "Network & internet",
            Category::Personalization => "Personalization",
            Category::Apps => "Apps",
            Category::AccountsTime => "Accounts & time",
            Category::PrivacySecurity => "Privacy & security",
            Category::Updates => "Updates",
            Category::About => "About",
        }
    }

    /// Russian name, always Russian: search index only.
    pub fn label_ru(self) -> &'static str {
        match self {
            Category::System => "Система",
            Category::Devices => "Устройства",
            Category::Network => "Сеть и интернет",
            Category::Personalization => "Персонализация",
            Category::Apps => "Приложения",
            Category::AccountsTime => "Учётные записи и время",
            Category::PrivacySecurity => "Конфиденциальность и безопасность",
            Category::Updates => "Обновления",
            Category::About => "О системе",
        }
    }
}

// ---------------------------------------------------------------------------
// Pages: the nineteen legacy rust-settings pages (legacy_index is their
// position in `pages()` / `PAGE_KEYS` there, 0..=18) plus new sub-pages.
// Every page has exactly one parent category; a sub-page also names the
// page it hangs under. Gaming and Accessibility fold into System and
// Accounts/Time merge, which is how nineteen pages fit nine parents
// without dropping any.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum PageId {
    // Legacy pages, in legacy order.
    Display,
    Sound,
    PowerStorage,
    Network,
    Bluetooth,
    Apps,
    WindowsUpdate,
    Personalization,
    RightClickMenu,
    Security,
    Shortcuts,
    About,
    StartupApps,
    Notifications,
    Accounts,
    TimeLanguage,
    Accessibility,
    Gaming,
    Clipboard,
    Theme,
    Wallpaper,
    Widgets,
    // New sub-pages.
    Multitasking,
    Touchpad,
    Recovery,
    Activation,
    AppPermissions,
    DataUsage,
    LockScreen,
    StartMenu,
    Fonts,
    ColorFilters,
    Captions,
    DefaultApps,
}

pub struct PageInfo {
    pub id: PageId,
    pub category: Category,
    /// Position in the legacy nineteen, `None` for a new sub-page.
    pub legacy_index: Option<usize>,
    /// The page this one hangs under, for a sub-page.
    pub parent: Option<PageId>,
    pub slug: &'static str,
    pub title_en: &'static str,
    pub title_ru: &'static str,
    /// Extra search/route words (English, Russian, Indonesian synonyms and
    /// the legacy `PAGE_KEYS` words). Matched after normalization.
    pub keywords: &'static [&'static str],
    /// The Windows Settings page for the same thing, when one exists: an
    /// external row may open it, and a route may arrive as `ms-settings:..`.
    pub ms_settings: Option<&'static str>,
}

const fn page(
    id: PageId,
    category: Category,
    legacy_index: Option<usize>,
    parent: Option<PageId>,
    slug: &'static str,
    title_en: &'static str,
    title_ru: &'static str,
    keywords: &'static [&'static str],
    ms_settings: Option<&'static str>,
) -> PageInfo {
    PageInfo { id, category, legacy_index, parent, slug, title_en, title_ru, keywords, ms_settings }
}

use Category as C;
use PageId as P;

pub const PAGES: &[PageInfo] = &[
    // --- System -----------------------------------------------------------
    page(P::Display, C::System, Some(0), None, "display", "Display", "Экран",
        &["display", "monitor", "resolution", "brightness", "экран", "монитор", "яркость", "layar", "kecerahan"], Some("ms-settings:display")),
    page(P::Sound, C::System, Some(1), None, "sound", "Sound", "Звук",
        &["sound", "audio", "volume", "speaker", "microphone", "звук", "громкость", "suara", "volume"], Some("ms-settings:sound")),
    page(P::PowerStorage, C::System, Some(2), None, "power-storage", "Power & storage", "Питание и диски",
        &["power", "battery", "storage", "disk", "питание", "батарея", "диски", "baterai", "penyimpanan", "daya"], Some("ms-settings:powersleep")),
    page(P::Notifications, C::System, Some(13), None, "notifications", "Notifications", "Уведомления",
        &["notifications", "notification", "уведомления", "notifikasi"], Some("ms-settings:notifications")),
    page(P::Accessibility, C::System, Some(16), None, "accessibility", "Accessibility", "Специальные возможности",
        &["accessibility", "easeofaccess", "специальные возможности", "aksesibilitas"], Some("ms-settings:easeofaccess")),
    page(P::Gaming, C::System, Some(17), None, "gaming", "Gaming", "Игры",
        &["gaming", "gamemode", "gamebar", "gamedvr", "игры", "game"], Some("ms-settings:gaming")),
    page(P::Clipboard, C::System, Some(18), None, "clipboard", "Clipboard", "Буфер обмена",
        &["clipboard", "буфер обмена", "papan klip", "salin"], Some("ms-settings:clipboard")),
    page(P::Multitasking, C::System, None, Some(P::Display), "multitasking", "Multitasking", "Многозадачность",
        &["multitasking", "snap", "window snapping", "alt tab", "многозадачность", "jendela"], Some("ms-settings:multitasking")),
    page(P::Recovery, C::System, None, Some(P::PowerStorage), "recovery", "Recovery", "Восстановление",
        &["recovery", "reset", "restore", "восстановление", "сброс", "pemulihan", "reset pc"], Some("ms-settings:recovery")),
    page(P::Activation, C::System, None, Some(P::About), "activation", "Activation", "Активация",
        &["activation", "license", "product key", "активация", "ключ", "aktivasi", "lisensi"], Some("ms-settings:activation")),
    page(P::ColorFilters, C::System, None, Some(P::Accessibility), "color-filters", "Color filters", "Цветовые фильтры",
        &["color filters", "colour filters", "colorblind", "цветовые фильтры", "filter warna"], Some("ms-settings:easeofaccess-colorfilter")),
    page(P::Captions, C::System, None, Some(P::Accessibility), "captions", "Captions", "Субтитры",
        &["captions", "subtitles", "субтитры", "takarir", "subtitle"], Some("ms-settings:easeofaccess-closedcaptioning")),
    // --- Devices ----------------------------------------------------------
    page(P::Bluetooth, C::Devices, Some(4), None, "bluetooth", "Bluetooth", "Bluetooth",
        &["bluetooth", "airplane", "блютуз", "perangkat"], Some("ms-settings:bluetooth")),
    page(P::Shortcuts, C::Devices, Some(10), None, "shortcuts", "Shortcuts", "Горячие клавиши",
        &["shortcut", "hotkey", "keyboard", "горячие клавиши", "клавиатура", "pintasan", "keyboard"], Some("ms-settings:typing")),
    page(P::Touchpad, C::Devices, None, Some(P::Bluetooth), "touchpad", "Touchpad", "Сенсорная панель",
        &["touchpad", "trackpad", "mouse", "gestures", "сенсорная панель", "мышь", "tetikus"], Some("ms-settings:devices-touchpad")),
    // --- Network ----------------------------------------------------------
    page(P::Network, C::Network, Some(3), None, "network", "Network", "Сеть",
        &["network", "wifi", "ethernet", "vpn", "proxy", "сеть", "jaringan", "internet"], Some("ms-settings:network")),
    page(P::DataUsage, C::Network, None, Some(P::Network), "data-usage", "Data usage", "Использование данных",
        &["data usage", "traffic", "quota", "использование данных", "трафик", "penggunaan data", "kuota"], Some("ms-settings:datausage")),
    // --- Personalization --------------------------------------------------
    page(P::Theme, C::Personalization, Some(19), None, "theme", "Theme", "Тема",
        &["theme", "color", "colors", "style", "personal", "dark mode", "accent", "тема", "цвет", "стиль", "tema", "warna", "gaya"], Some("ms-settings:personalization-colors")),
    page(P::Wallpaper, C::Personalization, Some(20), None, "wallpaper", "Wallpaper", "Обои",
        &["wallpaper", "background", "live wallpaper", "slideshow", "обои", "фон", "wallpaper", "latar"], Some("ms-settings:personalization-background")),
    page(P::Widgets, C::Personalization, Some(21), None, "widgets", "Widgets", "Виджеты",
        &["widget", "widgets", "dynamic island", "island", "виджеты", "остров", "widget", "pulau"], None),
    // the old Personalization page (slug kept, so favorites/recents survive):
    // what is left on it is the bar itself, so it is named for that now
    page(P::Personalization, C::Personalization, Some(7), None, "personalization", "Taskbar & dock", "Панель задач и док",
        &["taskbar", "dock", "personalization", "панель задач", "док", "taskbar", "dock"], Some("ms-settings:personalization-taskbar")),
    page(P::RightClickMenu, C::Personalization, Some(8), None, "right-click-menu", "Right-click menu", "Меню правой кнопки",
        &["contextmenu", "rightclick", "контекстное меню", "menu klik kanan"], None),
    page(P::LockScreen, C::Personalization, None, Some(P::Theme), "lock-screen", "Lock screen", "Экран блокировки",
        &["lock screen", "lockscreen", "экран блокировки", "layar kunci"], Some("ms-settings:lockscreen")),
    page(P::StartMenu, C::Personalization, None, Some(P::Personalization), "start-menu", "Start", "Пуск",
        &["start", "start menu", "пуск", "menu mulai", "startmenu"], Some("ms-settings:personalization-start")),
    page(P::Fonts, C::Personalization, None, Some(P::Theme), "fonts", "Fonts", "Шрифты",
        &["fonts", "font", "typeface", "шрифты", "huruf"], Some("ms-settings:fonts")),
    // --- Apps -------------------------------------------------------------
    page(P::Apps, C::Apps, Some(5), None, "apps", "Apps", "Приложения",
        &["apps", "installed", "uninstall", "приложения", "aplikasi", "program"], Some("ms-settings:appsfeatures")),
    page(P::StartupApps, C::Apps, Some(12), None, "startup-apps", "Startup apps", "Автозагрузка",
        &["startupapps", "autostart", "автозагрузка", "aplikasi startup"], Some("ms-settings:startupapps")),
    page(P::DefaultApps, C::Apps, None, Some(P::Apps), "default-apps", "Default apps", "Приложения по умолчанию",
        &["default apps", "default browser", "file association", "приложения по умолчанию", "браузер по умолчанию", "aplikasi default", "browser default"], Some("ms-settings:defaultapps")),
    // --- Accounts & time ----------------------------------------------------
    page(P::Accounts, C::AccountsTime, Some(14), None, "accounts", "Accounts", "Учётные записи",
        &["accounts", "signinoptions", "yourinfo", "account", "pin", "учётные записи", "akun"], Some("ms-settings:yourinfo")),
    page(P::TimeLanguage, C::AccountsTime, Some(15), None, "time-language", "Time & language", "Время и язык",
        &["timelanguage", "dateandtime", "regionlanguage", "language", "время и язык", "waktu", "bahasa", "tanggal"], Some("ms-settings:dateandtime")),
    // --- Privacy & security -------------------------------------------------
    page(P::Security, C::PrivacySecurity, Some(9), None, "security", "Security", "Безопасность",
        &["security", "defender", "firewall", "безопасность", "keamanan", "antivirus"], Some("ms-settings:windowsdefender")),
    page(P::AppPermissions, C::PrivacySecurity, None, Some(P::Security), "app-permissions", "App permissions", "Разрешения приложений",
        &["app permissions", "permissions", "camera", "microphone access", "location", "разрешения приложений", "izin aplikasi", "izin per aplikasi", "kamera"], Some("ms-settings:privacy")),
    // --- Updates ------------------------------------------------------------
    page(P::WindowsUpdate, C::Updates, Some(6), None, "windows-update", "Windows Update", "Центр обновления",
        &["update", "windows update", "центр обновления", "pembaruan", "update windows"], Some("ms-settings:windowsupdate")),
    // --- About --------------------------------------------------------------
    page(P::About, C::About, Some(11), None, "about", "About", "О системе",
        &["about", "version", "device specifications", "о системе", "tentang", "versi"], Some("ms-settings:about")),
];

pub fn page_info(id: PageId) -> &'static PageInfo {
    PAGES.iter().find(|p| p.id == id).expect("every PageId is in PAGES")
}

pub fn pages_in(category: Category) -> Vec<&'static PageInfo> {
    PAGES.iter().filter(|p| p.category == category).collect()
}

/// Top-level pages of a category (no parent), in catalog order.
pub fn top_pages_in(category: Category) -> Vec<&'static PageInfo> {
    PAGES.iter().filter(|p| p.category == category && p.parent.is_none()).collect()
}

pub fn sub_pages_of(parent: PageId) -> Vec<&'static PageInfo> {
    PAGES.iter().filter(|p| p.parent == Some(parent)).collect()
}

/// The page at a legacy index (0..=18), for the old `pages()` order and the
/// old numeric page constants in rust-settings.
pub fn legacy_page(index: usize) -> Option<PageId> {
    PAGES.iter().find(|p| p.legacy_index == Some(index)).map(|p| p.id)
}

impl PageId {
    pub fn info(self) -> &'static PageInfo {
        page_info(self)
    }
    pub fn category(self) -> Category {
        self.info().category
    }
    pub fn slug(self) -> &'static str {
        self.info().slug
    }
    /// Localized title (Russian first, English fallback; see module docs).
    pub fn label(self) -> &'static str {
        // t! needs literals, so the two titles are picked per page here
        // rather than read out of the table; a test pins them to the table.
        match self {
            P::Display => t!("Экран", "Display"),
            P::Sound => t!("Звук", "Sound"),
            P::PowerStorage => t!("Питание и диски", "Power & storage"),
            P::Network => t!("Сеть", "Network"),
            P::Bluetooth => "Bluetooth",
            P::Apps => t!("Приложения", "Apps"),
            P::WindowsUpdate => t!("Центр обновления", "Windows Update"),
            P::Personalization => t!("Панель задач и док", "Taskbar & dock"),
            P::Theme => t!("Тема", "Theme"),
            P::Wallpaper => t!("Обои", "Wallpaper"),
            P::Widgets => t!("Виджеты", "Widgets"),
            P::RightClickMenu => t!("Меню правой кнопки", "Right-click menu"),
            P::Security => t!("Безопасность", "Security"),
            P::Shortcuts => t!("Горячие клавиши", "Shortcuts"),
            P::About => t!("О системе", "About"),
            P::StartupApps => t!("Автозагрузка", "Startup apps"),
            P::Notifications => t!("Уведомления", "Notifications"),
            P::Accounts => t!("Учётные записи", "Accounts"),
            P::TimeLanguage => t!("Время и язык", "Time & language"),
            P::Accessibility => t!("Специальные возможности", "Accessibility"),
            P::Gaming => t!("Игры", "Gaming"),
            P::Clipboard => t!("Буфер обмена", "Clipboard"),
            P::Multitasking => t!("Многозадачность", "Multitasking"),
            P::Touchpad => t!("Сенсорная панель", "Touchpad"),
            P::Recovery => t!("Восстановление", "Recovery"),
            P::Activation => t!("Активация", "Activation"),
            P::AppPermissions => t!("Разрешения приложений", "App permissions"),
            P::DataUsage => t!("Использование данных", "Data usage"),
            P::LockScreen => t!("Экран блокировки", "Lock screen"),
            P::StartMenu => t!("Пуск", "Start"),
            P::Fonts => t!("Шрифты", "Fonts"),
            P::ColorFilters => t!("Цветовые фильтры", "Color filters"),
            P::Captions => t!("Субтитры", "Captions"),
            P::DefaultApps => t!("Приложения по умолчанию", "Default apps"),
        }
    }
}

/// Catalog invariants, checked by tests and callable by the UI in debug
/// builds: all nineteen legacy pages exactly once, every category
/// non-empty, slugs unique, a sub-page's parent exists in the same
/// category (Activation hangs under About but lives in System, the one
/// deliberate exception, like Windows itself).
pub fn validate_catalog() -> Result<(), String> {
    let mut legacy: Vec<usize> = PAGES.iter().filter_map(|p| p.legacy_index).collect();
    legacy.sort_unstable();
    if legacy != (0..22).collect::<Vec<_>>() {
        return Err(format!("legacy indices are not exactly 0..22: {legacy:?}"));
    }
    for category in Category::ALL {
        if pages_in(category).is_empty() {
            return Err(format!("category {} has no pages", category.slug()));
        }
    }
    for (i, a) in PAGES.iter().enumerate() {
        for b in &PAGES[i + 1..] {
            if a.slug == b.slug {
                return Err(format!("duplicate slug {}", a.slug));
            }
            if a.id == b.id {
                return Err(format!("duplicate page {:?}", a.id));
            }
        }
        if let Some(parent) = a.parent {
            let parent_info = page_info(parent);
            if parent == a.id {
                return Err(format!("{} is its own parent", a.slug));
            }
            if parent_info.category != a.category && a.id != P::Activation {
                return Err(format!("{} is in {} but its parent {} is in {}", a.slug, a.category.slug(), parent_info.slug, parent_info.category.slug()));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Two-level navigation state: home (dashboard + categories) -> a category's
// page list -> a page. Opening a page directly (search, deep link, a
// dashboard card) fills in its category so Back lands on that category's
// list, never on a blank state.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavLevel {
    Home,
    Category(Category),
    Page(PageId),
}

#[derive(Clone, Debug)]
pub struct NavState {
    level: NavLevel,
    /// Last category visited, kept while on Home so the sidebar can keep
    /// its highlight and a reopened window can restore it.
    last_category: Option<Category>,
}

impl Default for NavState {
    fn default() -> Self {
        NavState { level: NavLevel::Home, last_category: None }
    }
}

impl NavState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn level(&self) -> NavLevel {
        self.level
    }

    pub fn current_page(&self) -> Option<PageId> {
        match self.level {
            NavLevel::Page(id) => Some(id),
            _ => None,
        }
    }

    /// The category in view: the open page's, the open list's, or the last
    /// one visited while on Home.
    pub fn current_category(&self) -> Option<Category> {
        match self.level {
            NavLevel::Page(id) => Some(id.category()),
            NavLevel::Category(c) => Some(c),
            NavLevel::Home => self.last_category,
        }
    }

    pub fn open_home(&mut self) {
        self.level = NavLevel::Home;
    }

    pub fn open_category(&mut self, category: Category) {
        self.last_category = Some(category);
        self.level = NavLevel::Category(category);
    }

    pub fn open_page(&mut self, id: PageId) {
        self.last_category = Some(id.category());
        self.level = NavLevel::Page(id);
    }

    /// One step back: page -> its category list -> home. False on Home
    /// (the caller may close the window, like Esc on the home grid today).
    pub fn back(&mut self) -> bool {
        match self.level {
            NavLevel::Page(id) => {
                self.open_category(id.category());
                true
            }
            NavLevel::Category(_) => {
                self.level = NavLevel::Home;
                true
            }
            NavLevel::Home => false,
        }
    }

    pub fn can_back(&self) -> bool {
        self.level != NavLevel::Home
    }

    /// Breadcrumb trail, outermost first. Labels are localized at render
    /// time from the level, so this returns the levels themselves.
    pub fn breadcrumb(&self) -> Vec<NavLevel> {
        match self.level {
            NavLevel::Home => vec![NavLevel::Home],
            NavLevel::Category(c) => vec![NavLevel::Home, NavLevel::Category(c)],
            NavLevel::Page(id) => {
                let mut trail = vec![NavLevel::Home, NavLevel::Category(id.category())];
                if let Some(parent) = id.info().parent {
                    trail.push(NavLevel::Page(parent));
                }
                trail.push(NavLevel::Page(id));
                trail
            }
        }
    }

    /// The route string for the current level, for persistence/deep links:
    /// `home`, a category slug, or a page slug.
    pub fn route(&self) -> &'static str {
        match self.level {
            NavLevel::Home => "home",
            NavLevel::Category(c) => c.slug(),
            NavLevel::Page(id) => id.slug(),
        }
    }

    /// Restore from a route string; unknown input leaves the state alone
    /// and returns false instead of guessing a page.
    pub fn open_route(&mut self, route: &str) -> bool {
        if normalize(route) == "home" || route.trim().is_empty() {
            self.open_home();
            return true;
        }
        if let Some(id) = resolve_route(route) {
            self.open_page(id);
            return true;
        }
        if let Some(category) = Category::from_slug(&normalize(route).replace(' ', "-")) {
            self.open_category(category);
            return true;
        }
        false
    }
}

/// Resolve a route/deep link to a page: a slug (`data-usage`), a legacy
/// keyword (`wifi`, `startupapps`), an `ms-settings:` address
/// (`ms-settings:defaultapps`), or a bare title. Case, `-`, `_` and spaces
/// do not matter. Unknown input is `None`, never a guessed page.
pub fn resolve_route(route: &str) -> Option<PageId> {
    let wanted = normalize(route);
    if wanted.is_empty() {
        return None;
    }
    let compact = wanted.replace(' ', "");
    for info in PAGES {
        if normalize(info.slug) == wanted || normalize(info.title_en) == wanted || normalize(info.title_ru) == wanted {
            return Some(info.id);
        }
        if let Some(ms) = info.ms_settings {
            if normalize(ms) == wanted || normalize(ms.trim_start_matches("ms-settings:")) == wanted {
                return Some(info.id);
            }
        }
        for keyword in info.keywords {
            if normalize(keyword) == wanted || normalize(keyword).replace(' ', "") == compact {
                return Some(info.id);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Global search over setting labels.
// ---------------------------------------------------------------------------

/// Lowercase, fold Latin diacritics and Russian ё, and collapse every run
/// of non-alphanumerics to one space. `Wi-Fi`, `wifi`'s cousin `wi fi`,
/// `Écran` and `экран` all compare the way a person typing expects.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true; // also trims the front
    for ch in text.chars() {
        for lower in ch.to_lowercase() {
            let folded: &str = match lower {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => "a",
                'ç' | 'ć' | 'č' => "c",
                'è' | 'é' | 'ê' | 'ë' | 'ē' => "e",
                'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
                'ñ' | 'ń' => "n",
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => "o",
                'ù' | 'ú' | 'û' | 'ü' | 'ū' => "u",
                'ý' | 'ÿ' => "y",
                'ß' => "ss",
                'æ' => "ae",
                'œ' => "oe",
                'ё' => "е",
                'ş' | 'š' => "s",
                'ğ' => "g",
                'ı' => "i",
                'ž' | 'ź' | 'ż' => "z",
                'ł' => "l",
                'ř' => "r",
                'ď' => "d",
                'ť' => "t",
                'ň' => "n",
                other => {
                    if other.is_alphanumeric() {
                        out.push(other);
                        last_space = false;
                    } else if !last_space {
                        out.push(' ');
                        last_space = true;
                    }
                    continue;
                }
            };
            out.push_str(folded);
            last_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// One searchable label: a page title, a category name, or a single setting
/// row's label fed in by the UI (`index_labels`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelEntry {
    pub page: PageId,
    /// The text as shown to the user (the hit displays this).
    pub label: String,
    /// Extra match words that are not displayed.
    pub keywords: Vec<String>,
}

impl LabelEntry {
    pub fn new(page: PageId, label: impl Into<String>) -> Self {
        LabelEntry { page, label: label.into(), keywords: Vec::new() }
    }
    pub fn with_keywords(mut self, keywords: &[&str]) -> Self {
        self.keywords = keywords.iter().map(|k| k.to_string()).collect();
        self
    }
}

/// Built-in index: every page title (English and Russian), its keywords,
/// its category names, and the curated row labels below. The UI can extend
/// it with the real row labels of the pages it builds via `search_in`.
pub fn search_index() -> Vec<LabelEntry> {
    let mut index = Vec::new();
    for info in PAGES {
        let mut keywords: Vec<String> = info.keywords.iter().map(|k| k.to_string()).collect();
        keywords.push(info.category.label_en().to_string());
        keywords.push(info.category.label_ru().to_string());
        index.push(LabelEntry { page: info.id, label: info.title_en.to_string(), keywords: keywords.clone() });
        if info.title_ru != info.title_en {
            index.push(LabelEntry { page: info.id, label: info.title_ru.to_string(), keywords });
        }
    }
    for (page, en, ru, keywords) in SETTING_LABELS {
        index.push(LabelEntry::new(*page, *en).with_keywords(keywords));
        if ru != en {
            index.push(LabelEntry::new(*page, *ru).with_keywords(keywords));
        }
    }
    index
}

/// Curated setting-row labels so search finds the setting, not just its
/// page, before the UI feeds its real rows in: (page, English, Russian,
/// extra keywords).
pub const SETTING_LABELS: &[(PageId, &str, &str, &[&str])] = &[
    (P::Display, "Night light", "Ночной свет", &["night light", "blue light", "ночной свет", "cahaya malam"]),
    (P::Display, "Refresh rate", "Частота обновления", &["hz", "refresh rate", "частота", "hz layar"]),
    (P::Sound, "Volume", "Громкость", &["volume", "громкость", "suara"]),
    (P::PowerStorage, "Battery saver", "Экономия заряда", &["battery saver", "экономия заряда", "hemat baterai"]),
    (P::PowerStorage, "Storage sense", "Контроль памяти", &["storage sense", "cleanup", "очистка диска", "bersih bersih"]),
    (P::Network, "Wi-Fi", "Wi-Fi", &["wifi", "wi fi", "wireless", "вай фай"]),
    (P::Network, "Proxy", "Прокси", &["proxy", "прокси"]),
    (P::Network, "Mobile hotspot", "Мобильный хотспот", &["hotspot", "tethering", "хотспот"]),
    (P::Bluetooth, "Airplane mode", "Режим в самолёте", &["airplane", "flight mode", "режим полёта", "mode pesawat"]),
    (P::Apps, "Uninstall", "Удалить приложение", &["uninstall", "remove app", "удалить", "hapus aplikasi"]),
    (P::DefaultApps, "Default browser", "Браузер по умолчанию", &["default browser", "браузер по умолчанию", "browser default"]),
    (P::WindowsUpdate, "Check for updates", "Проверить обновления", &["check for updates", "проверить обновления", "cek pembaruan"]),
    (P::Theme, "Dark theme", "Тёмная тема", &["dark mode", "dark theme", "тёмная тема", "mode gelap", "tema gelap"]),
    (P::Theme, "Accent color", "Цвет акцента", &["accent", "цвет акцента", "warna aksen"]),
    (P::Wallpaper, "Live wallpaper", "Живые обои", &["live wallpaper", "video wallpaper", "живые обои", "wallpaper hidup"]),
    (P::Widgets, "Dynamic Island", "Dynamic Island", &["dynamic island", "island", "остров", "pulau dinamis"]),
    (P::Security, "Windows Defender", "Защитник Windows", &["defender", "antivirus", "защитник"]),
    (P::Security, "Firewall", "Брандмауэр", &["firewall", "брандмауэр"]),
    (P::AppPermissions, "Camera access", "Доступ к камере", &["camera", "камера", "izin kamera"]),
    (P::AppPermissions, "Microphone access", "Доступ к микрофону", &["microphone", "микрофон", "izin mikrofon"]),
    (P::AppPermissions, "Location access", "Доступ к геолокации", &["location", "геолокация", "izin lokasi"]),
    (P::Accounts, "Sign-in options", "Параметры входа", &["pin", "hello", "sign in", "параметры входа", "masuk"]),
    (P::TimeLanguage, "Time zone", "Часовой пояс", &["time zone", "timezone", "часовой пояс", "zona waktu"]),
    (P::Accessibility, "Text size", "Размер текста", &["text size", "размер текста", "ukuran teks"]),
    (P::Gaming, "Game Mode", "Игровой режим", &["game mode", "игровой режим", "mode game"]),
    (P::Clipboard, "Clipboard history", "Журнал буфера обмена", &["clipboard history", "журнал буфера", "riwayat papan klip"]),
    (P::Multitasking, "Snap windows", "Привязка окон", &["snap", "привязка окон", "jendela"]),
    (P::Touchpad, "Touchpad gestures", "Жесты сенсорной панели", &["gestures", "жесты", "gestur"]),
    (P::Recovery, "Reset this PC", "Сброс компьютера", &["reset", "сброс", "reset pc"]),
    (P::Activation, "Product key", "Ключ продукта", &["product key", "ключ продукта", "kunci produk"]),
    (P::DataUsage, "Data limit", "Лимит данных", &["data limit", "лимит", "batas data", "kuota"]),
    (P::LockScreen, "Lock screen picture", "Изображение экрана блокировки", &["lock screen picture", "gambar layar kunci"]),
    (P::Fonts, "Install font", "Установить шрифт", &["install font", "установить шрифт", "pasang font"]),
    (P::ColorFilters, "Colorblind filter", "Фильтр для дальтоников", &["colorblind", "дальтоник", "buta warna"]),
    (P::Captions, "Live captions", "Живые субтитры", &["live captions", "живые субтитры", "takarir langsung"]),
    (P::Notifications, "Do not disturb", "Не беспокоить", &["do not disturb", "focus", "не беспокоить", "jangan ganggu"]),
    (P::StartupApps, "Startup impact", "Влияние на запуск", &["startup impact", "влияние на запуск"]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MatchKind {
    ExactLabel,
    LabelPrefix,
    WordPrefix,
    LabelSubstring,
    KeywordExact,
    KeywordPrefix,
    KeywordSubstring,
    AllTokens,
}

impl MatchKind {
    fn score(self) -> u32 {
        match self {
            MatchKind::ExactLabel => 1000,
            MatchKind::LabelPrefix => 800,
            MatchKind::WordPrefix => 650,
            MatchKind::LabelSubstring => 500,
            MatchKind::KeywordExact => 450,
            MatchKind::KeywordPrefix => 350,
            MatchKind::KeywordSubstring => 250,
            MatchKind::AllTokens => 150,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub page: PageId,
    pub label: String,
    pub score: u32,
    pub kind: MatchKind,
}

fn match_kind(label: &str, keywords: &[String], query: &str) -> Option<MatchKind> {
    let label = normalize(label);
    if label == query {
        return Some(MatchKind::ExactLabel);
    }
    if label.starts_with(query) {
        return Some(MatchKind::LabelPrefix);
    }
    if label.split(' ').any(|word| word.starts_with(query)) {
        return Some(MatchKind::WordPrefix);
    }
    if label.contains(query) {
        return Some(MatchKind::LabelSubstring);
    }
    let mut best: Option<MatchKind> = None;
    for keyword in keywords {
        let keyword = normalize(keyword);
        let kind = if keyword == query {
            Some(MatchKind::KeywordExact)
        } else if keyword.starts_with(query) {
            Some(MatchKind::KeywordPrefix)
        } else if keyword.contains(query) {
            Some(MatchKind::KeywordSubstring)
        } else {
            None
        };
        if let Some(kind) = kind {
            if best.is_none_or(|b| kind.score() > b.score()) {
                best = Some(kind);
            }
        }
    }
    if best.is_some() {
        return best;
    }
    // Multi-word query: every token must appear in label + keywords.
    let haystack = format!("{} {}", label, keywords.iter().map(|k| normalize(k)).collect::<Vec<_>>().join(" "));
    let tokens: Vec<&str> = query.split(' ').filter(|t| !t.is_empty()).collect();
    if tokens.len() > 1 && tokens.iter().all(|t| haystack.contains(t)) {
        return Some(MatchKind::AllTokens);
    }
    None
}

/// Search an index. Ranking: exact label, then label prefix, word prefix,
/// label substring, then keyword matches, then all-tokens; ties break to
/// the shorter label, then catalog order, so results are stable. An empty
/// query finds nothing (the home screen shows favorites/recents instead).
pub fn search_in(index: &[LabelEntry], query: &str, limit: usize) -> Vec<SearchHit> {
    let query = normalize(query);
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut hits: Vec<SearchHit> = index
        .iter()
        .filter_map(|entry| {
            match_kind(&entry.label, &entry.keywords, &query).map(|kind| SearchHit {
                page: entry.page,
                label: entry.label.clone(),
                score: kind.score(),
                kind,
            })
        })
        .collect();
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.label.chars().count().cmp(&b.label.chars().count()))
            .then_with(|| a.page.info().slug.cmp(b.page.info().slug))
            .then_with(|| a.label.cmp(&b.label))
    });
    hits.truncate(limit);
    hits
}

/// Search the built-in index, best hit per page (what a navigation search
/// box shows: one row per destination).
pub fn search(query: &str, limit: usize) -> Vec<SearchHit> {
    if limit == 0 {
        return Vec::new();
    }
    let index = search_index();
    let mut seen: Vec<PageId> = Vec::new();
    let mut out = Vec::new();
    for hit in search_in(&index, query, usize::MAX) {
        if !seen.contains(&hit.page) {
            seen.push(hit.page);
            out.push(hit);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Dashboard summary: live values in (read by the UI), cards with a severity
// and a target page out. A missing reading is Unknown, never a guessed Ok.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Ok,
    Info,
    Warning,
    Critical,
    Unknown,
}

impl Severity {
    /// Attention rank; Unknown ranks below Ok so one unread sensor does not
    /// paint the whole dashboard, but an all-Unknown dashboard stays
    /// Unknown (see `Dashboard::overall`).
    pub fn rank(self) -> u8 {
        match self {
            Severity::Unknown => 0,
            Severity::Ok => 1,
            Severity::Info => 2,
            Severity::Warning => 3,
            Severity::Critical => 4,
        }
    }
    pub fn worst(a: Severity, b: Severity) -> Severity {
        if b.rank() > a.rank() { b } else { a }
    }
    pub fn needs_attention(self) -> bool {
        matches!(self, Severity::Warning | Severity::Critical)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardKind {
    Battery,
    Wifi,
    Update,
    Defender,
    Theme,
    Storage,
}

impl CardKind {
    pub fn label(self) -> &'static str {
        match self {
            CardKind::Battery => t!("Батарея", "Battery"),
            CardKind::Wifi => "Wi-Fi",
            CardKind::Update => t!("Обновления", "Updates"),
            CardKind::Defender => "Defender",
            CardKind::Theme => t!("Тема", "Theme"),
            CardKind::Storage => t!("Хранилище", "Storage"),
        }
    }
    pub fn target(self) -> PageId {
        match self {
            CardKind::Battery => P::PowerStorage,
            CardKind::Wifi => P::Network,
            CardKind::Update => P::WindowsUpdate,
            CardKind::Defender => P::Security,
            CardKind::Theme => P::Theme,
            CardKind::Storage => P::PowerStorage,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BatteryStatus {
    pub present: bool,
    pub percent: Option<u8>,
    pub charging: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WifiStatus {
    pub radio_on: bool,
    pub connected: bool,
    pub ssid: Option<String>,
    pub signal_percent: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateStatus {
    pub pending: u32,
    pub restart_required: bool,
    pub days_since_check: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DefenderStatus {
    pub enabled: bool,
    pub realtime_on: bool,
    pub threats_found: u32,
    pub definitions_age_days: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct ThemeStatus {
    pub dark: bool,
    pub accent: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StorageStatus {
    pub free_bytes: u64,
    pub total_bytes: u64,
}

impl StorageStatus {
    pub fn free_percent(&self) -> Option<u8> {
        if self.total_bytes == 0 {
            None
        } else {
            Some(((self.free_bytes.min(self.total_bytes) as u128 * 100) / self.total_bytes as u128) as u8)
        }
    }
}

/// Every field optional: the UI passes what it could actually read.
#[derive(Clone, Debug, Default)]
pub struct DashboardInput {
    pub battery: Option<BatteryStatus>,
    pub wifi: Option<WifiStatus>,
    pub update: Option<UpdateStatus>,
    pub defender: Option<DefenderStatus>,
    pub theme: Option<ThemeStatus>,
    pub storage: Option<StorageStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardCard {
    pub kind: CardKind,
    pub severity: Severity,
    /// Short value text ("82%", "HomeNet", "3 pending"); the UI may
    /// re-localize from `kind` + severity, the numbers stay as read.
    pub value: String,
    pub detail: String,
    pub target: PageId,
}

#[derive(Clone, Debug)]
pub struct Dashboard {
    pub cards: Vec<DashboardCard>,
}

impl Dashboard {
    pub fn overall(&self) -> Severity {
        let mut worst = Severity::Unknown;
        for card in &self.cards {
            worst = Severity::worst(worst, card.severity);
        }
        worst
    }
    pub fn attention_count(&self) -> usize {
        self.cards.iter().filter(|c| c.severity.needs_attention()).count()
    }
    pub fn card(&self, kind: CardKind) -> Option<&DashboardCard> {
        self.cards.iter().find(|c| c.kind == kind)
    }
}

fn card(kind: CardKind, severity: Severity, value: String, detail: String) -> DashboardCard {
    DashboardCard { kind, severity, value, detail, target: kind.target() }
}

pub fn dashboard(input: &DashboardInput) -> Dashboard {
    let mut cards = Vec::with_capacity(6);

    cards.push(match &input.battery {
        None => card(CardKind::Battery, Severity::Unknown, "?".into(), "not read".into()),
        Some(b) if !b.present => card(CardKind::Battery, Severity::Info, "AC".into(), "no battery".into()),
        Some(b) => match b.percent {
            None => card(CardKind::Battery, Severity::Unknown, "?".into(), "level unknown".into()),
            Some(raw) => {
                let percent = raw.min(100);
                let severity = if b.charging || percent > 20 {
                    Severity::Ok
                } else if percent > 10 {
                    Severity::Warning
                } else {
                    Severity::Critical
                };
                card(
                    CardKind::Battery,
                    severity,
                    format!("{percent}%"),
                    if b.charging { "charging".into() } else { "on battery".into() },
                )
            }
        },
    });

    cards.push(match &input.wifi {
        None => card(CardKind::Wifi, Severity::Unknown, "?".into(), "not read".into()),
        Some(w) if !w.radio_on => card(CardKind::Wifi, Severity::Warning, "Off".into(), "radio is off".into()),
        Some(w) if !w.connected => card(CardKind::Wifi, Severity::Warning, "Not connected".into(), "no network".into()),
        Some(w) => {
            let signal = w.signal_percent.map(|s| s.min(100));
            let severity = match signal {
                Some(s) if s < 25 => Severity::Warning,
                _ => Severity::Ok,
            };
            card(
                CardKind::Wifi,
                severity,
                w.ssid.clone().unwrap_or_else(|| "Connected".into()),
                signal.map_or_else(|| "connected".into(), |s| format!("signal {s}%")),
            )
        }
    });

    cards.push(match &input.update {
        None => card(CardKind::Update, Severity::Unknown, "?".into(), "not read".into()),
        Some(u) if u.restart_required => {
            card(CardKind::Update, Severity::Warning, "Restart needed".into(), format!("{} pending", u.pending))
        }
        Some(u) if u.pending > 0 => {
            card(CardKind::Update, Severity::Info, format!("{} pending", u.pending), "ready to install".into())
        }
        Some(u) => match u.days_since_check {
            Some(days) if days > 30 => {
                card(CardKind::Update, Severity::Warning, "Up to date".into(), format!("last checked {days} days ago"))
            }
            _ => card(CardKind::Update, Severity::Ok, "Up to date".into(), "no pending updates".into()),
        },
    });

    cards.push(match &input.defender {
        None => card(CardKind::Defender, Severity::Unknown, "?".into(), "not read".into()),
        Some(d) if !d.enabled || !d.realtime_on => {
            card(CardKind::Defender, Severity::Critical, "Off".into(), "real-time protection is off".into())
        }
        Some(d) if d.threats_found > 0 => {
            card(CardKind::Defender, Severity::Critical, format!("{} threats", d.threats_found), "action needed".into())
        }
        Some(d) => match d.definitions_age_days {
            Some(days) if days > 7 => {
                card(CardKind::Defender, Severity::Warning, "On".into(), format!("definitions {days} days old"))
            }
            _ => card(CardKind::Defender, Severity::Ok, "On".into(), "protected".into()),
        },
    });

    cards.push(match &input.theme {
        None => card(CardKind::Theme, Severity::Unknown, "?".into(), "not read".into()),
        Some(t) => card(
            CardKind::Theme,
            Severity::Ok,
            if t.dark { "Dark".into() } else { "Light".into() },
            t.accent.clone().unwrap_or_else(|| "default accent".into()),
        ),
    });

    cards.push(match &input.storage {
        None => card(CardKind::Storage, Severity::Unknown, "?".into(), "not read".into()),
        Some(s) => match s.free_percent() {
            None => card(CardKind::Storage, Severity::Unknown, "?".into(), "size unknown".into()),
            Some(free) => {
                let severity = if free < 5 {
                    Severity::Critical
                } else if free < 10 {
                    Severity::Warning
                } else {
                    Severity::Ok
                };
                card(
                    CardKind::Storage,
                    severity,
                    format!("{free}% free"),
                    format!("{} of {} free", gib(s.free_bytes.min(s.total_bytes)), gib(s.total_bytes)),
                )
            }
        },
    });

    Dashboard { cards }
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

// ---------------------------------------------------------------------------
// Favorites and recently opened pages (LRU). Persistence is a plain string
// the UI stores wherever it already stores settings; this module does no IO.
// ---------------------------------------------------------------------------

pub const DEFAULT_RECENT_CAP: usize = 8;

#[derive(Clone, Debug)]
pub struct PageHistory {
    favorites: Vec<PageId>,
    recent: Vec<PageId>,
    recent_cap: usize,
}

impl Default for PageHistory {
    fn default() -> Self {
        PageHistory { favorites: Vec::new(), recent: Vec::new(), recent_cap: DEFAULT_RECENT_CAP }
    }
}

impl PageHistory {
    pub fn new(recent_cap: usize) -> Self {
        PageHistory { recent_cap, ..Self::default() }
    }

    pub fn favorites(&self) -> &[PageId] {
        &self.favorites
    }

    /// Most recently opened first.
    pub fn recent(&self) -> &[PageId] {
        &self.recent
    }

    pub fn is_favorite(&self, id: PageId) -> bool {
        self.favorites.contains(&id)
    }

    /// Toggle; returns the new state. Favorites keep insertion order.
    pub fn toggle_favorite(&mut self, id: PageId) -> bool {
        if let Some(pos) = self.favorites.iter().position(|f| *f == id) {
            self.favorites.remove(pos);
            false
        } else {
            self.favorites.push(id);
            true
        }
    }

    /// Record an opening: move-to-front, de-duplicated, capped. A cap of
    /// zero keeps nothing (recents disabled).
    pub fn record_open(&mut self, id: PageId) {
        self.recent.retain(|r| *r != id);
        self.recent.insert(0, id);
        self.recent.truncate(self.recent_cap);
    }

    pub fn clear_recent(&mut self) {
        self.recent.clear();
    }

    /// Home-screen order: favorites first (their order), then recents that
    /// are not already favorites.
    pub fn home_shortcuts(&self) -> Vec<PageId> {
        let mut out = self.favorites.clone();
        for id in &self.recent {
            if !out.contains(id) {
                out.push(*id);
            }
        }
        out
    }

    /// `fav=display,apps;recent=network,display`
    pub fn serialize(&self) -> String {
        let join = |ids: &[PageId]| ids.iter().map(|id| id.slug()).collect::<Vec<_>>().join(",");
        format!("fav={};recent={}", join(&self.favorites), join(&self.recent))
    }

    /// Tolerant inverse of `serialize`: unknown slugs and junk sections are
    /// skipped, duplicates collapse, the recent cap still applies.
    pub fn parse(text: &str, recent_cap: usize) -> Self {
        let mut history = PageHistory::new(recent_cap);
        for section in text.split(';') {
            let mut parts = section.splitn(2, '=');
            let name = parts.next().unwrap_or("").trim();
            let values = parts.next().unwrap_or("");
            let ids: Vec<PageId> = values
                .split(',')
                .filter_map(|slug| resolve_route(slug.trim()))
                .collect();
            match name {
                "fav" => {
                    for id in ids {
                        if !history.favorites.contains(&id) {
                            history.favorites.push(id);
                        }
                    }
                }
                "recent" => {
                    for id in ids {
                        if !history.recent.contains(&id) {
                            history.recent.push(id);
                        }
                    }
                    history.recent.truncate(recent_cap);
                }
                _ => {}
            }
        }
        history
    }
}

// ---------------------------------------------------------------------------
// Row consistency: one classification for every row kind the settings UI
// draws, so affordances (switch, chevron, exit icon) cannot drift per page.
// ---------------------------------------------------------------------------

/// Segoe MDL2 "open in new window" glyph for rows that leave this app.
pub const EXIT_ICON: &str = "\u{E8A7}";
/// Text fallback where the icon font is unavailable.
pub const EXIT_ICON_FALLBACK: &str = "↗";
/// Chevron for rows that navigate inside this app.
pub const CHEVRON_ICON: &str = "\u{E76C}";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowKind {
    Toggle,
    Cycle,
    Slider,
    Info,
    External,
    Navigation,
    Action,
    Header,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RowAffordance {
    pub clickable: bool,
    pub shows_switch: bool,
    pub shows_slider: bool,
    pub shows_chevron: bool,
    pub shows_exit_icon: bool,
    /// Value text sits on the right edge (dim), label on the left.
    pub value_on_right: bool,
}

pub fn affordance(kind: RowKind) -> RowAffordance {
    let base = RowAffordance {
        clickable: false,
        shows_switch: false,
        shows_slider: false,
        shows_chevron: false,
        shows_exit_icon: false,
        value_on_right: true,
    };
    match kind {
        RowKind::Toggle => RowAffordance { clickable: true, shows_switch: true, ..base },
        RowKind::Cycle => RowAffordance { clickable: true, shows_chevron: true, ..base },
        RowKind::Slider => RowAffordance { clickable: true, shows_slider: true, ..base },
        RowKind::Info => base,
        RowKind::External => RowAffordance { clickable: true, shows_exit_icon: true, ..base },
        RowKind::Navigation => RowAffordance { clickable: true, shows_chevron: true, ..base },
        RowKind::Action => RowAffordance { clickable: true, ..base },
        RowKind::Header => RowAffordance { value_on_right: false, ..base },
    }
}

/// Map a legacy rust-settings `Row` variant name to the shared kind, for
/// auditing existing pages without touching their code. `Item` rows that
/// open Windows Settings are External; the caller says so via `external`.
pub fn classify_legacy_row(variant: &str, external: bool) -> Option<RowKind> {
    match variant {
        "Toggle" | "Switch" | "Menu" | "Optional" | "Startup" => Some(RowKind::Toggle),
        "Cycle" => Some(RowKind::Cycle),
        "Slider" => Some(RowKind::Slider),
        "Info" => Some(RowKind::Info),
        "Header" => Some(RowKind::Header),
        "Item" | "Wifi" | "Adapter" => Some(if external { RowKind::External } else { RowKind::Action }),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSpec {
    pub kind: RowKind,
    pub label: String,
    pub value: Option<String>,
    pub enabled: bool,
    /// Where an External row goes (`ms-settings:..`, a URI, an exe name).
    pub external_target: Option<String>,
    pub destructive: bool,
}

impl RowSpec {
    pub fn new(kind: RowKind, label: impl Into<String>) -> Self {
        RowSpec { kind, label: label.into(), value: None, enabled: true, external_target: None, destructive: false }
    }
    pub fn toggle(label: impl Into<String>, on: bool) -> Self {
        let mut row = Self::new(RowKind::Toggle, label);
        row.value = Some(if on { "On".into() } else { "Off".into() });
        row
    }
    pub fn cycle(label: impl Into<String>, value: impl Into<String>) -> Self {
        let mut row = Self::new(RowKind::Cycle, label);
        row.value = Some(value.into());
        row
    }
    pub fn slider(label: impl Into<String>, percent: u8) -> Self {
        let mut row = Self::new(RowKind::Slider, label);
        row.value = Some(format!("{}%", percent.min(100)));
        row
    }
    pub fn info(label: impl Into<String>, value: impl Into<String>) -> Self {
        let mut row = Self::new(RowKind::Info, label);
        row.value = Some(value.into());
        row
    }
    pub fn external(label: impl Into<String>, target: impl Into<String>) -> Self {
        let mut row = Self::new(RowKind::External, label);
        row.external_target = Some(target.into());
        row
    }
    pub fn affordance(&self) -> RowAffordance {
        affordance(self.kind)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowIssue {
    EmptyLabel,
    /// An external row must say where it goes and show the exit icon.
    ExternalWithoutTarget,
    /// A non-external row carrying a target would leave silently.
    TargetOnInternalRow,
    /// Toggle/cycle/slider/info rows read as broken without a value.
    MissingValue,
    DuplicateLabel(String),
}

/// Audit one page's rows for the consistency rules above.
pub fn audit_rows(rows: &[RowSpec]) -> Vec<(usize, RowIssue)> {
    let mut issues = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let label = normalize(&row.label);
        if label.is_empty() {
            issues.push((index, RowIssue::EmptyLabel));
        } else if seen.contains(&label) && row.kind != RowKind::Header {
            issues.push((index, RowIssue::DuplicateLabel(row.label.clone())));
        } else {
            seen.push(label);
        }
        match row.kind {
            RowKind::External => {
                if row.external_target.as_deref().is_none_or(|t| t.trim().is_empty()) {
                    issues.push((index, RowIssue::ExternalWithoutTarget));
                }
            }
            _ => {
                if row.external_target.is_some() {
                    issues.push((index, RowIssue::TargetOnInternalRow));
                }
            }
        }
        if matches!(row.kind, RowKind::Toggle | RowKind::Cycle | RowKind::Slider | RowKind::Info)
            && row.value.as_deref().is_none_or(|v| v.trim().is_empty())
        {
            issues.push((index, RowIssue::MissingValue));
        }
    }
    issues
}

/// Shared row metrics at 96 dpi; `scaled` is the one place DPI math lives
/// so pages cannot drift (legacy rust-settings: ROW_H 52, rows top 84).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowMetrics {
    pub row_height: i32,
    pub header_height: i32,
    pub side_padding: i32,
    pub value_gap: i32,
}

pub const ROW_METRICS: RowMetrics = RowMetrics { row_height: 52, header_height: 36, side_padding: 20, value_gap: 16 };

impl RowMetrics {
    pub fn scaled(self, dpi: i32) -> RowMetrics {
        let dpi = dpi.clamp(48, 480);
        let scale = |v: i32| (v * dpi + 48) / 96;
        RowMetrics {
            row_height: scale(self.row_height),
            header_height: scale(self.header_height),
            side_padding: scale(self.side_padding),
            value_gap: scale(self.value_gap),
        }
    }
}

// ---------------------------------------------------------------------------
// Default apps (UserChoice), as pure logic.
//
// Windows stores the chosen default in
//   HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\<ext>\UserChoice
//   HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\<scheme>\UserChoice
// as `ProgId` + `Hash`. The hash is computed by Windows from the user SID,
// the association and the ProgId with an undocumented algorithm; a UserChoice
// whose hash does not validate is ignored/reset by Windows. This module
// therefore never fabricates a hash: a write plan without a caller-supplied,
// plausibly-shaped hash is marked not applicable, with the honest reason,
// and the UI must fall back to opening Windows Settings (what rust-settings
// does today) or to a hash obtained from a real Windows computation.
// Nothing here writes the registry; a plan is data for a caller to execute
// through the existing backup-then-write path.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AssocKind {
    FileExtension,
    Protocol,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultAppError {
    EmptyProgId,
    InvalidProgId(String),
    InvalidExtension(String),
    InvalidScheme(String),
    UnknownCandidate(String),
}

impl std::fmt::Display for DefaultAppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DefaultAppError::EmptyProgId => write!(f, "ProgId is empty"),
            DefaultAppError::InvalidProgId(p) => write!(f, "invalid ProgId: {p:?}"),
            DefaultAppError::InvalidExtension(e) => write!(f, "invalid file extension: {e:?}"),
            DefaultAppError::InvalidScheme(s) => write!(f, "invalid protocol scheme: {s:?}"),
            DefaultAppError::UnknownCandidate(p) => write!(f, "ProgId is not among the candidates: {p:?}"),
        }
    }
}

impl std::error::Error for DefaultAppError {}

/// A validated ProgId (`MSEdgeHTM`, `Applications\notepad.exe`,
/// `AppX...` store ids). Permissive about shape, strict about anything
/// that could break out of a registry value or a command line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProgId(String);

impl ProgId {
    pub fn parse(raw: &str) -> Result<ProgId, DefaultAppError> {
        let prog = raw.trim();
        if prog.is_empty() {
            return Err(DefaultAppError::EmptyProgId);
        }
        let bad = prog.chars().any(|c| {
            !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '\\' | '{' | '}' | '!'))
        });
        if bad || prog.starts_with('.') || prog.starts_with('\\') || prog.ends_with('\\') || prog.contains("..") || prog.contains("\\\\") {
            return Err(DefaultAppError::InvalidProgId(raw.to_string()));
        }
        Ok(ProgId(prog.to_string()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProgId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Normalize an association key: extensions become `.pdf` (leading dot,
/// lowercase), schemes become `https` (lowercase, no `://`).
pub fn normalize_assoc_key(kind: AssocKind, raw: &str) -> Result<String, DefaultAppError> {
    let key = raw.trim().to_ascii_lowercase();
    match kind {
        AssocKind::FileExtension => {
            let ext = key.trim_start_matches('.');
            if ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(DefaultAppError::InvalidExtension(raw.to_string()));
            }
            Ok(format!(".{ext}"))
        }
        AssocKind::Protocol => {
            let scheme = key.trim_end_matches("://").trim_end_matches(':');
            let mut chars = scheme.chars();
            let ok = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if !ok {
                return Err(DefaultAppError::InvalidScheme(raw.to_string()));
            }
            Ok(scheme.to_string())
        }
    }
}

/// The UserChoice registry key for an association (HKCU-relative, the shape
/// `common::reg` and the settings backup journal already use).
pub fn user_choice_key(kind: AssocKind, normalized_key: &str) -> String {
    match kind {
        AssocKind::FileExtension => format!(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{normalized_key}\UserChoice"
        ),
        AssocKind::Protocol => format!(
            r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{normalized_key}\UserChoice"
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HashState {
    /// Present and plausibly shaped. Not proof Windows will accept it:
    /// only Windows can validate its own hash.
    Present,
    Missing,
    /// An obvious stand-in ("placeholder", "TODO", all zeros, ...). Writing
    /// it would be silently reset by Windows, so plans refuse it.
    Placeholder,
    Malformed,
}

/// Classify a UserChoice hash without pretending to verify it.
pub fn hash_state(hash: Option<&str>) -> HashState {
    let hash = match hash {
        None => return HashState::Missing,
        Some(h) => h.trim(),
    };
    if hash.is_empty() {
        return HashState::Missing;
    }
    let lower = hash.to_ascii_lowercase();
    if lower.contains("placeholder") || lower.contains("todo") || lower.contains("changeme") || lower == "hash" {
        return HashState::Placeholder;
    }
    if hash.chars().all(|c| c == hash.chars().next().unwrap()) {
        return HashState::Placeholder; // "00000000", "xxxxxxxx", ...
    }
    // Real hashes are base64-shaped (with `=` padding) and never tiny.
    let shaped = hash.len() >= 8
        && hash.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    if shaped {
        HashState::Present
    } else {
        HashState::Malformed
    }
}

/// A UserChoice as read from the registry by the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserChoice {
    pub kind: AssocKind,
    /// Normalized key: `.pdf` or `https`.
    pub key: String,
    pub prog_id: ProgId,
    pub hash: Option<String>,
}

impl UserChoice {
    pub fn parse(kind: AssocKind, key: &str, prog_id: &str, hash: Option<&str>) -> Result<UserChoice, DefaultAppError> {
        Ok(UserChoice {
            kind,
            key: normalize_assoc_key(kind, key)?,
            prog_id: ProgId::parse(prog_id)?,
            hash: hash.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()),
        })
    }
    pub fn registry_key(&self) -> String {
        user_choice_key(self.kind, &self.key)
    }
    pub fn hash_state(&self) -> HashState {
        hash_state(self.hash.as_deref())
    }
    /// True only when Windows plausibly honors this choice as-is.
    pub fn looks_honored(&self) -> bool {
        self.hash_state() == HashState::Present
    }
}

/// An app that could become the default for an association.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultAppCandidate {
    pub prog_id: ProgId,
    pub display_name: String,
    pub is_current: bool,
}

/// Mark the current default among candidates read from the registry
/// (OpenWithProgids / RegisteredApplications); unknown current = none.
pub fn mark_current(candidates: &mut [DefaultAppCandidate], current: Option<&UserChoice>) {
    for candidate in candidates.iter_mut() {
        candidate.is_current = current.is_some_and(|c| c.prog_id == candidate.prog_id);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryStep {
    /// Record the old value first (None = the value did not exist), the
    /// same backup rule the settings journal already follows.
    Backup { key: String, name: &'static str, old_value: Option<String> },
    SetValue { key: String, name: &'static str, value: String },
    DeleteValue { key: String, name: &'static str },
}

/// A registry write plan as data. `can_apply` is false when Windows would
/// reject the result (no valid-shaped hash): the steps are still shown so
/// the UI can explain, but a caller must not execute them as a default-app
/// change; open Windows Settings instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryWritePlan {
    pub steps: Vec<RegistryStep>,
    pub can_apply: bool,
    pub warnings: Vec<String>,
}

/// Plan setting `desired` as the default for an association, given the
/// current UserChoice (if any) and a hash the caller obtained from a real
/// Windows computation (never invented here).
pub fn plan_set_default(
    kind: AssocKind,
    key: &str,
    current: Option<&UserChoice>,
    desired: &ProgId,
    supplied_hash: Option<&str>,
) -> Result<RegistryWritePlan, DefaultAppError> {
    let normalized = normalize_assoc_key(kind, key)?;
    let registry_key = user_choice_key(kind, &normalized);
    let mut warnings = Vec::new();
    if let Some(current) = current {
        if current.kind != kind || current.key != normalized {
            warnings.push("current UserChoice is for a different association; its values are not backed up here".into());
        }
    }
    let same_assoc = current.filter(|c| c.kind == kind && c.key == normalized);
    let mut steps = vec![
        RegistryStep::Backup {
            key: registry_key.clone(),
            name: "ProgId",
            old_value: same_assoc.map(|c| c.prog_id.as_str().to_string()),
        },
        RegistryStep::Backup {
            key: registry_key.clone(),
            name: "Hash",
            old_value: same_assoc.and_then(|c| c.hash.clone()),
        },
        RegistryStep::SetValue { key: registry_key.clone(), name: "ProgId", value: desired.as_str().to_string() },
    ];
    let state = hash_state(supplied_hash);
    let can_apply = match state {
        HashState::Present => {
            steps.push(RegistryStep::SetValue {
                key: registry_key,
                name: "Hash",
                value: supplied_hash.unwrap().trim().to_string(),
            });
            true
        }
        HashState::Missing => {
            warnings.push(
                "no UserChoice hash supplied: Windows ignores a ProgId without a valid hash, so this plan must not be applied; open Windows Settings or supply a hash computed by Windows".into(),
            );
            false
        }
        HashState::Placeholder => {
            warnings.push("supplied hash is a placeholder; Windows would reset this UserChoice".into());
            false
        }
        HashState::Malformed => {
            warnings.push("supplied hash is not base64-shaped; Windows would reset this UserChoice".into());
            false
        }
    };
    Ok(RegistryWritePlan { steps, can_apply, warnings })
}

/// Plan choosing among known candidates; refuses a ProgId that is not one
/// of them (a typo must not become a broken default).
pub fn plan_choose_default(
    kind: AssocKind,
    key: &str,
    current: Option<&UserChoice>,
    candidates: &[DefaultAppCandidate],
    desired: &ProgId,
    supplied_hash: Option<&str>,
) -> Result<RegistryWritePlan, DefaultAppError> {
    if !candidates.iter().any(|c| &c.prog_id == desired) {
        return Err(DefaultAppError::UnknownCandidate(desired.as_str().to_string()));
    }
    plan_set_default(kind, key, current, desired, supplied_hash)
}

/// Plan restoring the backed-up values from a plan's Backup steps (undo):
/// old values are set back, values that did not exist are deleted.
pub fn plan_restore(plan: &RegistryWritePlan) -> RegistryWritePlan {
    let mut steps = Vec::new();
    for step in &plan.steps {
        if let RegistryStep::Backup { key, name, old_value } = step {
            steps.push(match old_value {
                Some(value) => RegistryStep::SetValue { key: key.clone(), name, value: value.clone() },
                None => RegistryStep::DeleteValue { key: key.clone(), name },
            });
        }
    }
    RegistryWritePlan { steps, can_apply: true, warnings: Vec::new() }
}

// ---------------------------------------------------------------------------
// Sticky section headers: offset math for a scrolling page whose section
// header sticks under the page title and is pushed away by the next section.
// All values are logical pixels in content coordinates.
// ---------------------------------------------------------------------------

/// Y where a section header should be drawn: its natural place until the
/// scroll passes it, then pinned at `scroll + top_inset`, then pushed up
/// so it never overlaps the end of its own section.
pub fn sticky_header_y(scroll_y: i32, section_top: i32, section_height: i32, header_height: i32, top_inset: i32) -> i32 {
    let header_height = header_height.max(0);
    let pinned = scroll_y.saturating_add(top_inset.max(0));
    let last = section_top.saturating_add(section_height.max(header_height)).saturating_sub(header_height);
    pinned.max(section_top).min(last.max(section_top))
}

/// True while the header is pinned (scrolling content slides under it).
pub fn header_is_stuck(scroll_y: i32, section_top: i32, top_inset: i32) -> bool {
    scroll_y.saturating_add(top_inset.max(0)) > section_top
}

/// How much top padding content needs so the first row is not hidden under
/// a stuck header.
pub fn sticky_content_inset(header_height: i32, top_inset: i32) -> i32 {
    header_height.max(0).saturating_add(top_inset.max(0))
}

/// Index of the section in view: the last whose top is at or above the
/// stuck header's bottom edge. Sections are `(top, height)` in order.
pub fn active_section(sections: &[(i32, i32)], scroll_y: i32, header_height: i32, top_inset: i32) -> Option<usize> {
    let edge = scroll_y.saturating_add(sticky_content_inset(header_height, top_inset));
    let mut active = None;
    for (index, (top, _height)) in sections.iter().enumerate() {
        if *top <= edge {
            active = Some(index);
        } else {
            break;
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_valid_and_covers_every_page() {
        validate_catalog().unwrap();
        assert_eq!(Category::ALL.len(), 9);
        assert_eq!(PAGES.iter().filter(|p| p.legacy_index.is_some()).count(), 22);
        for index in 0..22 {
            assert!(legacy_page(index).is_some(), "legacy {index}");
        }
        assert_eq!(legacy_page(0), Some(P::Display));
        assert_eq!(legacy_page(18), Some(P::Clipboard));
        assert_eq!(legacy_page(19), Some(P::Theme));
        assert_eq!(legacy_page(20), Some(P::Wallpaper));
        assert_eq!(legacy_page(21), Some(P::Widgets));
        assert_eq!(legacy_page(22), None);
        // The named new sub-pages all exist.
        for id in [
            P::Multitasking, P::Touchpad, P::Recovery, P::Activation, P::AppPermissions,
            P::DataUsage, P::LockScreen, P::StartMenu, P::Fonts, P::ColorFilters, P::Captions,
        ] {
            assert_eq!(id.info().legacy_index, None, "{id:?}");
            assert!(id.info().parent.is_some(), "{id:?} hangs under a page");
        }
    }

    #[test]
    fn every_legacy_page_has_one_parent_category() {
        let expected = [
            (P::Display, C::System), (P::Sound, C::System), (P::PowerStorage, C::System),
            (P::Network, C::Network), (P::Bluetooth, C::Devices), (P::Apps, C::Apps),
            (P::WindowsUpdate, C::Updates), (P::Personalization, C::Personalization),
            (P::RightClickMenu, C::Personalization), (P::Security, C::PrivacySecurity),
            (P::Shortcuts, C::Devices), (P::About, C::About), (P::StartupApps, C::Apps),
            (P::Notifications, C::System), (P::Accounts, C::AccountsTime),
            (P::TimeLanguage, C::AccountsTime), (P::Accessibility, C::System),
            (P::Gaming, C::System), (P::Clipboard, C::System), (P::Theme, C::Personalization),
            (P::Wallpaper, C::Personalization), (P::Widgets, C::Personalization),
        ];
        for (id, category) in expected {
            assert_eq!(id.category(), category, "{id:?}");
        }
        assert_eq!(P::DataUsage.category(), C::Network);
        assert_eq!(P::AppPermissions.category(), C::PrivacySecurity);
        assert_eq!(P::Touchpad.category(), C::Devices);
        assert_eq!(P::Fonts.category(), C::Personalization);
        for category in Category::ALL {
            assert!(!pages_in(category).is_empty(), "{}", category.slug());
            assert!(!top_pages_in(category).is_empty(), "{}", category.slug());
        }
    }

    #[test]
    fn labels_are_russian_in_tests_and_match_the_table() {
        // lang!() is Russian under cargo test; the standalone shim returns
        // the Russian arm too, so both runs agree here.
        for category in Category::ALL {
            assert_eq!(category.label(), category.label_ru(), "{}", category.slug());
            assert!(!category.label_en().is_empty());
        }
        for info in PAGES {
            assert_eq!(info.id.label(), info.title_ru, "{}", info.slug);
        }
    }

    #[test]
    fn two_level_navigation_and_back() {
        let mut nav = NavState::new();
        assert_eq!(nav.level(), NavLevel::Home);
        assert!(!nav.back());
        nav.open_category(C::Network);
        assert_eq!(nav.level(), NavLevel::Category(C::Network));
        nav.open_page(P::DataUsage);
        assert_eq!(nav.current_page(), Some(P::DataUsage));
        assert_eq!(nav.current_category(), Some(C::Network));
        assert_eq!(
            nav.breadcrumb(),
            vec![NavLevel::Home, NavLevel::Category(C::Network), NavLevel::Page(P::Network), NavLevel::Page(P::DataUsage)]
        );
        assert!(nav.back());
        assert_eq!(nav.level(), NavLevel::Category(C::Network));
        assert!(nav.back());
        assert_eq!(nav.level(), NavLevel::Home);
        assert_eq!(nav.current_category(), Some(C::Network)); // highlight kept
        assert!(!nav.back());
    }

    #[test]
    fn direct_page_open_and_routes() {
        let mut nav = NavState::new();
        assert!(nav.open_route("ms-settings:defaultapps"));
        assert_eq!(nav.current_page(), Some(P::DefaultApps));
        assert!(nav.back());
        assert_eq!(nav.level(), NavLevel::Category(C::Apps));
        assert!(nav.open_route("privacy-security"));
        assert_eq!(nav.level(), NavLevel::Category(C::PrivacySecurity));
        assert_eq!(nav.route(), "privacy-security");
        assert!(!nav.open_route("no-such-thing"));
        assert_eq!(nav.level(), NavLevel::Category(C::PrivacySecurity)); // unchanged
        assert_eq!(resolve_route("wifi"), Some(P::Network));
        assert_eq!(resolve_route("Wi-Fi"), Some(P::Network));
        assert_eq!(resolve_route("startupapps"), Some(P::StartupApps));
        assert_eq!(resolve_route("data usage"), Some(P::DataUsage));
        assert_eq!(resolve_route("Экран"), Some(P::Display));
        assert_eq!(resolve_route(""), None);
        assert_eq!(resolve_route("zzz"), None);
    }

    #[test]
    fn normalization_folds_case_diacritics_and_yo() {
        assert_eq!(normalize("  Wi-Fi  "), "wi fi");
        assert_eq!(normalize("Écran"), "ecran");
        assert_eq!(normalize("Тёмная тема"), "темная тема");
        assert_eq!(normalize("Ağ ve internet"), "ag ve internet");
        assert_eq!(normalize("Straße"), "strasse");
        assert_eq!(normalize("!!!"), "");
    }

    #[test]
    fn search_ranks_prefix_over_substring_over_keyword() {
        let index = vec![
            LabelEntry::new(P::Apps, "My display tools"),
            LabelEntry::new(P::Display, "Display"),
            LabelEntry::new(P::Sound, "Display audio").with_keywords(&["display"]),
            LabelEntry::new(P::Network, "Network").with_keywords(&["display sharing"]),
        ];
        let hits = search_in(&index, "display", 10);
        assert_eq!(hits[0].page, P::Display);
        assert_eq!(hits[0].kind, MatchKind::ExactLabel);
        assert_eq!(hits[1].page, P::Sound);
        assert_eq!(hits[1].kind, MatchKind::LabelPrefix);
        assert_eq!(hits[2].page, P::Apps); // word prefix beats keyword
        assert_eq!(hits[3].page, P::Network);
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
    }

    #[test]
    fn global_search_finds_pages_and_settings() {
        assert_eq!(search("wifi", 5)[0].page, P::Network);
        assert_eq!(search("default browser", 5)[0].page, P::DefaultApps);
        assert_eq!(search("izin kamera", 5)[0].page, P::AppPermissions);
        assert_eq!(search("тёмная тема", 5)[0].page, P::Theme);
        assert_eq!(search("widget", 5)[0].page, P::Widgets);
        assert_eq!(search("wallpaper", 5)[0].page, P::Wallpaper);
        assert_eq!(search("touchpad", 5)[0].page, P::Touchpad);
        assert!(search("", 5).is_empty());
        assert!(search("zzzqqq", 5).is_empty());
        assert!(search("display", 0).is_empty());
        // One hit per page in the navigation search.
        let hits = search("a", 50);
        let mut pages: Vec<PageId> = hits.iter().map(|h| h.page).collect();
        pages.sort_by_key(|p| p.slug());
        pages.dedup();
        assert_eq!(pages.len(), hits.len());
    }

    #[test]
    fn dashboard_severities() {
        let healthy = DashboardInput {
            battery: Some(BatteryStatus { present: true, percent: Some(82), charging: false }),
            wifi: Some(WifiStatus { radio_on: true, connected: true, ssid: Some("Home".into()), signal_percent: Some(80) }),
            update: Some(UpdateStatus { pending: 0, restart_required: false, days_since_check: Some(1) }),
            defender: Some(DefenderStatus { enabled: true, realtime_on: true, threats_found: 0, definitions_age_days: Some(1) }),
            theme: Some(ThemeStatus { dark: true, accent: None }),
            storage: Some(StorageStatus { free_bytes: 200 << 30, total_bytes: 500 << 30 }),
        };
        let dash = dashboard(&healthy);
        assert_eq!(dash.cards.len(), 6);
        assert_eq!(dash.overall(), Severity::Ok);
        assert_eq!(dash.attention_count(), 0);
        assert_eq!(dash.card(CardKind::Battery).unwrap().value, "82%");
        assert_eq!(dash.card(CardKind::Wifi).unwrap().target, P::Network);

        let bad = DashboardInput {
            battery: Some(BatteryStatus { present: true, percent: Some(5), charging: false }),
            wifi: Some(WifiStatus { radio_on: false, connected: false, ssid: None, signal_percent: None }),
            update: Some(UpdateStatus { pending: 2, restart_required: true, days_since_check: None }),
            defender: Some(DefenderStatus { enabled: true, realtime_on: false, threats_found: 0, definitions_age_days: None }),
            theme: None,
            storage: Some(StorageStatus { free_bytes: 1 << 30, total_bytes: 500 << 30 }),
        };
        let dash = dashboard(&bad);
        assert_eq!(dash.overall(), Severity::Critical);
        assert_eq!(dash.card(CardKind::Battery).unwrap().severity, Severity::Critical);
        assert_eq!(dash.card(CardKind::Wifi).unwrap().severity, Severity::Warning);
        assert_eq!(dash.card(CardKind::Update).unwrap().severity, Severity::Warning);
        assert_eq!(dash.card(CardKind::Defender).unwrap().severity, Severity::Critical);
        assert_eq!(dash.card(CardKind::Theme).unwrap().severity, Severity::Unknown);
        assert_eq!(dash.card(CardKind::Storage).unwrap().severity, Severity::Critical);
        assert_eq!(dash.attention_count(), 5);
    }

    #[test]
    fn dashboard_unknowns_and_clamps() {
        let dash = dashboard(&DashboardInput::default());
        assert_eq!(dash.overall(), Severity::Unknown);
        assert!(dash.cards.iter().all(|c| c.severity == Severity::Unknown));
        let clamped = dashboard(&DashboardInput {
            battery: Some(BatteryStatus { present: true, percent: Some(250), charging: true }),
            storage: Some(StorageStatus { free_bytes: 900, total_bytes: 0 }),
            ..Default::default()
        });
        assert_eq!(clamped.card(CardKind::Battery).unwrap().value, "100%");
        assert_eq!(clamped.card(CardKind::Storage).unwrap().severity, Severity::Unknown);
        // A desktop with no battery is Info, not a warning.
        let desktop = dashboard(&DashboardInput {
            battery: Some(BatteryStatus { present: false, percent: None, charging: false }),
            ..Default::default()
        });
        assert_eq!(desktop.card(CardKind::Battery).unwrap().severity, Severity::Info);
    }

    #[test]
    fn favorites_and_recent_lru() {
        let mut history = PageHistory::new(3);
        assert!(history.toggle_favorite(P::Display));
        assert!(history.toggle_favorite(P::Network));
        assert!(!history.toggle_favorite(P::Display));
        assert_eq!(history.favorites(), &[P::Network]);
        for id in [P::Display, P::Sound, P::Display, P::Apps, P::Gaming] {
            history.record_open(id);
        }
        assert_eq!(history.recent(), &[P::Gaming, P::Apps, P::Display]); // LRU, capped
        assert_eq!(history.home_shortcuts(), vec![P::Network, P::Gaming, P::Apps, P::Display]);
        let text = history.serialize();
        let parsed = PageHistory::parse(&text, 3);
        assert_eq!(parsed.favorites(), history.favorites());
        assert_eq!(parsed.recent(), history.recent());
        let junk = PageHistory::parse("fav=display,nope,display;recent=sound;wat=apps", 8);
        assert_eq!(junk.favorites(), &[P::Display]);
        assert_eq!(junk.recent(), &[P::Sound]);
        let mut disabled = PageHistory::new(0);
        disabled.record_open(P::Display);
        assert!(disabled.recent().is_empty());
    }

    #[test]
    fn row_affordances_and_audit() {
        assert!(affordance(RowKind::Toggle).shows_switch);
        assert!(affordance(RowKind::External).shows_exit_icon);
        assert!(!affordance(RowKind::External).shows_chevron);
        assert!(affordance(RowKind::Navigation).shows_chevron);
        assert!(!affordance(RowKind::Info).clickable);
        assert!(!affordance(RowKind::Header).clickable);
        assert_eq!(classify_legacy_row("Switch", false), Some(RowKind::Toggle));
        assert_eq!(classify_legacy_row("Item", true), Some(RowKind::External));
        assert_eq!(classify_legacy_row("Arrange", false), None);

        let good = vec![
            RowSpec::toggle("Wi-Fi", true),
            RowSpec::external("Default apps", "ms-settings:defaultapps"),
            RowSpec::info("Version", "1.0"),
        ];
        assert!(audit_rows(&good).is_empty());
        let bad = vec![
            RowSpec::new(RowKind::External, "Nowhere"),
            RowSpec::new(RowKind::Toggle, "No value"),
            RowSpec::toggle("Wi-Fi", true),
            RowSpec::toggle("wi fi", false),
            RowSpec { external_target: Some("ms-settings:x".into()), ..RowSpec::info("Sneaky", "v") },
        ];
        let issues = audit_rows(&bad);
        assert!(issues.contains(&(0, RowIssue::ExternalWithoutTarget)));
        assert!(issues.contains(&(1, RowIssue::MissingValue)));
        assert!(issues.iter().any(|(i, issue)| *i == 3 && matches!(issue, RowIssue::DuplicateLabel(_))));
        assert!(issues.contains(&(4, RowIssue::TargetOnInternalRow)));
        assert_eq!(ROW_METRICS.scaled(96), ROW_METRICS);
        assert_eq!(ROW_METRICS.scaled(192).row_height, 104);
        assert_eq!(ROW_METRICS.scaled(0).row_height, 26); // clamped dpi
    }

    #[test]
    fn prog_id_and_assoc_key_parsing() {
        assert_eq!(ProgId::parse("MSEdgeHTM").unwrap().as_str(), "MSEdgeHTM");
        assert_eq!(ProgId::parse(" Applications\\notepad.exe ").unwrap().as_str(), "Applications\\notepad.exe");
        assert!(ProgId::parse("").is_err());
        assert!(ProgId::parse("evil; rm").is_err());
        assert!(ProgId::parse("\"quoted\"").is_err());
        assert!(ProgId::parse("..\\evil").is_err());
        assert_eq!(normalize_assoc_key(AssocKind::FileExtension, "PDF").unwrap(), ".pdf");
        assert!(normalize_assoc_key(AssocKind::FileExtension, ".tar.gz").is_err());
        assert_eq!(normalize_assoc_key(AssocKind::Protocol, "HTTPS://").unwrap(), "https");
        assert!(normalize_assoc_key(AssocKind::Protocol, "1http").is_err());
        assert_eq!(
            user_choice_key(AssocKind::FileExtension, ".pdf"),
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.pdf\UserChoice"
        );
        assert_eq!(
            user_choice_key(AssocKind::Protocol, "https"),
            r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice"
        );
    }

    #[test]
    fn hash_classification_is_honest() {
        assert_eq!(hash_state(None), HashState::Missing);
        assert_eq!(hash_state(Some("")), HashState::Missing);
        assert_eq!(hash_state(Some("placeholder")), HashState::Placeholder);
        assert_eq!(hash_state(Some("000000000000")), HashState::Placeholder);
        assert_eq!(hash_state(Some("TODO-hash-here")), HashState::Placeholder);
        assert_eq!(hash_state(Some("not a hash!")), HashState::Malformed);
        assert_eq!(hash_state(Some("aGVsbG8td29ybGQ=")), HashState::Present);
        let choice = UserChoice::parse(AssocKind::Protocol, "https", "MSEdgeHTM", Some("aGVsbG8td29ybGQ=")).unwrap();
        assert!(choice.looks_honored());
        let no_hash = UserChoice::parse(AssocKind::FileExtension, "pdf", "AcroExch.Document", None).unwrap();
        assert!(!no_hash.looks_honored());
        assert_eq!(no_hash.key, ".pdf");
    }

    #[test]
    fn default_app_plan_backs_up_and_refuses_fake_hash() {
        let current = UserChoice::parse(AssocKind::Protocol, "https", "MSEdgeHTM", Some("b2xkLWhhc2gtdmFsdWU=")).unwrap();
        let desired = ProgId::parse("ChromeHTML").unwrap();

        // No hash: plan exists for explanation, but must not be applied.
        let plan = plan_set_default(AssocKind::Protocol, "https", Some(&current), &desired, None).unwrap();
        assert!(!plan.can_apply);
        assert!(plan.warnings.iter().any(|w| w.contains("ignores")));
        assert!(matches!(&plan.steps[0], RegistryStep::Backup { name: "ProgId", old_value: Some(v), .. } if v == "MSEdgeHTM"));
        assert!(matches!(&plan.steps[1], RegistryStep::Backup { name: "Hash", old_value: Some(_), .. }));

        // Placeholder hash: refused too.
        let plan = plan_set_default(AssocKind::Protocol, "https", Some(&current), &desired, Some("placeholder")).unwrap();
        assert!(!plan.can_apply);

        // Plausibly shaped hash from the caller: applicable, restore undoes.
        let plan = plan_set_default(AssocKind::Protocol, "https", Some(&current), &desired, Some("bmV3LWhhc2gtdmFsdWU=")).unwrap();
        assert!(plan.can_apply);
        assert!(plan.steps.iter().any(|s| matches!(s, RegistryStep::SetValue { name: "ProgId", value, .. } if value == "ChromeHTML")));
        let undo = plan_restore(&plan);
        assert!(undo.steps.iter().any(|s| matches!(s, RegistryStep::SetValue { name: "ProgId", value, .. } if value == "MSEdgeHTM")));

        // No current choice: restore deletes what the plan created.
        let plan = plan_set_default(AssocKind::FileExtension, ".pdf", None, &ProgId::parse("SumatraPDF").unwrap(), Some("bmV3LWhhc2gtdmFsdWU=")).unwrap();
        let undo = plan_restore(&plan);
        assert_eq!(undo.steps.len(), 2);
        assert!(undo.steps.iter().all(|s| matches!(s, RegistryStep::DeleteValue { .. })));

        // Candidates gate the choice.
        let candidates = vec![DefaultAppCandidate { prog_id: desired.clone(), display_name: "Chrome".into(), is_current: false }];
        assert!(plan_choose_default(AssocKind::Protocol, "https", None, &candidates, &ProgId::parse("FirefoxURL").unwrap(), None).is_err());
        let mut candidates = candidates;
        mark_current(&mut candidates, Some(&current));
        assert!(!candidates[0].is_current);
    }

    #[test]
    fn sticky_header_offsets() {
        // Not yet reached: natural place. Pinned: follows scroll + inset.
        assert_eq!(sticky_header_y(0, 200, 600, 36, 84), 200);
        assert_eq!(sticky_header_y(300, 200, 600, 36, 84), 384);
        assert!(header_is_stuck(300, 200, 84));
        assert!(!header_is_stuck(0, 200, 84));
        // Pushed away at the section end, never past it.
        assert_eq!(sticky_header_y(10_000, 200, 600, 36, 84), 764);
        // A section shorter than its header does not invert.
        assert_eq!(sticky_header_y(10_000, 200, 10, 36, 0), 200);
        assert_eq!(sticky_content_inset(36, 84), 120);
        let sections = [(0, 400), (400, 400), (800, 400)];
        assert_eq!(active_section(&sections, 0, 36, 0), Some(0));
        assert_eq!(active_section(&sections, 380, 36, 0), Some(1));
        assert_eq!(active_section(&sections, 5_000, 36, 0), Some(2));
        assert_eq!(active_section(&[], 0, 36, 0), None);
        assert_eq!(active_section(&[(100, 50)], 0, 36, 0), None);
    }
}
