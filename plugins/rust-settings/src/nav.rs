//! rust-settings: the flat sidebar and the global settings search, wired over
//! `winrust_common::settings_nav`. Every page sits at the same level in the
//! sidebar, grouped by a small label only: no category tiles, no dashboard
//! cards and no menu inside a menu. Status that the old dashboard cards showed
//! lives at the top of its own page (battery on Power, Wi-Fi on Network, and
//! so on). Search results are plain rows in the content area.

use super::*;
use winrust_common::settings_nav::{self as sn, PageId};

pub(super) use winrust_common::settings_nav::{Category, PageHistory};

/// One line of the sidebar: a small group label, or a page at the same level
/// as every other page.
#[derive(Clone)]
pub(super) enum SideItem {
    Group(String),
    Page { page: usize, title: String, fav: bool },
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

/// The sidebar lines: favorites first (when there are any), then every page
/// under its group label, in catalog order.
pub(super) fn sidebar_items(titles: &[String], history: &PageHistory) -> Vec<SideItem> {
    let mut out = Vec::new();
    let mut favorites: Vec<usize> = Vec::new();
    for page in history.favorites().iter().filter_map(|id| legacy_of(*id)) {
        if !favorites.contains(&page) {
            favorites.push(page);
        }
    }
    if !favorites.is_empty() {
        out.push(SideItem::Group(
            t!("Избранное", "Favorites", ja: "お気に入り", pt: "Favoritos", zh: "收藏", cs: "Oblíbené", es: "Favoritos", de: "Favoriten", fr: "Favoris", tr: "Favoriler", tw: "我的最愛", ko: "즐겨찾기").into(),
        ));
        for page in favorites {
            out.push(SideItem::Page { page, title: titles.get(page).cloned().unwrap_or_default(), fav: true });
        }
    }
    for cat in Category::ALL {
        let pages: Vec<usize> = sn::pages_in(cat).iter().filter_map(|info| info.legacy_index).collect();
        if pages.is_empty() {
            continue;
        }
        out.push(SideItem::Group(cat.label().into()));
        for page in pages {
            let fav = sn::legacy_page(page).is_some_and(|id| history.is_favorite(id));
            out.push(SideItem::Page { page, title: titles.get(page).cloned().unwrap_or_default(), fav });
        }
    }
    out
}

/// Rebuilds the sidebar lines from the cached titles and history.
pub(super) fn rebuild_side(a: &mut App) {
    let titles: Vec<String> = a.pages.iter().map(|p| p.title.clone()).collect();
    a.side_items = sidebar_items(&titles, &a.history);
}

/// One search result row: the page a click opens, its title, and where it sits.
#[derive(Clone)]
pub(super) struct SearchHit {
    pub page: usize,
    pub title: String,
    pub sub: String,
    pub fav: bool,
}

/// Search results, one per page a click would open (a sub-page hit opens its
/// parent, so two hits landing on the same page collapse to the better one).
pub(super) fn search_hits(query: &str, titles: &[String], history: &PageHistory) -> Vec<SearchHit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut seen: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for hit in sn::search(query, 64) {
        let Some(page) = legacy_of(hit.page) else { continue };
        if seen.contains(&page) {
            continue;
        }
        seen.push(page);
        let info = sn::page_info(hit.page);
        let sub = match info.parent {
            Some(parent) if info.legacy_index.is_none() => format!("{} \u{00B7} {}", info.category.label(), page_title(parent, titles)),
            _ => info.category.label().into(),
        };
        let fav = history.is_favorite(hit.page) || sn::legacy_page(page).is_some_and(|id| history.is_favorite(id));
        out.push(SearchHit { page, title: hit.label, sub, fav });
    }
    // Tepi help guide: everyday words ("azan", "kucing di layar") find
    // the feature and open the page that controls it. Guide hits rank
    // after exact page hits and never duplicate a page already shown.
    // the guide switch (help-guide) gates these hits for real
    let guide_hits = if crate::personal::guide_on() { winrust_common::help_guide::search(query, 8) } else { Vec::new() };
    for hit in guide_hits {
        use winrust_common::help_guide::Target as T;
        let slug = match hit.feature.route {
            T::Settings(slug) => slug,
            T::Wallpaper => "wallpaper",
            T::Island | T::IslandTab(_) | T::Dock | T::Bar | T::Desktop | T::Start | T::Tray => "personalization",
            T::None => continue,
        };
        let Some(info) = sn::PAGES.iter().find(|p| p.slug == slug) else { continue };
        let Some(page) = legacy_of(info.id) else { continue };
        if seen.contains(&page) {
            continue;
        }
        seen.push(page);
        let title = if winrust_common::lang!() == winrust_common::Lang::Id {
            hit.feature.title_id
        } else {
            hit.feature.title_en
        };
        let sub = if winrust_common::lang!() == winrust_common::Lang::Id {
            hit.feature.summary_id
        } else {
            hit.feature.summary_en
        };
        out.push(SearchHit { page, title: title.into(), sub: sub.into(), fav: false });
    }
    out
}

