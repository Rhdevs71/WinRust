//! One-file themes (`.wrtheme`): a tolerant `key=value` text file a person can edit, share and import.
//! Unknown keys are ignored and a broken value falls back to the default, so a hand-edited or half-written
//! file never crashes a program. The built-in themes are data in this format, not new hard-coded styles;
//! the user's own live in %ProgramData%\WinRust\themes\*.wrtheme and the active one is named by
//! %ProgramData%\WinRust\theme.txt (`builtin:<id>` or `user:<file stem>`). `style::pal()` lays the active
//! theme over the style's palette; the user's own colours (colors.txt) still win on top of it.
use crate::style::{self, Pal, Style, mix, rgb};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}},
};

#[derive(Clone, PartialEq, Debug)]
pub struct ThemeFile {
    pub name: String,
    pub author: String,
    /// COLORREF colours; None = derived from bg/text (or the style's own when bg/text are also None).
    pub bg: Option<u32>,
    pub text: Option<u32>,
    pub accent: Option<u32>,
    pub line: Option<u32>,
    pub hover: Option<u32>,
    pub active: Option<u32>,
    pub dim: Option<u32>,
    /// Corner radius, logical px (0 = square).
    pub radius: u8,
    /// Bar opacity, percent.
    pub opacity: u8,
    /// UI font face; empty = the style's own.
    pub font: String,
    pub font_size: u8,
    /// The bar style this theme is drawn with.
    pub bar_style: Style,
    /// Icon variant: 0 flat, 1 glass, 2 bevel (see icons.rs).
    pub icon_variant: u8,
}

impl Default for ThemeFile {
    fn default() -> ThemeFile {
        ThemeFile { name: String::new(), author: String::new(), bg: None, text: None, accent: None, line: None, hover: None, active: None, dim: None, radius: 8, opacity: 100, font: String::new(), font_size: 13, bar_style: Style::Normal, icon_variant: 2 }
    }
}

/// `#RRGGBB`, `RRGGBB`, `#RGB` or `rgb(r, g, b)`; anything else is None (the caller keeps its default).
fn parse_color(v: &str) -> Option<u32> {
    let v = v.trim();
    if let Some(inner) = v.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let mut it = inner.split(',').map(|s| s.trim().parse::<u8>().ok());
        return match (it.next()?, it.next()?, it.next()?) {
            (Some(r), Some(g), Some(b)) => Some(rgb(r, g, b)),
            _ => None,
        };
    }
    let hex = v.strip_prefix('#').unwrap_or(v);
    if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let d = |i: usize| u8::from_str_radix(&hex[i..i + 1].repeat(2), 16).ok();
        return Some(rgb(d(0)?, d(1)?, d(2)?));
    }
    if hex.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

fn hex(c: u32) -> String {
    format!("#{:02X}{:02X}{:02X}", c & 255, (c >> 8) & 255, (c >> 16) & 255)
}

/// flat/glass/bevel, the old a/b/c letters, or 0/1/2.
pub fn parse_icon_variant(v: &str) -> Option<u8> {
    match v.trim().to_ascii_lowercase().as_str() {
        "flat" | "a" | "0" => Some(0),
        "glass" | "b" | "1" => Some(1),
        "bevel" | "c" | "2" => Some(2),
        _ => None,
    }
}

pub fn icon_variant_name(v: u8) -> &'static str {
    ["flat", "glass", "bevel"][v.min(2) as usize]
}

impl ThemeFile {
    /// Tolerant: comments (`#`, `;` at line start), unknown keys and broken values are skipped, never an error.
    pub fn parse(text: &str) -> ThemeFile {
        let mut t = ThemeFile::default();
        for raw in text.trim_start_matches('\u{FEFF}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once(['=', ':']) else { continue };
            let (k, v) = (k.trim().to_ascii_lowercase().replace('_', "-"), v.trim());
            let num = |lo: u32, hi: u32| v.parse::<u32>().ok().map(|n| n.clamp(lo, hi) as u8);
            match k.as_str() {
                "name" | "title" => t.name = v.chars().take(80).collect(),
                "author" => t.author = v.chars().take(80).collect(),
                "bg" | "background" => t.bg = parse_color(v).or(t.bg),
                "text" | "foreground" | "fg" => t.text = parse_color(v).or(t.text),
                "accent" => t.accent = parse_color(v).or(t.accent),
                "line" | "border" => t.line = parse_color(v).or(t.line),
                "hover" => t.hover = parse_color(v).or(t.hover),
                "active" | "pressed" => t.active = parse_color(v).or(t.active),
                "dim" | "caption" | "captions" => t.dim = parse_color(v).or(t.dim),
                "radius" | "corner-radius" => t.radius = num(0, 24).unwrap_or(t.radius),
                "opacity" => t.opacity = num(30, 100).unwrap_or(t.opacity),
                "font" => t.font = v.chars().take(64).collect(),
                "font-size" | "size" => t.font_size = num(9, 24).unwrap_or(t.font_size),
                "bar-style" | "style" | "bar" => t.bar_style = Style::parse(v),
                "icons" | "icon-variant" | "icon-style" => t.icon_variant = parse_icon_variant(v).unwrap_or(t.icon_variant),
                _ => {} // a newer WinRust's key, or a typo: ignore it
            }
        }
        t
    }

