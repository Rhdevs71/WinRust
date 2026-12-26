//! The paw cursor scheme that travels with a cartoon theme: every role is
//! vector-drawn in code (ellipse paw pads with a thick outline, supersampled)
//! and written as a multi-size `.cur`, never an emoji or a downloaded asset.
//!
//! Applying is opt-in only (nothing here runs by itself): `apply` snapshots
//! the exact previous scheme — every value of `HKCU\Control Panel\Cursors`,
//! with its registry type and raw bytes, plus our own entry under `Schemes`
//! — into `%APPDATA%\WinRust\cursor-backup.txt` before touching anything,
//! and `restore` puts that snapshot back byte for byte (values that did not
//! exist are deleted again). Applying twice keeps the first backup, so
//! rollback always returns to the scheme from before the cartoon theme.

use std::{io, path::PathBuf};

/// The cursor roles Windows reads from `HKCU\Control Panel\Cursors`, in the
/// order a `Schemes` entry lists them.
pub const ROLES: [&str; 17] = [
    "Arrow", "Help", "AppStarting", "Wait", "Crosshair", "IBeam", "NWPen", "No", "SizeNS",
    "SizeWE", "SizeNWSE", "SizeNESW", "SizeAll", "UpArrow", "Hand", "Pin", "Person",
];

const CURSORS_KEY: &str = r"HKCU\Control Panel\Cursors";
const SCHEMES_KEY: &str = r"HKCU\Control Panel\Cursors\Schemes";
/// Sizes baked into every `.cur`, so Windows picks a crisp one per DPI.
const SIZES: [u32; 3] = [32, 48, 64];
/// The sizes Settings offers for the pointer itself, px. Windows
/// reads `CursorBaseSize` and scales whatever scheme is in force —
/// the original arrow or the paw — so size is the user's own choice,
/// independent of theme, and never part of the scheme snapshot.
pub const BASE_SIZES: [u32; 6] = [32, 48, 64, 80, 96, 128];

/// Nearest offered size; junk clamps to the ends.
pub fn snap_base_size(px: u32) -> u32 {
    *BASE_SIZES.iter().min_by_key(|v| v.abs_diff(px)).unwrap_or(&32)
}

/// Set the pointer size now and reload cursors so it shows at once.
/// Works over any scheme; 32 is the Windows default.
pub fn apply_size(px: u32) -> bool {
    let ok = crate::reg::set_dword(CURSORS_KEY, "CursorBaseSize", snap_base_size(px));
    if ok {
        reload_cursors();
    }
    ok
}

fn role_file(role: &str) -> String {
    format!("{}.cur", role.to_ascii_lowercase())
}

/// The scheme name shown in Windows' pointer settings for a theme.
pub fn scheme_name(theme: &crate::style::CartoonTheme) -> &'static str {
    match theme.id {
        "gerimis-cokelat" => "Gerimis Cokelat (WinRust)",
        _ => "Senja Oren (WinRust)",
    }
}

// ---------------------------------------------------------------- drawing

type Rgba = [u8; 4];

fn rgba(c: u32, a: u8) -> Rgba {
    [(c & 255) as u8, (c >> 8 & 255) as u8, (c >> 16 & 255) as u8, a]
}

#[derive(Clone, Copy)]
enum Shape {
    /// Ellipse in unit space: centre, radii, fill, outline colour (the
    /// outline is the same ellipse grown by a fixed band).
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32, fill: Rgba, outline: Rgba },
    /// Thick segment (bars, slashes, pen strokes).
    Seg { x0: f32, y0: f32, x1: f32, y1: f32, half: f32, fill: Rgba, outline: Rgba },
    /// Filled triangle (arrowheads, pen nib) with an outline band.
    Tri { p: [(f32, f32); 3], fill: Rgba, outline: Rgba },
    /// Ring (the No sign, the busy spinner).
    Ring { cx: f32, cy: f32, r: f32, half: f32, fill: Rgba },
}