pub(super) fn rebuild_search(a: &mut App) {
    let titles: Vec<String> = a.pages.iter().map(|p| p.title.clone()).collect();
    a.search_hits = if a.nav_query.trim().is_empty() { Vec::new() } else { search_hits(&a.nav_query, &titles, &a.history) };
}

// ---------------------------------------------------------------------------
// Geometry (device px). One layout for paint and hit tests, in the explorer's
// measures: a 232 px pane, 34 px rows, small group labels.
// ---------------------------------------------------------------------------

pub(super) const SIDE_W: i32 = 232;
pub(super) const SIDE_ROW: i32 = 34;
pub(super) const SIDE_HEAD: i32 = 28;
/// The search box's reserved band at the top of the sidebar (logical px):
/// its top inset, its height, and the clear gap under it. The sidebar
/// lines' scroll viewport starts below the whole band, so a scrolled row
/// can never slide under (or be half-covered by) the search box.
pub(super) const SEARCH_TOP: i32 = 16;
pub(super) const SEARCH_H: i32 = 40;
pub(super) const SEARCH_GAP: i32 = 20;
/// Where the sidebar lines start: below the reserved search band.
pub(super) const SIDE_TOP: i32 = SEARCH_TOP + SEARCH_H + SEARCH_GAP;

/// The top of the sidebar scroll viewport (device px): the first pixel a
/// sidebar line may paint or take a click on.
pub(super) fn side_viewport_top(dpi: i32) -> i32 {
    SIDE_TOP * dpi / 96
}

/// The sidebar's width for a client width: full size, narrower in a small
/// window so the content keeps room to work in.
pub(super) fn side_width(cw: i32, dpi: i32) -> i32 {
    let logical = cw * 96 / dpi.max(1);
    let w = if logical >= 720 { SIDE_W } else if logical >= 560 { 196 } else { 168 };
    w * dpi / 96
}

/// The global search box at the top of the sidebar, and the text field in it.
pub(super) fn search_rect(cw: i32, dpi: i32) -> (RECT, RECT) {
    let p = |v: i32| v * dpi / 96;
    let r = RECT { left: p(12), top: p(SEARCH_TOP), right: side_width(cw, dpi) - p(12), bottom: p(SEARCH_TOP + SEARCH_H) };
    (r, RECT { left: r.left + p(34), top: p(SEARCH_TOP + 10), right: r.right - p(8), bottom: p(SEARCH_TOP + SEARCH_H - 8) })
}

