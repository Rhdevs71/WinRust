//! Dock folders and groups, custom icons and tray arrangement, as
//! pure logic. A group is one dock tile that opens its items as a
//! list or a grid (the macOS stack / Windows taskbar folder idea);
//! the tray row can sit left, right, or follow the taskbar's own
//! alignment. Config is one tolerant text form; the caller owns
//! painting, launching and reading icon files.
//!
//! Motion lives here too so every surface moves the same way: a
//! group opens by expanding from its tile (scale + fade, items
//! staggered in reading order), never by popping in at full size,
//! and reduced motion collapses all of it to the end state.

/// How an opened group lays its items out.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GroupView {
    /// One row per item, icon left, label beside it.
    #[default]
    List,
    /// Icon tiles in columns, label under each.
    Grid,
}

impl GroupView {
    pub fn as_str(self) -> &'static str {
        match self {
            GroupView::List => "list",
            GroupView::Grid => "grid",
        }
    }
    pub fn parse(v: &str) -> Option<GroupView> {
        match v.trim().to_ascii_lowercase().as_str() {
            "list" => Some(GroupView::List),
            "grid" => Some(GroupView::Grid),
            _ => None,
        }
    }
    pub fn toggled(self) -> GroupView {
        match self {
            GroupView::List => GroupView::Grid,
            GroupView::Grid => GroupView::List,
        }
    }
}

/// One launchable thing inside a group.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DockItem {
    pub label: String,
    /// What to open: a path, a shell address or a URL, verbatim.
    pub target: String,
    /// The user's own icon file for this item; empty = the target's icon.
    pub icon: String,
}

/// One dock tile holding several items.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DockGroup {
    pub name: String,
    pub view: GroupView,
    /// The group's own tile icon; empty = a fan/grid of its items.
    pub icon: String,
    pub items: Vec<DockItem>,
}

impl DockGroup {
    pub fn new(name: &str) -> DockGroup {
        DockGroup { name: sanitize(name), view: GroupView::List, icon: String::new(), items: Vec::new() }
    }

    /// Add an item; the same target twice in one group is one item
    /// (re-adding updates its label/icon instead of duplicating).
    pub fn add(&mut self, item: DockItem) -> bool {
        let item = DockItem { label: sanitize(&item.label), target: item.target.trim().to_string(), icon: valid_icon(&item.icon) };
        if item.target.is_empty() {
            return false;
        }
        if let Some(old) = self.items.iter_mut().find(|i| i.target.eq_ignore_ascii_case(&item.target)) {
            *old = item;
            return false;
        }
        self.items.push(item);
        true
    }

    pub fn remove(&mut self, target: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| !i.target.eq_ignore_ascii_case(target.trim()));
        self.items.len() != before
    }

    /// Move the item at `from` to `to` (drag reorder), clamped.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || self.items.is_empty() {
            return false;
        }
        let item = self.items.remove(from);
        let to = to.min(self.items.len());
        self.items.insert(to, item);
        true
    }

    /// The icons the closed tile previews: its own custom icon when
    /// set, else up to four item icons in order (the fan). Items
    /// without a custom icon contribute nothing here; the painter
    /// falls back to the target's real icon for those slots.
    pub fn preview_icons(&self) -> Vec<&str> {
        if !self.icon.is_empty() {
            return vec![self.icon.as_str()];
        }
        self.items.iter().map(|i| i.icon.as_str()).filter(|s| !s.is_empty()).take(4).collect()
    }
}

/// Free text that survives the `|` field encoding and one-line files.
pub fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '|' | '=' | '\n' | '\r')).collect::<String>().trim().chars().take(64).collect()
}

