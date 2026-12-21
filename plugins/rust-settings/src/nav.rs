//! rust-settings: the home dashboard, the nine categories, favorites/recents
//! and the global settings search, wired over `winrust_common::settings_nav`.
//! Tiles are rebuilt when the view changes (never in paint) and the dashboard
//! readings are cached the same way: paint only draws what is in `App`.

use super::*;
use winrust_common::settings_nav::{self as sn, CardKind, Dashboard, DashboardInput, PageId};

pub(super) use winrust_common::settings_nav::{Category, PageHistory, Severity};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TileKind {
    Card,
    Chip,
    Category,
    Page,
}

/// One clickable tile of the home / category / search view. `legacy` is the
/// page a click opens (a sub-page tile opens its parent), `page` the catalog
/// page a star or right click favorites.
#[derive(Clone)]
pub(super) struct NavTile {
    pub kind: TileKind,
    pub title: String,
    pub value: String,
    pub sub: String,
    pub icon: Option<usize>,
    pub glyph: Option<&'static str>,
    pub color: u32,
    pub legacy: Option<usize>,
    pub category: Option<Category>,
    pub page: Option<PageId>,
    pub star: Option<bool>,
    pub severity: Option<Severity>,
}

impl NavTile {
    fn new(kind: TileKind, title: String) -> NavTile {
        NavTile { kind, title, value: String::new(), sub: String::new(), icon: None, glyph: None, color: 0, legacy: None, category: None, page: None, star: None, severity: None }
    }
}

/// The legacy page a catalog page opens: itself, or its parent for a sub-page.
pub(super) fn legacy_of(id: PageId) -> Option<usize> {
    let info = sn::page_info(id);
    info.legacy_index.or_else(|| info.parent.and_then(|p| sn::page_info(p).legacy_index))
}

fn page_title(id: PageId, titles: &[String]) -> String {
    match sn::page_info(id).legacy_index {
        Some(i) => titles.get(i).cloned().unwrap_or_else(|| id.label().into()),
        None => id.label().into(),
    }
}

fn page_tile(id: PageId, title: String, sub: String, history: &PageHistory) -> NavTile {
    let legacy = legacy_of(id);
    let mut tile = NavTile::new(TileKind::Page, title);
    tile.sub = sub;
    tile.icon = legacy;
    tile.legacy = legacy;
    tile.page = Some(id);
    tile.star = Some(history.is_favorite(id));
    tile
}

/// The tiles of one category: its legacy pages and its sub-pages (a sub-page
/// tile is titled as itself and opens the page it hangs under).
pub(super) fn category_tiles(cat: Category, titles: &[String], history: &PageHistory) -> Vec<NavTile> {
    sn::pages_in(cat)
        .iter()
        .map(|info| {
            let sub = match info.parent {
                Some(parent) if info.legacy_index.is_none() => page_title(parent, titles),
                _ => String::new(),
            };
            page_tile(info.id, page_title(info.id, titles), sub, history)
        })
        .collect()
}

/// Search result tiles: `settings_nav::search` hits, one per legacy page a
/// click would open (a sub-page hit opens its parent, so two hits landing on
/// the same page collapse to the better-ranked one).
pub(super) fn search_tiles(query: &str, titles: &[String], history: &PageHistory) -> Vec<NavTile> {
    let mut seen: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for hit in sn::search(query, 64) {
        let Some(legacy) = legacy_of(hit.page) else { continue };
        if seen.contains(&legacy) {
            continue;
        }
        seen.push(legacy);
        let info = sn::page_info(hit.page);
        let sub = match info.parent {
            Some(parent) if info.legacy_index.is_none() => format!("{} \u{00B7} {}", info.category.label(), page_title(parent, titles)),
            _ => info.category.label().into(),
        };
        out.push(page_tile(hit.page, hit.label, sub, history));
    }
    out
}