/// The rectangle of every sidebar line, not scrolled.
pub(super) fn side_layout(items: &[SideItem], cw: i32, dpi: i32) -> Vec<RECT> {
    let p = |v: i32| v * dpi / 96;
    let right = side_width(cw, dpi) - p(8);
    let mut y = p(SIDE_TOP);
    items
        .iter()
        .map(|item| {
            let h = p(match item {
                SideItem::Group(_) => SIDE_HEAD,
                SideItem::Page { .. } => SIDE_ROW,
            });
            let r = RECT { left: p(8), top: y, right, bottom: y + h };
            y += h;
            r
        })
        .collect()
}

/// The bottom of the last sidebar line (device px), without building the
/// whole layout: paint and the wheel handler ask on every frame and step.
fn side_end(items: &[SideItem], dpi: i32) -> i32 {
    let p = |v: i32| v * dpi / 96;
    p(SIDE_TOP) + items.iter().map(|item| p(match item { SideItem::Group(_) => SIDE_HEAD, SideItem::Page { .. } => SIDE_ROW })).sum::<i32>()
}

/// The most the sidebar can be scrolled in a client area `ch` px high (logical px).
pub(super) fn side_max_scroll(items: &[SideItem], cw: i32, ch: i32, dpi: i32) -> i32 {
    let _ = cw;
    let end = if items.is_empty() { 0 } else { side_end(items, dpi) };
    ((end + 16 * dpi / 96 - ch) * 96 / dpi.max(1)).max(0)
}

/// The rectangle of sidebar line `i`, not scrolled (device px).
pub(super) fn side_rect(items: &[SideItem], cw: i32, dpi: i32, i: usize) -> Option<RECT> {
    let p = |v: i32| v * dpi / 96;
    let mut y = p(SIDE_TOP);
    for (j, item) in items.iter().enumerate() {
        let h = p(match item { SideItem::Group(_) => SIDE_HEAD, SideItem::Page { .. } => SIDE_ROW });
        if j == i {
            return Some(RECT { left: p(8), top: y, right: side_width(cw, dpi) - p(8), bottom: y + h });
        }
        y += h;
    }
    None
}

/// The sidebar line under the pointer, if it is a page line.
pub(super) fn side_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    // the reserved search band is not part of the scroll viewport: a click
    // or hover there never lands on a row scrolled up under the search box
    if x < 0 || x >= side_width(cw, a.dpi) || y < side_viewport_top(a.dpi) {
        return None;
    }
    let y = y + a.side_scroll * a.dpi / 96;
    let p = |v: i32| v * a.dpi / 96;
    let (mut top, right) = (p(SIDE_TOP), side_width(cw, a.dpi) - p(8));
    for (i, item) in a.side_items.iter().enumerate() {
        let h = p(match item { SideItem::Group(_) => SIDE_HEAD, SideItem::Page { .. } => SIDE_ROW });
        if x >= p(8) && x < right && y >= top && y < top + h {
            return matches!(item, SideItem::Page { .. }).then_some(i);
        }
        top += h;
    }
    None
}

/// The star zone at the right end of a sidebar page line.
pub(super) fn side_star_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    let i = side_at(a, cw, x, y)?;
    let r = side_rect(&a.side_items, cw, a.dpi, i)?;
    (x >= r.right - 32 * a.dpi / 96).then_some(i)
}

/// The sidebar scroll that keeps `page` in view (logical px), moving as
/// little as possible from `scroll`.
pub(super) fn side_scroll_for(items: &[SideItem], cw: i32, ch: i32, dpi: i32, scroll: i32, page: usize) -> i32 {
    let p = |v: i32| v * dpi / 96;
    let layout = side_layout(items, cw, dpi);
    // the page's own line under its group, not a favorites copy of it
    let at = items
        .iter()
        .rposition(|item| matches!(item, SideItem::Page { page: pg, .. } if *pg == page))
        .map(|i| layout[i]);
    let Some(r) = at else { return scroll };
    let cur = p(scroll);
    let next = if r.top - cur < p(SIDE_TOP) {
        r.top - p(SIDE_TOP)
    } else if r.bottom - cur > ch - p(12) {
        r.bottom - (ch - p(12))
    } else {
        cur
    };
    (next * 96 / dpi.max(1)).clamp(0, side_max_scroll(items, cw, ch, dpi))
}