/// A custom icon path worth keeping: an image/icon file, no separators
/// that would break the config line. Anything else becomes empty
/// (fall back to the target's own icon) instead of a broken tile.
pub fn valid_icon(path: &str) -> String {
    let p = path.trim();
    let lower = p.to_ascii_lowercase();
    let ok = [".png", ".ico", ".jpg", ".jpeg", ".bmp", ".svg"].iter().any(|e| lower.ends_with(e));
    if ok && !p.contains(['|', '\n', '\r']) {
        p.to_string()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------- layout

/// The popup size for an opened group and whether it must scroll.
/// `cell` is one item's tile (grid) or row height (list); the caller
/// passes its scaled sizes. Grid columns cap at `max_cols`, list rows
/// cap at `max_rows`; past the cap the popup stops growing and scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GroupLayout {
    pub w: i32,
    pub h: i32,
    pub cols: usize,
    pub rows: usize,
    pub scrolls: bool,
}

pub fn group_layout(view: GroupView, count: usize, cell_w: i32, cell_h: i32, gap: i32, pad: i32, max_cols: usize, max_rows: usize) -> GroupLayout {
    let count = count.max(1);
    let (cols, rows) = match view {
        GroupView::List => (1, count),
        GroupView::Grid => {
            // near-square, but never wider than the cap
            let cols = ((count as f32).sqrt().ceil() as usize).clamp(1, max_cols.max(1)).min(count);
            (cols, count.div_ceil(cols))
        }
    };
    let shown_rows = rows.min(max_rows.max(1));
    GroupLayout {
        w: pad * 2 + cols as i32 * cell_w + (cols as i32 - 1).max(0) * gap,
        h: pad * 2 + shown_rows as i32 * cell_h + (shown_rows as i32 - 1).max(0) * gap,
        cols,
        rows,
        scrolls: rows > shown_rows,
    }
}

/// Where item `index` sits in the opened group, as `(col, row)`.
pub fn cell_of(view: GroupView, index: usize, cols: usize) -> (usize, usize) {
    match view {
        GroupView::List => (0, index),
        GroupView::Grid => {
            let cols = cols.max(1);
            (index % cols, index / cols)
        }
    }
}

// ---------------------------------------------------------------- tray arrangement

/// Where the tray / status cluster sits in the bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TrayArrange {
    Left,
    #[default]
    Right,
    /// Wherever the taskbar alignment puts its own tray: left-aligned
    /// taskbar keeps the tray right, centred keeps it right too, and a
    /// left-side vertical bar puts it at the end (bottom). Resolved by
    /// [`TrayArrange::resolve`] against the bar's own side.
    FollowTaskbar,
}

impl TrayArrange {
    pub const ALL: [TrayArrange; 3] = [TrayArrange::Left, TrayArrange::Right, TrayArrange::FollowTaskbar];

    pub fn as_str(self) -> &'static str {
        match self {
            TrayArrange::Left => "left",
            TrayArrange::Right => "right",
            TrayArrange::FollowTaskbar => "follow-taskbar",
        }
    }
    pub fn parse(v: &str) -> Option<TrayArrange> {
        match v.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "left" => Some(TrayArrange::Left),
            "right" => Some(TrayArrange::Right),
            "follow-taskbar" | "follow" => Some(TrayArrange::FollowTaskbar),
            _ => None,
        }
    }

    /// The concrete end of the bar: `Left` is the start, `Right` the
    /// end. Following the taskbar means the end opposite the start
    /// cluster: a bottom/top bar's tray is at the right, a left bar's
    /// at the bottom (still the end), a right bar's at the bottom too.
    /// Only an explicit `Left` moves it to the start.
    pub fn resolve(self) -> TrayArrange {
        match self {
            TrayArrange::Left => TrayArrange::Left,
            _ => TrayArrange::Right,
        }
    }
}

/// Order tray entries after a drag: move `from` to `to`, clamped, and
/// report whether anything changed (so the caller only then saves).
pub fn tray_reorder<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || items.is_empty() {
        return false;
    }
    let to = to.min(items.len() - 1);
    if to == from {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

/// Split bar entries into the start cluster and the end cluster for a
/// tray arrangement: with the tray on the left it leads, on the right
/// it trails; the app buttons keep their relative order either way.
pub fn arrange_clusters<'a, T>(apps: &'a [T], tray: &'a [T], arrange: TrayArrange) -> (Vec<&'a T>, Vec<&'a T>) {
    match arrange.resolve() {
        TrayArrange::Left => (tray.iter().collect(), apps.iter().collect()),
        _ => (apps.iter().collect(), tray.iter().collect()),
    }
}

// ---------------------------------------------------------------- motion

/// Ease-out cubic, clamped: fast start, soft landing, no overshoot
/// past the end state (a group popup must not bounce over its tile).
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far an opening group has expanded at `elapsed_ms` of a
/// `duration_ms` open: 0 at the tile, 1 fully open. Reduced motion
/// (or a zero duration) is the end state at once.
pub fn expand_progress(elapsed_ms: u32, duration_ms: u32, reduced_motion: bool) -> f32 {
    if reduced_motion || duration_ms == 0 {
        return 1.0;
    }
    ease_out(elapsed_ms as f32 / duration_ms as f32)
}

