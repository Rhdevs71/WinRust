//! One shared set of glass design tokens for every surface that draws a
//! translucent or raised panel: the bar, the island and Settings.
//!
//! The glass definition these tokens encode (owner, mandatory): a white or
//! light translucent fill (white alpha about 0.18-0.35 in a light look,
//! readable), backdrop blur of 12-24 px with saturation, one 1 px brighter
//! rim with a specular top highlight, a soft diffused tinted shadow only as
//! depth, and a generous radius. One surface, one rim: no ghost, no double
//! edge, no halo rectangle — the shadow is soft and offset, never a second
//! outline. Exactly one layer owns the translucency (the painted fill);
//! DWM acrylic behind it supplies blur and saturation with no tint of its
//! own, so the two never stack into a washed-out double translucency.
//!
//! A glass style or theme only changes the tokens through existing state:
//! `enabled` mirrors [`Style::glass`] (cartoon surfaces stay solid cream
//! everywhere, island included; the animal theme is not glass), the
//! radius follows the theme / `radius.txt` with a generous floor while
//! glass is enabled, and the colours follow the palette (which already
//! carries the active theme and the user's own colours).
//!
//! Token colours are blended with the same truncating mix the topbar and
//! Settings painters use, not the rounding [`super::mix`], so a surface that
//! switches to a token keeps its exact pixels.

use super::{Pal, Style};
use std::sync::Mutex;

/// `a` moved toward `b` by `t` (0..1), per channel, truncating like the
/// painters' local `mix` helpers (see the module note).
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| ((a >> s & 255) as f32 * (1.0 - t) + (b >> s & 255) as f32 * t) as u32;
    ch(0) | ch(8) << 8 | ch(16) << 16
}

/// The background alpha (0..=255) for an opacity percent, as the bar has
/// always computed it. Percents over 100 are clamped.
pub fn alpha_for_opacity(opacity_pct: u8) -> u8 {
    (255 * opacity_pct.min(100) as u32 / 100) as u8
}

/// The material a glass surface is drawn with, in the island's choice order
/// (`island-material` in personal.txt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GlassMaterial {
    Solid,
    Glass,
    Tinted,
    Clear,
}

impl GlassMaterial {
    /// The material an `island-material` index names; anything unknown is solid.
    pub fn from_index(index: u8) -> GlassMaterial {
        match index {
            1 => GlassMaterial::Glass,
            2 => GlassMaterial::Tinted,
            3 => GlassMaterial::Clear,
            _ => GlassMaterial::Solid,
        }
    }
}

/// One material's surface tokens: how far the background is pulled toward the
/// accent, the border colour, and the background's own alpha (text and
/// controls stay opaque, only the background goes see-through).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlassSurface {
    pub tint_mix: f32,
    pub border: u32,
    pub alpha: u8,
}

/// The surface tokens for `material` over a surface whose border, text and
/// accent colours are `line`, `text` and `accent`. `accent_chosen` says the
/// user picked a colour of their own instead of the theme's: even a solid
/// surface then tints a little, else the choice would only show in tiny
/// accents. Solid with the theme accent is the identity. Pure.
pub fn glass_surface(material: GlassMaterial, accent_chosen: bool, line: u32, text: u32, accent: u32) -> GlassSurface {
    match material {
        // glass: the one brighter rim catches the light; the fill alpha
        // keeps text readable over a colourful wallpaper (the island has
        // no DWM blur behind it, so it cannot go as clear as the bar)
        GlassMaterial::Glass => GlassSurface { tint_mix: 0.10, border: blend(line, text, 0.55), alpha: 168 },
        GlassMaterial::Tinted => GlassSurface { tint_mix: 0.38, border: blend(line, accent, 0.45), alpha: 224 },
        // clear needs its one rim to read as a shape at all
        GlassMaterial::Clear => GlassSurface { tint_mix: 0.06, border: blend(line, text, 0.70), alpha: 104 },
        GlassMaterial::Solid => {
            if accent_chosen {
                GlassSurface { tint_mix: 0.16, border: blend(line, accent, 0.30), alpha: 255 }
            } else {
                GlassSurface { tint_mix: 0.0, border: line, alpha: 255 }
            }
        }
    }
}