/// The search result under the pointer. It uses the same flat row geometry as
/// paint: content column, `ROWS_TOP`, then one `ROW_H` row per result.
pub(super) fn search_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    if a.nav_query.trim().is_empty() || x < side_width(cw, a.dpi) {
        return None;
    }
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let (cl, cr) = col(cw, a.dpi);
    if x < cl || x >= cr || y < p(ROWS_TOP - 8) {
        return None;
    }
    let at = y + p(a.scroll) - p(ROWS_TOP);
    if at < 0 {
        return None;
    }
    let i = (at / p(ROW_H).max(1)) as usize;
    (i < a.search_hits.len()).then_some(i)
}

/// The star zone at the right end of a search result row.
pub(super) fn search_star_at(a: &App, cw: i32, x: i32, y: i32) -> Option<usize> {
    let i = search_at(a, cw, x, y)?;
    let (_, cr) = col(cw, a.dpi);
    (x >= cr - 40 * a.dpi / 96).then_some(i)
}

/// The most the search results can be scrolled (logical px).
pub(super) fn search_max_scroll(hits: usize, ch: i32, dpi: i32) -> i32 {
    (ROWS_TOP + ROW_H * hits as i32 + 24 - ch * 96 / dpi.max(1)).max(0)
}

// ---------------------------------------------------------------------------
// Favorites/recents persistence: %APPDATA%\WinRust\settings-nav.txt
// ---------------------------------------------------------------------------

fn history_file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join(r"WinRust\settings-nav.txt"))
}

pub(super) fn load_history() -> PageHistory {
    history_file()
        .and_then(|p| {
            use std::io::Read;
            if std::fs::metadata(&p).map_or(true, |m| !m.is_file() || m.len() > 256 * 1024) {
                return None;
            }
            let mut text = String::new();
            std::fs::File::open(p).ok()?.take(256 * 1024).read_to_string(&mut text).ok()?;
            Some(text)
        })
        .map_or_else(PageHistory::default, |text| PageHistory::parse(&text, sn::DEFAULT_RECENT_CAP))
}