fn category_color(cat: Category) -> u32 {
    use winrust_common::style::rgb;
    match cat {
        Category::System => rgb(10, 132, 255),
        Category::Devices => rgb(0, 122, 255),
        Category::Network => rgb(50, 173, 230),
        Category::Personalization => rgb(191, 90, 242),
        Category::Apps => rgb(255, 159, 10),
        Category::AccountsTime => rgb(100, 210, 255),
        Category::PrivacySecurity => rgb(48, 176, 199),
        Category::Updates => rgb(52, 199, 89),
        Category::About => rgb(142, 142, 147),
    }
}

/// The home tiles: the six dashboard cards, the favorite/recent chips, then
/// the nine category tiles.
pub(super) fn home_tiles(dash: &Dashboard, input: &DashboardInput, history: &PageHistory, titles: &[String]) -> Vec<NavTile> {
    let mut out = Vec::new();
    for card in &dash.cards {
        let (value, detail) = card_text(card.kind, input);
        let mut tile = NavTile::new(TileKind::Card, card.kind.label().into());
        tile.value = value;
        tile.sub = detail;
        tile.legacy = legacy_of(card.target);
        tile.icon = tile.legacy;
        tile.page = Some(card.target);
        tile.severity = Some(card.severity);
        out.push(tile);
    }
    for id in history.home_shortcuts().into_iter().take(16) {
        let mut tile = NavTile::new(TileKind::Chip, page_title(id, titles));
        tile.legacy = legacy_of(id);
        tile.icon = tile.legacy;
        tile.page = Some(id);
        tile.star = Some(history.is_favorite(id));
        out.push(tile);
    }
    for cat in Category::ALL {
        let mut tile = NavTile::new(TileKind::Category, cat.label().into());
        tile.sub = tf!("страниц: {}", "{} pages", ja: "{} ページ", pt: "{} páginas", zh: "{} 个页面", es: "{} páginas", de: "{} Seiten", fr: "{} pages", tr: "{} sayfa", tw: "{} 個頁面", ko: "{}개 페이지", sn::pages_in(cat).len());
        tile.glyph = Some(cat.glyph());
        tile.color = category_color(cat);
        tile.category = Some(cat);
        out.push(tile);
    }
    out
}

/// Rebuilds the tiles of the view on screen from the cached state.
pub(super) fn rebuild(a: &mut App) {
    let titles: Vec<String> = a.pages.iter().map(|p| p.title.clone()).collect();
    a.nav_tiles = if !a.nav_query.trim().is_empty() {
        search_tiles(&a.nav_query, &titles, &a.history)
    } else if let Some(cat) = a.cat {
        category_tiles(cat, &titles, &a.history)
    } else {
        let (dash, input) = a.dash.clone().unwrap_or_else(|| {
            let input = DashboardInput::default();
            (sn::dashboard(&input), input)
        });
        home_tiles(&dash, &input, &a.history, &titles)
    };
}

// ---------------------------------------------------------------------------
// Geometry (device px, not scrolled). One layout for paint and hit tests.
// ---------------------------------------------------------------------------

/// Left and right edge of the home grid.
pub(super) fn grid(cw: i32, dpi: i32) -> (i32, i32) {
    let p = |v: i32| v * dpi / 96;
    let w = (cw - p(48)).min(p(928)).max(p(200));
    let l = ((cw - w) / 2).max(p(16));
    (l, l + w)
}

/// The global search box in the title area, like the Apps page search.
pub(super) fn search_rect(cw: i32, dpi: i32) -> (RECT, RECT) {
    let p = |v: i32| v * dpi / 96;
    let (l, right) = grid(cw, dpi);
    let width = ((right - l) / 2).min(p(320));
    let r = RECT { left: right - width, top: p(24), right, bottom: p(64) };
    let indent = if width >= p(244) { 110 } else { 34 };
    (r, RECT { left: r.left + p(indent), top: p(34), right: right - p(8), bottom: p(56) })
}