/// The shared glass tokens, derived from the current look. Logical px for
/// sizes, milliseconds for motion, COLORREF for colours.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlassTokens {
    /// The style itself is glass (Oxid): its renderer draws the material and
    /// the bar effects do not fight it. Mirrors [`Style::glass`].
    pub enabled: bool,
    /// The tint laid over the blur: the background pulled toward the accent.
    pub tint: u32,
    /// How far `tint` is pulled from the background toward the accent.
    pub tint_mix: f32,
    /// The background's alpha for the chosen bar opacity.
    pub surface_alpha: u8,
    /// The DWM tint alpha behind a blur accent: the minimum live value.
    /// Never 0 -- a fully transparent acrylic/blur tint is the pale-halo
    /// rectangle shape; 1 keeps the backdrop alive with no visible tint.
    pub blur_alpha: u8,
    /// The DWM tint alpha behind an acrylic accent, likewise 1: acrylic
    /// supplies blur and saturation only; the painted fill owns the
    /// translucency, so the surface is never tinted twice.
    pub acrylic_alpha: u8,
    /// The glass fill colour: white in a light look, the background lifted
    /// toward white in a dark one (white text stays readable on it).
    pub fill: u32,
    /// The fill's alpha: 0.18-0.35 of white in a light look; a dark look
    /// needs more body under white text over a bright wallpaper.
    pub fill_alpha: u8,
    /// Backdrop blur radius, logical px (12-24).
    pub blur_px: u8,
    /// Backdrop saturation multiplier the acrylic/liquid renderer applies.
    pub saturation: f32,
    /// The one 1 px rim: brighter than the fill, never a second outline.
    pub rim: u32,
    pub rim_alpha: u8,
    /// Specular top highlight colour and alpha; painters fade it down the
    /// top third and may brighten it under the pointer (the cheap liquid
    /// reaction — no refraction pass needed).
    pub specular: u32,
    pub specular_alpha: u8,
    /// Soft diffused shadow alpha (depth only, offset, never an outline).
    pub shadow_alpha: u8,
    /// Corner radius of controls and list items (0 = square corners).
    pub radius: u8,
    /// Corner radius of panels and drop-downs: one step above `radius`.
    pub radius_large: u8,
    /// The hairline border colour of a raised surface.
    pub border: u32,
    /// The hairline's width, logical px.
    pub border_width: u8,
    /// How far a hovered or lit surface is pulled toward the text colour.
    pub hover_mix: f32,
    /// How far the light catch on a glass edge is pulled toward the text colour.
    pub highlight_mix: f32,
    /// How far a side surface (the Settings sidebar) is pulled toward the text colour.
    pub side_mix: f32,
    /// How far an off or disabled control is pulled toward the text colour.
    pub off_mix: f32,
    /// The drop shadow colour under a floating panel.
    pub shadow: u32,
    /// How far a light look's shadow is pulled from the background toward black.
    pub shadow_mix_light: f32,
    /// How far a dark look's shadow is pulled from the background toward black.
    pub shadow_mix_dark: f32,
    /// How far the shadow spreads past the panel on each side, logical px.
    pub shadow_spread_x: i32,
    /// How far the shadow starts below the panel's top, logical px.
    pub shadow_top: i32,
    /// How far the shadow ends below the panel's bottom, logical px.
    pub shadow_bottom: i32,
    /// Hover-in motion.
    pub motion_fast_ms: u32,
    /// Hover-out and drop-down motion.
    pub motion_ms: u32,
    /// Press feedback motion.
    pub motion_slow_ms: u32,
}

impl GlassTokens {
    /// The tokens for one look. Pure: the caller reads the style, palette,
    /// light/dark, corner radius and bar opacity from wherever they live
    /// (`glass_tokens` reads the shared state). `radius` is clamped like
    /// `corner_radius` clamps it, and square styles stay square.
    pub fn derive(style: Style, pal: &Pal, light: bool, radius: u8, opacity_pct: u8) -> GlassTokens {
        let enabled = style.glass();
        // generous radius while glass is on; other styles keep theirs
        let radius = if style.square() { 0 } else if enabled { radius.clamp(16, 24) } else { radius.min(24) };
        GlassTokens {
            enabled,
            tint: blend(pal.bg, pal.accent, 0.35),
            tint_mix: 0.35,
            surface_alpha: alpha_for_opacity(opacity_pct),
            blur_alpha: 1,
            acrylic_alpha: 1,
            fill: if light { super::rgb(255, 255, 255) } else { blend(pal.bg, super::rgb(255, 255, 255), 0.12) },
            fill_alpha: if light { 89 } else { 190 }, // light: 0.35, the readable top of the range; dark: white text over a white/yellow wallpaper still clears 4.5:1
            blur_px: 18,
            saturation: 1.4,
            rim: blend(pal.bg, super::rgb(255, 255, 255), if light { 0.65 } else { 0.45 }),
            rim_alpha: if light { 200 } else { 150 },
            specular: super::rgb(255, 255, 255),
            specular_alpha: if light { 120 } else { 72 },
            shadow_alpha: if light { 56 } else { 110 },
            radius,
            radius_large: if radius == 0 { 0 } else if enabled { (radius + 8).max(24) } else { radius + 4 },
            border: blend(pal.bg, pal.text, 0.10),
            border_width: 1,
            hover_mix: 0.045,
            highlight_mix: 0.08,
            side_mix: 0.03,
            off_mix: 0.20,
            shadow: blend(pal.bg, 0, if light { 0.08 } else { 0.35 }),
            shadow_mix_light: 0.08,
            shadow_mix_dark: 0.35,
            shadow_spread_x: 6,
            shadow_top: 6,
            shadow_bottom: 18,
            motion_fast_ms: 130,
            motion_ms: 180,
            motion_slow_ms: 320,
        }
    }
}

