//! Fase 6 pure logic: batch-rename planning, in-folder search matching, the job queue's
//! ordering rules, split-view layout persistence, the wallpaper slideshow's due step and
//! the listing icon priority. No Windows calls here, so every rule is unit-tested.

use std::collections::HashSet;

// ---------- batch rename ----------

#[derive(Clone, Default, PartialEq, Debug)]
pub struct RenameOpts {
    pub prefix: String,
    pub suffix: String,
    pub find: String,
    pub replace: String,
    pub number: bool,
    pub start: u64,
    pub digits: usize,
    /// Whole-name template with {name} {ext} {n} {n:3}; empty = prefix/suffix/find rules.
    /// Without {ext} the original extension is appended, so it is never lost by accident.
    pub template: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RenameIssue {
    Invalid,   // bad characters, a reserved name, or an empty result
    Duplicate, // two planned names collide (case-insensitively)
    Exists,    // the target is taken by something outside the rename set
    Unchanged, // the name stays as it is: skipped, not an error
}

#[derive(Clone, PartialEq, Debug)]
pub struct Planned {
    pub old: String,
    pub new: String,
    pub issue: Option<RenameIssue>,
}

impl Planned {
    pub fn blocking(&self) -> bool {
        matches!(self.issue, Some(RenameIssue::Invalid | RenameIssue::Duplicate | RenameIssue::Exists))
    }
}

/// (stem, extension with its dot) of a file name; folders and dotfiles keep the whole name as stem.
pub fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(0) | None => (name, ""),
        Some(i) => (&name[..i], &name[i..]),
    }
}

pub fn invalid_name(name: &str) -> bool {
    if name.is_empty() || name.ends_with(['.', ' ']) || name.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'..='\u{1f}')) {
        return true;
    }
    let stem = split_ext(name, false).0.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0')
}

/// Case-insensitive replace of every `find` in `s` (an empty `find` changes nothing).
fn replace_ci(s: &str, find: &str, replace: &str) -> String {
    if find.is_empty() {
        return s.to_string();
    }
    let (hay, needle) = (s.to_lowercase(), find.to_lowercase());
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while let Some(rel) = hay[at..].find(&needle) {
        let hit = at + rel;
        out.push_str(&s[at..hit]);
        out.push_str(replace);
        at = hit + needle.len();
    }
    out.push_str(&s[at..]);
    out
}

fn numbered(opts: &RenameOpts, i: usize, digits: usize) -> String {
    format!("{:0width$}", opts.start + i as u64, width = digits.max(1))
}

/// One planned name from the template: {name} stem, {ext} extension without the dot,
/// {n} / {n:3} the sequence number (zero-padded to the given width).
fn from_template(template: &str, stem: &str, ext: &str, opts: &RenameOpts, i: usize) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let token = &rest[open + 1..open + close];
        match token {
            "name" => out.push_str(stem),
            "ext" => out.push_str(ext.strip_prefix('.').unwrap_or(ext)),
            "n" => out.push_str(&numbered(opts, i, opts.digits)),
            _ => match token.strip_prefix("n:").and_then(|d| d.parse::<usize>().ok()) {
                Some(d) => out.push_str(&numbered(opts, i, d.clamp(1, 12))),
                None => out.push_str(&rest[open..=open + close]), // an unknown token stays visible in the preview
            },
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    if !template.contains("{ext}") {
        out.push_str(ext);
    }
    out
}