impl Shape {
    /// The colour at unit point (x, y), None when the shape does not cover it.
    fn at(&self, x: f32, y: f32) -> Option<Rgba> {
        match *self {
            Shape::Ellipse { cx, cy, rx, ry, fill, outline } => {
                let q = ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2);
                if q <= 1.0 {
                    Some(fill)
                } else if q <= 1.55 {
                    Some(outline) // band about 0.045 units wide on a toe
                } else {
                    None
                }
            }
            Shape::Seg { x0, y0, x1, y1, half, fill, outline } => {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                let d = ((x - (x0 + dx * t)).powi(2) + (y - (y0 + dy * t)).powi(2)).sqrt();
                if d <= half {
                    Some(fill)
                } else if d <= half + 0.035 {
                    Some(outline)
                } else {
                    None
                }
            }
            Shape::Tri { p, fill, outline } => {
                let sign = |a: (f32, f32), b: (f32, f32)| (x - b.0) * (a.1 - b.1) - (a.0 - b.0) * (y - b.1);
                let (d0, d1, d2) = (sign(p[0], p[1]), sign(p[1], p[2]), sign(p[2], p[0]));
                if !((d0 < 0.0 || d1 < 0.0 || d2 < 0.0) && (d0 > 0.0 || d1 > 0.0 || d2 > 0.0)) {
                    return Some(fill);
                }
                // outside: the outline band is the distance to the nearest edge
                let nearest = [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])].into_iter().map(|(a, b)| {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    ((x - (a.0 + dx * t)).powi(2) + (y - (a.1 + dy * t)).powi(2)).sqrt()
                }).min_by(|a, b| a.total_cmp(b));
                nearest.filter(|d| *d <= 0.035).map(|_| outline)
            }
            Shape::Ring { cx, cy, r, half, fill } => {
                let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                ((d - r).abs() <= half).then_some(fill)
            }
        }
    }
}

/// One paw print centred on (cx, cy), `size` across: a wide main pad in the
/// accent, four toes in the surface colour, all with the cartoon outline.
fn paw(shapes: &mut Vec<Shape>, cx: f32, cy: f32, size: f32, t: &crate::style::CartoonTheme) {
    let (fill, pad, out) = (rgba(t.paw, 255), rgba(t.cheek, 255), rgba(t.pal.text, 255));
    for (dx, dy, rx, ry, c) in [
        (0.0, 0.17, 0.31, 0.25, pad),
        (-0.37, -0.15, 0.12, 0.18, fill),
        (-0.13, -0.30, 0.13, 0.20, fill),
        (0.13, -0.30, 0.13, 0.20, fill),
        (0.37, -0.15, 0.12, 0.18, fill),
    ] {
        shapes.push(Shape::Ellipse { cx: cx + dx * size, cy: cy + dy * size, rx: rx * size, ry: ry * size, fill: c, outline: out });
    }
}

