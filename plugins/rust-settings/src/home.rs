//! rust-settings: the page icons and the window's animations.
//! Icons are flat vector marks from `glyphs.rs` on a coloured rounded square,
//! the explorer pane's language: no emoji, no icon font, no raised cubes.
//! Values move towards their targets once per painted frame; `paint` asks for
//! the next one while something still moves.

use super::*;
use crate::glyphs::{GLYPHS, Seg};
use std::{collections::HashMap, time::Instant};
use windows_sys::Win32::Graphics::GdiPlus::*;

const STAGGER: f32 = 0.03;

#[derive(Default)]
pub(super) struct Fx {
    frame: Option<Instant>,
    /// When the view on screen appeared (None until its first paint, so a slow start does not eat the animation).
    shown: Option<Instant>,
    rows: Vec<f32>, // sidebar / result hover, 0..1, grown to fit the lines on screen
    row: (Option<usize>, f32),
    back: f32,
    pub back_hover: bool,
    switches: HashMap<usize, f32>,
    scroll: f32,
    wheel: f32, // the part of a wheel step smaller than a pixel
    moving: bool,
    dt: f32,
    still: bool, // Windows' "animation effects" are off
    last_wheel: Option<Instant>, // the periodic refresh waits while this is fresh
}

thread_local! { pub(super) static FX: RefCell<Fx> = RefCell::new(Fx::default()) }

pub(super) fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// `v` closer to `target`, by the same amount per second at any frame rate; snaps when close.
pub(super) fn approach(v: f32, target: f32, dt: f32, speed: f32) -> f32 {
    let n = v + (target - v) * (1.0 - (-speed * dt).exp());
    if (target - n).abs() < 0.004 { target } else { n }
}

fn animations() -> bool {
    // asked once a second, not once a frame: it is a system call in paint
    thread_local! { static CACHE: std::cell::Cell<Option<(Instant, bool)>> = const { std::cell::Cell::new(None) } }
    if let Some((at, on)) = CACHE.get() {
        if at.elapsed() < std::time::Duration::from_secs(1) {
            return on;
        }
    }
    let mut on: i32 = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as _, 0) };
    CACHE.set(Some((Instant::now(), on != 0)));
    on != 0
}

impl Fx {
    pub(super) fn begin(&mut self) {
        let now = Instant::now();
        // after a pause the first step is one ordinary frame, not the whole pause
        self.dt = self.frame.map_or(0.008, |f| (now - f).as_secs_f32().min(0.033));
        self.frame = Some(now);
        self.moving = false;
        self.still = !animations();
        self.shown.get_or_insert(now);
    }
    pub(super) fn moving(&self) -> bool {
        self.moving
    }
    fn step(&mut self, v: f32, target: f32, speed: f32) -> f32 {
        let n = if self.still { target } else { approach(v, target, self.dt, speed) };
        self.moving |= n != target;
        n
    }
    /// A new page or search appears: its rows come in again, the scroll starts at the top.
    pub(super) fn enter(&mut self) {
        self.shown = None;
        self.row = (None, 0.0);
        self.switches.clear();
        (self.scroll, self.back_hover) = (0.0, false);
    }
    /// How far the `k`-th row of the view has come in, 0..1 (linear).
    pub(super) fn appear(&mut self, k: usize, length: f32) -> f32 {
        if self.still {
            return 1.0;
        }
        let delay = STAGGER * k.min(12) as f32;
        let t = self.shown.map_or(0.0, |s| (s.elapsed().as_secs_f32() - delay) / length);
        self.moving |= t < 1.0;
        t.clamp(0.0, 1.0)
    }
    /// How lit sidebar / result line `i` is under the pointer, 0..1.
    pub(super) fn line(&mut self, i: usize, over: bool) -> f32 {
        if self.rows.len() <= i {
            self.rows.resize(i + 1, 0.0);
        }
        self.rows[i] = self.step(self.rows[i], over as u8 as f32, 18.0);
        self.rows[i]
    }
    pub(super) fn row_hover(&mut self, i: Option<usize>) -> f32 {
        if self.row.0 != i {
            self.row = (i, 0.0);
        }
        self.row.1 = self.step(self.row.1, i.is_some() as u8 as f32, 18.0);
        self.row.1
    }
    pub(super) fn back(&mut self) -> f32 {
        self.back = self.step(self.back, self.back_hover as u8 as f32, 16.0);
        self.back
    }
    /// Where the knob of the switch in row `i` is, 0 (off) .. 1 (on).
    pub(super) fn knob(&mut self, i: usize, on: bool) -> f32 {
        let target = on as u8 as f32;
        let v = *self.switches.get(&i).unwrap_or(&target);
        let v = self.step(v, target, 18.0);
        self.switches.insert(i, v);
        v
    }
    pub(super) fn scroll(&mut self, target: i32) -> i32 {
        // fast enough to feel attached to the wheel (a ~45 ms time constant),
        // still smooth between the wheel's coarse steps
        self.scroll = self.step(self.scroll, target as f32, 22.0);
        self.scroll.round() as i32
    }
    /// How far (logical px) a wheel step of `delta` scrolls; touchpads send many tiny ones, so fractions add up.
    pub(super) fn wheel(&mut self, delta: i16) -> i32 {
        self.wheel -= delta as f32 * 100.0 / 120.0;
        let by = self.wheel.trunc();
        self.wheel -= by;
        by as i32
    }
    pub(super) fn note_wheel(&mut self) {
        self.last_wheel = Some(Instant::now());
    }
    /// The wheel turned a moment ago: a page rebuild now would land in the
    /// middle of the scroll the hand is still making.
    pub(super) fn wheel_recent(&self) -> bool {
        self.wheel_within(1200)
    }
    pub(super) fn wheel_within(&self, ms: u64) -> bool {
        self.last_wheel.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(ms))
    }
    /// Nothing but the scroll position can be changing on the page: it has finished coming in.
    pub(super) fn settled(&self) -> bool {
        self.shown.is_some_and(|s| s.elapsed().as_secs_f32() > 0.7) // rows have finished coming in (0.3 s + stagger)
    }
}