/// Plans a batch rename. `items` are (name, is_dir) in display order; `existing` holds every
/// name already in the folder, lowercased. A target that is another item's old name is fine
/// (the executor renames through temporary names, so swaps work); a target taken by anything
/// else, or planned twice, is reported per row instead of failing halfway.
pub fn plan_rename(items: &[(String, bool)], existing: &HashSet<String>, opts: &RenameOpts) -> Vec<Planned> {
    let olds: HashSet<String> = items.iter().map(|(n, _)| n.to_lowercase()).collect();
    let mut planned: Vec<Planned> = items
        .iter()
        .enumerate()
        .map(|(i, (name, is_dir))| {
            let (stem, ext) = split_ext(name, *is_dir);
            let new = if !opts.template.trim().is_empty() {
                from_template(opts.template.trim(), stem, ext, opts, i)
            } else {
                let mut s = replace_ci(stem, &opts.find, &opts.replace);
                s = format!("{}{}{}", opts.prefix, s, opts.suffix);
                if opts.number {
                    s = format!("{} {}", s.trim_end(), numbered(opts, i, opts.digits));
                }
                format!("{s}{ext}")
            };
            let issue = if invalid_name(&new) {
                Some(RenameIssue::Invalid)
            } else if new == *name {
                Some(RenameIssue::Unchanged)
            } else if existing.contains(&new.to_lowercase()) && !olds.contains(&new.to_lowercase()) {
                Some(RenameIssue::Exists)
            } else {
                None
            };
            Planned { old: name.clone(), new, issue }
        })
        .collect();
    // duplicates among the planned targets (an unchanged row keeping its own name is not one)
    let mut seen: HashSet<String> = HashSet::new();
    let mut dup: HashSet<String> = HashSet::new();
    for p in &planned {
        if p.issue == Some(RenameIssue::Unchanged) {
            continue;
        }
        if !seen.insert(p.new.to_lowercase()) {
            dup.insert(p.new.to_lowercase());
        }
    }
    for p in &mut planned {
        if p.issue.is_none() && dup.contains(&p.new.to_lowercase()) {
            p.issue = Some(RenameIssue::Duplicate);
        }
    }
    planned
}

// ---------- in-folder search ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchMode {
    Name,
    Content,
    Both,
}

/// `isi:`/`content:` searches file contents, `nama:`/`name:` names only,
/// `semua:`/`both:` both; a plain query keeps the old behaviour (the caller decides).
pub fn parse_query(q: &str) -> (Option<SearchMode>, &str) {
    let lower = q.to_lowercase();
    for (prefix, mode) in [
        ("isi:", SearchMode::Content),
        ("content:", SearchMode::Content),
        ("nama:", SearchMode::Name),
        ("name:", SearchMode::Name),
        ("semua:", SearchMode::Both),
        ("both:", SearchMode::Both),
    ] {
        if lower.starts_with(prefix) {
            return (Some(mode), q[prefix.len()..].trim());
        }
    }
    (None, q.trim())
}

pub fn name_matches(name: &str, q_lower: &str, alt_lower: &str) -> bool {
    let name = name.to_lowercase();
    name.contains(q_lower) || (!alt_lower.is_empty() && alt_lower != q_lower && name.contains(alt_lower))
}

/// Files bigger than this are never opened for a content search.
pub const CONTENT_MAX: u64 = 2 << 20;

const TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "rs", "toml", "json", "jsonc", "xml", "html", "htm", "css", "scss", "js", "mjs", "ts", "tsx", "jsx",
    "py", "c", "h", "cpp", "hpp", "cs", "java", "kt", "kts", "go", "rb", "php", "sh", "bash", "zsh", "ps1", "bat", "cmd", "ini",
    "cfg", "conf", "log", "csv", "tsv", "yaml", "yml", "sql", "lua", "pl", "r", "swift", "scala", "hs", "ml", "ex", "exs", "erl",
    "clj", "groovy", "gradle", "properties", "env", "gitignore", "dockerfile", "makefile", "cmake", "asm", "s", "vhd", "vue",
    "svelte", "astro", "tex", "bib", "org", "rst", "adoc", "diff", "patch", "reg", "inf", "nfo", "srt", "vtt", "ass",
];