struct Cached {
    at: u64,
    style: Style,
    pal: [u32; 7],
    light: bool,
    opacity: u8,
    tokens: GlassTokens,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// The tokens of the look in force now. Paint paths ask per frame, so the
/// result is cached: it is rebuilt when the style, palette, light/dark or bar
/// opacity changes (all already cached reads), at most once a second for the
/// corner radius file, and at once on the style broadcast (`invalidate`).
pub fn glass_tokens() -> GlassTokens {
    let style = super::style();
    let pal = super::pal();
    let light = style.light();
    let opacity = super::bar_opacity();
    let key = [pal.bg, pal.line, pal.hover, pal.active, pal.accent, pal.text, pal.dim];
    let now = super::now_ms();
    {
        let cache = CACHE.lock().unwrap();
        if let Some(c) = cache.as_ref() {
            if c.style == style && c.pal == key && c.light == light && c.opacity == opacity && now.saturating_sub(c.at) <= 1000 {
                return c.tokens;
            }
        }
    }
    let tokens = GlassTokens::derive(style, pal, light, super::corner_radius(), opacity);
    *CACHE.lock().unwrap() = Some(Cached { at: now.max(1), style, pal: key, light, opacity, tokens });
    tokens
}

/// The look changed elsewhere (style broadcast): the next `glass_tokens`
/// derives again instead of waiting out its second.
pub(crate) fn invalidate() {
    *CACHE.lock().unwrap() = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::rgb;

    fn pal() -> Pal {
        // the normal style's palette
        Pal { bg: rgb(22, 22, 24), line: rgb(46, 46, 50), hover: rgb(36, 36, 40), active: rgb(44, 44, 49), accent: rgb(10, 132, 255), text: rgb(245, 245, 247), dim: rgb(142, 142, 147) }
    }

    #[test]
    fn default_look_keeps_the_old_constants() {
        let t = GlassTokens::derive(Style::Normal, &pal(), false, 8, 100);
        assert!(!t.enabled, "the normal style is not glass");
        assert_eq!(t.surface_alpha, 255);
        assert_eq!((t.blur_alpha, t.acrylic_alpha), (1, 1), "minimum live tint, never the halo shape and never a second tint");
        assert_eq!((t.radius, t.radius_large, t.border_width), (8, 12, 1));
        assert_eq!((t.tint_mix, t.hover_mix, t.highlight_mix, t.side_mix, t.off_mix), (0.35, 0.045, 0.08, 0.03, 0.20));
        // the truncating blend the painters already used, channel by channel
        assert_eq!(t.tint, rgb(17, 60, 104));
        assert_eq!(t.border, blend(pal().bg, pal().text, 0.10));
        assert_eq!((t.shadow_spread_x, t.shadow_top, t.shadow_bottom), (6, 6, 18), "soft diffused shadow, offset only");
        assert_eq!((t.shadow_mix_light, t.shadow_mix_dark), (0.08, 0.35));
        assert_eq!((t.motion_fast_ms, t.motion_ms, t.motion_slow_ms), (130, 180, 320));
    }

    #[test]
    fn tokens_follow_the_style_theme_and_opacity() {
        // only the glass style enables the material; Win7's Aero look never did
        assert!(GlassTokens::derive(Style::Mac, &pal(), false, 8, 100).enabled);
        // the owner glass definition, in tokens: white fill alpha inside
        // 0.18-0.35 in a light look, blur 12-24 px with saturation, one
        // brighter rim, a specular top highlight, a generous radius
        let light_pal = Pal { bg: rgb(236, 238, 242), text: rgb(28, 28, 30), ..pal() };
        let g = GlassTokens::derive(Style::Mac, &light_pal, true, 8, 100);
        assert_eq!(g.fill, rgb(255, 255, 255));
        assert!((46..=89).contains(&g.fill_alpha), "white alpha 0.18-0.35, got {}", g.fill_alpha);
        assert!((12..=24).contains(&g.blur_px) && g.saturation > 1.0);
        assert!(g.radius >= 16 && g.radius_large >= 24, "generous radius");
        assert_eq!(g.border_width, 1, "one rim, 1 px");
        assert!(g.specular_alpha > 0 && g.rim_alpha > g.fill_alpha, "rim and specular read over the fill");
        let dark = GlassTokens::derive(Style::Mac, &pal(), false, 8, 100);
        assert!(dark.fill_alpha > g.fill_alpha, "white text needs more body over a bright wallpaper");
        assert!(!GlassTokens::derive(Style::Win7, &pal(), false, 8, 100).enabled);
        // square styles stay square whatever radius the theme asks for
        let square = GlassTokens::derive(Style::Terminal, &pal(), false, 24, 100);
        assert_eq!((square.radius, square.radius_large), (0, 0));
        // the radius clamps like corner_radius, the large step follows it
        let round = GlassTokens::derive(Style::Normal, &pal(), false, 99, 100);
        assert_eq!((round.radius, round.radius_large), (24, 28));
        assert_eq!(GlassTokens::derive(Style::Normal, &pal(), false, 0, 100).radius_large, 0);
        // the surface alpha is the bar opacity, clamped
        assert_eq!(alpha_for_opacity(40), 102);
        assert_eq!(alpha_for_opacity(200), 255);
        assert_eq!(GlassTokens::derive(Style::Normal, &pal(), false, 8, 70).surface_alpha, 178);
        // a light look casts a fainter shadow than a dark one
        let grey = Pal { bg: rgb(100, 100, 100), ..pal() };
        assert_eq!(GlassTokens::derive(Style::Normal, &grey, false, 8, 100).shadow, rgb(65, 65, 65));
        assert_eq!(GlassTokens::derive(Style::Normal, &grey, true, 8, 100).shadow, rgb(92, 92, 92));
    }

    #[test]
    fn surface_materials_keep_the_island_table() {
        let (line, text, accent) = (rgb(40, 40, 44), rgb(255, 255, 255), rgb(0, 120, 215));
        // solid with the theme accent is the identity, fully opaque
        assert_eq!(glass_surface(GlassMaterial::Solid, false, line, text, accent), GlassSurface { tint_mix: 0.0, border: line, alpha: 255 });
        let chosen = glass_surface(GlassMaterial::Solid, true, line, text, accent);
        assert_eq!((chosen.tint_mix, chosen.alpha), (0.16, 255));
        assert_eq!(chosen.border, blend(line, accent, 0.30));
        let glass = glass_surface(GlassMaterial::Glass, false, line, text, accent);
        assert_eq!((glass.tint_mix, glass.alpha), (0.10, 168));
        assert_eq!(glass.border, blend(line, text, 0.55), "the one brighter rim");
        let tinted = glass_surface(GlassMaterial::Tinted, true, line, text, accent);
        assert_eq!((tinted.tint_mix, tinted.alpha), (0.38, 224));
        assert_eq!(tinted.border, blend(line, accent, 0.45));
        let clear = glass_surface(GlassMaterial::Clear, false, line, text, accent);
        assert_eq!((clear.tint_mix, clear.alpha), (0.06, 104));
        assert_eq!(clear.border, blend(line, text, 0.70));
        assert!(clear.alpha < glass.alpha && glass.alpha < tinted.alpha, "clear is the most see-through");
        // the island's indices, unknown ones solid
        assert_eq!(GlassMaterial::from_index(0), GlassMaterial::Solid);
        assert_eq!(GlassMaterial::from_index(1), GlassMaterial::Glass);
        assert_eq!(GlassMaterial::from_index(2), GlassMaterial::Tinted);
        assert_eq!(GlassMaterial::from_index(3), GlassMaterial::Clear);
        assert_eq!(GlassMaterial::from_index(99), GlassMaterial::Solid);
    }
}