    pub fn text(&self) -> String {
        let mut s = String::from("# WinRust theme (.wrtheme) - key=value, unknown keys are ignored\n");
        let mut put = |k: &str, v: String| s.push_str(&format!("{k}={v}\n"));
        if !self.name.is_empty() { put("name", self.name.clone()); }
        if !self.author.is_empty() { put("author", self.author.clone()); }
        for (k, c) in [("bg", self.bg), ("text", self.text), ("accent", self.accent), ("line", self.line), ("hover", self.hover), ("active", self.active), ("dim", self.dim)] {
            if let Some(c) = c { put(k, hex(c)); }
        }
        put("radius", self.radius.to_string());
        put("opacity", self.opacity.to_string());
        if !self.font.is_empty() { put("font", self.font.clone()); }
        put("font-size", self.font_size.to_string());
        put("bar-style", self.bar_style.name().into());
        put("icons", icon_variant_name(self.icon_variant).into());
        s
    }

    /// This theme over a style's palette; colours the file does not name follow bg/text, as colors.txt does.
    pub fn pal(&self, base: &Pal) -> Pal {
        let bg = self.bg.unwrap_or(base.bg);
        let text = self.text.unwrap_or(base.text);
        let derive = self.bg.is_some() || self.text.is_some();
        Pal {
            bg,
            line: self.line.unwrap_or(if derive { mix(bg, text, 0.12) } else { base.line }),
            hover: self.hover.unwrap_or(if derive { mix(bg, text, 0.07) } else { base.hover }),
            active: self.active.unwrap_or(if derive { mix(bg, text, 0.12) } else { base.active }),
            accent: self.accent.unwrap_or(base.accent),
            text,
            dim: self.dim.unwrap_or(if derive { mix(bg, text, 0.55) } else { base.dim }),
        }
    }

    /// Dark text on a light background, judged by the background the file names (None: it names none).
    pub fn light(&self) -> Option<bool> {
        self.bg.map(|bg| {
            let (r, g, b) = ((bg & 255) as f32, ((bg >> 8) & 255) as f32, ((bg >> 16) & 255) as f32);
            0.2126 * r + 0.7152 * g + 0.0722 * b > 140.0
        })
    }
}