/// The shapes of one role. The paw is the pointer: its top-left toe is the
/// hotspot for the pointing roles, the centre for the symmetric ones.
fn shapes(role: &str, t: &crate::style::CartoonTheme) -> (Vec<Shape>, (f32, f32)) {
    let (fill, out, accent, cheek) = (rgba(t.paw, 255), rgba(t.pal.text, 255), rgba(t.surface, 255), rgba(t.cheek, 255));
    let red = rgba(crate::style::rgb(216, 56, 44), 255);
    let mut v = Vec::new();
    let arrow = |v: &mut Vec<Shape>, cx: f32, cy: f32, dx: f32, dy: f32| {
        // an arrowhead pointing (dx, dy) from (cx, cy), with a short shaft
        let (px, py) = (-dy, dx);
        v.push(Shape::Seg { x0: cx - dx * 0.16, y0: cy - dy * 0.16, x1: cx + dx * 0.10, y1: cy + dy * 0.10, half: 0.045, fill, outline: out });
        v.push(Shape::Tri { p: [(cx + dx * 0.30, cy + dy * 0.30), (cx + px * 0.16, cy + py * 0.16), (cx - px * 0.16, cy - py * 0.16)], fill: accent, outline: out });
    };
    let hot = match role {
        "Hand" => {
            paw(&mut v, 0.5, 0.52, 0.92, t);
            v.push(Shape::Ellipse { cx: 0.5, cy: 0.68, rx: 0.13, ry: 0.09, fill: cheek, outline: cheek });
            (0.30, 0.16)
        }
        "Help" => {
            paw(&mut v, 0.42, 0.56, 0.78, t);
            // a question mark from dots: arc over a stem, dot under it
            for k in 0..5 {
                let a = std::f32::consts::PI * (0.15 + 0.2 * k as f32);
                v.push(Shape::Ellipse { cx: 0.74 + a.cos() * 0.11, cy: 0.24 - a.sin() * 0.11, rx: 0.045, ry: 0.045, fill: accent, outline: out });
            }
            v.push(Shape::Seg { x0: 0.74, y0: 0.30, x1: 0.74, y1: 0.42, half: 0.04, fill: accent, outline: out });
            v.push(Shape::Ellipse { cx: 0.74, cy: 0.54, rx: 0.05, ry: 0.05, fill: accent, outline: out });
            (0.14, 0.20)
        }
        "Wait" => {
            paw(&mut v, 0.5, 0.58, 0.80, t);
            for k in 0..3 {
                let a = std::f32::consts::PI * (0.25 + 0.25 * k as f32);
                v.push(Shape::Ellipse { cx: 0.5 + a.cos() * 0.38, cy: 0.52 - a.sin() * 0.38, rx: 0.055, ry: 0.055, fill: accent, outline: out });
            }
            (0.5, 0.5)
        }
        "AppStarting" => {
            paw(&mut v, 0.44, 0.50, 0.80, t);
            v.push(Shape::Ring { cx: 0.76, cy: 0.76, r: 0.15, half: 0.045, fill: accent });
            v.push(Shape::Ellipse { cx: 0.76, cy: 0.61, rx: 0.055, ry: 0.055, fill: cheek, outline: out });
            (0.14, 0.18)
        }
        "Crosshair" => {
            for (x0, y0, x1, y1) in [(0.5, 0.04, 0.5, 0.30), (0.5, 0.70, 0.5, 0.96), (0.04, 0.5, 0.30, 0.5), (0.70, 0.5, 0.96, 0.5)] {
                v.push(Shape::Seg { x0, y0, x1, y1, half: 0.035, fill: accent, outline: out });
            }
            paw(&mut v, 0.5, 0.5, 0.44, t);
            (0.5, 0.5)
        }
        "IBeam" => {
            v.push(Shape::Seg { x0: 0.42, y0: 0.10, x1: 0.42, y1: 0.90, half: 0.045, fill, outline: out });
            v.push(Shape::Seg { x0: 0.24, y0: 0.10, x1: 0.60, y1: 0.10, half: 0.045, fill, outline: out });
            v.push(Shape::Seg { x0: 0.24, y0: 0.90, x1: 0.60, y1: 0.90, half: 0.045, fill, outline: out });
            paw(&mut v, 0.72, 0.74, 0.40, t);
            (0.42, 0.5)
        }
        "NWPen" => {
            v.push(Shape::Tri { p: [(0.16, 0.84), (0.34, 0.44), (0.58, 0.68)], fill: accent, outline: out });
            v.push(Shape::Seg { x0: 0.46, y0: 0.56, x1: 0.82, y1: 0.20, half: 0.09, fill, outline: out });
            paw(&mut v, 0.72, 0.78, 0.38, t);
            (0.16, 0.84)
        }
        "No" => {
            paw(&mut v, 0.5, 0.52, 0.72, t);
            v.push(Shape::Ring { cx: 0.5, cy: 0.5, r: 0.42, half: 0.055, fill: red });
            v.push(Shape::Seg { x0: 0.20, y0: 0.80, x1: 0.80, y1: 0.20, half: 0.055, fill: red, outline: red });
            (0.5, 0.5)
        }
        "SizeNS" => {
            arrow(&mut v, 0.5, 0.30, 0.0, -1.0);
            arrow(&mut v, 0.5, 0.70, 0.0, 1.0);
            paw(&mut v, 0.5, 0.5, 0.36, t);
            (0.5, 0.5)
        }
        "SizeWE" => {
            arrow(&mut v, 0.30, 0.5, -1.0, 0.0);
            arrow(&mut v, 0.70, 0.5, 1.0, 0.0);
            paw(&mut v, 0.5, 0.5, 0.36, t);
            (0.5, 0.5)
        }
        "SizeNWSE" => {
            let d = std::f32::consts::FRAC_1_SQRT_2;
            arrow(&mut v, 0.32, 0.32, -d, -d);
            arrow(&mut v, 0.68, 0.68, d, d);
            paw(&mut v, 0.5, 0.5, 0.36, t);
            (0.5, 0.5)
        }
        "SizeNESW" => {
            let d = std::f32::consts::FRAC_1_SQRT_2;
            arrow(&mut v, 0.68, 0.32, d, -d);
            arrow(&mut v, 0.32, 0.68, -d, d);
            paw(&mut v, 0.5, 0.5, 0.36, t);
            (0.5, 0.5)
        }
        "SizeAll" => {
            arrow(&mut v, 0.5, 0.26, 0.0, -1.0);
            arrow(&mut v, 0.5, 0.74, 0.0, 1.0);
            arrow(&mut v, 0.26, 0.5, -1.0, 0.0);
            arrow(&mut v, 0.74, 0.5, 1.0, 0.0);
            paw(&mut v, 0.5, 0.5, 0.34, t);
            (0.5, 0.5)
        }
        "UpArrow" => {
            arrow(&mut v, 0.5, 0.34, 0.0, -1.0);
            paw(&mut v, 0.5, 0.72, 0.52, t);
            (0.5, 0.06)
        }
        "Pin" => {
            v.push(Shape::Ellipse { cx: 0.5, cy: 0.38, rx: 0.30, ry: 0.30, fill, outline: out });
            v.push(Shape::Tri { p: [(0.32, 0.58), (0.68, 0.58), (0.5, 0.94)], fill: accent, outline: out });
            paw(&mut v, 0.5, 0.38, 0.42, t);
            (0.5, 0.94)
        }
        "Person" => {
            v.push(Shape::Ellipse { cx: 0.5, cy: 0.34, rx: 0.22, ry: 0.22, fill, outline: out });
            v.push(Shape::Ellipse { cx: 0.5, cy: 0.86, rx: 0.34, ry: 0.26, fill: accent, outline: out });
            paw(&mut v, 0.74, 0.72, 0.36, t);
            (0.14, 0.14)
        }
        _ => {
            // Arrow: the paw itself points, top-left toe first
            paw(&mut v, 0.52, 0.54, 0.88, t);
            (0.16, 0.18)
        }
    };
    (v, hot)
}