/// The back button of a Security sub-page (device px), at the content column's left.
pub(super) fn back_rect(cw: i32, dpi: i32) -> RECT {
    let p = |v: i32| v * dpi / 96;
    let l = col(cw, dpi).0;
    RECT { left: l, top: p(24), right: l + p(40), bottom: p(64) }
}

fn argb(color: u32, a: f32) -> u32 {
    ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | (color & 255) << 16 | (color & 0xFF00) | (color >> 16 & 255)
}

unsafe fn rounded(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    unsafe {
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok || path.is_null() {
            return null_mut();
        }
        let d = d.min(w).min(h).max(0.1);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        path
    }
}

unsafe fn fill(g: *mut GpGraphics, path: *mut GpPath, color: u32) {
    unsafe {
        if path.is_null() {
            return;
        }
        let mut br = null_mut();
        if GdipCreateSolidFill(color, &mut br) == Ok && !br.is_null() {
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeleteBrush(br as *mut GpBrush);
        }
    }
}

unsafe fn seg_path(segs: &[Seg], x: f32, y: f32, k: f32) -> *mut GpPath {
    unsafe {
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok || path.is_null() {
            return null_mut();
        }
        let at = |px: f32, py: f32| (x + px * k, y + py * k);
        let mut pen = (0.0, 0.0);
        for s in segs {
            match *s {
                Seg::M(px, py) => {
                    GdipStartPathFigure(path);
                    pen = at(px, py);
                }
                Seg::L(px, py) => {
                    let to = at(px, py);
                    GdipAddPathLine(path, pen.0, pen.1, to.0, to.1);
                    pen = to;
                }
                Seg::C(ax, ay, bx, by, px, py) => {
                    let (a, b, to) = (at(ax, ay), at(bx, by), at(px, py));
                    GdipAddPathBezier(path, pen.0, pen.1, a.0, a.1, b.0, b.1, to.0, to.1);
                    pen = to;
                }
                Seg::Z => {
                    GdipClosePathFigure(path);
                }
            }
        }
        path
    }
}

