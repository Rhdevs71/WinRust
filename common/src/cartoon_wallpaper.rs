//! Prepared wallpapers for the cartoon themes: own-drawn vector scenes
//! (a sitting cat at dusk, a dog in the drizzle, and friends), rendered in
//! code to PNG in the theme's palette — no downloaded assets, no emoji.
//!
//! Applying one is part of the theme's one click, and ownership is the
//! common model ([`crate::ownership`]): the wallpaper the user had before
//! the theme is the layer's `pre` value and comes back exactly when the
//! theme goes off; a wallpaper the user picks by hand while the theme is on
//! becomes user-owned and is never overwritten again — not by reapplying
//! the theme, not by switching variant, not by rollback.

use std::{collections::BTreeMap, io, path::PathBuf};

/// One prepared scene. `id` is stable (it names the generated file and the
/// `wallpaper-variant` personal.txt value); titles are proper names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Variant {
    pub id: &'static str,
    pub species: crate::pet::Species,
    pub title: &'static str,
}

pub const VARIANTS: [Variant; 8] = [
    Variant { id: "senja-bukit", species: crate::pet::Species::Cat, title: "Senja di Bukit" },
    Variant { id: "sakura-sore", species: crate::pet::Species::Cat, title: "Sakura Sore" },
    Variant { id: "pagi-cerah", species: crate::pet::Species::Cat, title: "Pagi Cerah" },
    Variant { id: "ungu-senja", species: crate::pet::Species::Cat, title: "Ungu Senja" },
    Variant { id: "gerimis-teras", species: crate::pet::Species::Dog, title: "Gerimis di Teras" },
    Variant { id: "sore-cokelat", species: crate::pet::Species::Dog, title: "Sore Cokelat" },
    Variant { id: "taman-basah", species: crate::pet::Species::Dog, title: "Taman Basah" },
    Variant { id: "senja-kelabu", species: crate::pet::Species::Dog, title: "Senja Kelabu" },
];

/// The variants prepared for a theme, its own species first and only.
pub fn variants(theme: &crate::style::CartoonTheme) -> Vec<&'static Variant> {
    VARIANTS.iter().filter(|v| v.species == theme.species).collect()
}

/// A variant by id, or the theme's first when the id is unknown or belongs
/// to the other species (a saved choice never breaks applying).
pub fn variant(theme: &crate::style::CartoonTheme, id: &str) -> &'static Variant {
    variants(theme).into_iter().find(|v| v.id.eq_ignore_ascii_case(id.trim())).unwrap_or_else(|| variants(theme)[0])
}

// ------------------------------------------------------------------ painter

type Rgb = [u8; 3];

fn rgb(c: u32) -> Rgb {
    [(c & 255) as u8, (c >> 8 & 255) as u8, (c >> 16 & 255) as u8]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}

/// A tiny vector painter over an RGB buffer: ellipses, triangles, rounded
/// rectangles and thick segments, 2x2 supersampled at the edges. Shapes are
/// in unit space (0..1 across, 0..1 down) so a scene renders at any size.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![0; w * h * 3] }
    }
    fn gradient(&mut self, top: Rgb, bottom: Rgb) {
        for y in 0..self.h {
            let c = mix(top, bottom, y as f32 / self.h.max(1) as f32);
            for x in 0..self.w {
                let i = (y * self.w + x) * 3;
                self.px[i..i + 3].copy_from_slice(&c);
            }
        }
    }
    /// Fill where `inside(unit x, unit y)` holds, inside the given unit box.
    fn fill(&mut self, bx: (f32, f32, f32, f32), c: Rgb, inside: impl Fn(f32, f32) -> bool) {
        let (x0, y0) = ((bx.0 * self.w as f32).floor().max(0.0) as usize, (bx.1 * self.h as f32).floor().max(0.0) as usize);
        let (x1, y1) = ((bx.2 * self.w as f32).ceil() as usize, (bx.3 * self.h as f32).ceil() as usize);
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                let mut hits = 0u32;
                for sy in 0..2 {
                    for sx in 0..2 {
                        let ux = (x as f32 + 0.25 + 0.5 * sx as f32) / self.w as f32;
                        let uy = (y as f32 + 0.25 + 0.5 * sy as f32) / self.h as f32;
                        if inside(ux, uy) {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    let i = (y * self.w + x) * 3;
                    let old = [self.px[i], self.px[i + 1], self.px[i + 2]];
                    let out = mix(old, c, hits as f32 / 4.0);
                    self.px[i..i + 3].copy_from_slice(&out);
                }
            }
        }
    }
    fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb) {
        self.fill((cx - rx, cy - ry, cx + rx, cy + ry), c, |x, y| ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0);
    }
    fn ellipse_out(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb, outline: Rgb, o: f32) {
        self.ellipse(cx, cy, rx + o, ry + o * 1.6, outline);
        self.ellipse(cx, cy, rx, ry, c);
    }
    fn half_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb) {
        self.fill((cx - rx, cy - ry, cx + rx, cy), c, |x, y| y <= cy && ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0);
    }
    fn tri(&mut self, p: [(f32, f32); 3], c: Rgb) {
        let bx = (p.iter().map(|q| q.0).fold(1.0, f32::min), p.iter().map(|q| q.1).fold(1.0, f32::min), p.iter().map(|q| q.0).fold(0.0, f32::max), p.iter().map(|q| q.1).fold(0.0, f32::max));
        self.fill(bx, c, |x, y| {
            let sign = |a: (f32, f32), b: (f32, f32)| (x - b.0) * (a.1 - b.1) - (a.0 - b.0) * (y - b.1);
            let (d0, d1, d2) = (sign(p[0], p[1]), sign(p[1], p[2]), sign(p[2], p[0]));
            !((d0 < 0.0 || d1 < 0.0 || d2 < 0.0) && (d0 > 0.0 || d1 > 0.0 || d2 > 0.0))
        });
    }
    fn quad(&mut self, p: [(f32, f32); 4], c: Rgb) {
        self.tri([p[0], p[1], p[2]], c);
        self.tri([p[0], p[2], p[3]], c);
    }
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb) {
        self.fill((x, y, x + w, y + h), c, |px, py| {
            let (dx, dy) = ((px - (x + w / 2.0)).abs() - (w / 2.0 - r), (py - (y + h / 2.0)).abs() - (h / 2.0 - r * 1.6));
            dx.max(0.0).powi(2) + (dy.max(0.0) / 1.6).powi(2) <= r * r && px >= x && px <= x + w && py >= y && py <= y + h
        });
    }
    fn seg(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, half: f32, c: Rgb) {
        self.fill((x0.min(x1) - half, y0.min(y1) - half * 1.6, x0.max(x1) + half, y0.max(y1) + half * 1.6), c, |x, y| {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            ((x - (x0 + dx * t)).powi(2) + ((y - (y0 + dy * t)) / 1.6).powi(2)).sqrt() <= half
        });
    }
    fn curve(&mut self, pts: &[(f32, f32)], half: f32, c: Rgb) {
        for pair in pts.windows(2) {
            self.seg(pair[0].0, pair[0].1, pair[1].0, pair[1].1, half, c);
        }
    }
    fn paw(&mut self, cx: f32, cy: f32, size: f32, c: Rgb) {
        for (dx, dy, rx, ry) in [(0.0, 0.17, 0.31, 0.25), (-0.37, -0.15, 0.12, 0.18), (-0.13, -0.30, 0.13, 0.20), (0.13, -0.30, 0.13, 0.20), (0.37, -0.15, 0.12, 0.18)] {
            self.ellipse(cx + dx * size, cy + dy * size * 1.6, rx * size, ry * size * 1.6, c);
        }
    }
    fn cloud(&mut self, cx: f32, cy: f32, s: f32, c: Rgb) {
        for (dx, dy, rx, ry) in [(0.0, 0.0, 0.10, 0.085), (-0.07, 0.02, 0.07, 0.065), (0.07, 0.02, 0.075, 0.07), (0.0, 0.045, 0.11, 0.06)] {
            self.ellipse(cx + dx * s, cy + dy * s, rx * s, ry * s, c);
        }
    }
    fn flower(&mut self, cx: f32, cy: f32, s: f32, petal: Rgb, centre: Rgb, stem: Rgb) {
        self.seg(cx, cy, cx, cy + 0.045 * s, 0.0035 * s, stem);
        for k in 0..5 {
            let a = k as f32 / 5.0 * std::f32::consts::TAU;
            self.ellipse(cx + a.cos() * 0.013 * s, cy + a.sin() * 0.021 * s, 0.011 * s, 0.018 * s, petal);
        }
        self.ellipse(cx, cy, 0.009 * s, 0.015 * s, centre);
    }
    fn grass(&mut self, cx: f32, cy: f32, s: f32, c: Rgb) {
        for dx in [-0.014, -0.005, 0.005, 0.014] {
            self.seg(cx, cy, cx + dx * s, cy - 0.035 * s, 0.003 * s, c);
        }
    }
}