/// The back button of the category view (device px).
pub(super) fn back_rect(cw: i32, dpi: i32) -> RECT {
    let p = |v: i32| v * dpi / 96;
    let l = grid(cw, dpi).0;
    RECT { left: l, top: p(24), right: l + p(40), bottom: p(64) }
}

/// Tile rectangles and section labels of a view, in tile order.
pub(super) fn layout(tiles: &[NavTile], cw: i32, dpi: i32) -> (Vec<RECT>, Vec<(RECT, String)>) {
    let p = |v: i32| v * dpi / 96;
    let (gl, gr) = grid(cw, dpi);
    let gw = gr - gl;
    let mut rects = vec![RECT { left: 0, top: 0, right: 0, bottom: 0 }; tiles.len()];
    let mut labels = Vec::new();
    let mut y = p(92);
    let mut i = 0;
    while i < tiles.len() {
        let kind = tiles[i].kind;
        let mut j = i;
        while j < tiles.len() && tiles[j].kind == kind {
            j += 1;
        }
        let n = (j - i) as i32;
        match kind {
            TileKind::Card => {
                let cols = if gw >= p(720) { 3 } else if gw >= p(520) { 2 } else { 1 };
                let gap = p(14);
                let w = (gw - gap * (cols - 1)) / cols;
                let h = p(84);
                for k in 0..n {
                    let (x, top) = (gl + (k % cols) * (w + gap), y + (k / cols) * (h + gap));
                    rects[i + k as usize] = RECT { left: x, top, right: x + w, bottom: top + h };
                }
                y += ((n + cols - 1) / cols) * (h + gap) - gap;
            }
            TileKind::Chip => {
                labels.push((RECT { left: gl, top: y, right: gr, bottom: y + p(24) }, t!("Избранное и недавние", "Favorites & recent", ja: "お気に入りと最近", pt: "Favoritos e recentes", zh: "收藏与最近", es: "Favoritos y recientes", de: "Favoriten & zuletzt", fr: "Favoris et récents", tr: "Favoriler ve son kullanılanlar", tw: "我的最愛與最近", ko: "즐겨찾기 및 최근").into()));
                y += p(28);
                let (w, h, gap) = (p(168), p(36), p(8));
                let cols = ((gw + gap) / (w + gap)).max(1);
                for k in 0..n {
                    let (x, top) = (gl + (k % cols) * (w + gap), y + (k / cols) * (h + gap));
                    rects[i + k as usize] = RECT { left: x, top, right: (x + w).min(gr), bottom: top + h };
                }
                y += ((n + cols - 1) / cols) * (h + gap) - gap;
            }
            TileKind::Category | TileKind::Page => {
                if kind == TileKind::Category {
                    labels.push((RECT { left: gl, top: y, right: gr, bottom: y + p(24) }, t!("Категории", "Categories", ja: "カテゴリ", pt: "Categorias", zh: "类别", es: "Categorías", de: "Kategorien", fr: "Catégories", tr: "Kategoriler", tw: "類別", ko: "범주").into()));
                    y += p(28);
                }
                let cols = home::columns(cw, dpi) as i32;
                let w = (gw / cols).min(p(232));
                let left = gl + (gw - w * cols) / 2;
                for k in 0..n {
                    let (x, top) = (left + (k % cols) * w, y + (k / cols) * p(136));
                    rects[i + k as usize] = RECT { left: x + p(7), top: top + p(7), right: x + w - p(7), bottom: top + p(129) };
                }
                y += ((n + cols - 1) / cols) * p(136) - p(7);
            }
        }
        y += p(18);
        i = j;
    }
    (rects, labels)
}

/// The most the current view can be scrolled (logical px).
pub(super) fn max_scroll(tiles: &[NavTile], cw: i32, ch: i32, dpi: i32) -> i32 {
    let (rects, labels) = layout(tiles, cw, dpi);
    let end = rects.iter().chain(labels.iter().map(|(r, _)| r)).map(|r| r.bottom).max().unwrap_or(0);
    ((end + 24 * dpi / 96 - ch) * 96 / dpi.max(1)).max(0)
}

