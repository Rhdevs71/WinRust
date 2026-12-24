//! topbar: the bar's own vector icons, drawn shapes at one stroke weight.
//! Never the icon font (whose glyphs change with the icon setting and sit on
//! their own baseline) and never emoji: the island's HUD and live activities,
//! the volume OSD, the bar's speaker/bell/cable and the battery all draw from
//! this one set, so every surface speaks the same icon language.

use super::*;

/// One drawn icon. Coordinates in `draw_vec_icon` are box units (-0.5..0.5),
/// so every icon shares the same optical size and stroke at any scale.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VecIcon {
    Note,
    Sun,
    Calendar,
    Clock,
    Wrench,
    Sliders,
    Chip,
    Play,
    Pause,
    Prev,
    Next,
    Speaker,     // two arcs: loud
    SpeakerMid,  // one arc
    SpeakerLow,  // one short arc
    SpeakerZero, // the cone alone: volume at zero, not muted
    SpeakerMute, // cone and a cross
    Output,
    Camera,
    Bell,
    Keys,    // Caps Lock: a keyboard
    Timer,   // an hourglass, distinct from the Clock tab's stopwatch
    Down,    // a transfer coming down into a tray
    Up,      // a transfer going up out of a tray
    Copy,    // two overlapping sheets
    Cut,     // scissors: a move on its way
    Pack,    // a closed box
    Extract, // an open box with the file coming down out of it
    Trash,
    Backup, // two chasing arrows: the copy that keeps itself current
    Update, // one circular arrow: a restart waiting
    Gauge,  // the system row
    Battery,
    BatteryCharge,
    Cable, // wired network, beside the drawn wifi arcs
    Record, // a ring around a filled disc: recording, or the button that starts it
    Mic,    // dictation: a microphone in its cradle
    MicOff, // the same, crossed: dictation off or refused
}

/// The speaker for a level: muted and zero are different states and read
/// differently, as the old glyphs did. Pure.
pub(crate) fn speaker_icon(vol: i32, muted: bool) -> VecIcon {
    match (muted, vol) {
        (true, _) => VecIcon::SpeakerMute,
        (_, ..=0) => VecIcon::SpeakerZero,
        (_, 1..=33) => VecIcon::SpeakerLow,
        (_, 34..=66) => VecIcon::SpeakerMid,
        _ => VecIcon::Speaker,
    }
}

/// One stroke weight for every vector icon at a given size. Pure.
pub(crate) fn icon_stroke(size: f32) -> f32 {
    (size * 0.11).clamp(1.3, 2.6)
}