// ------------------------------------------------------- layered scene props
// Every scene is painted back to front: sky, distant hills and tree line,
// house and garden props, the pet large in the middle ground, then a
// foreground frame of grass and flowers. Detail lives at the edges and in
// the lower half so desktop icons (left) and widgets stay readable.

fn pine(cv: &mut Canvas, x: f32, y: f32, s: f32, c: Rgb, trunk: Rgb) {
    cv.seg(x, y, x, y - 0.10 * s, 0.012 * s, trunk);
    for (dy, w) in [(0.10, 0.16), (0.26, 0.13), (0.42, 0.095)] {
        cv.tri([(x - w * s, y - dy * s), (x + w * s, y - dy * s), (x, y - (dy + 0.30) * s)], c);
    }
}

fn tree(cv: &mut Canvas, x: f32, y: f32, s: f32, leaf: Rgb, leaf2: Rgb, trunk: Rgb, fruit: Rgb) {
    cv.seg(x, y, x, y - 0.42 * s, 0.030 * s, trunk);
    cv.seg(x, y - 0.30 * s, x - 0.13 * s, y - 0.48 * s, 0.018 * s, trunk);
    cv.seg(x, y - 0.34 * s, x + 0.14 * s, y - 0.52 * s, 0.018 * s, trunk);
    for (dx, dy, r, c) in [(0.0, -0.62, 0.24, leaf), (-0.17, -0.50, 0.18, leaf2), (0.17, -0.50, 0.18, leaf), (-0.08, -0.74, 0.17, leaf2), (0.10, -0.72, 0.16, leaf), (0.0, -0.44, 0.18, leaf2)] {
        cv.ellipse(x + dx * s, y + dy * s, r * s, r * 1.45 * s, c);
    }
    for (dx, dy) in [(-0.14, -0.58), (0.05, -0.70), (0.16, -0.48), (-0.03, -0.46), (0.12, -0.62)] {
        cv.ellipse(x + dx * s, y + dy * s, 0.022 * s, 0.035 * s, fruit);
    }
}

fn bush(cv: &mut Canvas, x: f32, y: f32, s: f32, c: Rgb, flower: Rgb) {
    for (dx, dy, r) in [(0.0, 0.0, 0.11), (-0.09, 0.02, 0.085), (0.09, 0.02, 0.085), (0.0, -0.05, 0.09)] {
        cv.ellipse(x + dx * s, y + dy * s, r * s, r * 1.4 * s, c);
    }
    for (dx, dy) in [(-0.07, -0.03), (0.04, -0.07), (0.10, 0.01), (-0.02, 0.03)] {
        cv.ellipse(x + dx * s, y + dy * s, 0.018 * s, 0.028 * s, flower);
    }
}

/// A detailed cottage: tiled roof, chimney with smoke, curtained windows
/// with flower boxes, arched door, striped porch awning, stone path.
/// (x, y) is the ground line under its centre, `s` its height.
fn house(cv: &mut Canvas, x: f32, y: f32, s: f32, wall: Rgb, roof: Rgb, outline: Rgb, accent: Rgb, lit: bool) {
    cv.ellipse(x, y + 0.01 * s, 0.34 * s, 0.045 * s, mix(wall, outline, 0.35));
    // chimney and smoke behind the roof
    cv.rrect(x + 0.115 * s, y - 0.82 * s, 0.07 * s, 0.28 * s, 0.01 * s, mix(wall, outline, 0.30));
    for (dx, dy, r) in [(0.16, -0.88, 0.032), (0.20, -0.96, 0.045), (0.26, -1.05, 0.06)] {
        cv.ellipse(x + dx * s, y + dy * s, r * s, r * 1.4 * s, mix(wall, [255, 255, 255], 0.55));
    }
    // walls, stone base, corner boards
    cv.rrect(x - 0.27 * s, y - 0.52 * s, 0.54 * s, 0.52 * s, 0.02 * s, wall);
    cv.rrect(x - 0.27 * s, y - 0.10 * s, 0.54 * s, 0.10 * s, 0.015 * s, mix(wall, outline, 0.28));
    for dx in [-0.20, -0.07, 0.07, 0.20] {
        cv.ellipse(x + dx * s, y - 0.05 * s, 0.045 * s, 0.035 * s, mix(wall, outline, 0.18));
    }
    // roof with tile rows and a ridge cap
    cv.tri([(x - 0.34 * s, y - 0.50 * s), (x + 0.34 * s, y - 0.50 * s), (x, y - 0.84 * s)], roof);
    for t in [0.25, 0.5, 0.75] {
        let (w, yy) = (0.34 * (1.0 - t), -0.50 - 0.34 * t);
        cv.seg(x - w * s, y + yy * s, x + w * s, y + yy * s, 0.008 * s, mix(roof, outline, 0.35));
    }
    cv.seg(x - 0.05 * s, y - 0.835 * s, x + 0.05 * s, y - 0.835 * s, 0.016 * s, mix(roof, outline, 0.3));
    // round attic window
    cv.ellipse_out(x, y - 0.62 * s, 0.045 * s, 0.07 * s, if lit { [255, 214, 130] } else { mix(wall, [170, 220, 245], 0.6) }, outline, 0.006 * s);
    cv.seg(x, y - 0.69 * s, x, y - 0.55 * s, 0.005 * s, outline);
    // windows with curtains and flower boxes
    for dx in [-0.17, 0.17] {
        cv.rrect(x + (dx - 0.075) * s, y - 0.44 * s, 0.15 * s, 0.20 * s, 0.015 * s, outline);
        cv.rrect(x + (dx - 0.062) * s, y - 0.43 * s, 0.124 * s, 0.18 * s, 0.01 * s, if lit { [255, 214, 130] } else { mix(wall, [170, 220, 245], 0.65) });
        cv.tri([(x + (dx - 0.062) * s, y - 0.43 * s), (x + (dx - 0.01) * s, y - 0.43 * s), (x + (dx - 0.062) * s, y - 0.30 * s)], accent);
        cv.tri([(x + (dx + 0.062) * s, y - 0.43 * s), (x + (dx + 0.01) * s, y - 0.43 * s), (x + (dx + 0.062) * s, y - 0.30 * s)], accent);
        cv.seg(x + dx * s, y - 0.43 * s, x + dx * s, y - 0.25 * s, 0.005 * s, outline);
        cv.rrect(x + (dx - 0.08) * s, y - 0.245 * s, 0.16 * s, 0.04 * s, 0.01 * s, mix(roof, outline, 0.2));
        for fx in [-0.05, 0.0, 0.05] {
            cv.ellipse(x + (dx + fx) * s, y - 0.255 * s, 0.02 * s, 0.03 * s, accent);
        }
    }
    // arched door, knob, porch awning and steps
    cv.rrect(x - 0.065 * s, y - 0.34 * s, 0.13 * s, 0.34 * s, 0.05 * s, mix(accent, outline, 0.25));
    cv.rrect(x - 0.045 * s, y - 0.30 * s, 0.09 * s, 0.13 * s, 0.03 * s, mix(accent, [255, 255, 255], 0.25));
    cv.ellipse(x + 0.04 * s, y - 0.16 * s, 0.012 * s, 0.02 * s, [255, 214, 110]);
    for i in 0..6 {
        let ax = x - 0.15 * s + i as f32 * 0.05 * s;
        cv.tri([(ax, y - 0.40 * s), (ax + 0.05 * s, y - 0.40 * s), (ax + 0.025 * s, y - 0.335 * s)], if i % 2 == 0 { accent } else { mix(wall, [255, 255, 255], 0.5) });
    }
    cv.rrect(x - 0.10 * s, y - 0.035 * s, 0.20 * s, 0.035 * s, 0.01 * s, mix(wall, outline, 0.35));
    // stone path from the door
    for (dy, w) in [(0.05, 0.09), (0.13, 0.11), (0.22, 0.13)] {
        cv.ellipse(x, y + dy * s, w * s, 0.035 * s, mix(wall, outline, 0.22));
    }
}