/// One role at `size` px as straight-alpha RGBA, top row first.
/// Supersampled 4x4 so the outline stays smooth at 32 px.
pub fn render(role: &str, theme: &crate::style::CartoonTheme, size: u32) -> Vec<u8> {
    let (shapes, _) = shapes(role, theme);
    let n = size.max(1) as usize;
    let mut px = vec![0u8; n * n * 4];
    const SS: usize = 4;
    for y in 0..n {
        for x in 0..n {
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let ux = ((x * SS + sx) as f32 + 0.5) / (n * SS) as f32;
                    let uy = ((y * SS + sy) as f32 + 0.5) / (n * SS) as f32;
                    if let Some(c) = shapes.iter().rev().find_map(|s| s.at(ux, uy)) {
                        r += c[0] as u32;
                        g += c[1] as u32;
                        b += c[2] as u32;
                        a += 1;
                    }
                }
            }
            if a > 0 {
                let i = (y * n + x) * 4;
                px[i] = (r / a) as u8;
                px[i + 1] = (g / a) as u8;
                px[i + 2] = (b / a) as u8;
                px[i + 3] = (a * 255 / (SS * SS) as u32) as u8;
            }
        }
    }
    px
}

/// A complete `.cur` for one role: 32/48/64 px BMP entries with alpha and
/// the role's hotspot in each.
pub fn cur_bytes(role: &str, theme: &crate::style::CartoonTheme) -> Vec<u8> {
    let (_, hot) = shapes(role, theme);
    let mut out = Vec::new();
    let push16 = |out: &mut Vec<u8>, v: u16| out.extend(v.to_le_bytes());
    let push32 = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    push16(&mut out, 0);
    push16(&mut out, 2); // cursor, not icon
    push16(&mut out, SIZES.len() as u16);
    let mut offset = 6 + 16 * SIZES.len() as u32;
    let mut images = Vec::new();
    for size in SIZES {
        let px = render(role, theme, size);
        let mask_row = (size as usize).div_ceil(32) * 4;
        let mut img = Vec::new();
        push32(&mut img, 40); // BITMAPINFOHEADER
        push32(&mut img, size);
        push32(&mut img, size * 2); // XOR + AND masks
        push16(&mut img, 1);
        push16(&mut img, 32);
        push32(&mut img, 0); // BI_RGB
        push32(&mut img, (size * size * 4) + (mask_row * size as usize) as u32);
        for _ in 0..4 {
            push32(&mut img, 0);
        }
        // XOR mask, bottom row first, BGRA
        for y in (0..size as usize).rev() {
            for x in 0..size as usize {
                let i = (y * size as usize + x) * 4;
                img.extend([px[i + 2], px[i + 1], px[i], px[i + 3]]);
            }
        }
        // AND mask: 1 where (nearly) transparent, bottom row first
        for y in (0..size as usize).rev() {
            let mut row = vec![0u8; mask_row];
            for x in 0..size as usize {
                if px[(y * size as usize + x) * 4 + 3] < 128 {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            }
            img.extend(row);
        }
        out.push(if size >= 256 { 0 } else { size as u8 });
        out.push(if size >= 256 { 0 } else { size as u8 });
        out.push(0);
        out.push(0);
        push16(&mut out, (hot.0 * size as f32) as u16);
        push16(&mut out, (hot.1 * size as f32) as u16);
        push32(&mut out, img.len() as u32);
        push32(&mut out, offset);
        offset += img.len() as u32;
        images.extend(img);
    }
    out.extend(images);
    out
}

// ------------------------------------------------------------- apply/restore

fn appdata() -> io::Result<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA"))
}