/// The built-in themes, as .wrtheme data (id, file text) - adding one is adding data, not a new style.
pub const BUILTINS: [(&str, &str); 18] = [
    ("sakura", "name=Sakura\nauthor=WinRust\nbg=#FFF5F7\ntext=#4A2432\naccent=#E75480\nline=#F3D3DD\nradius=14\nopacity=92\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("cyberpunk-neon", "name=Cyberpunk Neon\nauthor=WinRust\nbg=#0B0B1A\ntext=#E8F6FF\naccent=#FF2E88\nline=#2A2A4A\nradius=6\nopacity=88\nfont=Segoe UI\nfont-size=13\nbar-style=dock\nicons=glass\n"),
    // dim/hover/active are named, not derived: the derived dim washed
    // the date and Start mark out on the cream (run169), so the quiet
    // text is a real coffee brown that reads on bg, and the accent is
    // one step darker for the same reason
    ("kopi-susu", "name=Kopi Susu\nauthor=WinRust\nbg=#F3E9DC\ntext=#3E2A1E\naccent=#8F5A2B\nline=#D8C3A5\nhover=#EBDCC4\nactive=#E2CDA9\ndim=#6E5138\nradius=12\nopacity=95\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("hutan-lumut", "name=Hutan Lumut\nauthor=WinRust\nbg=#14231A\ntext=#E4F0E4\naccent=#7FB069\nline=#2C4634\nradius=10\nopacity=94\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=glass\n"),
    ("amber-terminal", "name=Amber Terminal\nauthor=WinRust\nbg=#120C02\ntext=#FFCC66\naccent=#FFA500\nline=#4A3405\nradius=0\nopacity=100\nfont=Consolas\nfont-size=13\nbar-style=terminal\nicons=bevel\n"),
    ("glass-terang", "name=Glass Terang\nauthor=WinRust\nbg=#EAF2F8\ntext=#1B2A3A\naccent=#2E9CCA\nline=#C9DCEA\nradius=16\nopacity=80\nfont=Segoe UI\nfont-size=13\nbar-style=oxid\nicons=glass\n"),
    ("laut-dalam", "name=Laut Dalam\nauthor=WinRust\nbg=#0A1B2A\ntext=#E6F2F8\naccent=#2FA8C9\nline=#1D3A4D\nhover=#122A3D\nactive=#1A3A52\ndim=#8FB3C7\nradius=12\nopacity=92\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=glass\n"),
    ("senja-ungu", "name=Senja Ungu\nauthor=WinRust\nbg=#1D1430\ntext=#F1EAFB\naccent=#9B7EDE\nline=#37275C\nhover=#2A1E47\nactive=#382A5E\ndim=#B3A4D6\nradius=14\nopacity=90\nfont=Segoe UI\nfont-size=13\nbar-style=dock\nicons=glass\n"),
    ("mint-segar", "name=Mint Segar\nauthor=WinRust\nbg=#EAF7F0\ntext=#17352A\naccent=#1F9D74\nline=#C4E6D6\nhover=#DDF0E6\nactive=#CDE9DB\ndim=#5E7A6E\nradius=14\nopacity=94\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("pasir-hangat", "name=Pasir Hangat\nauthor=WinRust\nbg=#F7EFE3\ntext=#3B2E20\naccent=#C47B3A\nline=#E4D3B8\nhover=#F0E3CE\nactive=#E8D5B8\ndim=#8A7458\nradius=10\nopacity=96\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("grafit-biru", "name=Grafit Biru\nauthor=WinRust\nbg=#15181D\ntext=#E8ECF2\naccent=#4C8DFF\nline=#2B3038\nhover=#1E232B\nactive=#29303B\ndim=#98A2B3\nradius=8\nopacity=94\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("merah-bata", "name=Merah Bata\nauthor=WinRust\nbg=#2A1410\ntext=#FBEAE4\naccent=#E0653A\nline=#4D2A20\nhover=#3A1E16\nactive=#4A271C\ndim=#C79A8C\nradius=8\nopacity=94\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=bevel\n"),
    ("lavender-kabut", "name=Lavender Kabut\nauthor=WinRust\nbg=#F0EDF8\ntext=#2E2A45\naccent=#7C6BD9\nline=#D8D2EE\nhover=#E4DEF4\nactive=#D9D1F0\ndim=#7A7396\nradius=16\nopacity=92\nfont=Segoe UI\nfont-size=13\nbar-style=oxid\nicons=glass\n"),
    ("zamrud-malam", "name=Zamrud Malam\nauthor=WinRust\nbg=#0C1F1C\ntext=#E2F2EE\naccent=#2EC4A6\nline=#1E3D38\nhover=#132E2A\nactive=#1C403A\ndim=#8FB8AF\nradius=12\nopacity=92\nfont=Segoe UI\nfont-size=13\nbar-style=dock\nicons=glass\n"),
    ("kuning-mentega", "name=Kuning Mentega\nauthor=WinRust\nbg=#FBF3D9\ntext=#3D3418\naccent=#D9A514\nline=#EBDCAC\nhover=#F5EAC4\nactive=#EFE0AE\ndim=#8A7C52\nradius=12\nopacity=96\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=flat\n"),
    ("rosewood", "name=Rosewood\nauthor=WinRust\nbg=#241318\ntext=#F7E8EC\naccent=#D96C85\nline=#452630\nhover=#331C23\nactive=#42242E\ndim=#C29AA6\nradius=10\nopacity=93\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=glass\n"),
    ("es-arktik", "name=Es Arktik\nauthor=WinRust\nbg=#EDF4F8\ntext=#1C303E\naccent=#3E8FB0\nline=#CFE0EA\nhover=#DEEBF2\nactive=#D2E3EE\ndim=#68808F\nradius=16\nopacity=88\nfont=Segoe UI\nfont-size=13\nbar-style=oxid\nicons=glass\n"),
    ("cokelat-kakao", "name=Cokelat Kakao\nauthor=WinRust\nbg=#201612\ntext=#F3E7DC\naccent=#C98B5E\nline=#40302A\nhover=#2E201A\nactive=#3D2C24\ndim=#B89C8A\nradius=10\nopacity=95\nfont=Segoe UI\nfont-size=13\nbar-style=normal\nicons=bevel\n"),
];

pub fn builtin(id: &str) -> Option<ThemeFile> {
    BUILTINS.iter().find(|(i, _)| i.eq_ignore_ascii_case(id)).map(|(_, text)| ThemeFile::parse(text))
}

/// %ProgramData%\WinRust\themes, where the user's .wrtheme files live.
pub fn themes_dir() -> Option<PathBuf> {
    style::data_dir().map(|d| d.join("themes"))
}

/// A file stem safe on disk: letters, digits and dashes, never empty, never a path.
pub fn slug(name: &str) -> String {
    let mut s: String = name.trim().to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while s.contains("--") { s = s.replace("--", "-"); }
    let s = s.trim_matches('-').chars().take(48).collect::<String>();
    if s.is_empty() { "theme".into() } else { s }
}

/// The user's themes in `dir`: (file stem, theme), sorted by stem; unreadable or broken files are skipped
/// only when they cannot be read at all - a readable file always parses (tolerantly).
pub fn user_themes_in(dir: &Path) -> Vec<(String, ThemeFile)> {
    // bounded scan: a themes folder stuffed with files must not be read
    // whole on every Personalization open
    let mut v: Vec<(String, ThemeFile)> = std::fs::read_dir(dir).into_iter().flatten().take(1024).flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wrtheme")))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            // a theme is a few hundred bytes; a giant file in the folder must
            // not be read whole on every Personalization open (import cap)
            if std::fs::metadata(&p).map_or(true, |m| m.len() > 64 * 1024) {
                return None;
            }
            let mut t = ThemeFile::parse(&std::fs::read_to_string(&p).ok()?);
            if t.name.is_empty() { t.name = stem.clone(); }
            Some((stem, t))
        })
        .collect();
    v.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    v
}

pub fn user_themes() -> Vec<(String, ThemeFile)> {
    themes_dir().map_or_else(Vec::new, |d| user_themes_in(&d))
}

/// Every theme the settings can offer: (id for theme.txt, theme), built-ins first, then the user's.
pub fn all_themes() -> Vec<(String, ThemeFile)> {
    let mut v: Vec<(String, ThemeFile)> = BUILTINS.iter().map(|(id, text)| (format!("builtin:{id}"), ThemeFile::parse(text))).collect();
    v.extend(user_themes().into_iter().map(|(stem, t)| (format!("user:{stem}"), t)));
    v
}

/// Resolves an id from theme.txt; a user stem may not escape the themes folder.
pub fn by_id(id: &str) -> Option<ThemeFile> {
    if let Some(b) = id.strip_prefix("builtin:") {
        return builtin(b);
    }
    let stem = id.strip_prefix("user:")?;
    if stem.is_empty() || stem.contains(['/', '\\', '.']) {
        return None;
    }
    let path = themes_dir()?.join(format!("{stem}.wrtheme"));
    // the same cap as the gallery and import: active() re-reads this on a
    // timer from paint paths, so a giant file is refused unread
    if std::fs::metadata(&path).map_or(true, |m| !m.is_file() || m.len() > 64 * 1024) {
        return None;
    }
    let mut t = ThemeFile::parse(&std::fs::read_to_string(path).ok()?);
    if t.name.is_empty() { t.name = stem.into(); }
    Some(t)
}

pub fn active_id() -> Option<String> {
    style::read_file("theme.txt").map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

static ACTIVE: Mutex<Option<Option<ThemeFile>>> = Mutex::new(None);
static ACTIVE_AT: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The active theme, re-read at most once a second (like the style). None = no theme over the style.
pub fn active() -> Option<ThemeFile> {
    let mut cache = ACTIVE.lock().unwrap();
    if cache.is_none() || now_ms().saturating_sub(ACTIVE_AT.load(Relaxed)) > 1000 {
        *cache = Some(active_id().and_then(|id| by_id(&id)));
        ACTIVE_AT.store(now_ms().max(1), Relaxed);
    }
    cache.clone().flatten()
}

/// Reads the active theme again now (on the "style changed" broadcast).
pub fn reload_active() {
    *ACTIVE.lock().unwrap() = None;
    ACTIVE_AT.store(0, Relaxed);
}

/// Switches every WinRust window to this theme: its bar style, opacity and icons come with it.
pub fn apply(id: &str, t: &ThemeFile) -> io::Result<()> {
    style::write_file("theme.txt", id)?;
    if active_id().as_deref() != Some(id) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "theme.txt did not read back"));
    }
    reload_active();
    crate::icons::try_set_variant(t.icon_variant)?;
    style::try_set_bar_opacity(t.opacity)?;
    style::try_set_style(t.bar_style)?; // writes style.txt and broadcasts; pal() now lays the theme over it
    style::broadcast();
    Ok(())
}