fn fence(cv: &mut Canvas, x0: f32, x1: f32, y: f32, s: f32, c: Rgb) {
    let n = ((x1 - x0) / (0.055 * s)).max(2.0) as i32;
    for i in 0..=n {
        let x = x0 + (x1 - x0) * i as f32 / n as f32;
        cv.rrect(x - 0.011 * s, y - 0.16 * s, 0.022 * s, 0.16 * s, 0.008 * s, c);
        cv.tri([(x - 0.013 * s, y - 0.16 * s), (x + 0.013 * s, y - 0.16 * s), (x, y - 0.20 * s)], c);
    }
    cv.seg(x0, y - 0.12 * s, x1, y - 0.12 * s, 0.010 * s, c);
    cv.seg(x0, y - 0.05 * s, x1, y - 0.05 * s, 0.010 * s, c);
}

fn lamp(cv: &mut Canvas, x: f32, y: f32, s: f32, outline: Rgb, glow: Rgb) {
    cv.ellipse(x, y - 0.52 * s, 0.062 * s, 0.10 * s, mix(glow, [255, 255, 255], 0.35));
    cv.seg(x, y, x, y - 0.46 * s, 0.014 * s, outline);
    cv.rrect(x - 0.035 * s, y - 0.58 * s, 0.07 * s, 0.11 * s, 0.02 * s, glow);
    cv.tri([(x - 0.055 * s, y - 0.57 * s), (x + 0.055 * s, y - 0.57 * s), (x, y - 0.66 * s)], outline);
    cv.rrect(x - 0.04 * s, y - 0.03 * s, 0.08 * s, 0.03 * s, 0.01 * s, outline);
}

fn bench(cv: &mut Canvas, x: f32, y: f32, s: f32, c: Rgb, outline: Rgb) {
    for dy in [-0.22, -0.15] {
        cv.rrect(x - 0.20 * s, y + dy * s, 0.40 * s, 0.045 * s, 0.015 * s, c);
    }
    cv.rrect(x - 0.22 * s, y - 0.09 * s, 0.44 * s, 0.05 * s, 0.015 * s, c);
    for dx in [-0.17, 0.17] {
        cv.seg(x + dx * s, y - 0.24 * s, x + dx * s, y, 0.014 * s, outline);
    }
}

/// Distant layer: two hill bands with a pine tree line on the far one.
fn distant(cv: &mut Canvas, far: Rgb, near: Rgb, pine_c: Rgb, trunk: Rgb) {
    cv.ellipse(0.22, 0.86, 0.62, 0.42, far);
    cv.ellipse(0.85, 0.88, 0.58, 0.40, far);
    for (x, y, s) in [(0.06, 0.60, 0.16), (0.16, 0.57, 0.20), (0.30, 0.59, 0.15), (0.68, 0.58, 0.18), (0.80, 0.56, 0.22), (0.93, 0.59, 0.16)] {
        pine(cv, x, y, s, pine_c, trunk);
    }
    cv.ellipse(0.14, 1.06, 0.66, 0.44, near);
    cv.ellipse(0.90, 1.09, 0.62, 0.42, near);
}

/// Foreground frame: grass blades and big flowers along the bottom edge,
/// denser in the corners, clear in the middle where the pet stands.
fn foreground(cv: &mut Canvas, grass: Rgb, petals: [Rgb; 3], centre: Rgb) {
    for i in 0..46 {
        let x = i as f32 / 45.0;
        let tall = 0.028 + ((i * 29) % 10) as f32 * 0.005;
        cv.seg(x, 1.0, x + ((i % 3) as f32 - 1.0) * 0.008, 1.0 - tall, 0.0028, grass);
    }
    for (i, (x, y, s)) in [(0.04, 0.93, 1.5), (0.11, 0.97, 1.2), (0.20, 0.94, 1.0), (0.82, 0.95, 1.1), (0.91, 0.92, 1.5), (0.97, 0.97, 1.2)].into_iter().enumerate() {
        cv.flower(x, y, s, petals[i % 3], centre, grass);
    }
    for x in [0.07, 0.16, 0.86, 0.94] {
        cv.grass(x, 0.99, 1.6, grass);
    }
}

fn string_lights(cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, outline: Rgb, bulbs: [Rgb; 3]) {
    let mut prev = (x0, y0);
    for i in 1..=16 {
        let t = i as f32 / 16.0;
        let p = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t + (t * (1.0 - t)) * 0.16);
        cv.seg(prev.0, prev.1, p.0, p.1, 0.0025, outline);
        if i % 2 == 0 && i < 16 {
            cv.ellipse(p.0, p.1 + 0.018, 0.011, 0.018, bulbs[(i / 2) % 3]);
        }
        prev = p;
    }
}

// ------------------------------------------------------------------- animals

struct Ink {
    fur: Rgb,
    belly: Rgb,
    outline: Rgb,
    cheek: Rgb,
    ear: Rgb,
    accent: Rgb,
}

/// A sitting cat, centre (cx, cy), `s` its height in unit space.
fn cat_sitting(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink, eyes_open: bool) {
    let o = 0.006 * s;
    // tail curling round the side
    let tail = [(cx - 0.08 * s, cy + 0.36 * s), (cx - 0.18 * s, cy + 0.42 * s), (cx - 0.24 * s, cy + 0.36 * s), (cx - 0.25 * s, cy + 0.26 * s), (cx - 0.21 * s, cy + 0.18 * s)];
    cv.curve(&tail, 0.035 * s, ink.outline);
    cv.curve(&tail, 0.026 * s, ink.fur);
    // body and chest
    cv.ellipse_out(cx, cy + 0.18 * s, 0.135 * s, 0.24 * s, ink.fur, ink.outline, o);
    cv.ellipse(cx, cy + 0.24 * s, 0.08 * s, 0.16 * s, ink.belly);
    // stripes on the back, kept inside the body
    for dy in [0.02, 0.12, 0.22] {
        cv.seg(cx - 0.125 * s, cy + dy * s, cx - 0.085 * s, cy + (dy + 0.025) * s, 0.009 * s, ink.outline);
        cv.seg(cx + 0.125 * s, cy + dy * s, cx + 0.085 * s, cy + (dy + 0.025) * s, 0.009 * s, ink.outline);
    }
    // front legs and paws
    for dx in [-0.07, 0.07] {
        cv.rrect(cx + dx * s - 0.032 * s, cy + 0.26 * s, 0.064 * s, 0.17 * s, 0.03 * s, ink.fur);
        cv.ellipse_out(cx + dx * s, cy + 0.44 * s, 0.05 * s, 0.03 * s, ink.belly, ink.outline, o * 0.7);
    }
    cat_head(cv, cx, cy - 0.18 * s, s, ink, eyes_open);
}

fn cat_head(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink, eyes_open: bool) {
    let o = 0.006 * s;
    for dx in [-1.0, 1.0] {
        cv.tri([(cx + dx * 0.105 * s, cy - 0.11 * s), (cx + dx * 0.13 * s, cy - 0.32 * s), (cx + dx * 0.025 * s, cy - 0.19 * s)], ink.outline);
        cv.tri([(cx + dx * 0.097 * s, cy - 0.12 * s), (cx + dx * 0.118 * s, cy - 0.29 * s), (cx + dx * 0.038 * s, cy - 0.18 * s)], ink.fur);
        cv.tri([(cx + dx * 0.09 * s, cy - 0.14 * s), (cx + dx * 0.105 * s, cy - 0.25 * s), (cx + dx * 0.05 * s, cy - 0.175 * s)], ink.ear);
    }
    cv.ellipse_out(cx, cy, 0.135 * s, 0.17 * s, ink.fur, ink.outline, o);
    for dx in [-0.05, 0.0, 0.05] {
        cv.seg(cx + dx * s, cy - 0.14 * s, cx + dx * s, cy - 0.09 * s, 0.011 * s, ink.outline);
    }
    for dx in [-0.06, 0.06] {
        if eyes_open {
            cv.ellipse(cx + dx * s, cy - 0.01 * s, 0.02 * s, 0.032 * s, ink.outline);
            cv.ellipse(cx + dx * s + 0.007 * s, cy - 0.022 * s, 0.007 * s, 0.011 * s, [255, 255, 255]);
        } else {
            cv.curve(&[(cx + dx * s - 0.03 * s, cy - 0.01 * s), (cx + dx * s, cy + 0.012 * s), (cx + dx * s + 0.03 * s, cy - 0.01 * s)], 0.009 * s, ink.outline);
        }
        cv.ellipse(cx + dx * 1.7 * s, cy + 0.05 * s, 0.035 * s, 0.022 * s, ink.cheek);
        for k in 0..3 {
            let dy = (k as f32 - 1.0) * 0.025 * s;
            cv.seg(cx + dx * 1.3 * s, cy + 0.04 * s + dy, cx + dx * 2.2 * s, cy + 0.03 * s + dy * 1.6, 0.004 * s, ink.outline);
        }
    }
    cv.tri([(cx - 0.022 * s, cy + 0.035 * s), (cx + 0.022 * s, cy + 0.035 * s), (cx, cy + 0.065 * s)], ink.cheek);
    cv.curve(&[(cx, cy + 0.065 * s), (cx - 0.02 * s, cy + 0.09 * s), (cx - 0.045 * s, cy + 0.085 * s)], 0.007 * s, ink.outline);
    cv.curve(&[(cx, cy + 0.065 * s), (cx + 0.02 * s, cy + 0.09 * s), (cx + 0.045 * s, cy + 0.085 * s)], 0.007 * s, ink.outline);
}