fn backup_file() -> io::Result<PathBuf> {
    Ok(appdata()?.join(r"WinRust\cursor-backup.txt"))
}

/// One registry value as it was: (key, name, Some((type, raw bytes)) or
/// None when the value did not exist). The empty name is the default value.
type Snapshot = Vec<(String, String, Option<(u32, Vec<u8>)>)>;

fn snapshot(scheme: &str) -> Snapshot {
    let mut v: Snapshot = Vec::new();
    let cursors = crate::reg::values(CURSORS_KEY);
    let mut seen: Vec<String> = Vec::new();
    for (name, ty, bytes) in cursors {
        if name == "CursorBaseSize" {
            continue; // the user's size choice outlives any scheme
        }
        seen.push(name.clone());
        v.push((CURSORS_KEY.into(), name, Some((ty, bytes))));
    }
    // known values that are absent must be absent again after a restore
    for name in ROLES.iter().copied().chain(["", "Scheme Source"]) {
        if !seen.iter().any(|n| n == name) {
            v.push((CURSORS_KEY.into(), name.into(), None));
        }
    }
    let ours = crate::reg::values(SCHEMES_KEY).into_iter().find(|(n, _, _)| n == scheme);
    v.push((SCHEMES_KEY.into(), scheme.into(), ours.map(|(_, ty, b)| (ty, b))));
    v
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() & 1 == 1 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn snapshot_text(v: &Snapshot) -> String {
    v.iter()
        .map(|(k, n, val)| match val {
            Some((ty, b)) => format!("{k}\t{n}\t{ty}\t{}\n", hex(b)),
            None => format!("{k}\t{n}\t-\n"),
        })
        .collect()
}

fn parse_snapshot(text: &str) -> Option<Snapshot> {
    let mut v = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let mut f = line.split('\t');
        let (k, n, ty) = (f.next()?, f.next()?, f.next()?);
        if ty == "-" {
            v.push((k.into(), n.into(), None));
        } else {
            v.push((k.into(), n.into(), Some((ty.parse().ok()?, unhex(f.next()?)?))));
        }
    }
    (!v.is_empty()).then_some(v)
}