/// Atomic: a crash or restart mid-write must not truncate favorites/recents
/// (the old direct write could). %APPDATA% is the user's own, so rename works.
pub(super) fn save_history(history: &PageHistory) {
    use std::io::Write;
    let Some(path) = history_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("txt.tmp");
    let written = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).and_then(|mut f| {
        f.write_all(history.serialize().as_bytes())?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles() -> Vec<String> {
        (0..22).map(|i| format!("Page {i}")).collect()
    }

    fn pages_of(items: &[SideItem]) -> Vec<usize> {
        items
            .iter()
            .filter_map(|item| match item {
                SideItem::Page { page, .. } => Some(*page),
                SideItem::Group(_) => None,
            })
            .collect()
    }

    #[test]
    fn every_page_sits_in_the_sidebar_once_under_a_group_label() {
        let items = sidebar_items(&titles(), &PageHistory::default());
        let mut pages = pages_of(&items);
        assert_eq!(pages.len(), 22);
        pages.sort_unstable();
        assert_eq!(pages, (0..22).collect::<Vec<_>>());
        // a group label comes before its pages, never a page first
        assert!(matches!(items.first(), Some(SideItem::Group(_))));
        assert_eq!(items.iter().filter(|i| matches!(i, SideItem::Group(_))).count(), Category::ALL.len());
    }

    #[test]
    fn favorites_lead_the_sidebar_and_keep_their_group_line() {
        let mut history = PageHistory::default();
        history.toggle_favorite(PageId::Apps);
        let items = sidebar_items(&titles(), &history);
        assert!(matches!(&items[0], SideItem::Group(g) if g == "Избранное"));
        assert!(matches!(&items[1], SideItem::Page { page: 5, fav: true, .. }));
        // Apps still has its own line under its group, marked as a favorite
        assert_eq!(pages_of(&items).iter().filter(|&&p| p == 5).count(), 2);
    }

    #[test]
    fn search_band_is_reserved_above_the_sidebar_viewport() {
        // at every scale the search box (and its field) ends a clear gap
        // above the first sidebar line, and the scroll viewport the paint
        // clips to starts at that line, never inside the search band: the
        // first row can not be half-covered by the search box, at rest or
        // scrolled (the viewport top does not move with the scroll)
        let items = sidebar_items(&titles(), &PageHistory::default());
        for (cw, dpi) in [(940, 96), (700, 96), (1410, 144), (1175, 120), (1880, 192), (480, 96)] {
            let (box_r, edit) = search_rect(cw, dpi);
            let first = side_layout(&items, cw, dpi)[0];
            assert_eq!(first.top, side_viewport_top(dpi), "dpi {dpi}");
            assert!(box_r.bottom + SEARCH_GAP * dpi / 96 <= first.top, "dpi {dpi}: box {} first {}", box_r.bottom, first.top);
            assert!(edit.top >= box_r.top && edit.bottom <= box_r.bottom, "dpi {dpi}");
            // scrolling the active page into view aligns it at or below
            // the viewport top, never under the search band
            for page in [0, 16, 21] {
                let scroll = side_scroll_for(&items, cw, 620 * dpi / 96, dpi, 0, page);
                let rects = side_layout(&items, cw, dpi);
                let at = items.iter().rposition(|i| matches!(i, SideItem::Page { page: pg, .. } if *pg == page)).unwrap();
                assert!(rects[at].top - scroll * dpi / 96 >= side_viewport_top(dpi), "dpi {dpi} page {page}");
            }
        }
    }

    #[test]
    fn search_hits_open_one_page_each() {
        let hits = search_hits("display", &titles(), &PageHistory::default());
        assert!(!hits.is_empty());
        let mut pages: Vec<usize> = hits.iter().map(|h| h.page).collect();
        let n = pages.len();
        pages.sort_unstable();
        pages.dedup();
        assert_eq!(pages.len(), n);
        assert!(search_hits("   ", &titles(), &PageHistory::default()).is_empty());
    }

    #[test]
    fn sidebar_layout_stays_in_the_pane_and_scrolls_to_the_active_page() {
        let items = sidebar_items(&titles(), &PageHistory::default());
        for (cw, dpi) in [(940, 96), (700, 96), (1410, 144), (480, 96)] {
            let rects = side_layout(&items, cw, dpi);
            assert_eq!(rects.len(), items.len());
            for r in &rects {
                assert!(r.left >= 0 && r.right <= side_width(cw, dpi) && r.bottom > r.top);
            }
            assert!(rects.windows(2).all(|w| w[1].top == w[0].bottom));
        }
        // the last page starts below a short window: scrolling to it brings it in
        let (cw, ch, dpi) = (940, 620, 96);
        assert!(side_max_scroll(&items, cw, ch, dpi) > 0);
        let scroll = side_scroll_for(&items, cw, ch, dpi, 0, 21);
        let rects = side_layout(&items, cw, dpi);
        let last = items.iter().rposition(|i| matches!(i, SideItem::Page { page: 21, .. })).unwrap();
        assert!(rects[last].bottom - scroll <= ch && rects[last].top - scroll >= SIDE_TOP);
        // a page already in view does not move the pane
        assert_eq!(side_scroll_for(&items, cw, ch, dpi, 0, 0), 0);
        let (box_r, edit) = search_rect(cw, dpi);
        assert!(box_r.right <= side_width(cw, dpi) && edit.left > box_r.left && edit.right < box_r.right);
    }
}