/// A walking cat facing right, chasing something just ahead of it.
fn cat_walking(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink) {
    let o = 0.006 * s;
    cv.curve(&[(cx - 0.24 * s, cy - 0.05 * s), (cx - 0.36 * s, cy - 0.22 * s), (cx - 0.34 * s, cy - 0.42 * s)], 0.034 * s, ink.outline);
    cv.curve(&[(cx - 0.24 * s, cy - 0.05 * s), (cx - 0.36 * s, cy - 0.22 * s), (cx - 0.34 * s, cy - 0.42 * s)], 0.025 * s, ink.fur);
    for (dx, dy) in [(-0.18, 0.20), (-0.10, 0.24), (0.14, 0.24), (0.22, 0.18)] {
        cv.seg(cx + dx * s, cy + 0.08 * s, cx + (dx + 0.03) * s, cy + dy * s, 0.03 * s, ink.outline);
        cv.seg(cx + dx * s, cy + 0.08 * s, cx + (dx + 0.03) * s, cy + dy * s, 0.022 * s, ink.fur);
    }
    cv.ellipse_out(cx, cy, 0.24 * s, 0.19 * s, ink.fur, ink.outline, o);
    cv.ellipse(cx + 0.02 * s, cy + 0.08 * s, 0.16 * s, 0.10 * s, ink.belly);
    for dx in [-0.16, -0.05, 0.06] {
        cv.seg(cx + dx * s, cy - 0.14 * s, cx + dx * s, cy - 0.06 * s, 0.013 * s, ink.outline);
    }
    cat_head(cv, cx + 0.30 * s, cy - 0.14 * s, s * 0.92, ink, true);
}

/// A sitting dog, centre (cx, cy), `s` its height in unit space.
fn dog_sitting(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink) {
    let o = 0.006 * s;
    cv.curve(&[(cx + 0.12 * s, cy + 0.36 * s), (cx + 0.26 * s, cy + 0.38 * s), (cx + 0.32 * s, cy + 0.26 * s)], 0.036 * s, ink.outline);
    cv.curve(&[(cx + 0.12 * s, cy + 0.36 * s), (cx + 0.26 * s, cy + 0.38 * s), (cx + 0.32 * s, cy + 0.26 * s)], 0.027 * s, ink.fur);
    cv.ellipse_out(cx, cy + 0.18 * s, 0.14 * s, 0.24 * s, ink.fur, ink.outline, o);
    cv.ellipse(cx, cy + 0.25 * s, 0.085 * s, 0.16 * s, ink.belly);
    cv.ellipse(cx - 0.11 * s, cy + 0.10 * s, 0.07 * s, 0.10 * s, mix(ink.fur, ink.outline, 0.35));
    for dx in [-0.075, 0.075] {
        cv.rrect(cx + dx * s - 0.034 * s, cy + 0.26 * s, 0.068 * s, 0.17 * s, 0.03 * s, ink.fur);
        cv.ellipse_out(cx + dx * s, cy + 0.44 * s, 0.055 * s, 0.032 * s, ink.belly, ink.outline, o * 0.7);
    }
    dog_head(cv, cx, cy - 0.20 * s, s, ink);
    // collar and tag
    cv.seg(cx - 0.085 * s, cy - 0.02 * s, cx + 0.085 * s, cy - 0.02 * s, 0.013 * s, ink.accent);
    cv.ellipse_out(cx, cy + 0.015 * s, 0.028 * s, 0.034 * s, [255, 214, 110], ink.outline, o * 0.6);
}

fn dog_head(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink) {
    let o = 0.006 * s;
    for dx in [-1.0, 1.0] {
        cv.ellipse_out(cx + dx * 0.13 * s, cy - 0.02 * s, 0.055 * s, 0.17 * s, mix(ink.fur, ink.outline, 0.30), ink.outline, o);
    }
    cv.ellipse_out(cx, cy, 0.14 * s, 0.175 * s, ink.fur, ink.outline, o);
    cv.ellipse(cx + 0.07 * s, cy - 0.06 * s, 0.06 * s, 0.10 * s, mix(ink.fur, ink.outline, 0.35));
    for dx in [-0.075, 0.075] {
        cv.ellipse(cx + dx * s, cy - 0.03 * s, 0.021 * s, 0.033 * s, ink.outline);
        cv.ellipse(cx + dx * s + 0.007 * s, cy - 0.042 * s, 0.007 * s, 0.011 * s, [255, 255, 255]);
        cv.ellipse(cx + dx * 1.75 * s, cy + 0.05 * s, 0.034 * s, 0.021 * s, ink.cheek);
    }
    // snout, nose, tongue
    cv.ellipse_out(cx, cy + 0.08 * s, 0.075 * s, 0.085 * s, ink.belly, ink.outline, o * 0.7);
    cv.ellipse(cx, cy + 0.045 * s, 0.038 * s, 0.028 * s, ink.outline);
    cv.rrect(cx - 0.028 * s, cy + 0.10 * s, 0.056 * s, 0.075 * s, 0.026 * s, ink.cheek);
    cv.seg(cx, cy + 0.11 * s, cx, cy + 0.16 * s, 0.006 * s, mix(ink.cheek, ink.outline, 0.3));
}

/// A running dog facing right, ears and tongue flying.
fn dog_running(cv: &mut Canvas, cx: f32, cy: f32, s: f32, ink: &Ink) {
    let o = 0.006 * s;
    cv.curve(&[(cx - 0.26 * s, cy - 0.06 * s), (cx - 0.40 * s, cy - 0.20 * s), (cx - 0.46 * s, cy - 0.12 * s)], 0.036 * s, ink.outline);
    cv.curve(&[(cx - 0.26 * s, cy - 0.06 * s), (cx - 0.40 * s, cy - 0.20 * s), (cx - 0.46 * s, cy - 0.12 * s)], 0.027 * s, ink.fur);
    for (x0, y0, x1, y1) in [(-0.18, 0.08, -0.34, 0.24), (-0.10, 0.10, -0.16, 0.30), (0.16, 0.10, 0.30, 0.26), (0.22, 0.08, 0.38, 0.16)] {
        cv.seg(cx + x0 * s, cy + y0 * s, cx + x1 * s, cy + y1 * s, 0.032 * s, ink.outline);
        cv.seg(cx + x0 * s, cy + y0 * s, cx + x1 * s, cy + y1 * s, 0.023 * s, ink.fur);
    }
    cv.ellipse_out(cx, cy, 0.25 * s, 0.19 * s, ink.fur, ink.outline, o);
    cv.ellipse(cx + 0.02 * s, cy + 0.09 * s, 0.17 * s, 0.10 * s, ink.belly);
    cv.ellipse(cx - 0.12 * s, cy - 0.05 * s, 0.09 * s, 0.09 * s, mix(ink.fur, ink.outline, 0.35));
    dog_head(cv, cx + 0.33 * s, cy - 0.16 * s, s * 0.95, ink);
}

// -------------------------------------------------------------------- scenes

fn ink(theme: &crate::style::CartoonTheme) -> Ink {
    Ink {
        fur: rgb(theme.paw),
        belly: if theme.light { rgb(theme.surface) } else { rgb(theme.pal.text) },
        outline: rgb(theme.pal.text),
        cheek: rgb(theme.cheek),
        ear: rgb(theme.ear),
        accent: rgb(theme.pal.accent),
    }
}