pub(super) fn tile_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    let y = y + a.scroll * a.dpi / 96;
    layout(&a.nav_tiles, cw, a.dpi).0.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

/// The tile whose star button is under the pointer, if any.
pub(super) fn star_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    let p = |v: i32| v * a.dpi / 96;
    let y = y + a.scroll * a.dpi / 96;
    layout(&a.nav_tiles, cw, a.dpi).0.iter().enumerate().find_map(|(i, r)| {
        (a.nav_tiles[i].kind == TileKind::Page && a.nav_tiles[i].star.is_some() && x >= r.right - p(38) && x < r.right && y >= r.top && y < r.top + p(38)).then_some(i)
    })
}

/// The tile an arrow key moves the focus to: the nearest centre in that
/// direction, across section boundaries too.
pub(super) fn neighbor(tiles: &[NavTile], cw: i32, dpi: i32, at: usize, dx: i32, dy: i32) -> usize {
    let (rects, _) = layout(tiles, cw, dpi);
    let Some(r) = rects.get(at) else { return at };
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let mut best = (i64::MAX, at);
    for (i, o) in rects.iter().enumerate() {
        if i == at {
            continue;
        }
        let (ox, oy) = ((o.left + o.right) / 2 - cx, (o.top + o.bottom) / 2 - cy);
        let (along, across) = if dx != 0 { (ox * dx, oy.abs()) } else { (oy * dy, ox.abs()) };
        if along <= 8 {
            continue;
        }
        let score = along as i64 + 3 * across as i64;
        if score < best.0 {
            best = (score, i);
        }
    }
    best.1
}

// ---------------------------------------------------------------------------
// Favorites/recents persistence: %APPDATA%\WinRust\settings-nav.txt
// ---------------------------------------------------------------------------

fn history_file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\settings-nav.txt"))
}

pub(super) fn load_history() -> PageHistory {
    history_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map_or_else(PageHistory::default, |text| PageHistory::parse(&text, sn::DEFAULT_RECENT_CAP))
}

pub(super) fn save_history(history: &PageHistory) {
    let Some(path) = history_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, history.serialize());
}

// ---------------------------------------------------------------------------
// Dashboard readings. Everything here runs outside paint (home opened, the
// 4 s timer, a background read finishing); a reading that fails is None and
// the card shows Unknown instead of a guess.
// ---------------------------------------------------------------------------

pub(super) fn read_dashboard() -> (Dashboard, DashboardInput) {
    let wifi = wifi::radio().and_then(|(soft, hard)| {
        let radio_on = soft && hard;
        if !radio_on {
            return Some(sn::WifiStatus { radio_on: false, connected: false, ssid: None, signal_percent: None });
        }
        let nets = wifi::list();
        match nets.iter().find(|n| n.connected) {
            Some(n) => Some(sn::WifiStatus { radio_on: true, connected: true, ssid: Some(n.ssid.clone()), signal_percent: Some(n.quality.min(100) as u8) }),
            // the list is hidden while location access is off: not "no network"
            None if wifi::DENIED.load(std::sync::atomic::Ordering::Relaxed) => None,
            None => Some(sn::WifiStatus { radio_on: true, connected: false, ssid: None, signal_percent: None }),
        }
    });
    let accent = winrust_common::style::pal().accent; // COLORREF 0x00BBGGRR
    let drives = power::drives();
    let drive = drives.iter().find(|d| d.0 == 'C').or_else(|| drives.first());
    let input = DashboardInput {
        battery: power::status(),
        wifi,
        update: wu::state().found.map(|found| sn::UpdateStatus { pending: wu::available(&found) as u32, restart_required: false, days_since_check: None }),
        defender: security::defender_status(),
        theme: Some(sn::ThemeStatus {
            dark: !winrust_common::style::style().light(),
            accent: Some(format!("#{:02X}{:02X}{:02X}", accent & 255, accent >> 8 & 255, accent >> 16 & 255)),
        }),
        storage: drive.map(|&(_, free, total)| sn::StorageStatus { free_bytes: free, total_bytes: total }),
    };
    (sn::dashboard(&input), input)
}