pub fn content_worth(ext: &str, size: u64) -> bool {
    size > 0 && size <= CONTENT_MAX && (ext.is_empty() || TEXT_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// Whether `bytes` hold `q` as text: UTF-8 (lossy) or UTF-16LE (BOM, or the zero-high-byte
/// pattern of plain ASCII in UTF-16). Binary content (NUL bytes that are not UTF-16) never matches.
pub fn content_matches(bytes: &[u8], q: &str) -> bool {
    let q = q.trim().to_lowercase();
    if q.is_empty() || bytes.is_empty() {
        return false;
    }
    let head = &bytes[..bytes.len().min(8192)];
    let odd: Vec<u8> = head.iter().skip(1).step_by(2).take(64).copied().collect();
    let utf16 = head.starts_with(&[0xFF, 0xFE])
        || (odd.len() >= 4 && odd.iter().filter(|&&b| b == 0).count() * 2 >= odd.len());
    if utf16 {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units).to_lowercase().contains(&q);
    }
    if head.contains(&0) {
        return false; // binary: a substring hit in it would be noise
    }
    String::from_utf8_lossy(bytes).to_lowercase().contains(&q)
}

// ---------- job queue ordering ----------

/// Index of the next job to run: the first queued job that is not paused. A paused job keeps
/// its place; later jobs may pass it (that is what pausing one job of a queue means).
pub fn next_runnable(paused: &[bool]) -> Option<usize> {
    paused.iter().position(|p| !p)
}

// ---------- split view layout ----------

#[derive(Clone, PartialEq, Debug)]
pub struct SplitLayout {
    pub on: bool,
    pub ratio_permille: u16, // the left pane's share of the width, 200..=800
    pub other_dir: String,
}

impl Default for SplitLayout {
    fn default() -> Self {
        SplitLayout { on: false, ratio_permille: 500, other_dir: String::new() }
    }
}

impl SplitLayout {
    pub fn parse(text: &str) -> SplitLayout {
        let mut lay = SplitLayout::default();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "on" => lay.on = v.trim() == "1",
                    "ratio" => lay.ratio_permille = v.trim().parse::<u16>().unwrap_or(500).clamp(200, 800),
                    "other" => lay.other_dir = v.to_string(),
                    _ => {}
                }
            }
        }
        lay
    }

    pub fn text(&self) -> String {
        format!("on={}\nratio={}\nother={}\n", self.on as u8, self.ratio_permille.clamp(200, 800), self.other_dir)
    }
}

/// (left x, left width, right x, right width) for a split of the area x..x+w with a `gap` divider.
pub fn split_rects(x: i32, w: i32, ratio_permille: u16, gap: i32) -> (i32, i32, i32, i32) {
    let usable = (w - gap).max(0);
    let left_w = (usable as i64 * ratio_permille.clamp(200, 800) as i64 / 1000) as i32;
    (x, left_w, x + left_w + gap, (usable - left_w).max(0))
}

// ---------- wallpaper slideshow host ----------

/// The slideshow step due at `now_unix`, when it differs from the last applied one and
/// nothing blocks it (a fullscreen app, the display off, a live wallpaper running).
pub fn slideshow_due(now_unix: u64, interval_secs: u32, last_step: Option<u64>, blocked: bool) -> Option<u64> {
    if blocked || interval_secs == 0 {
        return None;
    }
    let step = now_unix / interval_secs as u64;
    (last_step != Some(step)).then_some(step)
}

/// Whether a window rectangle covers a monitor rectangle (a fullscreen app or game),
/// with a small tolerance for borders that overshoot by a pixel or two.
pub fn covers(win: (i32, i32, i32, i32), mon: (i32, i32, i32, i32)) -> bool {
    let tol = 2;
    win.0 <= mon.0 + tol && win.1 <= mon.1 + tol && win.2 >= mon.2 - tol && win.3 >= mon.3 - tol
}

// ---------- listing icon priority ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconSource {
    UserCustom, // %ProgramData%\WinRust\icons\<name>.png
    Variant,    // the WinRust drawn variant inside a WinRust program's own exe
    App,        // the shell's icon for the file
}

pub fn icon_source(has_custom: bool, has_variant: bool) -> IconSource {
    if has_custom {
        IconSource::UserCustom
    } else if has_variant {
        IconSource::Variant
    } else {
        IconSource::App
    }
}