/// Render one scene as RGB bytes (row-major, top first) at `w`x`h`.
pub fn render(variant: &Variant, theme: &crate::style::CartoonTheme, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.clamp(320, 3840) as usize, h.clamp(200, 2160) as usize);
    let mut cv = Canvas::new(w, h);
    let t = theme;
    let (bg, soft, paw, accent, outline) = (rgb(t.pal.bg), rgb(t.paw_soft), rgb(t.paw), rgb(t.pal.accent), rgb(t.outline));
    let ink = ink(t);
    let trunk = mix(outline, paw, 0.35);
    match variant.id {
        "pagi-cerah" => {
            cv.gradient(mix(bg, [170, 225, 235], 0.55), mix(bg, [255, 240, 200], 0.4));
            cv.ellipse(0.88, 0.14, 0.05, 0.085, [255, 214, 110]);
            cv.cloud(0.30, 0.12, 1.0, [255, 255, 255]);
            cv.cloud(0.64, 0.09, 0.8, [255, 255, 255]);
            distant(&mut cv, mix(soft, [140, 205, 150], 0.5), mix(soft, [105, 185, 120], 0.55), mix([90, 165, 110], outline, 0.2), trunk);
            fence(&mut cv, 0.03, 0.97, 0.72, 0.55, mix(bg, outline, 0.30));
            tree(&mut cv, 0.16, 0.82, 0.64, mix([110, 195, 125], soft, 0.2), mix([90, 175, 110], soft, 0.25), trunk, accent);
            bush(&mut cv, 0.33, 0.80, 0.7, mix([100, 185, 115], soft, 0.2), [240, 140, 170]);
            bush(&mut cv, 0.90, 0.82, 0.8, mix([100, 185, 115], soft, 0.2), [255, 190, 90]);
            // watering can and pots by the tree
            cv.rrect(0.245, 0.80, 0.05, 0.055, 0.012, accent);
            cv.seg(0.245, 0.82, 0.215, 0.79, 0.008, accent);
            cv.curve(&[(0.27, 0.80), (0.27, 0.765), (0.295, 0.80)], 0.006, mix(accent, outline, 0.3));
            for (x, c) in [(0.36, [240, 140, 170]), (0.40, [255, 255, 255])] {
                cv.tri([(x - 0.02, 0.855), (x + 0.02, 0.855), (x + 0.014, 0.90)], mix(accent, outline, 0.2));
                cv.flower(x, 0.83, 0.9, c, [255, 214, 110], [80, 150, 90]);
            }
            cat_walking(&mut cv, 0.55, 0.70, 0.56, &ink);
            cv.curve(&[(0.78, 0.84), (0.74, 0.89), (0.69, 0.90), (0.65, 0.86)], 0.004, accent);
            cv.ellipse_out(0.82, 0.84, 0.045, 0.072, accent, outline, 0.004);
            for dy in [-0.03, 0.0, 0.03] {
                cv.curve(&[(0.782, 0.84 + dy), (0.82, 0.84 + dy * 1.6), (0.858, 0.84 + dy)], 0.004, mix(accent, outline, 0.35));
            }
            for dx in [-1.0, 1.0] {
                cv.ellipse(0.86 + dx * 0.022, 0.42, 0.024, 0.036, [170, 140, 240]);
                cv.ellipse(0.86 + dx * 0.018, 0.465, 0.018, 0.027, [240, 160, 200]);
            }
            cv.seg(0.86, 0.40, 0.86, 0.48, 0.005, outline);
            cv.paw(0.45, 0.90, 0.04, mix(soft, outline, 0.25));
            foreground(&mut cv, [75, 155, 95], [[240, 140, 170], [255, 255, 255], [255, 190, 90]], [255, 214, 110]);
        }
        "ungu-senja" => {
            let sky_top = mix(outline, [60, 45, 105], 0.55);
            cv.gradient(sky_top, mix(outline, accent, 0.30));
            for (x, y, s) in [(0.08, 0.10, 0.007), (0.22, 0.20, 0.005), (0.38, 0.08, 0.008), (0.55, 0.16, 0.005), (0.68, 0.08, 0.007), (0.95, 0.30, 0.006), (0.48, 0.28, 0.004), (0.14, 0.32, 0.005)] {
                cv.ellipse(x, y, s, s * 1.6, [255, 240, 200]);
            }
            cv.ellipse(0.86, 0.17, 0.05, 0.085, [255, 240, 200]);
            cv.ellipse(0.885, 0.155, 0.044, 0.074, mix(sky_top, [60, 45, 105], 0.25));
            distant(&mut cv, mix(outline, [70, 80, 110], 0.45), mix(outline, [55, 65, 85], 0.4), mix(outline, [40, 70, 70], 0.4), outline);
            house(&mut cv, 0.23, 0.84, 0.60, mix(bg, outline, 0.35), mix(accent, outline, 0.45), outline, accent, true);
            tree(&mut cv, 0.90, 0.84, 0.60, mix(outline, [60, 100, 80], 0.45), mix(outline, [50, 85, 70], 0.45), outline, [255, 214, 130]);
            lamp(&mut cv, 0.47, 0.86, 0.62, outline, [255, 214, 130]);
            bush(&mut cv, 0.08, 0.86, 0.7, mix(outline, [60, 100, 80], 0.4), [255, 214, 130]);
            // rug and the sleeping cat curled on it
            cv.ellipse(0.66, 0.90, 0.20, 0.06, mix(accent, outline, 0.30));
            cv.ellipse(0.66, 0.895, 0.165, 0.048, mix(accent, soft, 0.35));
            cv.ellipse_out(0.68, 0.825, 0.145, 0.095, ink.fur, outline, 0.004);
            cv.curve(&[(0.55, 0.87), (0.64, 0.90), (0.74, 0.89), (0.79, 0.85)], 0.018, outline);
            cv.curve(&[(0.55, 0.87), (0.64, 0.90), (0.74, 0.89), (0.79, 0.85)], 0.012, ink.fur);
            cat_head(&mut cv, 0.58, 0.795, 0.60, &ink, false);
            for (x, y) in [(0.40, 0.62), (0.80, 0.68), (0.52, 0.55)] {
                cv.ellipse(x, y, 0.006, 0.010, [255, 230, 150]);
            }
            foreground(&mut cv, mix(outline, [60, 100, 80], 0.45), [[255, 214, 130], [240, 160, 200], [200, 190, 240]], [255, 240, 200]);
        }
        "sakura-sore" => {
            // pink dusk in the cottage garden, petals drifting down
            cv.gradient(mix(bg, [250, 205, 220], 0.65), mix(bg, [245, 180, 175], 0.45));
            cv.ellipse(0.82, 0.30, 0.08, 0.13, mix(accent, [255, 225, 170], 0.5));
            cv.cloud(0.24, 0.12, 0.95, mix([255, 255, 255], [250, 220, 230], 0.5));
            cv.cloud(0.56, 0.08, 0.7, mix([255, 255, 255], [250, 220, 230], 0.5));
            distant(&mut cv, mix(soft, [235, 180, 195], 0.5), mix(soft, [220, 165, 150], 0.4), mix([180, 130, 150], outline, 0.2), trunk);
            house(&mut cv, 0.23, 0.86, 0.60, rgb(t.surface), mix([200, 110, 130], outline, 0.2), outline, accent, true);
            tree(&mut cv, 0.90, 0.86, 0.66, [248, 190, 210], [242, 165, 195], trunk, [255, 240, 245]);
            tree(&mut cv, 0.06, 0.84, 0.5, [248, 190, 210], [242, 165, 195], trunk, [255, 240, 245]);
            fence(&mut cv, 0.42, 0.72, 0.78, 0.5, mix(bg, outline, 0.35));
            bush(&mut cv, 0.45, 0.84, 0.7, mix([200, 170, 160], soft, 0.3), [250, 190, 210]);
            lamp(&mut cv, 0.76, 0.88, 0.55, outline, [255, 214, 160]);
            for i in 0..42 {
                let x = ((i * 41) % 100) as f32 / 100.0;
                let y = ((i * 29) % 70) as f32 / 100.0 + 0.08;
                cv.ellipse(x, y, 0.008, 0.013, [252, 205, 222]);
            }
            cat_sitting(&mut cv, 0.60, 0.56, 0.68, &ink, true);
            foreground(&mut cv, mix([170, 175, 130], outline, 0.15), [[250, 190, 210], [255, 255, 255], [245, 170, 190]], [255, 225, 170]);
        }
        "gerimis-teras" => {
            cv.gradient(mix(bg, [150, 175, 200], 0.35), mix(bg, outline, 0.20));
            cv.cloud(0.18, 0.12, 1.2, mix(soft, [255, 255, 255], 0.30));
            cv.cloud(0.56, 0.08, 1.0, mix(soft, [255, 255, 255], 0.20));
            cv.cloud(0.90, 0.14, 1.1, mix(soft, [255, 255, 255], 0.30));
            distant(&mut cv, mix(soft, outline, 0.35), mix(soft, outline, 0.48), mix(outline, [50, 90, 90], 0.4), outline);
            house(&mut cv, 0.20, 0.86, 0.58, mix(bg, [255, 244, 226], 0.35), mix(accent, outline, 0.35), outline, accent, true);
            tree(&mut cv, 0.90, 0.86, 0.60, mix([80, 140, 115], soft, 0.25), mix([70, 125, 105], soft, 0.25), trunk, accent);
            lamp(&mut cv, 0.40, 0.88, 0.60, outline, [255, 214, 130]);
            bench(&mut cv, 0.80, 0.90, 0.62, mix(paw, outline, 0.35), outline);
            for (x, y, rx) in [(0.30, 0.93, 0.10), (0.72, 0.95, 0.12), (0.52, 0.97, 0.08)] {
                cv.ellipse(x, y, rx, rx * 0.28, mix([150, 190, 225], bg, 0.30));
                cv.ellipse(x, y, rx * 0.55, rx * 0.15, mix([195, 225, 245], bg, 0.3));
                cv.ellipse(x, y, rx * 0.28, rx * 0.08, mix([150, 190, 225], bg, 0.30));
            }
            // umbrella over the dog, pole behind it so it never crosses the face
            cv.seg(0.64, 0.18, 0.64, 0.68, 0.006, outline);
            cv.half_ellipse(0.56, 0.32, 0.23, 0.20, mix([125, 158, 185], bg, 0.15));
            for dx in [-0.15, -0.075, 0.0, 0.075, 0.15] {
                cv.curve(&[(0.56, 0.125), (0.56 + dx * 0.7, 0.22), (0.56 + dx * 1.45, 0.32)], 0.004, mix([90, 120, 150], outline, 0.3));
            }
            cv.ellipse(0.56, 0.115, 0.012, 0.02, outline);
            dog_sitting(&mut cv, 0.54, 0.60, 0.62, &ink);
            for i in 0..80 {
                let x = ((i * 37) % 100) as f32 / 100.0;
                let y = ((i * 53) % 82) as f32 / 100.0 + 0.04;
                cv.seg(x, y, x - 0.012, y + 0.045, 0.0022, mix([195, 225, 245], bg, 0.20));
            }
            foreground(&mut cv, mix([80, 140, 115], outline, 0.25), [[240, 160, 200], [255, 214, 130], [200, 220, 245]], [255, 240, 200]);
        }
        "taman-basah" => {
            cv.gradient(mix(bg, [160, 215, 245], 0.55), mix(bg, [255, 240, 205], 0.35));
            cv.ellipse(0.10, 0.14, 0.05, 0.085, [255, 214, 110]);
            cv.cloud(0.42, 0.11, 1.0, [255, 255, 255]);
            cv.cloud(0.80, 0.17, 0.85, [255, 255, 255]);
            distant(&mut cv, mix(soft, [140, 205, 150], 0.45), mix(soft, [100, 185, 120], 0.55), mix([90, 165, 110], outline, 0.2), trunk);
            fence(&mut cv, 0.03, 0.97, 0.70, 0.55, mix([255, 244, 226], outline, 0.25));
            tree(&mut cv, 0.90, 0.84, 0.62, mix([110, 195, 125], soft, 0.2), mix([90, 175, 110], soft, 0.25), trunk, [240, 90, 90]);
            bush(&mut cv, 0.10, 0.84, 0.75, mix([100, 185, 115], soft, 0.2), [255, 255, 255]);
            // goal posts and a picnic blanket with a basket
            cv.seg(0.06, 0.86, 0.06, 0.62, 0.008, [255, 255, 255]);
            cv.seg(0.20, 0.86, 0.20, 0.62, 0.008, [255, 255, 255]);
            cv.seg(0.06, 0.62, 0.20, 0.62, 0.008, [255, 255, 255]);
            for i in 0..4 {
                for j in 0..2 {
                    cv.rrect(0.72 + i as f32 * 0.035, 0.90 + j as f32 * 0.035, 0.035, 0.035, 0.004, if (i + j) % 2 == 0 { [240, 90, 90] } else { [255, 255, 255] });
                }
            }
            cv.rrect(0.755, 0.865, 0.07, 0.045, 0.01, mix(paw, outline, 0.3));
            cv.curve(&[(0.76, 0.865), (0.79, 0.83), (0.82, 0.865)], 0.006, mix(paw, outline, 0.45));
            dog_running(&mut cv, 0.44, 0.70, 0.62, &ink);
            cv.ellipse_out(0.76, 0.76, 0.05, 0.08, [240, 90, 90], outline, 0.004);
            cv.curve(&[(0.715, 0.72), (0.76, 0.76), (0.805, 0.72)], 0.005, [255, 255, 255]);
            for r in [0.075, 0.10] {
                cv.curve(&[(0.76 - r, 0.70), (0.76 - r - 0.01, 0.76), (0.76 - r, 0.82)], 0.004, mix(soft, outline, 0.4));
            }
            foreground(&mut cv, [70, 155, 95], [[255, 255, 255], [240, 140, 170], [255, 190, 90]], [255, 214, 110]);
        }
        "sore-cokelat" => {
            cv.gradient(mix(bg, [125, 155, 215], 0.45), mix(bg, accent, 0.30));
            cv.ellipse(0.86, 0.16, 0.045, 0.074, [255, 240, 200]);
            cv.cloud(0.24, 0.12, 0.9, mix(soft, [255, 255, 255], 0.4));
            cv.cloud(0.58, 0.09, 0.7, mix(soft, [255, 255, 255], 0.3));
            distant(&mut cv, mix(soft, outline, 0.40), mix(soft, outline, 0.52), mix(outline, [50, 90, 90], 0.4), outline);
            house(&mut cv, 0.16, 0.70, 0.52, mix(bg, [255, 244, 226], 0.30), mix(accent, outline, 0.35), outline, accent, true);
            tree(&mut cv, 0.93, 0.72, 0.62, mix([80, 140, 115], soft, 0.25), mix([70, 125, 105], soft, 0.25), trunk, accent);
            // lake with reflections and a rowboat
            cv.rrect(0.0, 0.66, 1.0, 0.34, 0.0, mix([85, 150, 210], bg, 0.28));
            for (x, y, rx) in [(0.16, 0.74, 0.08), (0.72, 0.82, 0.11), (0.40, 0.92, 0.10), (0.88, 0.72, 0.07), (0.58, 0.72, 0.06), (0.24, 0.86, 0.07)] {
                cv.ellipse(x, y, rx, rx * 0.16, mix([195, 228, 250], bg, 0.32));
            }
            cv.ellipse(0.86, 0.74, 0.032, 0.011, mix([255, 240, 200], bg, 0.3));
            cv.quad([(0.10, 0.80), (0.24, 0.80), (0.215, 0.845), (0.125, 0.845)], mix(accent, outline, 0.3));
            cv.seg(0.17, 0.80, 0.17, 0.70, 0.006, trunk);
            cv.tri([(0.175, 0.70), (0.175, 0.79), (0.225, 0.79)], [255, 244, 226]);
            // dock the dog sits on, lantern at its end
            for i in 0..6 {
                cv.rrect(0.36 + i as f32 * 0.062, 0.845, 0.060, 0.034, 0.008, mix(paw, outline, 0.35));
            }
            cv.seg(0.39, 0.88, 0.39, 0.96, 0.010, mix(paw, outline, 0.5));
            cv.seg(0.70, 0.88, 0.70, 0.96, 0.010, mix(paw, outline, 0.5));
            lamp(&mut cv, 0.76, 0.86, 0.48, outline, [255, 214, 130]);
            dog_sitting(&mut cv, 0.54, 0.565, 0.58, &ink);
            for x in [0.05, 0.09, 0.92, 0.96] {
                cv.seg(x, 0.97, x + 0.01, 0.78, 0.004, mix([90, 170, 120], outline, 0.3));
                cv.ellipse(x + 0.01, 0.76, 0.008, 0.03, mix(paw, outline, 0.3));
            }
            foreground(&mut cv, mix([90, 160, 120], outline, 0.3), [[240, 160, 200], [255, 214, 130], [200, 220, 245]], [255, 240, 200]);
        }
        "senja-kelabu" => {
            let sky_top = mix(outline, [55, 40, 100], 0.55);
            cv.gradient(sky_top, mix(outline, accent, 0.28));
            for (x, y, s) in [(0.10, 0.08, 0.006), (0.34, 0.06, 0.005), (0.60, 0.10, 0.006), (0.88, 0.07, 0.005)] {
                cv.ellipse(x, y, s, s * 1.6, [255, 240, 200]);
            }
            cv.ellipse(0.93, 0.15, 0.04, 0.066, [255, 240, 200]);
            distant(&mut cv, mix(outline, [70, 80, 110], 0.45), mix(outline, [60, 62, 85], 0.4), mix(outline, [40, 70, 70], 0.4), outline);
            // market stalls left and right, string lights overhead
            for (x, awning) in [(0.16, [240, 90, 90]), (0.86, [90, 190, 200])] {
                cv.rrect(x - 0.11, 0.66, 0.22, 0.20, 0.012, mix(bg, [255, 244, 226], 0.30));
                for i in 0..6 {
                    let ax = x - 0.13 + i as f32 * 0.0435;
                    cv.tri([(ax, 0.58), (ax + 0.0435, 0.58), (ax + 0.0217, 0.66)], if i % 2 == 0 { awning } else { [255, 244, 226] });
                }
                cv.seg(x - 0.12, 0.58, x - 0.12, 0.86, 0.007, trunk);
                cv.seg(x + 0.12, 0.58, x + 0.12, 0.86, 0.007, trunk);
                for (dx, c) in [(-0.06, [255, 170, 60]), (0.0, [240, 90, 90]), (0.06, [140, 220, 120])] {
                    cv.rrect(x + dx - 0.028, 0.74, 0.056, 0.05, 0.008, mix(paw, outline, 0.35));
                    for fx in [-0.015, 0.0, 0.015] {
                        cv.ellipse(x + dx + fx, 0.735, 0.013, 0.02, c);
                    }
                }
                cv.ellipse(x, 0.63, 0.016, 0.026, [255, 214, 130]);
            }
            string_lights(&mut cv, 0.04, 0.30, 0.50, 0.22, outline, [[255, 214, 130], [240, 140, 170], [140, 220, 200]]);
            string_lights(&mut cv, 0.50, 0.22, 0.96, 0.30, outline, [[140, 220, 200], [255, 214, 130], [240, 140, 170]]);
            lamp(&mut cv, 0.36, 0.88, 0.58, outline, [255, 214, 130]);
            lamp(&mut cv, 0.76, 0.88, 0.55, outline, [255, 214, 130]);
            dog_sitting(&mut cv, 0.53, 0.58, 0.64, &ink);
            // a dropped satay skewer the dog is eyeing
            cv.seg(0.66, 0.92, 0.74, 0.88, 0.004, trunk);
            for i in 0..3 {
                cv.rrect(0.675 + i as f32 * 0.02, 0.905 - i as f32 * 0.01, 0.018, 0.026, 0.006, mix(accent, outline, 0.25));
            }
            foreground(&mut cv, mix(outline, [60, 100, 80], 0.45), [[255, 214, 130], [240, 140, 170], [140, 220, 200]], [255, 240, 200]);
        }
        _ => {
            // senja-bukit: dusk over the cottage garden, cat watching the sun
            cv.gradient(mix(bg, [255, 185, 125], 0.55), mix(bg, accent, 0.32));
            cv.ellipse(0.80, 0.34, 0.095, 0.155, mix(accent, [255, 220, 150], 0.45));
            cv.ellipse(0.80, 0.34, 0.072, 0.12, [255, 205, 120]);
            cv.cloud(0.22, 0.13, 1.0, mix([255, 255, 255], soft, 0.35));
            cv.cloud(0.54, 0.09, 0.75, mix([255, 255, 255], soft, 0.45));
            for (x, y) in [(0.36, 0.26), (0.44, 0.22), (0.66, 0.18)] {
                cv.curve(&[(x - 0.02, y), (x - 0.008, y - 0.012), (x, y)], 0.0035, outline);
                cv.curve(&[(x, y), (x + 0.008, y - 0.012), (x + 0.02, y)], 0.0035, outline);
            }
            distant(&mut cv, mix(soft, paw, 0.40), mix(soft, accent, 0.32), mix([120, 160, 100], outline, 0.25), trunk);
            house(&mut cv, 0.23, 0.86, 0.60, rgb(t.surface), mix(accent, outline, 0.30), outline, accent, true);
            tree(&mut cv, 0.90, 0.86, 0.62, mix([125, 185, 110], soft, 0.25), mix([105, 165, 100], soft, 0.25), trunk, accent);
            fence(&mut cv, 0.40, 0.72, 0.78, 0.5, mix(bg, outline, 0.35));
            bush(&mut cv, 0.44, 0.84, 0.7, mix([115, 180, 110], soft, 0.2), [240, 140, 170]);
            lamp(&mut cv, 0.70, 0.88, 0.58, outline, [255, 214, 130]);
            for (x, y, s) in [(0.36, 0.95, 0.035), (0.44, 0.91, 0.04), (0.51, 0.94, 0.045)] {
                cv.paw(x, y, s, mix(soft, outline, 0.30));
            }
            cat_sitting(&mut cv, 0.60, 0.56, 0.68, &ink, true);
            foreground(&mut cv, mix([110, 170, 95], outline, 0.15), [[240, 140, 170], [255, 255, 255], [255, 190, 90]], [255, 214, 110]);
        }
    }
    cv.px
}