/// Back to the plain style (the theme files stay).
pub fn clear_active() -> io::Result<()> {
    if let Some(f) = style::data_file("theme.txt") {
        match std::fs::remove_file(&f) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Settings holds write-only access to the shared files, not
            // delete: an empty theme.txt is the same "no theme" to every
            // reader (active_id filters empty), so write that instead.
            Err(_) => style::write_file("theme.txt", "")?,
        }
    }
    if active_id().is_some() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "theme.txt did not clear"));
    }
    reload_active();
    style::broadcast();
    Ok(())
}

/// Saves a theme as the user's own; returns its id. A name that is taken gets a number, unless it is the
/// same theme being saved again over itself (`over` = its current stem).
pub fn save_user(t: &ThemeFile, over: Option<&str>) -> io::Result<String> {
    let dir = themes_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ProgramData"))?;
    std::fs::create_dir_all(&dir)?;
    let stem = match over {
        Some(stem) if !stem.contains(['/', '\\', '.']) => stem.to_string(),
        _ => {
            let base = slug(&t.name);
            let mut stem = base.clone();
            let mut n = 2;
            while dir.join(format!("{stem}.wrtheme")).exists() {
                stem = format!("{base}-{n}");
                n += 1;
            }
            stem
        }
    };
    std::fs::write(dir.join(format!("{stem}.wrtheme")), t.text())?;
    Ok(format!("user:{stem}"))
}