/// The scale and opacity an opening group paints at: it grows from
/// the tile's size toward full and fades in over the first half, so
/// it reads as coming out of the tile, not appearing beside it.
pub fn expand_transform(progress: f32) -> (f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    (0.72 + 0.28 * p, (p * 2.0).min(1.0))
}

/// When item `index` starts its own fade/slide inside the opening
/// group: reading order, capped so a big group does not crawl.
pub fn stagger_delay_ms(index: usize, reduced_motion: bool) -> u32 {
    if reduced_motion {
        0
    } else {
        (index.min(11) as u32) * 18
    }
}

/// Dock magnification for one tile: `distance` in tile widths from
/// the pointer, `max_scale` at the centre, easing to 1 at the edge
/// of the wave. Reduced motion keeps every tile at 1.
pub fn magnify(distance_tiles: f32, max_scale: f32, reduced_motion: bool) -> f32 {
    if reduced_motion || !distance_tiles.is_finite() {
        return 1.0;
    }
    let d = distance_tiles.abs();
    if d >= 2.5 {
        return 1.0;
    }
    let fall = (1.0 - d / 2.5).powi(2);
    1.0 + (max_scale.clamp(1.0, 2.0) - 1.0) * fall
}

// ---------------------------------------------------------------- tile behaviour

/// Which screen edge the dock sits on. Folder popups open away from
/// that edge; the tray arrangement is independent of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DockPosition {
    #[default]
    Bottom,
    Left,
    Right,
}

impl DockPosition {
    pub const ALL: [DockPosition; 3] = [DockPosition::Bottom, DockPosition::Left, DockPosition::Right];
    pub fn as_str(self) -> &'static str {
        match self {
            DockPosition::Bottom => "bottom",
            DockPosition::Left => "left",
            DockPosition::Right => "right",
        }
    }
    pub fn parse(v: &str) -> Option<DockPosition> {
        DockPosition::ALL.into_iter().find(|p| p.as_str() == v.trim().to_ascii_lowercase())
    }
    /// True for a vertical dock: tiles stack, groups open sideways,
    /// indicator dots sit beside the tile instead of under it.
    pub fn vertical(self) -> bool {
        self != DockPosition::Bottom
    }
}

/// How a hovered tile grows. `InPlace` is the default: the pointed
/// icon enlarges where it stands and no neighbour moves, so the row
/// never shoves targets out from under the pointer. `Wave` is the
/// classic falloff ([`magnify`]) for those who want it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MagnifyMode {
    #[default]
    InPlace,
    Wave,
}

/// The scale tile `index` paints at while `hovered` is pointed at,
/// and how far its layout slot shifts. In-place: only the hovered
/// tile scales and nothing shifts, ever. Wave: neighbours scale by
/// distance and the row spreads (the caller lays out by scale).
pub fn tile_scale(mode: MagnifyMode, index: usize, hovered: Option<usize>, max_scale: f32, reduced_motion: bool) -> (f32, i32) {
    let Some(h) = hovered else { return (1.0, 0) };
    match mode {
        MagnifyMode::InPlace => {
            if index == h && !reduced_motion {
                (max_scale.clamp(1.0, 2.0), 0)
            } else {
                (1.0, 0)
            }
        }
        MagnifyMode::Wave => (magnify(index as f32 - h as f32, max_scale, reduced_motion), 0),
    }
}

/// Indicator dots under a tile: one per open window, at most three,
/// so "many windows" reads at a glance without counting. Returns the
/// dot count and each dot's centre offset from the tile centre.
pub fn indicator_dots(windows: usize, spacing: i32) -> Vec<i32> {
    let n = windows.min(3) as i32;
    (0..n).map(|i| (i * 2 - (n - 1)) * spacing.max(1) / 2).collect()
}