/// The scene as a PNG (flat colours compress well; no asset files in the repo).
pub fn png_bytes(variant: &Variant, theme: &crate::style::CartoonTheme, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.clamp(320, 3840), h.clamp(200, 2160));
    let px = render(variant, theme, w, h);
    let mut raw = Vec::with_capacity((w * 3 + 1) as usize * h as usize);
    for y in 0..h as usize {
        raw.push(0); // filter: none
        raw.extend_from_slice(&px[y * w as usize * 3..(y + 1) * w as usize * 3]);
    }
    let idat = miniz_oxide::deflate::compress_to_vec(&raw, 6);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(data);
        let mut crc = 0xFFFF_FFFFu32;
        for b in kind.iter().chain(data) {
            crc ^= *b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        out.extend((!crc).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

// ------------------------------------------------------------- apply/restore

/// What applying the theme wallpaper did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Applied {
    /// The prepared scene is now the wallpaper.
    Set,
    /// The user picked a wallpaper by hand while the theme was on; it is
    /// user-owned and was left exactly as it is.
    KeptManual,
}

fn appdata() -> io::Result<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA"))
}

fn ledger_file() -> io::Result<PathBuf> {
    Ok(appdata()?.join(r"WinRust\cartoon-ownership.txt"))
}

fn load_ledger() -> crate::ownership::Ownership {
    ledger_file().ok().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| crate::ownership::Ownership::from_text(&t)).unwrap_or_default()
}