/// The variant-icon resource id inside a WinRust program's exe, by file stem
/// (scripts/make-icons.mjs: every program carries its own at id 1, the wintools at 1..8).
pub fn variant_resource_id(stem: &str) -> Option<u16> {
    Some(match stem.to_ascii_lowercase().as_str() {
        "rust-explorer" | "topbar" | "rust-settings" | "wiztree" | "photoview" | "rtaskmgr" | "rust-search" | "plugin-launcher" | "notepad" => 1,
        "calc" => 2,
        "regedit" => 3,
        "events" => 4,
        "devices" => 5,
        "disks" => 6,
        "player" => 7,
        "notify" => 8,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_lowercase()).collect()
    }

    #[test]
    fn rename_numbering_prefix_suffix_and_replace() {
        let items = vec![("foto lama.jpg".into(), false), ("foto baru.jpg".into(), false)];
        let opts = RenameOpts { prefix: "liburan-".into(), find: "foto".into(), replace: "img".into(), number: true, start: 7, digits: 3, ..Default::default() };
        let plan = plan_rename(&items, &existing(&["foto lama.jpg", "foto baru.jpg"]), &opts);
        assert_eq!(plan[0].new, "liburan-img lama 007.jpg");
        assert_eq!(plan[1].new, "liburan-img baru 008.jpg");
        assert!(plan.iter().all(|p| p.issue.is_none()));
    }

    #[test]
    fn rename_template_keeps_extension_and_pads() {
        let items = vec![("a.txt".into(), false), ("b.md".into(), false), ("folder".into(), true)];
        let opts = RenameOpts { template: "bab-{n:2}-{name}".into(), start: 1, ..Default::default() };
        let plan = plan_rename(&items, &existing(&["a.txt", "b.md", "folder"]), &opts);
        assert_eq!(plan[0].new, "bab-01-a.txt");
        assert_eq!(plan[1].new, "bab-02-b.md");
        assert_eq!(plan[2].new, "bab-03-folder");
        let opts = RenameOpts { template: "{name}.{ext}.bak".into(), ..Default::default() };
        assert_eq!(plan_rename(&items[..1], &existing(&["a.txt"]), &opts)[0].new, "a.txt.bak");
    }

    #[test]
    fn rename_conflicts_are_reported_per_row() {
        // duplicate targets
        let items = vec![("a.txt".into(), false), ("b.txt".into(), false)];
        let opts = RenameOpts { template: "sama".into(), ..Default::default() };
        let plan = plan_rename(&items, &existing(&["a.txt", "b.txt"]), &opts);
        assert!(plan.iter().all(|p| p.issue == Some(RenameIssue::Duplicate) && p.blocking()));
        // taken by a file outside the set
        let opts = RenameOpts { template: "c".into(), ..Default::default() };
        let plan = plan_rename(&items[..1], &existing(&["a.txt", "c.txt"]), &opts);
        assert_eq!(plan[0].issue, Some(RenameIssue::Exists));
        // a swap inside the set is allowed (temporary names make it work)
        let opts = RenameOpts { find: "a".into(), replace: "b".into(), ..Default::default() };
        let plan = plan_rename(&items[..1], &existing(&["a.txt", "b.txt"]), &opts);
        assert_eq!(plan[0].issue, Some(RenameIssue::Exists), "b.txt is outside a one-item set");
        let swap = vec![("a.txt".into(), false), ("b.txt".into(), false)];
        let opts = RenameOpts { template: "{name}x".into(), ..Default::default() };
        assert!(plan_rename(&swap, &existing(&["a.txt", "b.txt"]), &opts).iter().all(|p| p.issue.is_none()));
        // invalid and unchanged
        let opts = RenameOpts { prefix: "a/b".into(), ..Default::default() };
        assert_eq!(plan_rename(&items[..1], &existing(&["a.txt"]), &opts)[0].issue, Some(RenameIssue::Invalid));
        let plan = plan_rename(&items[..1], &existing(&["a.txt"]), &RenameOpts::default());
        assert_eq!(plan[0].issue, Some(RenameIssue::Unchanged));
        assert!(!plan[0].blocking());
        assert!(invalid_name("CON.txt") && invalid_name("nama.") && !invalid_name("console.txt"));
    }

    #[test]
    fn search_query_modes_and_matching() {
        assert_eq!(parse_query("isi: halo"), (Some(SearchMode::Content), "halo"));
        assert_eq!(parse_query("Content:Halo"), (Some(SearchMode::Content), "Halo"));
        assert_eq!(parse_query("nama: foto"), (Some(SearchMode::Name), "foto"));
        assert_eq!(parse_query("semua: x"), (Some(SearchMode::Both), "x"));
        assert_eq!(parse_query("foto"), (None, "foto"));
        assert!(name_matches("Foto Liburan.JPG", "liburan", ""));
        assert!(name_matches("документы.txt", "ljrevtyn", "документ"));
        assert!(!name_matches("foto.jpg", "video", ""));
        assert!(content_worth("txt", 100) && content_worth("", 100) && !content_worth("exe", 100));
        assert!(!content_worth("txt", CONTENT_MAX + 1) && !content_worth("txt", 0));
    }

    #[test]
    fn content_matching_utf8_utf16_and_binary() {
        assert!(content_matches("halo dunia, ini isi berkas".as_bytes(), "DUNIA"));
        assert!(!content_matches("halo".as_bytes(), "dunia"));
        let utf16: Vec<u8> = "halo dunia".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert!(content_matches(&utf16, "dunia"), "UTF-16LE without BOM");
        let mut bom = vec![0xFF, 0xFE];
        bom.extend(&utf16);
        assert!(content_matches(&bom, "halo"));
        assert!(!content_matches(&[0x7f, b'E', b'L', b'F', 0, 1, 0, b'h', b'a', b'l', b'o'], "halo"), "binary never matches");
        assert!(!content_matches(b"", "x") && !content_matches(b"x", " "));
    }

    #[test]
    fn queue_paused_jobs_keep_place_and_are_passed() {
        assert_eq!(next_runnable(&[]), None);
        assert_eq!(next_runnable(&[false, false]), Some(0));
        assert_eq!(next_runnable(&[true, false, false]), Some(1), "a paused head does not block the queue");
        assert_eq!(next_runnable(&[true, true]), None, "all paused: nothing runs");
    }

    #[test]
    fn split_layout_round_trips_and_rects_add_up() {
        let lay = SplitLayout { on: true, ratio_permille: 350, other_dir: r"D:\Foto Liburan".into() };
        assert_eq!(SplitLayout::parse(&lay.text()), lay);
        assert_eq!(SplitLayout::parse("ratio=9999").ratio_permille, 800);
        assert_eq!(SplitLayout::parse("junk").ratio_permille, 500);
        let (lx, lw, rx, rw) = split_rects(100, 1000, 500, 6);
        assert_eq!((lx, lw, rx, rw), (100, 497, 603, 497));
        let (_, lw, _, rw) = split_rects(0, 100, 200, 4);
        assert_eq!(lw + rw + 4, 100);
    }

    #[test]
    fn slideshow_due_only_on_a_new_unblocked_step() {
        assert_eq!(slideshow_due(0, 60, None, false), Some(0));
        assert_eq!(slideshow_due(59, 60, Some(0), false), None);
        assert_eq!(slideshow_due(60, 60, Some(0), false), Some(1));
        assert_eq!(slideshow_due(3600, 60, Some(0), true), None, "fullscreen/display off: hold");
        assert_eq!(slideshow_due(3600, 0, None, false), None);
        assert!(covers((0, 0, 1920, 1080), (0, 0, 1920, 1080)));
        assert!(covers((-1, -1, 1921, 1081), (0, 0, 1920, 1080)));
        assert!(!covers((0, 0, 1920, 1040), (0, 0, 1920, 1080)), "a maximised window over the taskbar strip is not fullscreen");
    }

    #[test]
    fn icon_priority_is_custom_then_variant_then_app() {
        assert_eq!(icon_source(true, true), IconSource::UserCustom);
        assert_eq!(icon_source(false, true), IconSource::Variant);
        assert_eq!(icon_source(false, false), IconSource::App);
        assert_eq!(variant_resource_id("rust-explorer"), Some(1));
        assert_eq!(variant_resource_id("Calc"), Some(2));
        assert_eq!(variant_resource_id("chrome"), None);
    }
}