/// The tooltip pill over a hovered tile: the name, then its state
/// after a middle dot ("Terminal · Open", "Files · 3 windows",
/// "Music · Pinned"), in the current language. A closed unpinned
/// tile is just its name.
pub fn tooltip_text(name: &str, windows: usize, pinned: bool) -> String {
    let name = name.trim();
    match windows {
        0 if pinned => format!("{name} · {}", crate::t!("Закреплено", "Pinned", ja: "ピン留め済み", pt: "Fixado", zh: "已固定", cs: "Připnuto", es: "Fijado", de: "Angeheftet", fr: "Épinglé", tr: "Sabitlendi", tw: "已釘選", ko: "고정됨", id: "Disematkan")),
        0 => name.to_string(),
        1 => format!("{name} · {}", crate::t!("Открыто", "Open", ja: "起動中", pt: "Aberto", zh: "已打开", cs: "Otevřeno", es: "Abierto", de: "Geöffnet", fr: "Ouvert", tr: "Açık", tw: "已開啟", ko: "열림", id: "Terbuka")),
        n => format!("{name} · {n} {}", windows_word(n)),
    }
}

/// The word after a window count of two or more, with the Russian
/// and Czech plurals ("3 окна", "5 окон"; "3 okna", "5 oken").
fn windows_word(n: usize) -> &'static str {
    use crate::Lang;
    match crate::lang!() {
        Lang::En => "windows",
        Lang::Ru => match (n % 10, n % 100) {
            (1, x) if x != 11 => "окно",
            (2..=4, x) if !(12..=14).contains(&x) => "окна",
            _ => "окон",
        },
        Lang::Ja => "ウィンドウ",
        Lang::Pt => "janelas",
        Lang::Zh => "个窗口",
        Lang::Cs => if (2..=4).contains(&n) { "okna" } else { "oken" },
        Lang::Es => "ventanas",
        Lang::De => "Fenster",
        Lang::Fr => "fenêtres",
        Lang::Tr => "pencere",
        Lang::ZhTw => "個視窗",
        Lang::Ko => "개 창",
        Lang::Id => "jendela",
    }
}

/// Whether the tooltip may show yet: it waits out a short hover so
/// sweeping across the dock does not flash a pill per tile, and it
/// hides the moment the pointer leaves.
pub fn tooltip_visible(hovered_ms: u32, delay_ms: u32) -> bool {
    hovered_ms >= delay_ms.min(2000)
}

/// The live window-preview size for a hovered tile: the window's own
/// aspect fitted into the preview box, never upscaled past it and
/// never degenerate, so previews of portrait and ultrawide windows
/// both stay readable.
pub fn preview_size(window_w: i32, window_h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    if window_w <= 0 || window_h <= 0 || max_w <= 0 || max_h <= 0 {
        return (0, 0);
    }
    let scale = (max_w as f32 / window_w as f32).min(max_h as f32 / window_h as f32).min(1.0);
    (((window_w as f32 * scale).round() as i32).max(1), ((window_h as f32 * scale).round() as i32).max(1))
}

// ---------------------------------------------------------------- config text

/// Groups as tolerant text, one group and its items per block:
///
/// ```text
/// group=Kerja|view=grid|icon=C:\icons\kerja.png
/// item=Kerja|Editor|C:\Apps\editor.exe|
/// tray=left
/// ```
///
/// Unknown lines are ignored, a broken view falls back to list, an
/// item naming a group that was never declared creates it (so a
/// half-written file still shows its items).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DockGroups {
    pub groups: Vec<DockGroup>,
    pub tray: TrayArrange,
}

impl DockGroups {
    pub fn group_mut(&mut self, name: &str) -> &mut DockGroup {
        if let Some(i) = self.groups.iter().position(|g| g.name.eq_ignore_ascii_case(name.trim())) {
            return &mut self.groups[i];
        }
        self.groups.push(DockGroup::new(name));
        self.groups.last_mut().unwrap()
    }