/// Write one raw registry value (any type), honouring the installer's
/// signed-in-user hive mapping like the rest of `reg`.
fn set_raw(path: &str, name: &str, ty: u32, bytes: &[u8]) -> bool {
    use windows_sys::Win32::System::Registry::*;
    let path = crate::reg::user_path(path);
    let Some((root_name, sub)) = path.split_once('\\') else { return false };
    let root = match root_name.to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        _ => return false,
    };
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { RegSetKeyValueW(root, w(sub).as_ptr(), w(name).as_ptr(), ty, bytes.as_ptr().cast(), bytes.len() as u32) == 0 }
}

fn set_expand_sz(path: &str, name: &str, text: &str) -> bool {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect();
    set_raw(path, name, 2, &bytes) // REG_EXPAND_SZ, so %APPDATA% travels with the user
}

fn reload_cursors() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPIF_SENDCHANGE, SPI_SETCURSORS, SystemParametersInfoW};
    unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), SPIF_SENDCHANGE) };
}

/// True when the paw scheme of `theme` is the one in force.
pub fn is_applied(theme: &crate::style::CartoonTheme) -> bool {
    crate::reg::get_text(CURSORS_KEY, "").as_deref() == Some(scheme_name(theme))
}

/// Apply the theme's paw cursors: write the `.cur` files, snapshot the
/// exact previous scheme (once), point every role at the paw, reload.
/// Returns the backup file a later `restore` reads.
pub fn apply(theme: &crate::style::CartoonTheme) -> io::Result<PathBuf> {
    let dir = appdata()?.join(format!(r"WinRust\cursors\{}", theme.id));
    std::fs::create_dir_all(&dir)?;
    for role in ROLES {
        let bytes = cur_bytes(role, theme);
        let path = dir.join(role_file(role));
        std::fs::write(&path, &bytes)?;
        if std::fs::read(&path)? != bytes {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "cursor file did not read back"));
        }
    }
    let backup = backup_file()?;
    if !is_applied(theme) && !backup.exists() {
        // the first snapshot wins: re-applying (or switching cat to dog)
        // must not overwrite the way back to the pre-cartoon scheme
        if let Some(parent) = backup.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&backup, snapshot_text(&snapshot(scheme_name(theme))))?;
    }
    let at = |role: &str| format!(r"%APPDATA%\WinRust\cursors\{}\{}", theme.id, role_file(role));
    let mut ok = set_expand_sz(CURSORS_KEY, "", scheme_name(theme));
    for role in ROLES {
        ok &= set_expand_sz(CURSORS_KEY, role, &at(role));
    }
    ok &= crate::reg::set_dword(CURSORS_KEY, "Scheme Source", 1);
    let scheme_list = ROLES.iter().map(|r| at(r)).collect::<Vec<_>>().join(",");
    ok &= set_expand_sz(SCHEMES_KEY, scheme_name(theme), &scheme_list);
    if !ok {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "cursor registry write refused"));
    }
    reload_cursors();
    Ok(backup)
}