/// Draws `icon` centred on (cx, cy) in a `size` px box, in `ink`.
pub(crate) unsafe fn draw_vec_icon(dc: HDC, icon: VecIcon, cx: i32, cy: i32, size: i32, ink: u32) {
    let (cx, cy, u) = (cx as f32, cy as f32, size.max(8) as f32);
    let argb = 0xFF00_0000 | (ink & 255) << 16 | (ink & 0xFF00) | (ink >> 16 & 255);
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+: a small filled diamond still marks the spot
        let d = (u * 0.36) as i32;
        fill(dc, RECT { left: cx as i32 - d / 2, top: cy as i32 - d / 2, right: cx as i32 - d / 2 + d, bottom: cy as i32 - d / 2 + d }, ink, d);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(argb, icon_stroke(u), UnitPixel, &mut pen);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    if !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        windows_sys::Win32::Graphics::GdiPlus::GdipSetPenLineJoin(pen, windows_sys::Win32::Graphics::GdiPlus::LineJoinRound);
    }
    // box units -> window px
    let x = |v: f32| cx + v * u;
    let y = |v: f32| cy + v * u;
    let line = |g: *mut GpGraphics, pen: *mut GpPen, x1: f32, y1: f32, x2: f32, y2: f32| {
        if !pen.is_null() {
            GdipDrawLine(g, pen, x(x1), y(y1), x(x2), y(y2));
        }
    };
    let ring = |g: *mut GpGraphics, pen: *mut GpPen, ccx: f32, ccy: f32, rx: f32, ry: f32| {
        if !pen.is_null() {
            windows_sys::Win32::Graphics::GdiPlus::GdipDrawEllipse(g, pen, x(ccx - rx), y(ccy - ry), rx * 2.0 * u, ry * 2.0 * u);
        }
    };
    let disc = |g: *mut GpGraphics, br: *mut GpSolidFill, ccx: f32, ccy: f32, rx: f32, ry: f32| {
        if !br.is_null() {
            GdipFillEllipse(g, br as *mut GpBrush, x(ccx - rx), y(ccy - ry), rx * 2.0 * u, ry * 2.0 * u);
        }
    };
    let rect = |g: *mut GpGraphics, pen: *mut GpPen, x1: f32, y1: f32, x2: f32, y2: f32| {
        if !pen.is_null() {
            windows_sys::Win32::Graphics::GdiPlus::GdipDrawRectangle(g, pen, x(x1), y(y1), (x2 - x1) * u, (y2 - y1) * u);
        }
    };
    let fill_rect = |g: *mut GpGraphics, br: *mut GpSolidFill, x1: f32, y1: f32, x2: f32, y2: f32| {
        if !br.is_null() {
            windows_sys::Win32::Graphics::GdiPlus::GdipFillRectangle(g, br as *mut GpBrush, x(x1), y(y1), (x2 - x1) * u, (y2 - y1) * u);
        }
    };
    let poly = |g: *mut GpGraphics, br: *mut GpSolidFill, pts: &[(f32, f32)]| {
        if !br.is_null() {
            let p: Vec<windows_sys::Win32::Graphics::GdiPlus::PointF> =
                pts.iter().map(|&(px, py)| windows_sys::Win32::Graphics::GdiPlus::PointF { X: x(px), Y: y(py) }).collect();
            windows_sys::Win32::Graphics::GdiPlus::GdipFillPolygon(g, br as *mut GpBrush, p.as_ptr(), p.len() as i32, FillModeAlternate);
        }
    };
    let tri = |g: *mut GpGraphics, br: *mut GpSolidFill, pts: [(f32, f32); 3]| poly(g, br, &pts);
    let arc = |g: *mut GpGraphics, pen: *mut GpPen, ccx: f32, ccy: f32, r: f32, from: f32, sweep: f32| {
        if !pen.is_null() {
            GdipDrawArc(g, pen, x(ccx - r), y(ccy - r), r * 2.0 * u, r * 2.0 * u, from, sweep);
        }
    };
    match icon {
        VecIcon::Note => {
            disc(g, br, -0.10, 0.30, 0.19, 0.14);
            line(g, pen, 0.08, 0.30, 0.08, -0.36);
            line(g, pen, 0.08, -0.36, 0.34, -0.26);
            line(g, pen, 0.34, -0.26, 0.34, -0.08);
        }
        VecIcon::Sun => {
            ring(g, pen, 0.0, 0.0, 0.20, 0.20);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                line(g, pen, a.cos() * 0.30, a.sin() * 0.30, a.cos() * 0.42, a.sin() * 0.42);
            }
        }
        VecIcon::Calendar => {
            rect(g, pen, -0.36, -0.28, 0.36, 0.38);
            line(g, pen, -0.36, -0.08, 0.36, -0.08);
            line(g, pen, -0.18, -0.42, -0.18, -0.28);
            line(g, pen, 0.18, -0.42, 0.18, -0.28);
            for dx in [-0.16, 0.02] {
                for dy in [0.08, 0.24] {
                    disc(g, br, dx, dy, 0.045, 0.045);
                }
            }
        }
        VecIcon::Clock => {
            ring(g, pen, 0.0, 0.04, 0.36, 0.36);
            line(g, pen, 0.0, 0.04, 0.0, -0.18);
            line(g, pen, 0.0, 0.04, 0.16, 0.12);
            line(g, pen, -0.10, -0.42, 0.10, -0.42);
        }
        VecIcon::Wrench => {
            // open jaw at the top right, handle down to the bottom left
            arc(g, pen, 0.16, -0.16, 0.23, -38.0, 276.0);
            line(g, pen, 0.02, -0.02, -0.32, 0.36);
            line(g, pen, 0.16, -0.16, 0.38, -0.38);
        }
        VecIcon::Sliders => {
            for (dy, kx) in [(-0.26, -0.12), (0.0, 0.16), (0.26, -0.02)] {
                line(g, pen, -0.38, dy, 0.38, dy);
                disc(g, br, kx, dy, 0.09, 0.09);
            }
        }
        VecIcon::Chip => {
            rect(g, pen, -0.28, -0.28, 0.28, 0.28);
            rect(g, pen, -0.12, -0.12, 0.12, 0.12);
            for t in [-0.16, 0.0, 0.16] {
                line(g, pen, t, -0.42, t, -0.28);
                line(g, pen, t, 0.28, t, 0.42);
                line(g, pen, -0.42, t, -0.28, t);
                line(g, pen, 0.28, t, 0.42, t);
            }
        }
        VecIcon::Play => tri(g, br, [(-0.20, -0.32), (-0.20, 0.32), (0.36, 0.0)]),
        VecIcon::Pause => {
            fill_rect(g, br, -0.28, -0.32, -0.08, 0.32);
            fill_rect(g, br, 0.08, -0.32, 0.28, 0.32);
        }
        VecIcon::Prev => {
            fill_rect(g, br, -0.38, -0.30, -0.26, 0.30);
            tri(g, br, [(0.36, -0.32), (0.36, 0.32), (-0.14, 0.0)]);
        }
        VecIcon::Next => {
            fill_rect(g, br, 0.26, -0.30, 0.38, 0.30);
            tri(g, br, [(-0.36, -0.32), (-0.36, 0.32), (0.14, 0.0)]);
        }
        VecIcon::Speaker | VecIcon::SpeakerMid | VecIcon::SpeakerLow | VecIcon::SpeakerZero | VecIcon::SpeakerMute | VecIcon::Output => {
            fill_rect(g, br, -0.40, -0.12, -0.22, 0.12);
            tri(g, br, [(-0.22, -0.12), (-0.22, 0.12), (0.02, 0.34)]);
            tri(g, br, [(-0.22, -0.12), (0.02, -0.34), (0.02, 0.34)]);
            match icon {
                VecIcon::Speaker => {
                    arc(g, pen, 0.02, 0.0, 0.20, -55.0, 110.0);
                    arc(g, pen, 0.02, 0.0, 0.34, -55.0, 110.0);
                }
                VecIcon::SpeakerMid => arc(g, pen, 0.02, 0.0, 0.24, -55.0, 110.0),
                VecIcon::SpeakerLow => arc(g, pen, 0.02, 0.0, 0.17, -45.0, 90.0),
                VecIcon::SpeakerZero => disc(g, br, 0.22, 0.0, 0.045, 0.045),
                VecIcon::SpeakerMute => {
                    line(g, pen, 0.14, -0.16, 0.38, 0.16);
                    line(g, pen, 0.38, -0.16, 0.14, 0.16);
                }
                _ => {
                    // Output: the next device, a chevron past the speaker
                    line(g, pen, 0.16, -0.18, 0.34, 0.0);
                    line(g, pen, 0.34, 0.0, 0.16, 0.18);
                }
            }
        }
        VecIcon::Camera => {
            rect(g, pen, -0.40, -0.22, 0.40, 0.34);
            line(g, pen, -0.14, -0.22, -0.08, -0.36);
            line(g, pen, -0.08, -0.36, 0.14, -0.36);
            line(g, pen, 0.14, -0.36, 0.20, -0.22);
            ring(g, pen, 0.0, 0.06, 0.16, 0.16);
            disc(g, br, 0.28, -0.10, 0.04, 0.04);
        }
        VecIcon::Bell => {
            arc(g, pen, 0.0, -0.02, 0.27, 180.0, 180.0); // the dome
            line(g, pen, -0.27, -0.02, -0.34, 0.26);
            line(g, pen, 0.27, -0.02, 0.34, 0.26);
            line(g, pen, -0.38, 0.26, 0.38, 0.26); // the rim
            disc(g, br, 0.0, 0.38, 0.07, 0.07); // the clapper
            line(g, pen, 0.0, -0.36, 0.0, -0.29); // the loop's stem
        }
        VecIcon::Keys => {
            rect(g, pen, -0.42, -0.26, 0.42, 0.30);
            for dx in [-0.28, -0.10, 0.08, 0.26] {
                disc(g, br, dx, -0.10, 0.04, 0.04);
            }
            line(g, pen, -0.20, 0.14, 0.20, 0.14); // the space bar
        }
        VecIcon::Timer => {
            line(g, pen, -0.26, -0.40, 0.26, -0.40);
            line(g, pen, -0.26, 0.40, 0.26, 0.40);
            line(g, pen, -0.20, -0.40, 0.20, 0.40);
            line(g, pen, 0.20, -0.40, -0.20, 0.40);
            tri(g, br, [(-0.13, 0.40), (0.13, 0.40), (0.0, 0.16)]); // the sand that has run through
        }
        VecIcon::Down | VecIcon::Up => {
            let (tip, tail) = if icon == VecIcon::Down { (0.10, -0.40) } else { (-0.40, 0.10) };
            line(g, pen, 0.0, tail, 0.0, tip);
            let dir = if icon == VecIcon::Down { 1.0 } else { -1.0 };
            line(g, pen, -0.16, tip - dir * 0.16, 0.0, tip);
            line(g, pen, 0.16, tip - dir * 0.16, 0.0, tip);
            // the tray it lands in / leaves from
            line(g, pen, -0.36, 0.18, -0.36, 0.38);
            line(g, pen, 0.36, 0.18, 0.36, 0.38);
            line(g, pen, -0.36, 0.38, 0.36, 0.38);
        }
        VecIcon::Copy => {
            rect(g, pen, -0.34, -0.40, 0.20, 0.24); // the sheet behind
            rect(g, pen, -0.16, -0.20, 0.38, 0.42); // the copy in front
        }
        VecIcon::Cut => {
            ring(g, pen, -0.28, 0.28, 0.11, 0.11);
            ring(g, pen, 0.02, 0.34, 0.11, 0.11);
            line(g, pen, -0.20, 0.20, 0.30, -0.36); // the blades, crossed
            line(g, pen, -0.02, 0.26, -0.34, -0.30);
        }
        VecIcon::Pack => {
            rect(g, pen, -0.36, -0.24, 0.36, 0.36);
            line(g, pen, -0.36, -0.24, 0.0, -0.40); // the lid's fold
            line(g, pen, 0.36, -0.24, 0.0, -0.40);
            line(g, pen, 0.0, -0.40, 0.0, 0.36); // the tape seam
        }
        VecIcon::Extract => {
            line(g, pen, -0.36, 0.02, -0.36, 0.38);
            line(g, pen, 0.36, 0.02, 0.36, 0.38);
            line(g, pen, -0.36, 0.38, 0.36, 0.38);
            line(g, pen, -0.36, 0.02, -0.14, -0.12); // the flaps, open
            line(g, pen, 0.36, 0.02, 0.14, -0.12);
            line(g, pen, 0.0, -0.42, 0.0, -0.08); // the file coming down out of it
            line(g, pen, -0.13, -0.21, 0.0, -0.08);
            line(g, pen, 0.13, -0.21, 0.0, -0.08);
        }
        VecIcon::Trash => {
            line(g, pen, -0.38, -0.26, 0.38, -0.26); // the lid
            line(g, pen, -0.12, -0.38, 0.12, -0.38); // its handle
            line(g, pen, -0.28, -0.26, -0.22, 0.40);
            line(g, pen, 0.28, -0.26, 0.22, 0.40);
            line(g, pen, -0.22, 0.40, 0.22, 0.40);
            line(g, pen, 0.0, -0.10, 0.0, 0.26); // one rib
        }
        VecIcon::Backup => {
            arc(g, pen, 0.0, 0.0, 0.32, -160.0, 150.0);
            arc(g, pen, 0.0, 0.0, 0.32, 20.0, 150.0);
            tri(g, br, [(0.30, -0.34), (0.42, -0.08), (0.14, -0.12)]); // arrowheads
            tri(g, br, [(-0.30, 0.34), (-0.42, 0.08), (-0.14, 0.12)]);
        }
        VecIcon::Update => {
            arc(g, pen, 0.0, 0.02, 0.33, -60.0, 300.0);
            tri(g, br, [(0.36, -0.30), (0.40, -0.02), (0.13, -0.14)]);
        }
        VecIcon::Gauge => {
            arc(g, pen, 0.0, 0.10, 0.36, 180.0, 180.0); // the dial
            line(g, pen, -0.36, 0.10, 0.36, 0.10);
            line(g, pen, 0.0, 0.10, 0.20, -0.12); // the needle, up in the warning end
            disc(g, br, 0.0, 0.10, 0.06, 0.06);
            line(g, pen, -0.20, 0.34, 0.20, 0.34); // its foot
        }
        VecIcon::Battery | VecIcon::BatteryCharge => {
            rect(g, pen, -0.42, -0.22, 0.30, 0.22);
            fill_rect(g, br, 0.34, -0.10, 0.44, 0.10); // the terminal nub
            if icon == VecIcon::BatteryCharge {
                poly(g, br, &[(-0.02, -0.34), (-0.20, 0.06), (-0.05, 0.06), (-0.10, 0.34), (0.10, -0.06), (-0.05, -0.06)]);
            } else {
                fill_rect(g, br, -0.34, -0.14, 0.02, 0.14); // half charge
            }
        }
        VecIcon::Record => {
            ring(g, pen, 0.0, 0.0, 0.38, 0.38);
            disc(g, br, 0.0, 0.0, 0.17, 0.17);
        }
        VecIcon::Mic | VecIcon::MicOff => {
            ring(g, pen, 0.0, -0.14, 0.14, 0.24); // the capsule
            arc(g, pen, 0.0, -0.04, 0.28, 0.0, 180.0); // the cradle under it
            line(g, pen, 0.0, 0.24, 0.0, 0.40); // the stem
            line(g, pen, -0.16, 0.42, 0.16, 0.42); // the foot
            if icon == VecIcon::MicOff {
                line(g, pen, -0.34, -0.40, 0.34, 0.40);
            }
        }
        VecIcon::Cable => {
            rect(g, pen, -0.30, -0.40, 0.30, 0.02); // the plug head
            for dx in [-0.15, 0.0, 0.15] {
                line(g, pen, dx, -0.40, dx, -0.26); // its contacts
            }
            line(g, pen, 0.0, 0.02, 0.0, 0.20);
            arc(g, pen, 0.0, 0.20, 0.20, 0.0, 180.0); // the cable curving away
        }
    }
    if !pen.is_null() {
        GdipDeletePen(pen);
    }
    if !br.is_null() {
        GdipDeleteBrush(br as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
}

/// The battery as the bar draws it — outline, terminal nub, the charge as a
/// fill, a bolt over it while plugged in — centred on (cx, cy) at `w`×`h`.
/// `bg` is the surface behind it: the bolt is cut out of the fill in that
/// colour so it stays readable on a full green cell. One drawing for the
/// island and any HUD that shows a charge; the bar keeps its own animated
/// charging bars in paint.rs.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_battery(dc: HDC, cx: i32, cy: i32, w: i32, h: i32, pct: i32, ac: bool, ink: u32, bg: u32) {
    let (x0, y0) = (cx - w / 2, cy - h / 2);
    let body = RECT { left: x0, top: y0, right: x0 + w - (w / 8).max(2), bottom: y0 + h };
    fill(dc, body, ink, (h / 3).max(2));
    let inset = (h / 8).max(1);
    fill(dc, RECT { left: body.left + inset, top: body.top + inset, right: body.right - inset, bottom: body.bottom - inset }, bg, (h / 4).max(2));
    let inner_w = body.right - body.left - 2 * inset - inset;
    let fw = (inner_w * pct.clamp(0, 100) / 100).max(if pct > 0 { inset } else { 0 });
    if fw > 0 {
        fill(dc, RECT { left: body.left + 2 * inset, top: body.top + 2 * inset, right: body.left + 2 * inset + fw, bottom: body.bottom - 2 * inset }, ink, inset.max(1));
    }
    fill(dc, RECT { left: body.right + 1, top: cy - h / 5, right: x0 + w, bottom: cy + h / 5 }, ink, 1); // the nub
    if ac {
        // the bolt, cut out of the fill: drawn in bg, then its core in ink
        let (bw, bh) = ((w / 3).max(4) as f32, (h + h / 2).max(6) as f32);
        let bolt = |c: u32, k: f32| {
            let pts = [(0.62, 0.0), (0.18, 0.55), (0.42, 0.55), (0.30, 1.0), (0.82, 0.42), (0.56, 0.42), (0.78, 0.0)];
            let mut g: *mut GpGraphics = null_mut();
            if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
                return;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut br: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br);
            if !br.is_null() {
                let (ox, oy) = (cx as f32 - bw * k / 2.0, cy as f32 - bh * k / 2.0);
                let p: Vec<windows_sys::Win32::Graphics::GdiPlus::PointF> = pts
                    .iter()
                    .map(|&(px, py)| windows_sys::Win32::Graphics::GdiPlus::PointF { X: ox + px * bw * k, Y: oy + py * bh * k })
                    .collect();
                windows_sys::Win32::Graphics::GdiPlus::GdipFillPolygon(g, br as *mut GpBrush, p.as_ptr(), p.len() as i32, FillModeAlternate);
                GdipDeleteBrush(br as *mut GpBrush);
            }
            GdipDeleteGraphics(g);
        };
        bolt(bg, 1.25);
        bolt(ink, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_levels_are_distinct_states() {
        assert_eq!(speaker_icon(50, true), VecIcon::SpeakerMute);
        assert_eq!(speaker_icon(0, true), VecIcon::SpeakerMute);
        assert_eq!(speaker_icon(0, false), VecIcon::SpeakerZero);
        assert_eq!(speaker_icon(1, false), VecIcon::SpeakerLow);
        assert_eq!(speaker_icon(33, false), VecIcon::SpeakerLow);
        assert_eq!(speaker_icon(34, false), VecIcon::SpeakerMid);
        assert_eq!(speaker_icon(66, false), VecIcon::SpeakerMid);
        assert_eq!(speaker_icon(67, false), VecIcon::Speaker);
        assert_eq!(speaker_icon(100, false), VecIcon::Speaker);
    }

    #[test]
    fn one_stroke_weight_grows_and_clamps() {
        assert_eq!(icon_stroke(8.0), 1.3);
        assert!(icon_stroke(16.0) < icon_stroke(24.0));
        assert_eq!(icon_stroke(64.0), 2.6);
    }
}