    pub fn parse(text: &str) -> DockGroups {
        let mut out = DockGroups::default();
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("group=") {
                let mut parts = rest.split('|');
                let name = sanitize(parts.next().unwrap_or(""));
                if name.is_empty() {
                    continue;
                }
                let g = out.group_mut(&name);
                for part in parts {
                    if let Some(v) = part.strip_prefix("view=") {
                        g.view = GroupView::parse(v).unwrap_or_default();
                    } else if let Some(v) = part.strip_prefix("icon=") {
                        g.icon = valid_icon(v);
                    }
                }
            } else if let Some(rest) = line.strip_prefix("item=") {
                let parts: Vec<&str> = rest.split('|').collect();
                if parts.len() < 3 {
                    continue;
                }
                let (group, label, target) = (parts[0], parts[1], parts[2]);
                let icon = parts.get(3).copied().unwrap_or("");
                if sanitize(group).is_empty() {
                    continue;
                }
                out.group_mut(group).add(DockItem { label: label.to_string(), target: target.to_string(), icon: icon.to_string() });
            } else if let Some(v) = line.strip_prefix("tray=") {
                out.tray = TrayArrange::parse(v).unwrap_or_default();
            }
        }
        out
    }

    pub fn format(&self) -> String {
        let mut out = format!("tray={}\n", self.tray.as_str());
        for g in &self.groups {
            out.push_str(&format!("group={}|view={}|icon={}\n", sanitize(&g.name), g.view.as_str(), valid_icon(&g.icon)));
            for i in &g.items {
                out.push_str(&format!("item={}|{}|{}|{}\n", sanitize(&g.name), sanitize(&i.label), i.target.trim(), valid_icon(&i.icon)));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, target: &str) -> DockItem {
        DockItem { label: label.into(), target: target.into(), icon: String::new() }
    }

    #[test]
    fn group_items_dedupe_move_and_preview() {
        let mut g = DockGroup::new("Kerja");
        assert!(g.add(item("Editor", r"C:\Apps\editor.exe")));
        assert!(g.add(DockItem { label: "Chat".into(), target: "https://chat.example".into(), icon: r"C:\i\chat.png".into() }));
        assert!(!g.add(item("Editor lagi", r"c:\apps\EDITOR.exe"))); // same target: update, not duplicate
        assert_eq!(g.items.len(), 2);
        assert_eq!(g.items[0].label, "Editor lagi");
        assert!(g.move_item(1, 0));
        assert_eq!(g.items[0].label, "Chat");
        assert!(!g.move_item(9, 0));
        assert_eq!(g.preview_icons(), vec![r"C:\i\chat.png"]);
        g.icon = r"C:\i\kerja.png".into();
        assert_eq!(g.preview_icons(), vec![r"C:\i\kerja.png"]); // the group's own icon wins
        assert!(g.remove("https://chat.example"));
        assert!(!g.remove("https://chat.example"));
        assert_eq!(valid_icon(r"C:\i\x.txt"), "");
        assert_eq!(valid_icon(r"C:\i\x.PNG"), r"C:\i\x.PNG");
    }

    #[test]
    fn list_and_grid_layouts_cap_and_scroll() {
        let list = group_layout(GroupView::List, 5, 220, 36, 4, 8, 4, 8);
        assert_eq!((list.cols, list.rows, list.scrolls), (1, 5, false));
        assert_eq!(list.h, 16 + 5 * 36 + 4 * 4);
        let grid = group_layout(GroupView::Grid, 9, 72, 84, 6, 10, 4, 3);
        assert_eq!((grid.cols, grid.rows), (3, 3));
        let big = group_layout(GroupView::Grid, 40, 72, 84, 6, 10, 4, 3);
        assert_eq!(big.cols, 4);
        assert!(big.scrolls);
        assert_eq!(big.h, 20 + 3 * 84 + 2 * 6); // stops growing at the cap
        assert_eq!(cell_of(GroupView::Grid, 5, 3), (2, 1));
        assert_eq!(cell_of(GroupView::List, 5, 3), (0, 5));
        assert_eq!(GroupView::List.toggled(), GroupView::Grid);
    }

    #[test]
    fn tray_arrange_resolves_and_reorders() {
        assert_eq!(TrayArrange::parse("follow"), Some(TrayArrange::FollowTaskbar));
        assert_eq!(TrayArrange::FollowTaskbar.resolve(), TrayArrange::Right);
        assert_eq!(TrayArrange::Left.resolve(), TrayArrange::Left);
        let apps = vec!["a", "b"];
        let tray = vec!["net", "sound"];
        let (start, end) = arrange_clusters(&apps, &tray, TrayArrange::Left);
        assert_eq!(start, vec![&"net", &"sound"]);
        assert_eq!(end, vec![&"a", &"b"]);
        let (start, end) = arrange_clusters(&apps, &tray, TrayArrange::FollowTaskbar);
        assert_eq!(start, vec![&"a", &"b"]);
        assert_eq!(end, vec![&"net", &"sound"]);
        let mut v = vec![1, 2, 3];
        assert!(tray_reorder(&mut v, 0, 2));
        assert_eq!(v, vec![2, 3, 1]);
        assert!(!tray_reorder(&mut v, 1, 1));
    }

    #[test]
    fn motion_expands_from_the_tile_and_reduced_motion_is_instant() {
        assert_eq!(expand_progress(0, 220, false), 0.0);
        assert_eq!(expand_progress(220, 220, false), 1.0);
        assert_eq!(expand_progress(0, 220, true), 1.0);
        let (scale0, alpha0) = expand_transform(0.0);
        assert!(scale0 < 1.0 && alpha0 == 0.0);
        assert_eq!(expand_transform(1.0), (1.0, 1.0));
        assert_eq!(stagger_delay_ms(3, false), 54);
        assert_eq!(stagger_delay_ms(99, false), 11 * 18);
        assert_eq!(stagger_delay_ms(3, true), 0);
        assert!(magnify(0.0, 1.6, false) > magnify(1.0, 1.6, false));
        assert_eq!(magnify(3.0, 1.6, false), 1.0);
        assert_eq!(magnify(0.0, 1.6, true), 1.0);
    }

    #[test]
    fn in_place_magnify_never_moves_neighbours_and_dots_cap_at_three() {
        assert_eq!(tile_scale(MagnifyMode::InPlace, 2, Some(2), 1.5, false), (1.5, 0));
        assert_eq!(tile_scale(MagnifyMode::InPlace, 3, Some(2), 1.5, false), (1.0, 0));
        assert_eq!(tile_scale(MagnifyMode::InPlace, 2, Some(2), 1.5, true), (1.0, 0));
        assert!(tile_scale(MagnifyMode::Wave, 3, Some(2), 1.5, false).0 > 1.0);
        assert_eq!(tile_scale(MagnifyMode::Wave, 2, None, 1.5, false), (1.0, 0));
        assert_eq!(indicator_dots(0, 8), Vec::<i32>::new());
        assert_eq!(indicator_dots(1, 8), vec![0]);
        assert_eq!(indicator_dots(2, 8), vec![-4, 4]);
        assert_eq!(indicator_dots(9, 8), vec![-8, 0, 8]); // at most three
        assert_eq!(DockPosition::parse("left"), Some(DockPosition::Left));
        assert!(DockPosition::Right.vertical() && !DockPosition::Bottom.vertical());
    }

    #[test]
    fn tooltip_pill_names_the_state_and_waits_out_the_sweep() {
        // unit tests speak Russian (lang!()); the Indonesian words are
        // the id: arms of the same texts
        assert_eq!(tooltip_text("Terminal", 1, false), "Terminal · Открыто");
        assert_eq!(tooltip_text("Files", 3, true), "Files · 3 окна");
        assert_eq!(tooltip_text("Files", 5, true), "Files · 5 окон");
        assert_eq!(tooltip_text("Music", 0, true), "Music · Закреплено");
        assert_eq!(tooltip_text("Music", 0, false), "Music");
        assert!(!tooltip_visible(200, 450));
        assert!(tooltip_visible(450, 450));
        assert_eq!(preview_size(1920, 1080, 320, 200), (320, 180));
        assert_eq!(preview_size(400, 900, 320, 200), (89, 200));
        assert_eq!(preview_size(100, 50, 320, 200), (100, 50)); // never upscaled
        assert_eq!(preview_size(0, 50, 320, 200), (0, 0));
    }

    #[test]
    fn config_round_trips_and_tolerates_damage() {
        let text = "tray=left\ngroup=Kerja|view=grid|icon=C:\\i\\kerja.png\nitem=Kerja|Editor|C:\\Apps\\editor.exe|\nitem=Hantu|Sendiri|C:\\x.exe|C:\\i\\x.ico\nasing=1\ngroup=Rusak|view=ngawur\n";
        let cfg = DockGroups::parse(text);
        assert_eq!(cfg.tray, TrayArrange::Left);
        assert_eq!(cfg.groups.len(), 3); // Kerja, Hantu (from its item), Rusak
        assert_eq!(cfg.groups[0].view, GroupView::Grid);
        assert_eq!(cfg.groups[2].view, GroupView::List); // broken view falls back
        assert_eq!(DockGroups::parse(&cfg.format()), cfg);
    }
}