fn save_ledger(ledger: &crate::ownership::Ownership) -> io::Result<()> {
    let path = ledger_file()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, ledger.to_text())
}

/// The live wallpaper state as ownership values (path + fit).
fn snapshot() -> BTreeMap<String, String> {
    let mut v = BTreeMap::new();
    if let Some(p) = crate::wallpaper::current_path() {
        v.insert("wallpaper".into(), p.to_string_lossy().into_owned());
    }
    v.insert("wallpaper-fit".into(), crate::wallpaper::fit().name().into());
    v
}

/// Pure planning, split out for tests: observe manual edits first (a hand
/// pick while the theme owns the wallpaper becomes user-owned), then apply
/// the theme layer. The returned changes are what to write to Windows.
fn plan_apply(ledger: &mut crate::ownership::Ownership, current: &BTreeMap<String, String>, path: &str) -> Vec<crate::ownership::Change> {
    ledger.observe(current);
    ledger.apply(crate::ownership::THEME_LAYER, current, &[("wallpaper", path), ("wallpaper-fit", "fill")])
}

fn plan_restore(ledger: &mut crate::ownership::Ownership, current: &BTreeMap<String, String>) -> Vec<crate::ownership::Change> {
    ledger.observe(current);
    ledger.remove_layer(crate::ownership::THEME_LAYER, current)
}