/// The first free `stem.ext`, `stem-2.ext`, ... in `dir` (an export never overwrites a file).
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// One-click export: the theme lands in the user's Downloads as `<slug>.wrtheme` (numbered when
/// taken, never overwritten) and the path is returned so the caller can say where it went.
pub fn export_to_downloads(t: &ThemeFile) -> io::Result<PathBuf> {
    let dir = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE"))?;
    std::fs::create_dir_all(&dir)?;
    let dst = unique_path(&dir, &slug(&t.name), "wrtheme");
    export_file(t, &dst)?;
    Ok(dst)
}

/// Imports a .wrtheme file into the user's themes (parsed tolerantly, saved canonically); returns its id.
/// A theme is a few hundred bytes of text: anything past 64 KiB is not one and is refused unread.
pub fn import_file(src: &Path) -> io::Result<(String, ThemeFile)> {
    if std::fs::metadata(src)?.len() > 64 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "theme file too large"));
    }
    let mut t = ThemeFile::parse(&std::fs::read_to_string(src)?);
    if t.name.is_empty() {
        t.name = src.file_stem().map_or_else(|| "Theme".into(), |s| s.to_string_lossy().into_owned());
    }
    let id = save_user(&t, None)?;
    Ok((id, t))
}

/// Writes a theme to `dst` as a shareable .wrtheme file.
pub fn export_file(t: &ThemeFile, dst: &Path) -> io::Result<()> {
    std::fs::write(dst, t.text())
}