/// Put the snapshotted scheme back exactly: raw type and bytes for values
/// that existed, deletion for values that did not. False when there is no
/// backup (nothing of ours was applied, or it was already restored).
pub fn restore() -> io::Result<bool> {
    let backup = backup_file()?;
    let Ok(text) = std::fs::read_to_string(&backup) else { return Ok(false) };
    let Some(snap) = parse_snapshot(&text) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "cursor backup is unreadable"));
    };
    let mut ok = true;
    for (key, name, val) in &snap {
        ok &= match val {
            Some((ty, bytes)) => set_raw(key, name, *ty, bytes),
            None => crate::reg::delete_value(key, name),
        };
    }
    if !ok {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "cursor registry restore refused"));
    }
    reload_cursors();
    let _ = std::fs::remove_file(&backup);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> &'static crate::style::CartoonTheme {
        crate::style::cartoon_theme("senja-oren").unwrap()
    }

    #[test]
    fn cur_files_are_well_formed() {
        for role in ROLES {
            let b = cur_bytes(role, cat());
            assert_eq!(&b[0..4], &[0, 0, 2, 0], "{role}: cursor magic");
            assert_eq!(u16::from_le_bytes([b[4], b[5]]), 3, "{role}: three sizes");
            let mut off = 6usize;
            for size in SIZES {
                assert_eq!(b[off] as u32, size, "{role}: entry width");
                let (hx, hy) = (u16::from_le_bytes([b[off + 4], b[off + 5]]), u16::from_le_bytes([b[off + 6], b[off + 7]]));
                assert!((hx as u32) < size && (hy as u32) < size, "{role}: hotspot inside");
                let (len, at) = (u32::from_le_bytes(b[off + 8..off + 12].try_into().unwrap()), u32::from_le_bytes(b[off + 12..off + 16].try_into().unwrap()));
                assert!(at as usize + len as usize <= b.len(), "{role}: image inside file");
                // BITMAPINFOHEADER: width, double height, 32 bpp
                let img = &b[at as usize..];
                assert_eq!(u32::from_le_bytes(img[4..8].try_into().unwrap()), size);
                assert_eq!(u32::from_le_bytes(img[8..12].try_into().unwrap()), size * 2);
                assert_eq!(u16::from_le_bytes([img[14], img[15]]), 32);
                off += 16;
            }
        }
        // deterministic: the same theme draws the same bytes every time
        assert_eq!(cur_bytes("Arrow", cat()), cur_bytes("Arrow", cat()));
        assert_ne!(cur_bytes("Arrow", cat()), cur_bytes("Arrow", crate::style::cartoon_theme("gerimis-cokelat").unwrap()));
    }

    #[test]
    fn paw_is_drawn_not_blank() {
        for role in ROLES {
            let px = render(role, cat(), 48);
            let covered = px.chunks(4).filter(|p| p[3] > 128).count();
            assert!(covered > 200 && covered < 48 * 48 - 200, "{role}: coverage {covered}");
            // the dark outline colour is present: the paw is outlined, not a
            // blob (cursor outline is the text colour, readable on any
            // wallpaper; theme.outline is the pale pill/card edge)
            let o = rgba(cat().pal.text, 255);
            assert!(px.chunks(4).any(|p| p[..3] == o[..3] && p[3] > 200), "{role}: outline drawn");
        }
    }

    #[test]
    fn base_size_snaps_to_offered_sizes() {
        assert_eq!(snap_base_size(0), 32);
        assert_eq!(snap_base_size(32), 32);
        assert_eq!(snap_base_size(40), 32);
        assert_eq!(snap_base_size(41), 48);
        assert_eq!(snap_base_size(64), 64);
        assert_eq!(snap_base_size(200), 128);
    }

    #[test]
    fn snapshot_round_trips_exactly() {
        let snap: Snapshot = vec![
            (CURSORS_KEY.into(), "".into(), Some((1, "Windows Default\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect()))),
            (CURSORS_KEY.into(), "Arrow".into(), Some((2, vec![37, 0, 65, 0]))),
            (CURSORS_KEY.into(), "Hand".into(), None),
            (CURSORS_KEY.into(), "Scheme Source".into(), Some((4, 2u32.to_le_bytes().to_vec()))),
            (SCHEMES_KEY.into(), "Senja Oren (WinRust)".into(), None),
        ];
        assert_eq!(parse_snapshot(&snapshot_text(&snap)), Some(snap));
        assert!(parse_snapshot("junk").is_none());
        assert!(parse_snapshot("").is_none());
    }
}