fn write_changes(changes: &[crate::ownership::Change]) -> bool {
    let mut ok = true;
    for change in changes {
        match (change.key.as_str(), &change.value) {
            ("wallpaper", Some(path)) => ok &= crate::wallpaper::set_for_monitor(None, std::path::Path::new(path)) || crate::wallpaper::set_system(std::path::Path::new(path)),
            ("wallpaper", None) => ok &= crate::wallpaper::clear_system(),
            ("wallpaper-fit", Some(fit)) => ok &= crate::wallpaper::set_fit(crate::wallpaper::Fit::parse(fit)),
            _ => {}
        }
    }
    ok
}

/// Generate the scene file (1920x1080) under `%APPDATA%\WinRust\wallpapers`
/// and apply it as the theme layer's wallpaper. A manual pick made while
/// the theme was on is kept ([`Applied::KeptManual`]).
pub fn apply(theme: &crate::style::CartoonTheme, variant_id: &str) -> io::Result<Applied> {
    let variant = variant(theme, variant_id);
    let dir = appdata()?.join(r"WinRust\wallpapers");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}-{}.png", theme.id, variant.id));
    let bytes = png_bytes(variant, theme, 1920, 1080);
    std::fs::write(&path, &bytes)?;
    if std::fs::read(&path)? != bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "wallpaper file did not read back"));
    }
    let mut ledger = load_ledger();
    let changes = plan_apply(&mut ledger, &snapshot(), &path.to_string_lossy());
    save_ledger(&ledger)?;
    if !changes.iter().any(|c| c.key == "wallpaper") {
        return Ok(Applied::KeptManual);
    }
    if !write_changes(&changes) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Windows refused the wallpaper change"));
    }
    Ok(Applied::Set)
}

/// Roll the theme wallpaper back: the pre-theme wallpaper and fit return
/// exactly, unless the user picked one by hand meanwhile (theirs stays).
/// False when no theme wallpaper layer was applied.
pub fn restore() -> io::Result<bool> {
    let mut ledger = load_ledger();
    if !ledger.has_layer(crate::ownership::THEME_LAYER) {
        return Ok(false);
    }
    let changes = plan_restore(&mut ledger, &snapshot());
    save_ledger(&ledger)?;
    if !write_changes(&changes) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Windows refused the wallpaper restore"));
    }
    Ok(true)
}

/// The generated file for one variant, without generating it: Settings
/// matches the live wallpaper against these paths for the picker state.
pub fn variant_path(theme: &crate::style::CartoonTheme, variant: &Variant) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\wallpapers").join(format!("{}-{}.png", theme.id, variant.id)))
}

/// A variant picked by hand in Settings: generate and set it, then pin it
/// user-owned (not theme-owned), so reapplying/switching/leaving a theme
/// never overwrites the manual choice.
pub fn apply_manual(theme: &crate::style::CartoonTheme, variant_id: &str) -> io::Result<PathBuf> {
    let variant = variant(theme, variant_id);
    let dir = appdata()?.join(r"WinRust\wallpapers");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}-{}.png", theme.id, variant.id));
    let bytes = png_bytes(variant, theme, 1920, 1080);
    std::fs::write(&path, &bytes)?;
    if std::fs::read(&path)? != bytes {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "wallpaper file did not read back"));
    }
    let _ = crate::wallpaper::set_fit(crate::wallpaper::Fit::Fill);
    if !(crate::wallpaper::set_for_monitor(None, &path) || crate::wallpaper::set_system(&path)) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Windows refused the wallpaper change"));
    }
    let mut ledger = load_ledger();
    ledger.mark_user_owned("wallpaper", Some(&path.to_string_lossy()));
    save_ledger(&ledger)?;
    Ok(path)
}

/// The user picked a wallpaper by hand in Settings: pin it user-owned so no
/// theme apply or rollback overwrites it. Manual stays manual even when
/// picked before the theme (mockup: manual settings are not carried by a
/// theme/profile), matching the Settings ledger's `@wallpaper` pin.
pub fn note_manual_pick(path: Option<&str>) -> io::Result<()> {
    let mut ledger = load_ledger();
    ledger.mark_user_owned("wallpaper", path);
    save_ledger(&ledger)
}

/// The wallpaper the user picked by hand, when one is pinned: every
/// theme that brings its own wallpaper (cartoon, retro) must leave this
/// exact picture standing. `None` when no manual pick is pinned.
pub fn manual_pin() -> Option<String> {
    let ledger = load_ledger();
    match ledger.user_owned_value("wallpaper") {
        Some(Some(path)) if !path.is_empty() => Some(path.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> &'static crate::style::CartoonTheme {
        crate::style::cartoon_theme("senja-oren").unwrap()
    }
    fn dog() -> &'static crate::style::CartoonTheme {
        crate::style::cartoon_theme("gerimis-cokelat").unwrap()
    }

    #[test]
    fn four_variants_per_species_in_theme_palette() {
        assert_eq!(variants(cat()).len(), 4);
        assert_eq!(variants(dog()).len(), 4);
        assert_eq!(variant(cat(), "gerimis-teras").species, crate::pet::Species::Cat, "the other species' scene never applies");
        assert_eq!(variant(dog(), "junk").id, "gerimis-teras");
        for theme in [cat(), dog()] {
            for v in variants(theme) {
                let px = render(v, theme, 320, 200);
                assert_eq!(px.len(), 320 * 200 * 3);
                // the theme's own colours are in the scene (one identity)
                let has = |c: u32| px.chunks(3).any(|p| p == rgb(c));
                assert!(has(theme.paw) || has(theme.pal.accent), "{}: theme colour present", v.id);
                assert_eq!(render(v, theme, 320, 200), px, "{}: deterministic", v.id);
            }
        }
    }

    #[test]
    fn png_is_well_formed() {
        let b = png_bytes(variant(cat(), "senja-bukit"), cat(), 320, 200);
        assert_eq!(&b[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&b[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(b[16..20].try_into().unwrap()), 320);
        assert_eq!(u32::from_be_bytes(b[20..24].try_into().unwrap()), 200);
        assert!(b.windows(4).any(|w| w == b"IDAT") && b.windows(4).any(|w| w == b"IEND"));
    }

    #[test]
    fn manual_wallpaper_is_never_overwritten() {
        use crate::ownership::Ownership;
        let snap = |wall: Option<&str>| {
            let mut v = BTreeMap::new();
            if let Some(w) = wall {
                v.insert("wallpaper".into(), w.into());
            }
            v.insert("wallpaper-fit".into(), "fit".into());
            v
        };
        // the user's own wallpaper before the theme: covered while the
        // theme is on, restored exactly when it goes off
        let mut ledger = Ownership::new();
        let changes = plan_apply(&mut ledger, &snap(Some(r"C:\mine.jpg")), r"C:\theme.png");
        assert!(changes.iter().any(|c| c.key == "wallpaper" && c.value.as_deref() == Some(r"C:\theme.png")));
        // after apply the live fit is the theme's "fill", not the pre-theme "fit"
        let mut live = snap(Some(r"C:\theme.png"));
        live.insert("wallpaper-fit".into(), "fill".into());
        let changes = plan_restore(&mut ledger, &live);
        assert!(changes.iter().any(|c| c.key == "wallpaper" && c.value.as_deref() == Some(r"C:\mine.jpg")), "pre-theme wallpaper returns");
        assert!(changes.iter().any(|c| c.key == "wallpaper-fit" && c.value.as_deref() == Some("fit")));
        // a hand pick while the theme is on becomes user-owned: reapplying
        // the theme, switching variant and rollback all leave it alone
        let mut ledger = Ownership::new();
        plan_apply(&mut ledger, &snap(Some(r"C:\mine.jpg")), r"C:\theme.png");
        let changes = plan_apply(&mut ledger, &snap(Some(r"C:\hand-picked.jpg")), r"C:\theme2.png");
        assert!(!changes.iter().any(|c| c.key == "wallpaper"), "manual pick kept on reapply");
        let changes = plan_restore(&mut ledger, &snap(Some(r"C:\hand-picked.jpg")));
        assert!(!changes.iter().any(|c| c.key == "wallpaper"), "manual pick kept on rollback");
        assert!(ledger.is_user_owned("wallpaper"));
    }
}