/// What is on screen now, as a theme of the user's own (the editor's starting point).
pub fn current(name: &str) -> ThemeFile {
    let p = style::pal();
    let a = active();
    ThemeFile {
        name: name.into(),
        author: String::new(),
        bg: Some(p.bg),
        text: Some(p.text),
        accent: Some(p.accent),
        line: Some(p.line),
        hover: Some(p.hover),
        active: Some(p.active),
        dim: Some(p.dim),
        radius: a.as_ref().map_or_else(style::corner_radius, |t| t.radius),
        opacity: style::bar_opacity(),
        font: a.as_ref().map_or_else(String::new, |t| t.font.clone()),
        font_size: a.as_ref().map_or(13, |t| t.font_size),
        bar_style: style::style(),
        icon_variant: crate::icons::variant(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_is_tolerant_and_never_crashes() {
        let t = ThemeFile::parse("\u{FEFF}# hi\nname = Sakura X \nunknown-key=zzz\nbg=#FFF\naccent=rgb(1, 2, 3)\ntext=not-a-color\nradius=999\nopacity=1\nfont-size=x\nicons=glass\nbar-style=terminal\nbroken line\n=orphan\n");
        assert_eq!(t.name, "Sakura X");
        assert_eq!(t.bg, Some(rgb(255, 255, 255)));
        assert_eq!(t.accent, Some(rgb(1, 2, 3)));
        assert_eq!(t.text, None); // broken value: default kept
        assert_eq!((t.radius, t.opacity, t.font_size), (24, 30, 13)); // clamped, junk ignored
        assert_eq!((t.icon_variant, t.bar_style), (1, Style::Terminal));
        assert_eq!(ThemeFile::parse(""), ThemeFile::default());
        assert_eq!(ThemeFile::parse("\u{0}\u{1}===\nbg=#12345\nradius=-3"), ThemeFile::default());
    }

    #[test]
    fn text_round_trips() {
        let t = ThemeFile { name: "Kopi".into(), author: "Me".into(), bg: Some(rgb(1, 2, 3)), accent: Some(rgb(250, 128, 0)), radius: 0, opacity: 55, font: "Consolas".into(), font_size: 15, bar_style: Style::Dock, icon_variant: 0, ..ThemeFile::default() };
        assert_eq!(ThemeFile::parse(&t.text()), t);
    }

    #[test]
    fn builtins_are_data_and_complete() {
        assert_eq!(BUILTINS.len(), 18);
        for (id, _) in BUILTINS {
            let t = builtin(id).unwrap();
            assert!(!t.name.is_empty() && t.bg.is_some() && t.text.is_some() && t.accent.is_some() && t.line.is_some(), "{id}");
            assert!(t.light().is_some());
        }
        assert_eq!(builtin("SAKURA").unwrap().name, "Sakura");
        assert!(builtin("nope").is_none());
        assert_eq!(builtin("amber-terminal").unwrap().radius, 0);
        assert_eq!(builtin("glass-terang").unwrap().icon_variant, 1);
    }

    #[test]
    fn pal_derives_missing_colours() {
        let base = style::PALS[0];
        let t = ThemeFile::parse("bg=#000000\ntext=#FFFFFF\naccent=#FF0000\n");
        let p = t.pal(&base);
        assert_eq!((p.bg, p.text, p.accent), (rgb(0, 0, 0), rgb(255, 255, 255), rgb(255, 0, 0)));
        assert_eq!(p.line, mix(p.bg, p.text, 0.12));
        assert_eq!(ThemeFile::default().pal(&base).bg, base.bg);
    }

    #[test]
    fn user_themes_list_and_slug() {
        assert_eq!(slug("Kopi Susu!"), "kopi-susu");
        assert_eq!(slug("../.."), "theme");
        let dir = std::env::temp_dir().join(format!("winrust-themes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.wrtheme"), "bg=#010203\n").unwrap();
        std::fs::write(dir.join("A.WRTHEME"), "name=Alpha\n").unwrap();
        std::fs::write(dir.join("note.txt"), "name=No\n").unwrap();
        let v = user_themes_in(&dir);
        assert_eq!(v.iter().map(|(s, t)| (s.as_str(), t.name.as_str())).collect::<Vec<_>>(), [("A", "Alpha"), ("b", "b")]);
        // one-click export naming never overwrites: taken names get a number
        assert_eq!(unique_path(&dir, "kopi", "wrtheme"), dir.join("kopi.wrtheme"));
        std::fs::write(dir.join("kopi.wrtheme"), "name=Kopi\n").unwrap();
        assert_eq!(unique_path(&dir, "kopi", "wrtheme"), dir.join("kopi-2.wrtheme"));
        // an oversized "theme" is refused before it is read into memory
        let big = dir.join("big.wrtheme");
        std::fs::write(&big, vec![b'x'; 64 * 1024 + 1]).unwrap();
        assert!(import_file(&big).is_err());
        // and listing the folder skips it instead of reading it whole
        assert!(user_themes_in(&dir).iter().all(|(stem, _)| stem != "big"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