/// One set of paths in one colour, `k` px per grid unit; `filled` fills the
/// closed shapes as well as stroking them.
unsafe fn draw_segs(g: *mut GpGraphics, segs: &[Seg], x: f32, y: f32, k: f32, ink: u32, filled: bool, width: f32) {
    unsafe {
        if segs.is_empty() {
            return;
        }
        let path = seg_path(segs, x, y, k);
        if path.is_null() {
            return;
        }
        if filled {
            fill(g, path, ink);
        }
        let mut pen = null_mut();
        if GdipCreatePen1(ink, width, UnitPixel, &mut pen) == Ok && !pen.is_null() {
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawPath(g, pen, path);
            GdipDeletePen(pen);
        }
        GdipDeletePath(path);
    }
}

/// The paint's shared GDI+ graphics (draw::gp): one per paint, not one per
/// icon or mark. None when GDI+ never started: no GDI+ call is allowed then.
unsafe fn canvas(dc: HDC) -> Option<*mut GpGraphics> {
    unsafe { draw::gp(dc) }
}

/// A small vector mark (`glyphs::SEARCH`, `STAR`, a chevron...) centred on
/// (cx, cy), `s` px across, in `color`. `filled` is for the star.
pub(super) unsafe fn mark(dc: HDC, segs: &[Seg], filled: bool, cx: f32, cy: f32, s: f32, color: u32) {
    unsafe {
        let Some(g) = canvas(dc) else { return };
        let k = s / 24.0;
        draw_segs(g, segs, cx - 12.0 * k, cy - 12.0 * k, k, argb(color, 1.0), filled, (1.9 * k).max(1.2));
    }
}

/// The icon of page `i`, `s` px wide around (cx, cy): its white vector mark on
/// a flat coloured rounded square. Square styles get the bare mark in `mono`.
pub(super) unsafe fn icon(dc: HDC, i: usize, cx: f32, cy: f32, s: f32, alpha: f32, mono: Option<u32>) {
    unsafe {
        let Some(g) = canvas(dc) else { return };
        let Some(gl) = GLYPHS.get(i) else { return };
        if let Some(ink) = mono {
            let k = s * 0.86 / 24.0;
            let c = argb(ink, alpha);
            let width = if gl.body.is_empty() { 2.1 } else { 1.7 } * k;
            draw_segs(g, gl.body, cx - 12.0 * k, cy - 12.0 * k, k, c, true, width);
            draw_segs(g, gl.detail, cx - 12.0 * k, cy - 12.0 * k, k, c, false, width);
        } else {
            let tile = ICONS.get(i).copied().unwrap_or(0x808080);
            let face = rounded(cx - s / 2.0, cy - s / 2.0, s, s, s * 0.28);
            fill(g, face, argb(tile, alpha));
            if !face.is_null() {
                GdipDeletePath(face);
            }
            let k = s * 0.68 / 24.0;
            let white = argb(0xFF_FFFF, alpha);
            let width = if gl.body.is_empty() { 2.2 } else { 1.8 } * k;
            draw_segs(g, gl.body, cx - 12.0 * k, cy - 12.0 * k, k, white, true, width);
            draw_segs(g, gl.detail, cx - 12.0 * k, cy - 12.0 * k, k, if gl.cut { argb(tile, alpha) } else { white }, false, width);
        }
    }
}

/// Lays `color` over `r` with opacity `a`: fading what is under it, GDI text included.
pub(super) unsafe fn veil(dc: HDC, r: RECT, color: u32, a: f32, d: i32) {
    unsafe {
        // through the shared graphics, which also keeps the GDI+ startup
        // guard this call used to skip: a failed startup must not be called
        if a <= 0.0 {
            return;
        }
        let Some(g) = canvas(dc) else { return };
        let p = rounded(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, d as f32);
        fill(g, p, argb(color, a));
        if !p.is_null() {
            GdipDeletePath(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fx_lines_grow_to_fit_the_sidebar() {
        let mut fx = Fx::default();
        fx.still = true;
        assert_eq!(fx.line(0, true), 1.0);
        assert_eq!(fx.line(27, false), 0.0);
        assert_eq!(fx.rows.len(), 28);
    }

    #[test]
    fn values_reach_their_target() {
        let mut v = 0.0;
        for _ in 0..200 {
            v = approach(v, 1.0, 0.008, 16.0);
        }
        assert_eq!(v, 1.0);
        assert!(ease_out(0.0) == 0.0 && ease_out(2.0) == 1.0);
    }
}