fn unknown() -> &'static str {
    t!("Неизвестно", "Unknown", ja: "不明", pt: "Desconhecido", zh: "未知", es: "Desconocido", de: "Unbekannt", fr: "Inconnu", tr: "Bilinmiyor", tw: "未知", ko: "알 수 없음")
}

/// A card's value and detail in the UI language, from the same readings the
/// card's severity came from (the card's own strings stay English in common).
pub(super) fn card_text(kind: CardKind, input: &DashboardInput) -> (String, String) {
    match kind {
        CardKind::Battery => match &input.battery {
            None => ("?".into(), unknown().into()),
            Some(b) if !b.present => ("AC".into(), t!("Нет батареи", "No battery", ja: "バッテリーなし", pt: "Sem bateria", zh: "无电池", es: "Sin batería", de: "Kein Akku", fr: "Aucune batterie", tr: "Pil yok", tw: "無電池", ko: "배터리 없음").into()),
            Some(b) => match b.percent {
                None => ("?".into(), unknown().into()),
                Some(percent) => (
                    format!("{}%", percent.min(100)),
                    if b.charging {
                        t!("Заряжается", "Charging", ja: "充電中", pt: "Carregando", zh: "正在充电", es: "Cargando", de: "Lädt", fr: "En charge", tr: "Şarj oluyor", tw: "充電中", ko: "충전 중").into()
                    } else {
                        t!("От батареи", "On battery", ja: "バッテリー駆動", pt: "Na bateria", zh: "使用电池", es: "Con batería", de: "Im Akkubetrieb", fr: "Sur batterie", tr: "Pilden çalışıyor", tw: "使用電池", ko: "배터리 사용 중").into()
                    },
                ),
            },
        },
        CardKind::Wifi => match &input.wifi {
            None => ("?".into(), unknown().into()),
            Some(w) if !w.radio_on => (
                t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "已关闭", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "已關閉", ko: "꺼짐").into(),
                t!("Радио выключено", "Radio is off", ja: "無線がオフです", pt: "O rádio está desligado", zh: "无线电已关闭", es: "La radio está desactivada", de: "Funk ist aus", fr: "La radio est désactivée", tr: "Radyo kapalı", tw: "無線電已關閉", ko: "무선이 꺼져 있습니다").into(),
            ),
            Some(w) if !w.connected => (
                t!("Нет подключения", "Not connected", ja: "未接続", pt: "Não conectado", zh: "未连接", es: "Sin conexión", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線", ko: "연결 안 됨").into(),
                t!("Нет сети", "No network", ja: "ネットワークなし", pt: "Sem rede", zh: "无网络", es: "Sin red", de: "Kein Netzwerk", fr: "Aucun réseau", tr: "Ağ yok", tw: "無網路", ko: "네트워크 없음").into(),
            ),
            Some(w) => (
                w.ssid.clone().unwrap_or_else(|| t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線", ko: "연결됨").into()),
                w.signal_percent.map_or_else(
                    || t!("Подключено", "Connected", ja: "接続済み", pt: "Conectado", zh: "已连接", es: "Conectado", de: "Verbunden", fr: "Connecté", tr: "Bağlı", tw: "已連線", ko: "연결됨").into(),
                    |s| tf!("Сигнал {}%", "Signal {}%", ja: "信号 {}%", pt: "Sinal {}%", zh: "信号 {}%", es: "Señal {}%", de: "Signal {}%", fr: "Signal {}%", tr: "Sinyal %{}", tw: "訊號 {}%", ko: "신호 {}%", s.min(100)),
                ),
            ),
        },
        CardKind::Update => match &input.update {
            None => ("?".into(), unknown().into()),
            Some(u) if u.pending > 0 => (
                tf!("Ожидает: {}", "{} pending", ja: "{} 件待機中", pt: "{} pendentes", zh: "{} 个待处理", es: "{} pendientes", de: "{} ausstehend", fr: "{} en attente", tr: "{} bekliyor", tw: "{} 個待處理", ko: "{}개 대기 중", u.pending),
                t!("Готово к установке", "Ready to install", ja: "インストール可能", pt: "Pronto para instalar", zh: "可安装", es: "Listo para instalar", de: "Bereit zur Installation", fr: "Prêt à installer", tr: "Yüklemeye hazır", tw: "可安裝", ko: "설치 준비됨").into(),
            ),
            Some(_) => (
                t!("Обновлено", "Up to date", ja: "最新の状態です", pt: "Atualizado", zh: "已是最新", es: "Actualizado", de: "Aktuell", fr: "À jour", tr: "Güncel", tw: "已是最新", ko: "최신 상태").into(),
                t!("Нет ожидающих обновлений", "No pending updates", ja: "待機中の更新はありません", pt: "Sem atualizações pendentes", zh: "无待处理更新", es: "Sin actualizaciones pendientes", de: "Keine ausstehenden Updates", fr: "Aucune mise à jour en attente", tr: "Bekleyen güncelleme yok", tw: "無待處理更新", ko: "대기 중인 업데이트 없음").into(),
            ),
        },
        CardKind::Defender => match &input.defender {
            None => ("?".into(), unknown().into()),
            Some(d) if !d.enabled || !d.realtime_on => (
                t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "已关闭", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "已關閉", ko: "꺼짐").into(),
                t!("Защита в реальном времени выключена", "Real-time protection is off", ja: "リアルタイム保護がオフです", pt: "A proteção em tempo real está desligada", zh: "实时保护已关闭", es: "La protección en tiempo real está desactivada", de: "Echtzeitschutz ist aus", fr: "La protection en temps réel est désactivée", tr: "Gerçek zamanlı koruma kapalı", tw: "即時保護已關閉", ko: "실시간 보호가 꺼져 있습니다").into(),
            ),
            Some(_) => (
                t!("Вкл.", "On", ja: "オン", pt: "Ligado", zh: "已开启", es: "Activado", de: "Ein", fr: "Activé", tr: "Açık", tw: "已開啟", ko: "켜짐").into(),
                t!("Защищено", "Protected", ja: "保護されています", pt: "Protegido", zh: "已受保护", es: "Protegido", de: "Geschützt", fr: "Protégé", tr: "Korunuyor", tw: "已受保護", ko: "보호 중").into(),
            ),
        },
        CardKind::Theme => match &input.theme {
            None => ("?".into(), unknown().into()),
            Some(th) => (
                if th.dark {
                    t!("Тёмная", "Dark", ja: "ダーク", pt: "Escuro", zh: "深色", es: "Oscuro", de: "Dunkel", fr: "Sombre", tr: "Koyu", tw: "深色", ko: "어두움").into()
                } else {
                    t!("Светлая", "Light", ja: "ライト", pt: "Claro", zh: "浅色", es: "Claro", de: "Hell", fr: "Clair", tr: "Açık", tw: "淺色", ko: "밝음").into()
                },
                th.accent.clone().unwrap_or_else(|| unknown().into()),
            ),
        },
        CardKind::Storage => match &input.storage {
            None => ("?".into(), unknown().into()),
            Some(s) => match s.free_percent() {
                None => ("?".into(), unknown().into()),
                Some(free) => (
                    tf!("Свободно {}%", "{}% free", ja: "空き {}%", pt: "{}% livre", zh: "{}% 可用", es: "{}% libre", de: "{}% frei", fr: "{}% libre", tr: "%{} boş", tw: "{}% 可用", ko: "{}% 사용 가능", free),
                    tf!("{} из {} свободно", "{} of {} free", ja: "{} 中 {} 空き", pt: "{} de {} livres", zh: "{} / {} 可用", es: "{} de {} libres", de: "{} von {} frei", fr: "{} sur {} libres", tr: "{} / {} boş", tw: "{} / {} 可用", ko: "{} / {} 사용 가능", power::size(s.free_bytes.min(s.total_bytes)), power::size(s.total_bytes)),
                ),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles() -> Vec<String> {
        (0..19).map(|i| format!("Page {i}")).collect()
    }

    #[test]
    fn category_tiles_open_their_legacy_page_and_sub_pages_open_the_parent() {
        let history = PageHistory::default();
        let system = category_tiles(Category::System, &titles(), &history);
        assert!(system.iter().any(|t| t.page == Some(PageId::Display) && t.legacy == Some(0) && t.title == "Page 0"));
        let multi = system.iter().find(|t| t.page == Some(PageId::Multitasking)).unwrap();
        assert_eq!(multi.legacy, Some(0)); // hangs under Display
        assert_eq!(multi.sub, "Page 0");
        for cat in Category::ALL {
            assert!(!category_tiles(cat, &titles(), &history).is_empty());
        }
    }

    #[test]
    fn search_tiles_dedup_by_the_page_they_open() {
        let history = PageHistory::default();
        let hits = search_tiles("display", &titles(), &history);
        assert!(!hits.is_empty());
        let mut legacies: Vec<usize> = hits.iter().filter_map(|t| t.legacy).collect();
        let n = legacies.len();
        legacies.sort_unstable();
        legacies.dedup();
        assert_eq!(legacies.len(), n);
        assert!(search_tiles("   ", &titles(), &history).is_empty());
    }

    #[test]
    fn home_tiles_are_cards_then_chips_then_categories() {
        let mut history = PageHistory::default();
        history.toggle_favorite(PageId::Apps);
        history.record_open(PageId::Network);
        history.record_open(PageId::Apps); // already a favorite: one chip
        let input = DashboardInput::default();
        let tiles = home_tiles(&sn::dashboard(&input), &input, &history, &titles());
        assert_eq!(tiles.iter().filter(|t| t.kind == TileKind::Card).count(), 6);
        assert_eq!(tiles.iter().filter(|t| t.kind == TileKind::Category).count(), 9);
        let chips: Vec<&NavTile> = tiles.iter().filter(|t| t.kind == TileKind::Chip).collect();
        assert_eq!(chips.len(), 2);
        assert_eq!(chips[0].page, Some(PageId::Apps));
        assert_eq!(chips[0].star, Some(true));
        assert_eq!(chips[1].star, Some(false));
        // unread readings stay Unknown, never a guessed value
        assert!(tiles.iter().filter(|t| t.kind == TileKind::Card).all(|t| t.value == "?"));
    }

    #[test]
    fn layout_sections_do_not_overlap_and_scroll_covers_the_end() {
        let mut history = PageHistory::default();
        history.record_open(PageId::Display);
        let input = DashboardInput::default();
        let tiles = home_tiles(&sn::dashboard(&input), &input, &history, &titles());
        for (cw, dpi) in [(940, 96), (700, 96), (1410, 144), (400, 96)] {
            let (rects, labels) = layout(&tiles, cw, dpi);
            assert_eq!(rects.len(), tiles.len());
            assert_eq!(labels.len(), 2); // chips + categories
            for (i, r) in rects.iter().enumerate() {
                assert!(r.left >= 0 && r.right <= cw && r.bottom > r.top, "tile {i}");
                assert!(rects[i + 1..].iter().all(|o| o.left >= r.right || o.top >= r.bottom || o.right <= r.left || o.bottom <= r.top), "overlap at {i}");
            }
        }
        assert_eq!(max_scroll(&tiles, 940, 2000, 96), 0);
        assert!(max_scroll(&tiles, 400, 620, 96) > 0);
        // arrow keys walk down the sections and back up
        let down = neighbor(&tiles, 940, 96, 0, 0, 1);
        assert!(down > 0);
        assert_eq!(neighbor(&tiles, 940, 96, down, 0, -1), 0);
    }
}
