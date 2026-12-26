//! Desktop widget cards: clock, month calendar, weather, sticky note, system monitor, a photo
//! slideshow and the drawn scene cards (sun/moon, vinyl, orbit, polaroid, plant, aquarium,
//! rocket, living weather), one small window each, only while switched on (a card that is off has no window and
//! no timer). A card starts unlocked and drags by its whole body: pet,
//! music and vinyl tell a click from a drag by distance (a still press
//! feeds / skips, a moved press drags), and the note drags by its title
//! strip and frame so its EDIT keeps typing and text selection.
//! Locking it (right-click menu) parents it to the desktop's WorkerW layer
//! behind the icons, where it cannot be dragged; unlocking brings it back to
//! the bottom of the normal z-order. The WorkerW is found once and cached:
//! asking Progman to spawn it again on every sync (the old code, once per
//! card) made Explorer re-lay the desktop and the shortcut icons glitched
//! or vanished until a click forced a repaint. The place is saved as a share
//! of its monitor, so it survives restarts and resolution changes. Cards follow the theme palette;
//! opacity, click-through, scale (70..=150%), shape (rounded/pill/square/round) and accent
//! (theme/blue/pink/green/amber/violet/mono) are per card.
use super::*;
use crate::widgetcfg::{Cfg, DESK_ALL, DeskState, DeskWidget, calendar_grid, deoverlap, next_photo, photo_files, rel_to_abs};
use winrust_common::pet::{Accessory, Drink, Emotion, Food, Mood, PetConfig, PetState, Pose, Species};

const CLASS: &str = "WinRustDeskWidget";
const KEY: u32 = 0x00FF_00FF; // magenta colour key = transparent corners, as the free widgets use
static WORKERW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

struct Card {
    kind: DeskWidget,
    hwnd: HWND,
    edit: HWND, // the note's EDIT child, null for the rest
    last: String, // what the last paint showed: a timer repaints only when this changes
    photo: usize,
    photos: Vec<String>,
    photo_dir: String,
    desk: DeskState, // the state apply() last placed it with: the pet timer reads this, not the config file
    pet_ms: u32, // the pet timer's current interval (50 moving / 250 idle / 1000 hidden)
    pet_skip: Option<(i32, i32, i32, i32)>, // rect the pet timer invalidated: an identical frame may skip its blit
}

thread_local! {
    static CARDS: RefCell<Vec<Card>> = const { RefCell::new(Vec::new()) };
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) }; // the cfg the cards were built from
}

/// One card's back buffer: a memory DC over a 32-bit DIB the size of the
/// card. Every card paints into this and blits the finished rect once, so
/// the magenta colour-key fill and every half-drawn shape stay off screen
/// (painting straight to the window at the pet's 20 fps was the flicker:
/// head, body, text and buttons vanished in turn). The buffer is cached
/// per card and remade only when the card's pixel size or DPI changes.
/// `hash` is the last frame actually blitted, over `hash_rect`: a pet
/// timer frame identical to it skips the blit entirely.
struct BackBuffer {
    hwnd: isize,
    dc: HDC,
    bmp: HBITMAP,
    stock: HGDIOBJ, // the DC's first bitmap, restored before the DIB is deleted
    bits: *mut u32,
    w: i32,
    h: i32,
    dpi: u32,
    hash: u64,
    hash_rect: (i32, i32, i32, i32),
    hash_valid: bool,
}

thread_local! {
    static BUFFERS: RefCell<Vec<BackBuffer>> = const { RefCell::new(Vec::new()) };
}

/// Does the cached buffer still fit the card? Size or DPI moving is the
/// only reason to remake it; a repaint at the same size reuses it.
fn buffer_rebuild(cur: Option<(i32, i32, u32)>, w: i32, h: i32, dpi: u32) -> bool {
    cur != Some((w, h, dpi))
}

fn rect_tuple(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

/// FNV-1a over the RGB of one rect of the DIB (the alpha byte is GDI's,
/// not the picture's, so it never decides identity).
fn frame_hash(px: &[u32], stride: i32, r: RECT) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ ((r.right - r.left) as u64) << 32 ^ (r.bottom - r.top) as u64;
    for y in r.top.max(0)..r.bottom {
        for x in r.left.max(0)..r.right {
            let v = px.get((y * stride + x) as usize).copied().unwrap_or(0) & 0x00FF_FFFF;
            hash ^= v as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// May this paint skip its blit? Only a pet-timer paint (which armed the
/// exact rect it invalidated, with no erase) whose finished frame is
/// pixel-identical to the last frame blitted over that same rect. Any
/// other paint — a full invalidate, an exposure, a merged rect — blits,
/// because the screen may no longer hold what the buffer last showed.
fn skip_blit(armed: Option<(i32, i32, i32, i32)>, dirty: RECT, hash_valid: bool, hash_rect: (i32, i32, i32, i32), was: u64, now: u64) -> bool {
    armed == Some(rect_tuple(dirty)) && hash_valid && hash_rect == rect_tuple(dirty) && was == now
}

/// Antialiased edges over the magenta key blend toward magenta, and the
/// colour key only removes exact magenta: the blend survives as a pink
/// fringe dot at the card corner (run173). A pixel whose red and blue
/// both tower over green is key fringe, never card art (no surface,
/// accent or pet fur is magenta-dominant), so it snaps to the exact key.
fn key_fringe(v: u32) -> bool {
    let (r, g, b) = ((v >> 16) & 255, (v >> 8) & 255, v & 255);
    r > 90 && b > 90 && r > g + 60 && b > g + 60
}

fn scrub_key_fringe(px: &mut [u32], stride: i32, r: RECT) {
    for y in r.top.max(0)..r.bottom {
        for x in r.left.max(0)..r.right {
            if let Some(p) = px.get_mut((y * stride + x) as usize) {
                if key_fringe(*p) {
                    *p = KEY;
                }
            }
        }
    }
}

fn take_buffer(hwnd: HWND) -> Option<BackBuffer> {
    BUFFERS.with_borrow_mut(|v| v.iter().position(|b| b.hwnd == hwnd as isize).map(|i| v.remove(i)))
}

unsafe fn free_buffer(b: BackBuffer) {
    if !b.dc.is_null() {
        if !b.stock.is_null() {
            SelectObject(b.dc, b.stock);
        }
        if !b.bmp.is_null() {
            DeleteObject(b.bmp);
        }
        DeleteDC(b.dc);
    }
}

/// The card is gone (or its window died): its buffer goes with it.
unsafe fn forget_buffer(hwnd: HWND) {
    if let Some(b) = take_buffer(hwnd) {
        free_buffer(b);
    }
}

unsafe fn put_buffer(b: BackBuffer) {
    // a nested paint of the same card may have left its own buffer behind;
    // the newest finished frame is the one worth keeping
    if let Some(old) = take_buffer(b.hwnd as HWND) {
        free_buffer(old);
    }
    BUFFERS.with_borrow_mut(|v| v.push(b));
}

/// A top-down 32-bit DIB of exactly the card, bits readable for the hash.
unsafe fn dib(dc: HDC, w: i32, h: i32) -> (HBITMAP, *mut u32) {
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight) = (w.max(1), -h.max(1));
    (bmi.bmiHeader.biPlanes, bmi.bmiHeader.biBitCount) = (1, 32);
    let mut bits = null_mut();
    let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (bmp, bits as *mut u32)
}

/// The card's buffer at its current size and DPI, taken out of the cache
/// for the paint (so the painter may borrow the card list freely) and put
/// back by the caller. The bool says the DIB was remade, which owes a
/// full repaint and blit whatever rect was invalidated. None only when
/// GDI itself refuses, and the caller paints direct rather than blank.
unsafe fn ensure_buffer(screen: HDC, hwnd: HWND, w: i32, h: i32, dpi: u32) -> Option<(BackBuffer, bool)> {
    let b = take_buffer(hwnd);
    if let Some(cur) = &b {
        if !buffer_rebuild(Some((cur.w, cur.h, cur.dpi)), w, h, dpi) {
            return b.map(|b| (b, false));
        }
    }
    let (dc, stock) = match &b {
        Some(cur) => {
            // same DC, new DIB: hand the stock bitmap back first, or the
            // old DIB is still selected and DeleteObject refuses it
            SelectObject(cur.dc, cur.stock);
            DeleteObject(cur.bmp);
            (cur.dc, cur.stock)
        }
        None => {
            let dc = CreateCompatibleDC(screen);
            if dc.is_null() {
                return None;
            }
            (dc, null_mut())
        }
    };
    let (bmp, bits) = dib(dc, w, h);
    if bmp.is_null() || bits.is_null() {
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        return None;
    }
    let first = SelectObject(dc, bmp);
    Some((
        BackBuffer {
            hwnd: hwnd as isize,
            dc,
            bmp,
            stock: if stock.is_null() { first } else { stock },
            bits,
            w,
            h,
            dpi,
            hash: 0,
            hash_rect: (0, 0, 0, 0),
            hash_valid: false,
        },
        true,
    ))
}

/// The personalisation switch for a card (personal.txt, written by Settings).
/// Every card has one now; the bar-settings switch in topbar-widgets.txt also
/// shows it, and either one is enough. Placement, lock, monitor and opacity
/// always come from the card's own saved state, so dragging/locking works the
/// same whichever switch turned it on.
fn personal_on(kind: DeskWidget) -> bool {
    let cfg = crate::personal_ui::cfg();
    match kind {
        DeskWidget::Clock => cfg.widget_clock,
        DeskWidget::Calendar => cfg.widget_calendar,
        DeskWidget::Weather => cfg.widget_weather,
        DeskWidget::Agenda => cfg.widget_agenda,
        DeskWidget::Network => cfg.widget_network,
        DeskWidget::Note => cfg.widget_note,
        DeskWidget::System => cfg.widget_system,
        DeskWidget::Photo => cfg.widget_photo,
        DeskWidget::AnalogClock => cfg.widget_analog_clock,
        DeskWidget::Disk => cfg.widget_disk,
        DeskWidget::Music => cfg.widget_music,
        DeskWidget::Countdown => cfg.widget_countdown,
        DeskWidget::SunMoon => cfg.widget_sun_moon,
        DeskWidget::Vinyl => cfg.widget_vinyl,
        DeskWidget::Orbit => cfg.widget_orbit,
        DeskWidget::Polaroid => cfg.widget_polaroid,
        DeskWidget::Plant => cfg.widget_plant,
        DeskWidget::Aquarium => cfg.widget_aquarium,
        DeskWidget::Rocket => cfg.widget_rocket,
        DeskWidget::LivingWeather => cfg.widget_living_weather,
        // the desktop Pet card is removed; pet-* keys now drive only the
        // taskbar/roam pet and its house, never a desk card
        DeskWidget::Pet => false,
    }
}

/// A card's scale as a percent, clamped to the saved range (the parser clamps
/// too; this keeps a hand-built state honest as well).
fn card_pct(st: &DeskState) -> i32 {
    (st.scale as i32).clamp(70, 150)
}

/// The card's logical size at its own scale; the window and the painting both
/// use it, so a bigger card is the same drawing bigger, never stretched.
fn card_size(kind: DeskWidget, st: &DeskState) -> (i32, i32) {
    let (w, h) = kind.size();
    let pct = card_pct(st);
    ((w * pct + 50) / 100, (h * pct + 50) / 100)
}

thread_local! {
    /// The scale of the card being painted, so `s()` can size its insides.
    static PAINT_PCT: Cell<i32> = const { Cell::new(100) };
}

/// `sc()` at the card's own scale: every offset, radius and font inside a card
/// goes through here, which is what makes scale resize the whole drawing.
fn s(v: i32) -> i32 {
    (sc(v) as f32 * PAINT_PCT.with(|p| p.get()) as f32 / 100.0).round() as i32
}

/// The card's accent colour: the theme's own, or the chosen one. Mono is the
/// midpoint of text and background, so it stays grey in either theme.
fn accent_of(st: &DeskState) -> u32 {
    match st.accent {
        1 => rgb(56, 132, 255),
        2 => rgb(236, 72, 153),
        3 => rgb(34, 197, 94),
        4 => rgb(245, 158, 11),
        5 => rgb(139, 92, 246),
        6 => mix(pal().text, pal().bg, 0.45),
        _ => pal().accent,
    }
}

/// Text on a filled accent: dark on a light fill, white on a dark one.
fn on_color(c: u32) -> u32 {
    let lum = 0.299 * (c & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * ((c >> 16) & 255) as f32;
    if lum > 150.0 { rgb(24, 24, 28) } else { rgb(255, 255, 255) }
}

/// The card surface's corner diameter for its shape: rounded keeps the house
/// radius (rounder on glass), pill rounds the short side fully, square is
/// square, round is most of the way to a pill. The card's own choice wins
/// over the bar style, so this draws through `fill_card`, not `fill`. The
/// rounded radius is the shared glass token plus the card's own extra, so a
/// theme that rounds (or squares) the bar rounds the cards with it; at the
/// default tokens it is the old 26 (glass) / 18.
fn shape_rad(st: &DeskState, cr: RECT, glass: bool) -> i32 {
    let short = (cr.right - cr.left).min(cr.bottom - cr.top);
    let tokens = i18n::style::glass_tokens();
    match st.shape {
        1 => short,
        2 => 0,
        3 => (short * 3 / 4).max(s(36)),
        _ if glass => s(14 + tokens.radius_large as i32),
        _ => s(10 + tokens.radius as i32),
    }
}

/// A rounded rect fill that honours the card's shape even in a square bar
/// style (`fill` would flatten every radius there).
unsafe fn fill_card(dc: HDC, r: RECT, c: u32, rad: i32) {
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        FillRect(dc, &r, b);
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// A rounded-rect outline (the card's border), GDI+ path stroke, inset half
/// a pixel so it sits on the card edge instead of outside it.
unsafe fn ring_outline(dc: HDC, r: RECT, rad: i32, c: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::GdipDrawPath;
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let mut g: *mut GpGraphics = null_mut();
    if w <= 2.0 || h <= 2.0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y, d) = (r.left as f32 + 0.5, r.top as f32 + 0.5, (rad as f32).min(w).min(h).max(0.0));
    let (w, h) = (w - 1.0, h - 1.0);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if d <= 0.0 {
        GdipAddPathArc(path, x, y, 1.0, 1.0, 180.0, 90.0);
        GdipAddPathArc(path, x + w - 1.0, y, 1.0, 1.0, 270.0, 90.0);
        GdipAddPathArc(path, x + w - 1.0, y + h - 1.0, 1.0, 1.0, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - 1.0, 1.0, 1.0, 90.0, 90.0);
    } else {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    }
    GdipClosePathFigure(path);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), 1.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawPath(g, pen, path);
        GdipDeletePen(pen);
    }
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// Frosted-glass look for the cards: only when the owner switched frosted
/// glass on. Switching a widget on must not force glass on it (owner,
/// run144: pale washed-out cards) — the default card is a solid rounded
/// surface in the theme palette, readable on any wallpaper.
fn glass_on() -> bool {
    // cartoon cards are solid cream: a frosted-glass switch left on by
    // another style must not fade them (paint already excluded cartoon,
    // but the layered alpha in apply() did not)
    crate::personal_ui::cfg().macos_frosted_glass && i18n::style::cartoon_tokens().is_none()
}

/// What the cards were built from. Per-card scale/shape/accent ride inside
/// `c.serialize()`, so a style change alone rebuilds the cards too.
fn seen_key(c: &Cfg) -> String {
    let cfg = crate::personal_ui::cfg();
    format!(
        "{}|{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}|{}|{}|{}|{}|{}",
        c.serialize(),
        cfg.widget_clock as u8,
        cfg.widget_calendar as u8,
        cfg.widget_weather as u8,
        cfg.widget_agenda as u8,
        cfg.widget_network as u8,
        cfg.widget_note as u8,
        cfg.widget_system as u8,
        cfg.widget_photo as u8,
        cfg.widget_analog_clock as u8,
        cfg.widget_disk as u8,
        cfg.widget_music as u8,
        cfg.widget_countdown as u8,
        cfg.widget_sun_moon as u8,
        cfg.widget_vinyl as u8,
        cfg.widget_orbit as u8,
        cfg.widget_polaroid as u8,
        cfg.widget_plant as u8,
        cfg.widget_aquarium as u8,
        cfg.widget_rocket as u8,
        cfg.widget_living_weather as u8,
        cfg.macos_frosted_glass as u8,
        cfg.frost_intensity_pct,
        cfg.countdown_label,
        cfg.countdown_date,
        cfg.weather_place,
    ) + &pet_cfg().key() + &pet_focus_cfg().key()
}

/// Builds, removes and re-places the cards to match the choices. Called at start and after every
/// settings change; `sync_if_changed` covers hand edits of the file.
pub(crate) unsafe fn sync() {
    let mut c = crate::widgets::cfg();
    // De-overlap only when the set of shown cards changes — first sync
    // (inherited places from older builds) or a template/switch turning
    // cards on over each other (run169: Weather buried under Calendar).
    // A drag changes no set, so a dropped card is never shuffled by the
    // save that follows it, and a neat hand arrangement never moves
    // (widgetcfg::deoverlap only untangles heavy overlaps anyway).
    thread_local! {
        static LAST_ON: Cell<Option<[bool; 21]>> = const { Cell::new(None) };
    }
    let on: [bool; 21] = std::array::from_fn(|i| DESK_ALL[i] != DeskWidget::Pet && (c.desk[i].on || personal_on(DESK_ALL[i])));
    let last = LAST_ON.with(|v| v.replace(Some(on)));
    if last != Some(on) {
        // cards already shown keep their place; newly shown ones step aside
        let keep = last.unwrap_or(on);
        let sizes: [(i32, i32); 21] = std::array::from_fn(|i| {
            let (w, h) = card_size(DESK_ALL[i], &c.desk[i]);
            (sc(w), sc(h))
        });
        let mons = crate::appmenu::monitors();
        if deoverlap(&mut c.desk, &on, &keep, &sizes, &mons) {
            // persist the untangled places; save_cfg re-enters sync with
            // the same set, which then builds the cards from them
            crate::widgets::save_cfg(&c);
            return;
        }
    }
    SEEN.with_borrow_mut(|s| *s = seen_key(&c));
    for kind in DESK_ALL {
        let st = *c.desk(kind);
        let at = CARDS.with_borrow(|v| v.iter().position(|k| k.kind == kind));
        match (kind != DeskWidget::Pet && (st.on || personal_on(kind)), at) {
            (true, Some(i)) if IsWindow(CARDS.with_borrow(|v| v[i].hwnd)) == 0 => {
                // the window died under us (Explorer restart takes the
                // WorkerW layer and every locked card parented into it):
                // rescue is a fresh card at the saved place, not a dead
                // handle apply() would keep failing to show
                let dead = CARDS.with_borrow_mut(|v| v.remove(i));
                forget_buffer(dead.hwnd); // no WM_DESTROY is coming for a dead window
                create(kind, &c);
            }
            (true, None) => create(kind, &c),
            (false, Some(i)) => {
                let card = CARDS.with_borrow_mut(|v| v.remove(i));
                let was_parented = !GetParent(card.hwnd).is_null();
                forget_buffer(card.hwnd); // already out of CARDS, so WM_DESTROY cannot find it
                DestroyWindow(card.hwnd);
                if was_parented {
                    refresh_icons(); // the icons repaint now, not on the next click
                }
            }
            (true, Some(_)) => apply(kind, &st),
            (false, None) => {}
        }
    }
}

/// Once a second from the bar tick: a hand-edited choices file applies without a restart. The
/// comparison is one small string; nothing is rebuilt while it stands.
pub(crate) unsafe fn sync_if_changed() {
    let c = crate::widgets::cfg();
    if SEEN.with_borrow(|s| *s != seen_key(&c)) {
        sync();
        return;
    }
    rescue_sweep(&c);
}

/// Does this rect show on any monitor at all (even partly)? A card fully
/// off every monitor is unseen wherever it was saved.
pub(crate) fn rect_on_any_monitor(mons: &[[i32; 4]], r: RECT) -> bool {
    mons.iter().any(|m| r.left < m[2] && r.right > m[0] && r.top < m[3] && r.bottom > m[1])
}

/// Rescue, checked at most every five seconds on the bar tick: a card the
/// shell left unseen comes back without the owner toggling it off and on.
/// apply() already fixes each of these; the sweep only finds the card that
/// needs it, because apply otherwise runs only when the choices change —
/// an Explorer restart, a monitor unplug or an older build's HWND_BOTTOM
/// changes no choice, so nothing ever re-applied the card (run155's
/// vanished widget, and locked cards whose WorkerW died with Explorer).
/// A healthy card is left exactly as it is: no reparent, no re-stack, no
/// move, so the sweep cannot shuffle the desktop it watches.
unsafe fn rescue_sweep(c: &Cfg) {
    thread_local! {
        static LAST: Cell<u64> = const { Cell::new(0) };
    }
    let now = GetTickCount64();
    if now.saturating_sub(LAST.with(|v| v.get())) < 5000 {
        return;
    }
    LAST.with(|v| v.set(now));
    let cards: Vec<(DeskWidget, HWND)> = CARDS.with_borrow(|v| v.iter().map(|k| (k.kind, k.hwnd)).collect());
    if cards.is_empty() {
        return;
    }
    let mons = crate::appmenu::monitors();
    for (kind, hwnd) in cards {
        let st = *c.desk(kind);
        if IsWindow(hwnd) == 0 {
            sync(); // dead window: sync recreates it at the saved place
            return;
        }
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        let parent = GetParent(hwnd);
        let unseen = IsWindowVisible(hwnd) == 0 || (!mons.is_empty() && !rect_on_any_monitor(&mons, r));
        // parented while unlocked (or top-level while locked, once a layer
        // exists again) is a layer the card no longer belongs in. The
        // locked side reads only the cached layer: asking workerw() here
        // would re-send the Progman spawn request every sweep on a desktop
        // with no layer, and that request is what re-lays the icons. A
        // locked card waiting top-level is visible and right-clickable
        // meanwhile; the next choice change does the full search in apply.
        let cached = WORKERW.load(Relaxed) as HWND;
        let layer_ready = !cached.is_null() && IsWindow(cached) != 0 && IsWindowVisible(cached) != 0;
        let wrong_layer = if st.locked || st.click_through { parent.is_null() && layer_ready } else { !parent.is_null() };
        if unseen || wrong_layer {
            apply(kind, &st);
        } else if !st.locked && !st.click_through && parent.is_null() && behind_desktop(hwnd) {
            settle_above_desktop(hwnd);
        }
    }
}

unsafe fn create(kind: DeskWidget, c: &Cfg) {
    static REGISTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !REGISTERED.swap(true, Relaxed) {
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
    }
    let (w, h) = card_size(kind, c.desk(kind));
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        wide(CLASS).as_ptr(),
        wide(kind.name()).as_ptr(),
        WS_POPUP,
        0,
        0,
        sc(w),
        sc(h),
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    // the note is typed in, so it gets a real EDIT child (only reachable while unlocked)
    let edit = if kind == DeskWidget::Note {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide(&note_text()).as_ptr(),
            WS_CHILD | WS_VISIBLE | 0x0004 | 0x0040 | WS_VSCROLL /* ES_MULTILINE | ES_AUTOVSCROLL */,
            sc(20 * card_pct(c.desk(kind)) / 100),
            sc(50 * card_pct(c.desk(kind)) / 100),
            sc(w - 28 * card_pct(c.desk(kind)) / 100),
            sc(h - 58 * card_pct(c.desk(kind)) / 100),
            hwnd,
            1 as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    } else {
        null_mut()
    };
    CARDS.with_borrow_mut(|v| v.push(Card { kind, hwnd, edit, last: String::new(), photo: 0, photos: Vec::new(), photo_dir: String::new(), desk: *c.desk(kind), pet_ms: 50, pet_skip: None }));
    // each card wakes only as often as its content can change; the note never (typing drives it)
    // animated scenes wake every second or two (and still repaint only when
    // their content string moved); the still ones once a minute
    let every = match kind {
        DeskWidget::Clock | DeskWidget::AnalogClock | DeskWidget::Vinyl | DeskWidget::Aquarium => 1000,
        DeskWidget::System | DeskWidget::Network | DeskWidget::Music | DeskWidget::Orbit | DeskWidget::LivingWeather => 2000,
        DeskWidget::Calendar | DeskWidget::Weather | DeskWidget::Agenda | DeskWidget::Disk | DeskWidget::Countdown | DeskWidget::SunMoon | DeskWidget::Plant | DeskWidget::Rocket => 60_000,
        DeskWidget::Photo | DeskWidget::Polaroid => 30_000,
        // the pet starts at 20 fps and its own timer stretches from there:
        // 50 ms while it moves, 250 ms idle or asleep, 1 s hidden or
        // fullscreen, and no window (so no timer at all) while switched off
        DeskWidget::Pet => 50,
        DeskWidget::Note => 0,
    };
    if every > 0 {
        SetTimer(hwnd, 1, every, None);
    }
    apply(kind, c.desk(kind));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    // a fresh unlocked card starts at the desktop's bottom (just above the
    // shell desktop, below the apps), not wherever creation left it and
    // never HWND_BOTTOM, which is behind Progman and invisible (run155)
    let st = c.desk(kind);
    if !st.locked && !st.click_through {
        settle_above_desktop(hwnd);
    }
    InvalidateRect(hwnd, null(), 0);
}

/// Size, place, opacity and click-through from the saved state.
unsafe fn apply(kind: DeskWidget, st: &DeskState) {
    let Some(hwnd) = card_hwnd(kind) else { return };
    CARDS.with_borrow_mut(|v| {
        if let Some(k) = v.iter_mut().find(|k| k.kind == kind) {
            k.desk = *st;
        }
    });
    let (w, h) = card_size(kind, st);
    let (w, h) = (sc(w), sc(h));
    let mons = crate::appmenu::monitors();
    let m = mons.get(st.monitor).or_else(|| mons.first()).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let (x, y) = rel_to_abs(m, (w, h), st.rx, st.ry);
    // Parenting changes only on a real locked/unlocked transition, never
    // on every sync: save_place after a drag re-enters here through
    // save_cfg -> sync, and reparenting (or re-stacking to HWND_BOTTOM,
    // behind Progman) there is what made a dropped card vanish (run155).
    let want_parent = if st.locked || st.click_through { workerw() } else { null_mut() };
    let reparented = GetParent(hwnd) != want_parent;
    if reparented {
        SetParent(hwnd, want_parent);
    }
    // a card parented to the desktop takes coordinates in the desktop's own space
    let (x, y) = if want_parent.is_null() {
        (x, y)
    } else {
        let mut pr: RECT = zeroed();
        GetWindowRect(want_parent, &mut pr);
        (x - pr.left, y - pr.top)
    };
    let mut cur: RECT = zeroed();
    GetWindowRect(hwnd, &mut cur);
    // The drop is the display: a card already within permille rounding
    // (<=2 px) of its saved place is not moved at all, so the save after
    // a drag cannot make it jump. A real move (settings, display change,
    // snap grid, pulled fully inside a monitor) still lands on the saved
    // place, with the z-order left exactly as it was.
    let (sx, sy) = rel_to_abs(m, (w, h), st.rx, st.ry); // screen space, for the comparison below
    let at_place = !reparented && (cur.left - sx).abs() <= 2 && (cur.top - sy).abs() <= 2;
    if at_place && cur.right - cur.left == w && cur.bottom - cur.top == h {
        // already shown where it is saved: touch neither place nor z-order
    } else if at_place {
        SetWindowPos(hwnd, null_mut(), 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE);
    } else {
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
    }
    if reparented {
        if want_parent.is_null() {
            settle_above_desktop(hwnd); // unlocked: above the desktop, below the apps
        } else {
            // bottom child of the WorkerW layer: behind the icons, still
            // above the wallpaper that layer paints
            SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        refresh_icons();
    } else if want_parent.is_null() && behind_desktop(hwnd) {
        settle_above_desktop(hwnd); // rescue a card an older build bottomed behind Progman
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let want = if st.click_through { ex | WS_EX_TRANSPARENT as isize } else { ex & !(WS_EX_TRANSPARENT as isize) };
    if want != ex {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }
    let alpha = if glass_on() {
        winrust_common::personal::frosted_glass(crate::personal_ui::cfg().frost_intensity_pct, !style().light(), None).alpha
    } else {
        i18n::style::alpha_for_opacity(st.opacity)
    };
    SetLayeredWindowAttributes(hwnd, KEY, alpha, LWA_COLORKEY | LWA_ALPHA); // corners outside the rounded shape are transparent, never stale/black squares
    if kind == DeskWidget::Note {
        if let Some(edit) = CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.edit)) {
            if !edit.is_null() {
                // locked behind the icons the painted text shows; the EDIT (white by default) only
                // exists on screen while the card can actually be typed in
                ShowWindow(edit, if !st.locked && !st.click_through { SW_SHOW } else { SW_HIDE });
                // the EDIT follows the card's scale, like the painted text under it
                let pct = card_pct(st);
                SetWindowPos(edit, null_mut(), sc(20 * pct / 100), sc(50 * pct / 100), (w - sc(28 * pct / 100)).max(1), (h - sc(58 * pct / 100)).max(1), SWP_NOACTIVATE | SWP_NOZORDER);
            }
        }
    }
    if kind == DeskWidget::Photo || kind == DeskWidget::Polaroid {
        load_photos(hwnd, kind);
    }
    // a card sync decided to show is shown: a window left hidden by an
    // earlier parenting/layout change does not stay switched on and unseen
    if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    InvalidateRect(hwnd, null(), 0);
}

fn card_hwnd(kind: DeskWidget) -> Option<HWND> {
    CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.hwnd))
}

fn kind_of(hwnd: HWND) -> Option<DeskWidget> {
    CARDS.with_borrow(|v| v.iter().find(|k| k.hwnd == hwnd).map(|k| k.kind))
}

/// The desktop icon view (SHELLDLL_DefView) and its list, wherever Explorer
/// put them: child of Progman (Win11 24H2) or of a top-level WorkerW
/// (classic). Nulls when there is no Explorer desktop.
unsafe fn defview() -> HWND {
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if !progman.is_null() {
        let def = FindWindowExW(progman, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            return def;
        }
    }
    static FOUND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    FOUND.store(0, Relaxed);
    unsafe extern "system" fn each(hwnd: HWND, _lp: LPARAM) -> i32 {
        let def = FindWindowExW(hwnd, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() {
            FOUND.store(def as isize, Relaxed);
            return 0;
        }
        1
    }
    EnumWindows(Some(each), 0);
    FOUND.load(Relaxed) as HWND
}

/// Repaint the desktop icons after a card joins/leaves the layer behind
/// them, so they are correct at once instead of glitching or disappearing
/// until the owner clicks the desktop (run144). Invalidate only, no erase:
/// erasing is what flickers.
unsafe fn refresh_icons() {
    let def = defview();
    if def.is_null() {
        return;
    }
    RedrawWindow(def, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW);
}

/// The layer behind the desktop icons, found once and cached while it stays
/// a live visible window. Asking Progman (0x052C) is what spawns/re-lays
/// that layer, so it happens only on a cache miss — never once per card
/// per sync, which was the icon-glitch root cause. Layouts are decided by
/// `widgetcfg::desktop_layer`: classic next-WorkerW, or the WorkerW child
/// of Progman on Win11 24H2. No layer (rust-explorer desktop) = null, and
/// the card stays top-level at the z-order bottom.
unsafe fn workerw() -> HWND {
    let cached = WORKERW.load(Relaxed) as HWND;
    if !cached.is_null() && IsWindow(cached) != 0 && IsWindowVisible(cached) != 0 {
        return cached;
    }
    WORKERW.store(0, Relaxed);
    let progman = FindWindowW(wide("Progman").as_ptr(), null());
    if progman.is_null() {
        return null_mut();
    }
    let mut result = 0usize;
    // 0xD/1 is the documented-in-the-wild spawn request rs-wallpaper uses;
    // 0/0 on 24H2 does not reliably create the child WorkerW.
    SendMessageTimeoutW(progman, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 200, &mut result);
    let child = FindWindowExW(progman, null_mut(), wide("WorkerW").as_ptr(), null());
    let def = defview();
    let host_class = if def.is_null() {
        String::new()
    } else {
        let host = GetParent(def);
        let mut cls = [0u16; 32];
        let n = if host.is_null() { 0 } else { GetClassNameW(host, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize };
        String::from_utf16_lossy(&cls[..n]).to_string()
    };
    let layer = match crate::widgetcfg::desktop_layer(&host_class, !child.is_null()) {
        crate::widgetcfg::DesktopLayer::ProgmanChild => child,
        crate::widgetcfg::DesktopLayer::Classic => {
            // the WorkerW right after the one holding the icons
            let host = GetParent(def);
            let mut next = FindWindowExW(null_mut(), host, wide("WorkerW").as_ptr(), null());
            if next.is_null() {
                next = host;
            }
            next
        }
        crate::widgetcfg::DesktopLayer::None => null_mut(),
    };
    if !layer.is_null() && IsWindowVisible(layer) != 0 {
        WORKERW.store(layer as isize, Relaxed);
        return layer;
    }
    null_mut()
}

/// The shell desktop window (Progman), or null with no Explorer desktop.
/// An unlocked card's floor is just above this window: HWND_BOTTOM is
/// below it, behind the wallpaper and icons, which is invisible — the
/// run155 "dragged the widget and it vanished" bug.
pub(crate) unsafe fn shell_desktop() -> HWND {
    let shell = GetShellWindow();
    if shell.is_null() { FindWindowW(wide("Progman").as_ptr(), null()) } else { shell }
}

/// Is this top-level card stacked behind the shell desktop (unseen)?
pub(crate) unsafe fn behind_desktop(hwnd: HWND) -> bool {
    let shell = shell_desktop();
    if shell.is_null() || shell == hwnd {
        return false;
    }
    // GW_HWNDNEXT walks down the z-order: above the desktop, the walk
    // reaches it; behind it, the walk ends without ever meeting it
    let mut w = GetWindow(hwnd, GW_HWNDNEXT);
    while !w.is_null() {
        if w == shell {
            return false;
        }
        w = GetWindow(w, GW_HWNDNEXT);
    }
    true
}

/// Put an unlocked card just above the shell desktop and below the apps,
/// without moving it. No-op when it already sits there, and with no
/// Explorer desktop the z-order is left alone entirely.
pub(crate) unsafe fn settle_above_desktop(hwnd: HWND) {
    let shell = shell_desktop();
    if shell.is_null() || shell == hwnd {
        return;
    }
    // insert-after is the window that ends up in front of the card, so
    // the window currently in front of the desktop is the anchor; the
    // card already being that window means it is already settled
    let front = GetWindow(shell, GW_HWNDPREV);
    if front == hwnd {
        return;
    }
    // a topmost anchor would pull the card into the topmost band; when
    // the window in front of the desktop is topmost, no ordinary window
    // sits above the desktop, so the top of the ordinary band is the
    // same place without the promotion
    let after = if front.is_null() || GetWindowLongPtrW(front, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0 { HWND_TOP } else { front };
    SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
}

/// The monitor a dropped rect mostly lies on (largest overlap, not the
/// centre point): a card dropped across a monitor seam is saved on the
/// monitor showing most of it, so the saved place replays where it fell.
pub(crate) fn drop_monitor(mons: &[[i32; 4]], r: RECT) -> usize {
    let area = |m: &[i32; 4]| {
        let w = (r.right.min(m[2]) - r.left.max(m[0])).max(0) as i64;
        let h = (r.bottom.min(m[3]) - r.top.max(m[1])).max(0) as i64;
        w * h
    };
    // first monitor wins ties (max_by_key would pick the last), so a card
    // off every monitor lands on the first, never an arbitrary one
    let mut best = (0usize, 0i64);
    for (i, m) in mons.iter().enumerate() {
        let a = area(m);
        if a > best.1 { best = (i, a); }
    }
    best.0
}

/// After a drag: the monitor the card ended on and its share of that monitor go back to the file.
unsafe fn save_place(kind: DeskWidget, hwnd: HWND) {
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    let mons = crate::appmenu::monitors();
    let i = drop_monitor(&mons, r);
    let m = mons.get(i).copied().unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let mut c = crate::widgets::cfg();
    // the shared snap choice (free-snap/free-grid, toggled in either card
    // menu): off by default, so a drag lands exactly where it was dropped
    let lay = winrust_common::widgetfree::Layout::parse(&c.free_lines.join("\n"));
    let grid = if lay.snap { lay.grid } else { 0 };
    let (rx, ry) = crate::widgetcfg::abs_to_rel_snapped(m, (r.right - r.left, r.bottom - r.top), r.left, r.top, grid);
    let st = c.desk_mut(kind);
    (st.monitor, st.rx, st.ry) = (i, rx, ry);
    crate::widgets::save_cfg(&c);
}

fn note_file() -> PathBuf {
    appdata_file("topbar-widget-note.txt")
}

fn note_text() -> String {
    std::fs::read_to_string(note_file()).unwrap_or_default().chars().take(4000).collect()
}

unsafe fn save_note(edit: HWND) {
    let mut b = vec![0u16; 4096];
    let n = GetWindowTextW(edit, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    let _ = std::fs::write(note_file(), String::from_utf16_lossy(&b[..n]));
}

/// The text a card shows now; the timer compares it with the last paint and repaints on a change
/// only, so a clock card wakes once a second and paints once a minute.
fn content(kind: DeskWidget, c: &Cfg) -> String {
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    match kind {
        DeskWidget::Clock => format!("{:02}:{:02}\n{:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear),
        DeskWidget::Calendar => format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay),
        DeskWidget::Weather => {
            if let Some(key) = weather_key(c) { crate::weather::ensure_fresh(&key); }
            match crate::weather::current() {
                Some((w, stale)) => format!("{:.0}°{}|{}|{}", w.temp, crate::widgetcfg::weather_label(w.code), w.place, stale),
                None if weather_key(c).is_none() => "no-place".into(),
                None => "waiting".into(),
            }
        }
        DeskWidget::Agenda => agenda_lines().join("\n"),
        DeskWidget::Network => network_text(),
        DeskWidget::Note => note_text(),
        DeskWidget::System => system_text(),
        DeskWidget::Photo => String::new(), // the picture itself is the content; its timer advances it
        DeskWidget::AnalogClock => format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond),
        DeskWidget::Disk => disk_text(),
        DeskWidget::Music => music_text(),
        DeskWidget::Countdown => countdown_text(),
        DeskWidget::SunMoon => format!("{:02}:{:02}|{:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear),
        DeskWidget::Vinyl => music_text(), // the position in it is what spins the record
        DeskWidget::Orbit => {
            let (cpu, ram) = cpu_ram();
            format!("{cpu}|{ram}|{}", crate::quick::wall_ms() / 2000) // the satellites move on the same beat
        }
        DeskWidget::Polaroid => String::new(), // like Photo: the timer advances the picture
        DeskWidget::Plant => format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay), // it grows by the day
        DeskWidget::Aquarium => format!("{}", crate::quick::wall_ms() / 1000), // fish and bubbles step each second
        DeskWidget::Rocket => format!("{}|{:02}:{:02}", countdown_text(), t.wHour, t.wMinute),
        DeskWidget::Pet => {
            let st = pet_state();
            format!("{}|{:.0}|{:.0}|{:.0}|{:.0}|{}", st.asleep, st.needs.satiety, st.needs.energy, st.needs.happiness, st.needs.cleanliness, pet_cfg().key())
        }
        DeskWidget::LivingWeather => {
            if let Some(key) = weather_key(c) { crate::weather::ensure_fresh(&key); }
            let sky = match crate::weather::current() {
                Some((w, stale)) => format!("{:.0}°{}|{}|{}", w.temp, crate::widgetcfg::weather_label(w.code), w.place, stale),
                None if weather_key(c).is_none() => "no-place".into(),
                None => "waiting".into(),
            };
            // rain and snow fall on a two-second beat; a clear sky does not
            // need the repaint, but the beat is what the timer already runs at
            format!("{sky}|{}", crate::quick::wall_ms() / 2000)
        }
    }
}

/// CPU and RAM percent for the orbit card, recomputed at most every second
/// and a half and shared between the timer and the paint (a fresh baseline
/// on every ask would always read zero). Its own readings, so it never
/// disturbs the system card's or the bar pills' deltas.
fn cpu_ram() -> (u32, u32) {
    use std::sync::Mutex;
    use windows_sys::Win32::System::{SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX}, Threading::GetSystemTimes};
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u32, u32)>> = Mutex::new(None);
    let mut slot = WAS.lock().unwrap();
    if let Some((_, _, at, cpu, ram)) = *slot {
        if at.elapsed().as_millis() < 1500 {
            return (cpu, ram);
        }
    }
    let mut t: [FILETIME; 3] = unsafe { zeroed() };
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let now = (n(&t[0]), n(&t[1]) + n(&t[2]));
    let cpu = match *slot {
        Some((idle, total, _, _, _)) => crate::widgets::busy((idle, total), now) as u32,
        None => 0,
    };
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    *slot = Some((now.0, now.1, std::time::Instant::now(), cpu, m.dwMemoryLoad));
    (cpu, m.dwMemoryLoad)
}

/// The weather place: the bar's own choice wins, then the personalisation place
/// (Settings writes it to personal.txt). Neither set = nothing is fetched.
fn weather_key(c: &Cfg) -> Option<String> {
    c.weather_key().or_else(|| {
        let place = crate::personal_ui::cfg().weather_place;
        (!place.trim().is_empty()).then(|| place.trim().to_string())
    })
}

/// Today's and tomorrow's reminders still ahead, from the calendar's own reminder list
/// (the only agenda source the bar has). Empty stays empty: the card says so.
fn agenda_lines() -> Vec<String> {
    let now = crate::rem::now();
    let today = (now.0, now.1, now.2);
    let mut out: Vec<String> = crate::rem::on_day(today)
        .into_iter()
        .filter(|r| (r.at.3, r.at.4) >= (now.3, now.4))
        .map(|r| format!("{:02}:{:02}  {}", r.at.3, r.at.4, r.text))
        .collect();
    if out.len() < 4 {
        // tomorrow, via the civil-date arithmetic in the model (no locale involved)
        let days = winrust_common::personal::days_from_civil(now.0, now.1 as u32, now.2 as u32) + 1;
        let (mut y, mut m, mut d) = (now.0, now.1 as u32, now.2 as u32);
        // walk at most a month boundary: one day forward from a real date
        let dim = winrust_common::personal::days_in_month(y, m);
        if d < dim {
            d += 1;
        } else if m < 12 {
            m += 1;
            d = 1;
        } else {
            y += 1;
            m = 1;
            d = 1;
        }
        debug_assert_eq!(winrust_common::personal::days_from_civil(y, m, d), days);
        for r in crate::rem::on_day((y, m as i32, d as i32)) {
            if out.len() >= 4 {
                break;
            }
            out.push(format!("{:02}:{:02}  {}", r.at.3, r.at.4, r.text));
        }
    }
    out.truncate(4);
    out
}

/// Network card: the connection in use and the machine's total throughput. There is no
/// per-app byte counter Windows hands out without tracing, so the card shows the total
/// and says so instead of inventing a per-app split.
fn network_text() -> String {
    use std::sync::Mutex;
    // (last counters, when, last rates): paint and the timer both ask, and a fresh
    // baseline on every ask would always read zero, so rates are recomputed at most
    // once a second and shared between the two callers
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u64, u64)>> = Mutex::new(None);
    let (rx, tx) = crate::widgets::net_octets();
    let now = std::time::Instant::now();
    let (down, up) = {
        let mut slot = WAS.lock().unwrap();
        match *slot {
            Some((_, _, at, d, u)) if now.duration_since(at).as_secs_f64() < 1.0 => (d, u),
            Some((r0, t0, at, _, _)) => {
                let secs = now.duration_since(at).as_secs_f64().max(0.001);
                let rates = ((rx.saturating_sub(r0) as f64 / secs) as u64, (tx.saturating_sub(t0) as f64 / secs) as u64);
                *slot = Some((rx, tx, now, rates.0, rates.1));
                rates
            }
            None => {
                *slot = Some((rx, tx, now, 0, 0));
                (0, 0)
            }
        }
    };
    format!("{:?}|{}|{}", crate::net(), crate::widgets::rate(down), crate::widgets::rate(up))
}

/// CPU/RAM/network for the system card. Its own last readings, so it never disturbs the bar
/// pills' deltas; read only while the card is on, every two seconds.
fn system_text() -> String {
    use std::sync::Mutex;
    use windows_sys::Win32::System::{SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX}, Threading::GetSystemTimes};
    static WAS: Mutex<Option<(u64, u64, std::time::Instant, u64, u64)>> = Mutex::new(None);
    let mut t: [FILETIME; 3] = unsafe { zeroed() };
    let [idle, kernel, user] = &mut t;
    unsafe { GetSystemTimes(idle, kernel, user) };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let cpu_now = (n(&t[0]), n(&t[1]) + n(&t[2]));
    let (rx, tx) = crate::widgets::net_octets();
    let now = std::time::Instant::now();
    let was = WAS.lock().unwrap().replace((cpu_now.0, cpu_now.1, now, rx, tx));
    let (cpu, down, up) = match was {
        Some((idle, total, at, r0, t0)) if now > at => {
            let secs = (now - at).as_secs_f64();
            (
                crate::widgets::busy((idle, total), cpu_now),
                (rx.saturating_sub(r0) as f64 / secs) as u64,
                (tx.saturating_sub(t0) as f64 / secs) as u64,
            )
        }
        _ => (0, 0, 0),
    };
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    format!("CPU {cpu}%\nRAM {}%\n\u{2193}{} \u{2191}{}", m.dwMemoryLoad, crate::widgets::rate(down), crate::widgets::rate(up))
}

/// System-drive space for the disk card: (drive, free bytes, total bytes).
fn disk_space() -> (String, u64, u64) {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut());
    }
    (drive, free, total)
}

fn disk_text() -> String {
    let (drive, free, total) = disk_space();
    format!("{drive}|{free}|{total}")
}

/// The music card reads the shared media session (quick.rs). The WinRT read
/// itself runs on a worker, at most one at a time, like the island's poll:
/// the card's timer and paint only look at the last answer.
fn music_text() -> String {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if !BUSY.swap(true, Ordering::Relaxed) {
        let spawned = std::thread::Builder::new().name("desk-music".into()).spawn(|| {
            crate::quick::read_media();
            BUSY.store(false, Ordering::Relaxed);
        });
        if spawned.is_err() {
            BUSY.store(false, Ordering::Relaxed);
        }
    }
    match crate::quick::MEDIA.lock().ok().and_then(|m| m.clone()) {
        Some(m) if !m.title.is_empty() => {
            let pos = if m.playing { m.pos + (crate::quick::wall_ms().saturating_sub(m.at)) as i64 } else { m.pos };
            format!("{}|{}|{}|{}|{}", m.title, m.artist, m.playing as u8, pos.clamp(0, m.len.max(0)), m.len)
        }
        _ => String::new(),
    }
}

/// Days from today to the countdown target (negative: it passed), with its label.
fn countdown_text() -> String {
    let cfg = crate::personal_ui::cfg();
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let days = winrust_common::personal::parse_countdown_date(&cfg.countdown_date).map(|(y, m, d)| {
        winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
    });
    format!("{}|{}|{}", cfg.countdown_label, cfg.countdown_date, days.map_or_else(|| "?".into(), |d| d.to_string()))
}

/// A press on a card, waiting to learn whether it is a click or a drag:
/// the cursor's screen point and the window's place when it landed, so a
/// drag moves the body itself by exactly the cursor's travel. The system
/// move loop (HTCAPTION) only drags an outline when the owner's
/// DragFullWindows is off — the card stayed behind until the drop, which
/// read as the body not following at all.
#[derive(Clone, Copy)]
struct Press {
    hwnd: isize,
    sx: i32,
    sy: i32,
    wx: i32,
    wy: i32,
    dragging: bool,
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

/// Does this client point on the note card drag it (title strip and
/// frame, never the EDIT)? The same geometry WM_NCHITTEST used.
unsafe fn note_press_drags(hwnd: HWND, st: &DeskState, x: i32, y: i32) -> bool {
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    let pct = card_pct(st);
    let edit = RECT {
        left: sc(20 * pct / 100),
        top: sc(50 * pct / 100),
        right: sc(20 * pct / 100) + (r.right - r.left - sc(28 * pct / 100)).max(1),
        bottom: sc(50 * pct / 100) + (r.bottom - r.top - sc(58 * pct / 100)).max(1),
    };
    note_drag_at(sc(48 * pct / 100), edit, x, y)
}

/// Has a press moved far enough to be a drag, not a click? The same
/// threshold on both axes, so a shaky click still feeds/skips and a real
/// pull always takes the card with it.
fn drag_started(dx: i32, dy: i32, thr: i32) -> bool {
    dx.abs() > thr || dy.abs() > thr
}

/// Does this point on the note card drag it? The title strip and the frame
/// around the EDIT do; inside the EDIT the press belongs to typing and
/// text selection, which a body drag would steal.
fn note_drag_at(title_h: i32, edit: RECT, x: i32, y: i32) -> bool {
    y < title_h || x < edit.left || x >= edit.right || y >= edit.bottom
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(kind) = kind_of(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        // the back buffer owns every pixel, colour-key corners included:
        // a system erase first would flash the card empty under the blit
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hwnd, kind);
            0
        }
        WM_TIMER => {
            if kind == DeskWidget::Pet {
                pet_timer(hwnd);
                return 0;
            }
            let c = crate::widgets::cfg();
            if kind == DeskWidget::Photo || kind == DeskWidget::Polaroid {
                advance_photo(hwnd, kind);
            } else {
                let now = content(kind, &c);
                let changed = CARDS.with_borrow_mut(|v| {
                    v.iter_mut().find(|k| k.kind == kind).is_some_and(|k| std::mem::replace(&mut k.last, now.clone()) != now)
                });
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_NCHITTEST => {
            // Every unlocked card is HTCLIENT: the press reaches
            // WM_LBUTTONDOWN, where distance tells a click (pet care
            // buttons, music/vinyl transport thirds) from a body drag
            // that moves the card itself. HTCAPTION handed the drag to
            // the system move loop, which drags only an outline when
            // DragFullWindows is off. The note's EDIT child keeps its
            // own presses; its title strip and frame drag (see
            // note_press_drags). Locked: no drag, clicks still land.
            let st = *crate::widgets::cfg().desk(kind);
            if st.click_through { HTTRANSPARENT as LRESULT } else { HTCLIENT as LRESULT }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            // An unlocked card records the press and captures it;
            // WM_MOUSEMOVE promotes it to a drag past the threshold,
            // WM_LBUTTONUP before that is the click. A locked card
            // records nothing: it cannot drag, its click lands on the
            // up as before. The note drags by title/frame only.
            let st = *crate::widgets::cfg().desk(kind);
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            if !st.locked && !st.click_through && (kind != DeskWidget::Note || note_press_drags(hwnd, &st, x, y)) {
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                PRESS.with(|p| p.set(Some(Press { hwnd: hwnd as isize, sx: pt.x, sy: pt.y, wx: r.left, wy: r.top, dragging: false })));
                SetCapture(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Some(mut press) = PRESS.with(|p| p.get()) {
                if press.hwnd == hwnd as isize {
                    let mut pt: POINT = zeroed();
                    GetCursorPos(&mut pt);
                    let (dx, dy) = (pt.x - press.sx, pt.y - press.sy);
                    if !press.dragging && drag_started(dx, dy, sc(6)) {
                        press.dragging = true;
                    }
                    if press.dragging {
                        // the body itself follows, in the z-order it had
                        SetWindowPos(hwnd, null_mut(), press.wx + dx, press.wy + dy, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
                    }
                    PRESS.with(|p| p.set(Some(press)));
                }
            }
            0
        }
        WM_CAPTURECHANGED => {
            // Capture lost without an up (another window took it): a drag
            // in flight still persists where the card now stands, a press
            // that never moved is neither click nor drag any more.
            let press = PRESS.with(|p| {
                let cur = p.get().filter(|pr| pr.hwnd == hwnd as isize);
                if cur.is_some() {
                    p.set(None);
                }
                cur
            });
            if let Some(press) = press {
                if press.dragging {
                    save_place(kind, hwnd);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let st = *crate::widgets::cfg().desk(kind);
            let press = PRESS.with(|p| {
                let cur = p.get().filter(|pr| pr.hwnd == hwnd as isize);
                if cur.is_some() {
                    p.set(None);
                }
                cur
            });
            if press.is_some() {
                ReleaseCapture();
            }
            match press {
                // the drop persists exactly where the body was let go;
                // the save's sync cannot shuffle it (same shown set, and
                // apply leaves an at-place card untouched)
                Some(pr) if pr.dragging => save_place(kind, hwnd),
                _ if st.click_through => {}
                // a still press is the click: pet care, transport thirds.
                // Locked pet keeps its click; locked music/vinyl never had one.
                _ if kind == DeskWidget::Pet && (st.locked || press.is_some()) => {
                    let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                    pet_click(hwnd, x, y);
                }
                _ if (kind == DeskWidget::Music || kind == DeskWidget::Vinyl) && press.is_some() && !st.locked => {
                    let mut r: RECT = zeroed();
                    GetClientRect(hwnd, &mut r);
                    let x = (lp & 0xFFFF) as i16 as i32;
                    let third = ((r.right - r.left) / 3).max(1);
                    crate::quick::media(if x < third { 0 } else if x < third * 2 { 1 } else { 2 });
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_RBUTTONUP => {
            menu(hwnd, kind);
            0
        }
        WM_EXITSIZEMOVE => {
            // Save only: the card stays exactly where it was dropped, in
            // the z-order the drag left it. Re-stacking to HWND_BOTTOM
            // here put it behind Progman and it vanished (run155); the
            // save's own sync likewise leaves an at-place card untouched
            // (see apply), and no icon repaint is owed — an unlocked card
            // was never in the icons' layer.
            save_place(kind, hwnd);
            0
        }
        WM_DISPLAYCHANGE => {
            let c = crate::widgets::cfg();
            apply(kind, c.desk(kind)); // same share of the (new) monitor size
            0
        }
        WM_CTLCOLOREDIT => {
            // the note's EDIT in the card's colours, not stock white
            let dc = wp as HDC;
            SetTextColor(dc, pal().text);
            SetBkColor(dc, mix(pal().bg, pal().hover, 0.55));
            thread_local! { static BRUSH: Cell<(u32, isize)> = const { Cell::new((0, 0)) }; }
            let want = mix(pal().bg, pal().hover, 0.55);
            BRUSH.with(|b| {
                let (was, brush) = b.get();
                if was != want || brush == 0 {
                    if brush != 0 {
                        DeleteObject(brush as HGDIOBJ);
                    }
                    b.set((want, CreateSolidBrush(want) as isize));
                }
                b.get().1 as LRESULT
            })
        }
        WM_COMMAND if wp >> 16 == 0x0300 /* EN_CHANGE */ => {
            if let Some(edit) = CARDS.with_borrow(|v| v.iter().find(|k| k.kind == kind).map(|k| k.edit)) {
                if !edit.is_null() {
                    save_note(edit);
                }
            }
            0
        }
        WM_DESTROY => {
            if kind == DeskWidget::Pet {
                pet_save();
            }
            forget_buffer(hwnd);
            KillTimer(hwnd, 1);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// The card's own menu: lock, click-through, opacity, hide. The same choices as the settings rows.
unsafe fn menu(hwnd: HWND, kind: DeskWidget) {
    let c = crate::widgets::cfg();
    let st = *c.desk(kind);
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    let item = |id: usize, label: &str, on: bool| {
        AppendMenuW(m, MF_STRING | if on { MF_CHECKED } else { 0 }, id, wide(label).as_ptr());
    };
    if kind == DeskWidget::Pet {
        // feed and drink menus differ by species; the same choices the
        // card's buttons open, for a locked card behind the icons
        let cfg = pet_cfg();
        let feed = CreatePopupMenu();
        for (i, food) in winrust_common::pet::food_menu(cfg.species).iter().enumerate() {
            AppendMenuW(feed, MF_STRING, 100 + i, wide(food_label(*food)).as_ptr());
        }
        AppendMenuW(m, MF_STRING | MF_POPUP, feed as usize, wide(feed_label()).as_ptr());
        let drink = CreatePopupMenu();
        for (i, d) in winrust_common::pet::drink_menu(cfg.species).iter().enumerate() {
            AppendMenuW(drink, MF_STRING, 110 + i, wide(drink_label(*d)).as_ptr());
        }
        AppendMenuW(m, MF_STRING | MF_POPUP, drink as usize, wide(drink_word()).as_ptr());
        item(120, play_label(), false);
        item(121, bath_label(), false);
        item(123, comb_label(), false);
        item(122, if pet_state().asleep { wake_label() } else { sleep_label() }, false);
        if !PET_LAST_DISTRACTION.with_borrow(|v| v.is_empty()) {
            item(124, allow_label(), false);
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null());
    }
    item(1, t!("Закрепить (за значками)", "Lock (behind the icons)", ja: "固定（アイコンの後ろ）", pt: "Bloquear (atrás dos ícones)", zh: "锁定（图标后面）", cs: "Zamknout (za ikonami)", es: "Bloquear (detrás de los iconos)", de: "Sperren (hinter den Symbolen)", fr: "Verrouiller (derrière les icônes)", tr: "Kilitle (simgelerin arkasında)", tw: "鎖定（圖示後面）", ko: "잠금(아이콘 뒤)"), st.locked);
    item(2, t!("Пропускать клики", "Click through", ja: "クリックを透過", pt: "Cliques atravessam", zh: "点击穿透", cs: "Kliknutí procházejí", es: "Los clics atraviesan", de: "Klicks durchlassen", fr: "Les clics traversent", tr: "Tıklamalar geçer", tw: "點擊穿透", ko: "클릭 통과"), st.click_through);
    item(3, t!("Прозрачнее", "More transparent", ja: "もっと透明に", pt: "Mais transparente", zh: "更透明", cs: "Průhlednější", es: "Más transparente", de: "Transparenter", fr: "Plus transparent", tr: "Daha saydam", tw: "更透明", ko: "더 투명하게"), false);
    item(4, t!("Плотнее", "Less transparent", ja: "もっと不透明に", pt: "Menos transparente", zh: "更不透明", cs: "Méně průhledné", es: "Menos transparente", de: "Weniger transparent", fr: "Moins transparent", tr: "Daha az saydam", tw: "更不透明", ko: "덜 투명하게"), false);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    let snap_on = winrust_common::widgetfree::Layout::parse(&c.free_lines.join("\n")).snap;
    item(6, t!("Прилипать к сетке", "Snap to grid when dragging", ja: "ドラッグ時にグリッドへ吸着", pt: "Encaixar na grade ao arrastar", zh: "拖动时对齐网格", cs: "Při tažení přichytit k mřížce", es: "Ajustar a la cuadrícula al arrastrar", de: "Beim Ziehen am Raster einrasten", fr: "Aligner sur la grille en glissant", tr: "Sürüklerken ızgaraya yapış", tw: "拖曳時對齊格線", ko: "드래그 시 격자에 맞추기", id: "Menempel ke kisi saat digeser"), snap_on);
    item(5, t!("Скрыть виджет", "Hide this widget", ja: "ウィジェットを隠す", pt: "Ocultar widget", zh: "隐藏小组件", cs: "Skrýt widget", es: "Ocultar widget", de: "Widget ausblenden", fr: "Masquer le widget", tr: "Widget'ı gizle", tw: "隱藏小工具", ko: "위젯 숨기기"), false);
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, null_mut());
    DestroyMenu(m);
    if id == 0 {
        return;
    }
    if kind == DeskWidget::Pet && pet_menu_action(id as usize) {
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    let mut c = crate::widgets::cfg();
    if id == 6 {
        let mut lay = winrust_common::widgetfree::Layout::parse(&c.free_lines.join("\n"));
        lay.snap = !lay.snap;
        c.free_lines = lay.text().lines().map(str::to_string).collect();
        crate::widgets::save_cfg(&c);
        return;
    }
    let st = c.desk_mut(kind);
    match id {
        1 => st.locked = !st.locked,
        2 => st.click_through = !st.click_through,
        3 => st.opacity = st.opacity.saturating_sub(10).max(30),
        4 => st.opacity = (st.opacity + 10).min(100),
        5 => {
            st.on = false;
            if kind == DeskWidget::Pet {
                pet_set_enabled(false); // its own switch, else it stays
            }
            crate::personal_ui::hide_widget(kind); // the personal switch too, else it stays
        }
        _ => return,
    }
    crate::widgets::save_cfg(&c);
}

/// (Re)lists the photo folder when it changed; the listing is the only folder walk, once per change.
/// Photo and Polaroid read the same folder; each keeps its own place in it.
unsafe fn load_photos(hwnd: HWND, kind: DeskWidget) {
    let dir = crate::widgets::cfg().photo_dir.trim().to_string();
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == kind) else { return false };
        if card.photo_dir == dir {
            return false;
        }
        card.photo_dir = dir.clone();
        card.photos = std::fs::read_dir(&dir)
            .map(|rd| photo_files(rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string())))
            .unwrap_or_default();
        card.photo = 0;
        true
    });
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn advance_photo(hwnd: HWND, kind: DeskWidget) {
    load_photos(hwnd, kind);
    let changed = CARDS.with_borrow_mut(|v| {
        let Some(card) = v.iter_mut().find(|k| k.kind == kind) else { return false };
        match next_photo(card.photo, card.photos.len()) {
            Some(n) if n != card.photo => {
                card.photo = n;
                true
            }
            _ => false,
        }
    });
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn font(px: i32, weight: i32) -> HFONT {
    CreateFontW(-s(px).max(1), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(ui_face()).as_ptr())
}

unsafe fn line(dc: HDC, s: &str, r: RECT, c: u32, px: i32, weight: i32, flags: u32) {
    let f = font(px, weight);
    let old = SelectObject(dc, f);
    winrust_common::dwrite::draw_text(dc, s, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dc, old);
    DeleteObject(f);
}

/// Paints one card through its back buffer: the whole drawing (magenta
/// colour-key fill included) lands in the memory DC, clipped to the
/// invalid rect, and one BitBlt puts the finished rect on screen. The
/// window never shows a half-drawn card. A remade buffer (first paint,
/// new size, new DPI) repaints and blits the whole card whatever rect
/// was invalidated; a pet-timer frame identical to the last blitted one
/// skips the blit (see `skip_blit`).
unsafe fn paint(hwnd: HWND, kind: DeskWidget) {
    let mut ps: PAINTSTRUCT = zeroed();
    let screen = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let dirty = RECT {
        left: ps.rcPaint.left.max(cr.left),
        top: ps.rcPaint.top.max(cr.top),
        right: ps.rcPaint.right.min(cr.right),
        bottom: ps.rcPaint.bottom.min(cr.bottom),
    };
    if dirty.right <= dirty.left || dirty.bottom <= dirty.top || cr.right <= cr.left || cr.bottom <= cr.top {
        EndPaint(hwnd, &ps);
        return;
    }
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
    let Some((mut buf, rebuilt)) = ensure_buffer(screen, hwnd, cr.right - cr.left, cr.bottom - cr.top, dpi) else {
        // GDI refused a buffer: a direct paint can flicker, a blank card
        // is worse, and this path is never the steady state
        paint_card(screen, hwnd, kind, cr);
        EndPaint(hwnd, &ps);
        return;
    };
    let dirty = if rebuilt { cr } else { dirty };
    // clip the drawing to what will be blitted: the rest of the buffer
    // still holds the last frame, and rasterising it again is the CPU
    // the pet card used to burn at 20 fps
    let rgn = CreateRectRgn(dirty.left, dirty.top, dirty.right, dirty.bottom);
    if !rgn.is_null() {
        SelectClipRgn(buf.dc, rgn);
        DeleteObject(rgn);
    }
    paint_card(buf.dc, hwnd, kind, cr);
    SelectClipRgn(buf.dc, null_mut());
    GdiFlush();
    scrub_key_fringe(std::slice::from_raw_parts_mut(buf.bits, (buf.w.max(0) * buf.h.max(0)) as usize), buf.w, dirty);
    let px = std::slice::from_raw_parts(buf.bits, (buf.w.max(0) * buf.h.max(0)) as usize);
    let hash = frame_hash(px, buf.w, dirty);
    // only the pet timer arms a skip, and only for the rect it invalidated
    let armed = if kind == DeskWidget::Pet {
        CARDS.with_borrow_mut(|v| v.iter_mut().find(|k| k.kind == kind).and_then(|k| k.pet_skip.take()))
    } else {
        None
    };
    if !skip_blit(armed, dirty, buf.hash_valid, buf.hash_rect, buf.hash, hash) {
        BitBlt(screen, dirty.left, dirty.top, dirty.right - dirty.left, dirty.bottom - dirty.top, buf.dc, dirty.left, dirty.top, SRCCOPY);
    }
    // the stored hash always describes the last frame the screen was
    // given (a skipped blit means it already held this one), so the next
    // comparison is against what is actually showing
    buf.hash = hash;
    buf.hash_rect = rect_tuple(dirty);
    buf.hash_valid = true;
    put_buffer(buf);
    EndPaint(hwnd, &ps);
}

/// The card drawing itself, into whatever DC it is handed (the back
/// buffer, or the window only when no buffer could be made). Config is
/// read once here and shared by the arms below; the pet arm takes the
/// timer's snapshot the same way (see `pet_snapshot`).
unsafe fn paint_card(dc: HDC, hwnd: HWND, kind: DeskWidget, cr: RECT) {
    let p = pal();
    let c = crate::widgets::cfg();
    let st = *c.desk(kind);
    let pcfg = crate::personal_ui::cfg();
    PAINT_PCT.with(|v| v.set(card_pct(&st)));
    let acc = accent_of(&st);
    // the card follows the theme: its surface is the palette's, lifted a little toward hover.
    // A glass widget takes the frosted tint instead and a rounder corner; the layered
    // window's alpha (apply) is what lets the wallpaper through. A chosen accent
    // tints the surface toward itself; the theme accent leaves it as it was.
    let cartoon = i18n::style::cartoon_tokens();
    // cartoon widget cards are solid cream (mockup); frosted glass only
    // when the user manually turned it on (template default is off)
    let glass = pcfg.macos_frosted_glass && cartoon.is_none(); // glass_on(), from this paint's one snapshot
    let acc = if st.accent == 0 { cartoon.map_or(acc, |t| t.paw) } else { acc };
    let base = if let Some(t) = cartoon {
        t.surface
    } else if glass {
        let frost = winrust_common::personal::frosted_glass(pcfg.frost_intensity_pct, !style().light(), Some(winrust_common::personal::Rgb::from_colorref(acc)));
        mix(frost.tint.to_colorref(), p.hover, 0.25)
    } else {
        // solid by default: a lifted theme surface, not pale forced glass
        mix(p.bg, p.hover, 0.35)
    };
    // a chosen accent tints the surface by the shared solid amount
    let tint = i18n::style::glass_surface(i18n::style::GlassMaterial::Solid, true, p.line, p.text, acc).tint_mix;
    let surface = if st.accent == 0 { base } else { mix(base, acc, tint) };
    // transparent margin for a soft shadow; the card itself is inset, so
    // corners outside the rounded shape show wallpaper, not a square edge.
    // This fill only ever lands in the back buffer, never on screen.
    let key_brush = CreateSolidBrush(KEY);
    FillRect(dc, &cr, key_brush);
    DeleteObject(key_brush);
    let m = s(6);
    let cr = RECT { left: cr.left + m, top: cr.top + m, right: cr.right - m, bottom: cr.bottom - m };
    let rad = cartoon.map_or_else(|| shape_rad(&st, cr, glass), |t| s(t.radius * 2));
    if st.shape != 2 {
        let shadow = cartoon.map_or_else(|| mix(p.bg, rgb(0, 0, 0), 0.45), |t| t.shadow);
        let off = cartoon.map_or(s(3), |t| s(t.shadow_offset));
        fill_card(dc, RECT { top: cr.top + off, bottom: cr.bottom + off, ..cr }, shadow, rad);
    }
    fill_card(dc, cr, surface, rad);
    ring_outline(dc, cr, rad, cartoon.map_or_else(|| mix(surface, p.text, if glass { 0.28 } else { 0.18 }), |t| t.outline));
    if glass {
        // a hairline rim, the way a glass card catches the light; inset past
        // the curve so a pill or round card does not paint it over the edge
        let inset = (rad / 4).max(s(10));
        fill(dc, RECT { left: cr.left + inset, right: cr.right - inset, top: cr.top + s(1), bottom: cr.top + s(2) }, mix(surface, p.text, 0.35), s(2));
    }
    // pill and round cards curve away at the sides: the content steps in
    let pad = if matches!(st.shape, 1 | 3) { s(26) } else { s(14) };
    fill(dc, RECT { left: cr.left + pad, right: cr.left + pad + s(24), top: cr.top + s(12), bottom: cr.top + s(16) }, acc, s(i18n::style::glass_tokens().radius as i32 / 2));
    let inner = RECT { left: cr.left + pad, right: cr.right - pad, top: cr.top + s(20), bottom: cr.bottom - if matches!(st.shape, 1 | 3) { s(24) } else { s(10) } };
    let title = match kind {
        DeskWidget::Clock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        DeskWidget::Calendar => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "달력"),
        DeskWidget::Weather => t!("Погода", "Weather", ja: "天気", pt: "Tempo", zh: "天气", cs: "Počasí", es: "Tiempo", de: "Wetter", fr: "Météo", tr: "Hava durumu", tw: "天氣", ko: "날씨"),
        DeskWidget::Note => t!("Заметка", "Note", ja: "メモ", pt: "Nota", zh: "便签", cs: "Poznámka", es: "Nota", de: "Notiz", fr: "Note", tr: "Not", tw: "便條", ko: "메모"),
        DeskWidget::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
        DeskWidget::Photo => t!("Фото", "Photos", ja: "写真", pt: "Fotos", zh: "照片", cs: "Fotky", es: "Fotos", de: "Fotos", fr: "Photos", tr: "Fotoğraflar", tw: "照片", ko: "사진"),
        DeskWidget::Agenda => t!("Расписание", "Agenda", ja: "予定", pt: "Agenda", zh: "日程", cs: "Program", es: "Agenda", de: "Termine", fr: "Agenda", tr: "Ajanda", tw: "行程", ko: "일정"),
        DeskWidget::Network => t!("Сеть", "Network", ja: "ネットワーク", pt: "Rede", zh: "网络", cs: "Síť", es: "Red", de: "Netzwerk", fr: "Réseau", tr: "Ağ", tw: "網路", ko: "네트워크"),
        DeskWidget::AnalogClock => t!("Часы", "Clock", ja: "時計", pt: "Relógio", zh: "时钟", cs: "Hodiny", es: "Reloj", de: "Uhr", fr: "Horloge", tr: "Saat", tw: "時鐘", ko: "시계"),
        DeskWidget::Disk => t!("Диск", "Disk", ja: "ディスク", pt: "Disco", zh: "磁盘", cs: "Disk", es: "Disco", de: "Datenträger", fr: "Disque", tr: "Disk", tw: "磁碟", ko: "디스크"),
        DeskWidget::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"),
        DeskWidget::Countdown => t!("Обратный отсчёт", "Countdown", ja: "カウントダウン", pt: "Contagem regressiva", zh: "倒计时", cs: "Odpočet", es: "Cuenta atrás", de: "Countdown", fr: "Compte à rebours", tr: "Geri sayım", tw: "倒數計時", ko: "카운트다운"),
        DeskWidget::SunMoon => t!("Солнце и луна", "Sun & moon", ja: "太陽と月", pt: "Sol e lua", zh: "日月", cs: "Slunce a měsíc", es: "Sol y luna", de: "Sonne und Mond", fr: "Soleil et lune", tr: "Güneş ve ay", tw: "日月", ko: "해와 달"),
        DeskWidget::Vinyl => t!("Винил", "Vinyl", ja: "レコード", pt: "Vinil", zh: "黑胶", cs: "Vinyl", es: "Vinilo", de: "Vinyl", fr: "Vinyle", tr: "Plak", tw: "黑膠", ko: "바이닐"),
        DeskWidget::Orbit => t!("Орбита", "Orbit", ja: "軌道", pt: "Órbita", zh: "轨道", cs: "Orbita", es: "Órbita", de: "Orbit", fr: "Orbite", tr: "Yörünge", tw: "軌道", ko: "궤도"),
        DeskWidget::Polaroid => t!("Полароид", "Polaroid", ja: "ポラロイド", pt: "Polaroid", zh: "拍立得", cs: "Polaroid", es: "Polaroid", de: "Polaroid", fr: "Polaroid", tr: "Polaroid", tw: "拍立得", ko: "폴라로이드"),
        DeskWidget::Plant => t!("Растение", "Plant", ja: "植物", pt: "Planta", zh: "植物", cs: "Rostlina", es: "Planta", de: "Pflanze", fr: "Plante", tr: "Bitki", tw: "植物", ko: "식물"),
        DeskWidget::Aquarium => t!("Аквариум", "Aquarium", ja: "水槽", pt: "Aquário", zh: "鱼缸", cs: "Akvárium", es: "Acuario", de: "Aquarium", fr: "Aquarium", tr: "Akvaryum", tw: "魚缸", ko: "어항"),
        DeskWidget::Rocket => t!("Ракета", "Rocket", ja: "ロケット", pt: "Foguete", zh: "火箭", cs: "Raketa", es: "Cohete", de: "Rakete", fr: "Fusée", tr: "Roket", tw: "火箭", ko: "로켓"),
        DeskWidget::LivingWeather => t!("Живая погода", "Living weather", ja: "ライブ天気", pt: "Tempo vivo", zh: "动态天气", cs: "Živé počasí", es: "Tiempo vivo", de: "Lebendiges Wetter", fr: "Météo vivante", tr: "Canlı hava", tw: "動態天氣", ko: "살아있는 날씨"),
        DeskWidget::Pet => t!("Питомец", "Pet", ja: "ペット", pt: "Animal de estimação", zh: "宠物", cs: "Mazlíček", es: "Mascota", de: "Haustier", fr: "Animal", tr: "Evcil hayvan", tw: "寵物", ko: "반려동물"),
    };
    let title_c = if st.accent == 0 { p.dim } else { mix(acc, p.text, 0.2) };
    line(dc, title, RECT { top: cr.top + s(18), bottom: cr.top + s(40), ..inner }, title_c, 12, 600, DT_LEFT);
    let body = RECT { top: cr.top + s(42), ..inner };
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    match kind {
        DeskWidget::Clock => {
            line(dc, &format!("{:02}:{:02}", t.wHour, t.wMinute), RECT { bottom: body.top + s(56), ..body }, p.text, 44, 600, DT_LEFT);
            line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { top: body.top + s(56), bottom: body.top + s(80), ..body }, p.dim, 14, 400, DT_LEFT);
        }
        DeskWidget::Calendar => {
            let grid = calendar_grid(t.wYear as i32, t.wMonth as u32);
            let (cw, ch) = ((body.right - body.left) / 7, s(28));
            for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
                let r = RECT { left: body.left + i as i32 * cw, right: body.left + (i as i32 + 1) * cw, top: body.top, bottom: body.top + ch };
                line(dc, d, r, p.dim, 11, 600, DT_CENTER);
            }
            for (w, week) in grid.iter().enumerate() {
                for (d, day) in week.iter().enumerate() {
                    let Some(day) = day else { continue };
                    let r = RECT {
                        left: body.left + d as i32 * cw,
                        right: body.left + (d as i32 + 1) * cw,
                        top: body.top + (w as i32 + 1) * ch,
                        bottom: body.top + (w as i32 + 2) * ch,
                    };
                    if *day == t.wDay as u32 {
                        fill(dc, RECT { left: r.left + s(3), right: r.right - s(3), top: r.top + s(2), bottom: r.bottom - s(2) }, acc, s(12));
                        line(dc, &day.to_string(), r, on_color(acc), 13, 600, DT_CENTER);
                    } else {
                        line(dc, &day.to_string(), r, p.text, 13, 400, DT_CENTER);
                    }
                }
            }
        }
        DeskWidget::Weather => {
            match crate::weather::current() {
                Some((w, stale)) => {
                    // vector sun + cloud mark at the right, drawn, no emoji
                    let (mx, my) = (body.right - s(34), body.top + s(26));
                    disc(dc, mx - s(10), my - s(8), s(11), rgb(245, 180, 60));
                    disc(dc, mx - s(6), my + s(6), s(12), mix(p.text, p.bg, 0.3));
                    disc(dc, mx + s(10), my + s(6), s(10), mix(p.text, p.bg, 0.3));
                    fill_card(dc, RECT { left: mx - s(18), right: mx + s(20), top: my + s(6), bottom: my + s(16) }, mix(p.text, p.bg, 0.3), s(10));
                    line(dc, &format!("{:.0}°", w.temp), RECT { bottom: body.top + s(52), ..body }, p.text, 40, 600, DT_LEFT);
                    let label = crate::widgetcfg::weather_label(w.code);
                    let sub = if stale {
                        format!("{label} · {}", t!("данные устарели", "stale", ja: "古いデータ", pt: "desatualizado", zh: "数据已过期", cs: "zastaralé", es: "desactualizado", de: "veraltet", fr: "périmé", tr: "güncel değil", tw: "資料已過期", ko: "오래된 데이터"))
                    } else {
                        format!("{label} · {}", w.place)
                    };
                    line(dc, &sub, RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    let msg = if weather_key(&c).is_none() {
                        t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
                    } else {
                        t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
                    };
                    line(dc, msg, RECT { bottom: body.top + s(40), ..body }, p.dim, 13, 400, DT_LEFT);
                }
            }
        }
        DeskWidget::Note => {
            // the EDIT child covers the body while unlocked; locked, the text is painted here
            if st.locked || st.click_through {
                let f = font(14, 400);
                let old = SelectObject(dc, f);
                winrust_common::dwrite::draw_text(dc, &note_text(), body, p.text, DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS);
                SelectObject(dc, old);
                DeleteObject(f);
            }
        }
        DeskWidget::System => {
            for (i, row) in system_text().lines().enumerate() {
                let top = body.top + i as i32 * s(32);
                line(dc, row, RECT { top, bottom: top + s(32), ..body }, p.text, 19, 600, DT_LEFT);
            }
        }
        DeskWidget::Agenda => {
            let lines = agenda_lines();
            if lines.is_empty() {
                line(dc, t!("Ничего не запланировано", "Nothing scheduled", ja: "予定はありません", pt: "Nada agendado", zh: "没有安排", cs: "Nic naplánováno", es: "Nada programado", de: "Nichts geplant", fr: "Rien de prévu", tr: "Planlanmış bir şey yok", tw: "沒有安排", ko: "예정된 일정 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
                line(dc, t!("Напоминания из календаря появятся здесь", "Calendar reminders show up here", ja: "カレンダーのリマインダーがここに表示されます", pt: "Lembretes do calendário aparecem aqui", zh: "日历提醒会显示在这里", cs: "Připomínky z kalendáře se zobrazí zde", es: "Los recordatorios del calendario aparecen aquí", de: "Kalendererinnerungen erscheinen hier", fr: "Les rappels du calendrier apparaissent ici", tr: "Takvim hatırlatıcıları burada görünür", tw: "行事曆提醒會顯示在這裡", ko: "달력 알림이 여기에 표시됩니다"), RECT { top: body.top + s(32), bottom: body.top + s(60), ..body }, p.dim, 12, 400, DT_LEFT);
            } else {
                for (i, row) in lines.iter().enumerate() {
                    let top = body.top + i as i32 * s(34);
                    fill(dc, RECT { left: body.left, right: body.left + s(4), top: top + s(6), bottom: top + s(24) }, acc, s(4));
                    line(dc, row, RECT { left: body.left + s(12), top, bottom: top + s(32), ..body }, p.text, 14, 500, DT_LEFT);
                }
            }
        }
        DeskWidget::Network => {
            let head = match crate::net() {
                crate::Link::Wifi(q) => tf!("Wi-Fi · сигнал {q}%", "Wi-Fi · signal {q}%", ja: "Wi-Fi · 信号 {q}%", pt: "Wi-Fi · sinal {q}%", zh: "Wi-Fi · 信号 {q}%", cs: "Wi-Fi · signál {q} %", es: "Wi-Fi · señal {q}%", de: "Wi-Fi · Signal {q} %", fr: "Wi-Fi · signal {q} %", tr: "Wi-Fi · sinyal %{q}", tw: "Wi-Fi · 訊號 {q}%", ko: "Wi-Fi · 신호 {q}%"),
                crate::Link::NoInternet(q) => tf!("Wi-Fi · сигнал {q}%, интернета нет", "Wi-Fi · signal {q}%, no internet", ja: "Wi-Fi · 信号 {q}%、インターネットなし", pt: "Wi-Fi · sinal {q}%, sem internet", zh: "Wi-Fi · 信号 {q}%，无网络", cs: "Wi-Fi · signál {q} %, bez internetu", es: "Wi-Fi · señal {q}%, sin internet", de: "Wi-Fi · Signal {q} %, kein Internet", fr: "Wi-Fi · signal {q} %, pas d'internet", tr: "Wi-Fi · sinyal %{q}, internet yok", tw: "Wi-Fi · 訊號 {q}%，無網路", ko: "Wi-Fi · 신호 {q}%, 인터넷 없음"),
                crate::Link::Cable => t!("Интернет по кабелю", "Internet over a cable", ja: "有線接続", pt: "Internet por cabo", zh: "有线网络", cs: "Internet přes kabel", es: "Internet por cable", de: "Internet über Kabel", fr: "Internet par câble", tr: "Kablolu internet", tw: "有線網路", ko: "유선 인터넷").into(),
                crate::Link::Offline => t!("Нет подключения", "Not connected", ja: "未接続", pt: "Sem conexão", zh: "未连接", cs: "Bez připojení", es: "Sin conexión", de: "Nicht verbunden", fr: "Non connecté", tr: "Bağlı değil", tw: "未連線", ko: "연결 안 됨").into(),
            };
            line(dc, &head, RECT { bottom: body.top + s(30), ..body }, p.text, 15, 600, DT_LEFT);
            // signal bars, vector: filled by strength, dim for the rest
            if let crate::Link::Wifi(q) | crate::Link::NoInternet(q) = crate::net() {
                let lit = ((q * 4 + 99) / 100).clamp(0, 4);
                for i in 0..4 {
                    let h = s(6 + i * 4);
                    let x = body.right - s(44) + i * s(11);
                    fill_card(dc, RECT { left: x, right: x + s(7), top: body.top + s(26) - h, bottom: body.top + s(26) }, if i < lit { acc } else { mix(p.bg, p.text, 0.2) }, s(3));
                }
            }
            let rates = network_text();
            let mut parts = rates.split('|');
            let _ = parts.next();
            let (down, up) = (parts.next().unwrap_or("0"), parts.next().unwrap_or("0"));
            line(dc, &format!("\u{2193} {down}   \u{2191} {up}"), RECT { top: body.top + s(34), bottom: body.top + s(66), ..body }, p.text, 19, 600, DT_LEFT);
            line(dc, t!("Всего по компьютеру", "Whole computer total", ja: "パソコン全体の合計", pt: "Total do computador", zh: "整机总计", cs: "Celkem za počítač", es: "Total del equipo", de: "Gesamt für den Computer", fr: "Total de l'ordinateur", tr: "Bilgisayar toplamı", tw: "整機總計", ko: "컴퓨터 전체 합계"), RECT { top: body.top + s(66), bottom: body.top + s(90), ..body }, p.dim, 12, 400, DT_LEFT);
        }
        DeskWidget::AnalogClock => paint_analog(dc, body, &t, acc),
        DeskWidget::Disk => {
            let (drive, free, total) = disk_space();
            let used = total.saturating_sub(free);
            let pct = if total > 0 { (used as u128 * 100 / total as u128) as i32 } else { 0 };
            let gb = |v: u64| format!("{:.0} GB", v as f64 / 1_000_000_000.0);
            line(dc, &format!("{drive}  {pct}%"), RECT { bottom: body.top + s(36), ..body }, p.text, 24, 600, DT_LEFT);
            let bar = RECT { left: body.left, right: body.right, top: body.top + s(44), bottom: body.top + s(54) };
            fill(dc, bar, mix(p.bg, p.text, 0.16), s(5));
            fill(dc, RECT { right: bar.left + (bar.right - bar.left) * pct.clamp(0, 100) / 100, ..bar }, acc, s(5));
            line(dc, &tf!("{} свободно из {}", "{} free of {}", ja: "{} 中 {} 空き", pt: "{} livres de {}", zh: "{} 可用，共 {}", cs: "{} volných z {}", es: "{} libres de {}", de: "{} frei von {}", fr: "{} libres sur {}", tr: "{} / {} boş", tw: "{} 可用，共 {}", ko: "{} 중 {} 사용 가능", gb(free), gb(total)), RECT { top: body.top + s(60), bottom: body.top + s(84), ..body }, p.dim, 13, 400, DT_LEFT);
        }
        DeskWidget::Music => paint_music(dc, body, acc),
        DeskWidget::Countdown => {
            let label = if pcfg.countdown_label.trim().is_empty() { t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").to_string() } else { pcfg.countdown_label.clone() };
            match winrust_common::personal::parse_countdown_date(&pcfg.countdown_date) {
                Some((y, m, d)) => {
                    let days = winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
                    let big = if days > 0 {
                        tf!("{} дн.", "{} days", ja: "{} 日", pt: "{} dias", zh: "{} 天", cs: "{} dní", es: "{} días", de: "{} Tage", fr: "{} jours", tr: "{} gün", tw: "{} 天", ko: "{}일", days)
                    } else if days == 0 {
                        t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd'hui", tr: "Bugün", tw: "今天", ko: "오늘").to_string()
                    } else {
                        tf!("{} дн. назад", "{} days ago", ja: "{} 日前", pt: "há {} dias", zh: "{} 天前", cs: "před {} dny", es: "hace {} días", de: "vor {} Tagen", fr: "il y a {} jours", tr: "{} gün önce", tw: "{} 天前", ko: "{}일 전", -days)
                    };
                    line(dc, &big, RECT { bottom: body.top + s(48), ..body }, p.text, 34, 600, DT_LEFT);
                    line(dc, &format!("{label} · {:04}-{:02}-{:02}", y, m, d), RECT { top: body.top + s(52), bottom: body.top + s(76), ..body }, p.dim, 13, 400, DT_LEFT);
                }
                None => {
                    line(dc, &label, RECT { bottom: body.top + s(32), ..body }, p.text, 16, 600, DT_LEFT);
                    line(dc, t!("Укажите дату в настройках", "Set a date in Settings", ja: "設定で日付を指定", pt: "Defina uma data nas Configurações", zh: "在设置中选择日期", cs: "Nastavte datum v Nastavení", es: "Elige una fecha en Configuración", de: "Datum in den Einstellungen wählen", fr: "Choisissez une date dans les Paramètres", tr: "Ayarlarda tarih seçin", tw: "在設定中選擇日期", ko: "설정에서 날짜 선택"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 13, 400, DT_LEFT);
                }
            }
        }
        DeskWidget::Photo => paint_photo(dc, body, kind),
        DeskWidget::SunMoon => paint_sun_moon(dc, body, &t, acc, surface),
        DeskWidget::Vinyl => paint_vinyl(dc, body, acc),
        DeskWidget::Orbit => paint_orbit(dc, body, acc),
        DeskWidget::Polaroid => paint_polaroid(dc, body, &t, acc),
        DeskWidget::Plant => paint_plant(dc, body, &t, acc),
        DeskWidget::Aquarium => paint_aquarium(dc, body, acc),
        DeskWidget::Rocket => paint_rocket(dc, body, &t, acc),
        DeskWidget::LivingWeather => paint_living_weather(dc, body, acc),
        DeskWidget::Pet => {
            // attribution + duty: span it, and remember the cost so
            // pet_timer can stretch instead of burning a core share
            let _perf = crate::perf::span(winrust_common::perf::Surface::Pet);
            let t0 = crate::quick::wall_ms();
            paint_pet(dc, hwnd, body, acc);
            PET_PAINT_MS.with(|v| v.set(crate::quick::wall_ms().saturating_sub(t0) as u32));
        }
    }
}

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// The analog clock: a vector face, ticks and three hands (no image, no font glyph).
unsafe fn paint_analog(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (cx, cy) = ((body.left + body.right) / 2, (body.top + body.bottom) / 2);
    let r = ((body.right - body.left).min(body.bottom - body.top) / 2 - s(6)).max(s(20)) as f32;
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let pen = |c: u32, w: f32| {
        let mut pen: *mut GpPen = null_mut();
        if GdipCreatePen1(argb(c), w, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            pen
        } else {
            null_mut()
        }
    };
    let ring = pen(mix(p.bg, p.text, 0.35), (s(2) as f32).max(1.5));
    if !ring.is_null() {
        GdipDrawArc(g, ring, cx as f32 - r, cy as f32 - r, r * 2.0, r * 2.0, 0.0, 360.0);
        GdipDeletePen(ring);
    }
    let tick = pen(p.dim, (s(2) as f32).max(1.0));
    if !tick.is_null() {
        for i in 0..12 {
            let a = i as f32 * std::f32::consts::TAU / 12.0;
            let (inner, outer) = if i % 3 == 0 { (r * 0.82, r * 0.94) } else { (r * 0.88, r * 0.94) };
            GdipDrawLine(g, tick, cx as f32 + a.sin() * inner, cy as f32 - a.cos() * inner, cx as f32 + a.sin() * outer, cy as f32 - a.cos() * outer);
        }
        GdipDeletePen(tick);
    }
    let hand = |turns: f32, len: f32, c: u32, w: f32| {
        let pen = pen(c, w);
        if !pen.is_null() {
            let a = turns * std::f32::consts::TAU;
            GdipDrawLine(g, pen, cx as f32, cy as f32, cx as f32 + a.sin() * len, cy as f32 - a.cos() * len);
            GdipDeletePen(pen);
        }
    };
    hand(((t.wHour % 12) as f32 + t.wMinute as f32 / 60.0) / 12.0, r * 0.52, p.text, (s(5) as f32).max(2.5));
    hand((t.wMinute as f32 + t.wSecond as f32 / 60.0) / 60.0, r * 0.76, p.text, (s(3) as f32).max(1.8));
    hand(t.wSecond as f32 / 60.0, r * 0.84, acc, (s(1) as f32).max(1.0));
    let dot = s(5).max(3);
    fill(dc, RECT { left: cx - dot, top: cy - dot, right: cx + dot, bottom: cy + dot }, acc, dot * 2);
    GdipDeleteGraphics(g);
}

/// The music card: title, artist, progress and vector transport marks.
/// Clicking the unlocked card's thirds is previous / play-pause / next.
unsafe fn paint_music(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let m = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone());
    match m.filter(|m| !m.title.is_empty()) {
        Some(m) => {
            line(dc, &m.title, RECT { bottom: body.top + s(30), ..body }, p.text, 17, 600, DT_LEFT);
            line(dc, &m.artist, RECT { top: body.top + s(30), bottom: body.top + s(52), ..body }, p.dim, 13, 400, DT_LEFT);
            if m.len > 0 {
                let pos = if m.playing { m.pos + crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { m.pos };
                let part = (pos.clamp(0, m.len) as f32 / m.len as f32).clamp(0.0, 1.0);
                let bar = RECT { left: body.left, right: body.right, top: body.top + s(58), bottom: body.top + s(64) };
                fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * part) as i32, ..bar }, acc, s(3));
            }
            // transport marks: bars + triangles drawn as shapes, never glyphs
            let cy = body.bottom - s(16);
            let third = (body.right - body.left) / 3;
            let tri = |cx: i32, dir: i32, c: u32| {
                let pts = [POINT { x: cx - dir * s(7), y: cy - s(8) }, POINT { x: cx - dir * s(7), y: cy + s(8) }, POINT { x: cx + dir * s(8), y: cy }];
                let b = CreateSolidBrush(c);
                let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
                Polygon(dc, pts.as_ptr(), 3);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                DeleteObject(b);
            };
            let prev_cx = body.left + third / 2;
            fill(dc, RECT { left: prev_cx - s(10), top: cy - s(8), right: prev_cx - s(7), bottom: cy + s(8) }, p.dim, 0);
            tri(prev_cx + s(3), -1, p.dim);
            let mid_cx = body.left + third + third / 2;
            if m.playing {
                fill(dc, RECT { left: mid_cx - s(8), top: cy - s(9), right: mid_cx - s(3), bottom: cy + s(9) }, p.text, s(2));
                fill(dc, RECT { left: mid_cx + s(3), top: cy - s(9), right: mid_cx + s(8), bottom: cy + s(9) }, p.text, s(2));
            } else {
                tri(mid_cx, 1, p.text);
            }
            let next_cx = body.left + third * 2 + third / 2;
            tri(next_cx - s(3), 1, p.dim);
            fill(dc, RECT { left: next_cx + s(7), top: cy - s(8), right: next_cx + s(10), bottom: cy + s(8) }, p.dim, 0);
        }
        None => {
            line(dc, t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음"), RECT { bottom: body.top + s(32), ..body }, p.dim, 14, 400, DT_LEFT);
            line(dc, t!("Музыка из любого приложения появится здесь", "Music from any app shows up here", ja: "どのアプリの音楽もここに表示されます", pt: "Música de qualquer app aparece aqui", zh: "任何应用的音乐都会显示在这里", cs: "Hudba z jakékoli aplikace se zobrazí zde", es: "La música de cualquier app aparece aquí", de: "Musik aus jeder App erscheint hier", fr: "La musique de toute app apparaît ici", tr: "Her uygulamanın müziği burada görünür", tw: "任何應用程式的音樂都會顯示在這裡", ko: "모든 앱의 음악이 여기에 표시됩니다"), RECT { top: body.top + s(34), bottom: body.top + s(58), ..body }, p.dim, 12, 400, DT_LEFT);
        }
    }
}

/// The current picture of a photo card (Photo or Polaroid), drawn cover-fit
/// into `r`; the file name back for a caption, None when there is no picture
/// to draw (no folder, empty folder, or a file GDI+ cannot read).
unsafe fn draw_photo(dc: HDC, r: RECT, kind: DeskWidget) -> Option<String> {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateFromHDC, GdipDeleteGraphics, GdipDisposeImage, GdipDrawImageRectI, GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipSetInterpolationMode, GpGraphics, GpImage, InterpolationModeHighQualityBicubic};
    let (dir, name) = CARDS.with_borrow(|v| {
        v.iter()
            .find(|k| k.kind == kind)
            .map(|k| (k.photo_dir.clone(), k.photos.get(k.photo).cloned()))
            .unwrap_or_default()
    });
    let name = name?;
    let path = std::path::Path::new(&dir).join(&name);
    let mut img: *mut GpImage = null_mut();
    if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) != 0 || img.is_null() {
        return None;
    }
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    let mut g: *mut GpGraphics = null_mut();
    let mut drawn = false;
    if iw > 0 && ih > 0 && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        // cover the rect, cropping the longer side, never stretching
        let (bw, bh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let scale = (bw / iw as f32).max(bh / ih as f32);
        let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
        GdipDrawImageRectI(g, img, r.left + ((bw - dw) / 2.0) as i32, r.top + ((bh - dh) / 2.0) as i32, dw as i32, dh as i32);
        GdipDeleteGraphics(g);
        drawn = true;
    }
    GdipDisposeImage(img);
    drawn.then_some(name)
}

unsafe fn paint_photo(dc: HDC, body: RECT, kind: DeskWidget) {
    if draw_photo(dc, body, kind).is_none() {
        let c = crate::widgets::cfg();
        let msg = if c.photo_dir.trim().is_empty() {
            t!("Укажите папку в настройках панели", "Set a folder in the bar settings", ja: "バーの設定でフォルダを指定", pt: "Defina uma pasta nas configurações da barra", zh: "在栏设置中指定文件夹", cs: "Nastavte složku v nastavení lišty", es: "Define una carpeta en los ajustes de la barra", de: "Ordner in den Leisten-Einstellungen festlegen", fr: "Définissez un dossier dans les réglages de la barre", tr: "Çubuk ayarlarında klasör belirleyin", tw: "在列設定中指定資料夾", ko: "바 설정에서 폴더를 지정하세요")
        } else {
            t!("В папке нет фото", "No photos in that folder", ja: "そのフォルダに写真がありません", pt: "Sem fotos nessa pasta", zh: "该文件夹中没有照片", cs: "V této složce nejsou fotky", es: "Sin fotos en esa carpeta", de: "Keine Fotos in diesem Ordner", fr: "Aucune photo dans ce dossier", tr: "Bu klasörde fotoğraf yok", tw: "該資料夾中沒有照片", ko: "해당 폴더에 사진이 없음")
        };
        line(dc, msg, RECT { bottom: body.top + s(40), ..body }, pal().dim, 13, 400, DT_LEFT);
    }
}

// ---------- drawn scene cards: vector shapes only, no image, no font glyph ----------

/// A filled ellipse in `r` (GDI+, so a square bar style cannot flatten it).
unsafe fn oval(dc: HDC, r: RECT, c: u32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        fill(dc, r, c, (r.right - r.left).min(r.bottom - r.top));
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(c), &mut br);
    GdipFillEllipse(g, br as *mut GpBrush, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

unsafe fn disc(dc: HDC, cx: i32, cy: i32, r: i32, c: u32) {
    if r > 0 {
        oval(dc, RECT { left: cx - r, top: cy - r, right: cx + r, bottom: cy + r }, c);
    }
}

/// An ellipse outline (or one arc of it: degrees clockwise from the right).
unsafe fn arc(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, from: f32, sweep: f32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if rx <= 0 || ry <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawArc(g, pen, (cx - rx) as f32, (cy - ry) as f32, (rx * 2) as f32, (ry * 2) as f32, from, sweep);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn ring(dc: HDC, cx: i32, cy: i32, rx: i32, ry: i32, c: u32, w: i32) {
    arc(dc, cx, cy, rx, ry, 0.0, 360.0, c, w);
}

/// A round-capped line segment.
unsafe fn seg(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, w: i32) {
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let mut pen: *mut GpPen = null_mut();
    if GdipCreatePen1(argb(c), (w as f32).max(1.0), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipDrawLine(g, pen, x1 as f32, y1 as f32, x2 as f32, y2 as f32);
        GdipDeletePen(pen);
    }
    GdipDeleteGraphics(g);
}

unsafe fn poly(dc: HDC, pts: &[(i32, i32)], c: u32) {
    let pts: Vec<POINT> = pts.iter().map(|&(x, y)| POINT { x, y }).collect();
    let b = CreateSolidBrush(c);
    let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
    Polygon(dc, pts.as_ptr(), pts.len() as i32);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(b);
}

/// A cloud: three puffs over a flat base, centred on (cx, cy), `w` wide.
unsafe fn cloud(dc: HDC, cx: i32, cy: i32, w: i32, c: u32) {
    disc(dc, cx - w / 4, cy, w / 4, c);
    disc(dc, cx, cy - w / 8, w / 3, c);
    disc(dc, cx + w / 4, cy, w / 4, c);
    fill(dc, RECT { left: cx - w / 2, right: cx + w / 2, top: cy, bottom: cy + w / 5 }, c, w / 5);
}

/// A stable scatter for stars, drops and bubbles: same scene every repaint,
/// only the phase the caller adds moves it.
fn scatter(i: u32, span: i32) -> i32 {
    if span <= 0 {
        return 0;
    }
    ((i.wrapping_mul(2654435761) >> 9) % span as u32) as i32
}

/// Sun by day, moon by night, riding the same arc across the card; the
/// position is the local hour, so the card is a clock you read by the sky.
unsafe fn paint_sun_moon(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32, surface: u32) {
    // The hills are ovals centred past the card's edges and the orb's
    // rays reach past the horizon ends: unclipped they painted over the
    // wallpaper below the card (run169, Aurora). Clip the whole scene
    // to the body, restore the caller's clip after.
    let saved = SaveDC(dc);
    let clip = CreateRoundRectRgn(body.left, body.top, body.right + 1, body.bottom + 1, s(32), s(32));
    if !clip.is_null() {
        SelectClipRgn(dc, clip);
        DeleteObject(clip);
    }
    paint_sun_moon_scene(dc, body, t, acc, surface);
    RestoreDC(dc, saved);
}

unsafe fn paint_sun_moon_scene(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32, surface: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let hour = t.wHour as f32 + t.wMinute as f32 / 60.0;
    let day = (6.0..18.0).contains(&hour);
    let frac = if day { (hour - 6.0) / 12.0 } else { ((hour + 24.0 - 18.0) % 24.0) / 12.0 };
    let dusk = (frac.min(1.0 - frac) * 4.0).clamp(0.0, 1.0); // 0 at the horizon, 1 high up
    let sky = if day {
        mix(mix(surface, rgb(255, 166, 88), 0.45), mix(surface, rgb(110, 180, 255), 0.45), dusk)
    } else {
        mix(mix(surface, rgb(88, 70, 140), 0.4), mix(surface, rgb(16, 24, 64), 0.55), dusk)
    };
    fill(dc, body, sky, s(16));
    if !day {
        for i in 0..26 {
            let (x, y) = (body.left + s(8) + scatter(i, bw - s(16)), body.top + s(6) + scatter(i + 40, bh * 2 / 3));
            disc(dc, x, y, if i % 5 == 0 { s(2).max(2) } else { 1 }, mix(sky, rgb(255, 255, 255), 0.75));
        }
    }
    let horizon = body.bottom - s(24);
    // the arc the orb rides, dotted
    for i in 0..=16 {
        let f = i as f32 / 16.0;
        let (x, y) = (body.left + s(18) + ((bw - s(36)) as f32 * f) as i32, horizon - ((bh - s(52)) as f32 * (f * std::f32::consts::PI).sin()) as i32);
        disc(dc, x, y, 1, mix(sky, p.text, 0.35));
    }
    let ox = body.left + s(18) + ((bw - s(36)) as f32 * frac) as i32;
    let oy = horizon - ((bh - s(52)) as f32 * (frac * std::f32::consts::PI).sin()) as i32;
    if day {
        let sun = mix(rgb(255, 176, 32), acc, 0.15);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0 + t.wMinute as f32 * 0.02;
            seg(dc, ox + (a.cos() * s(17) as f32) as i32, oy + (a.sin() * s(17) as f32) as i32, ox + (a.cos() * s(24) as f32) as i32, oy + (a.sin() * s(24) as f32) as i32, sun, s(3).max(2));
        }
        disc(dc, ox, oy, s(14), sun);
        disc(dc, ox - s(4), oy - s(4), s(5), mix(sun, rgb(255, 255, 255), 0.45));
    } else {
        let moon = mix(rgb(240, 238, 220), acc, 0.1);
        disc(dc, ox, oy, s(13), moon);
        disc(dc, ox + s(7), oy - s(4), s(11), sky); // the shadow that makes the crescent
        disc(dc, ox - s(5), oy + s(4), s(2).max(2), mix(moon, sky, 0.35));
    }
    // hills and the ground the arc lands on
    let hill = mix(sky, rgb(52, 140, 84), if day { 0.55 } else { 0.3 });
    oval(dc, RECT { left: body.left - bw / 4, right: body.left + bw / 2, top: horizon - s(6), bottom: body.bottom + s(30) }, hill);
    oval(dc, RECT { left: body.right - bw / 2, right: body.right + bw / 4, top: horizon - s(2), bottom: body.bottom + s(30) }, mix(hill, sky, 0.25));
    let ink = on_color(sky);
    line(dc, &format!("{:02}:{:02}", t.wHour, t.wMinute), RECT { left: body.right - s(96), right: body.right - s(10), top: body.bottom - s(34), bottom: body.bottom - s(6) }, ink, 22, 600, DT_RIGHT);
    line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { left: body.left + s(10), right: body.left + s(110), top: body.bottom - s(28), bottom: body.bottom - s(6) }, mix(ink, sky, 0.25), 12, 500, DT_LEFT);
}

/// A record that turns while music plays (33 rpm, stepped by the one-second
/// timer), its label in the card's accent, tonearm down on the groove.
unsafe fn paint_vinyl(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let m = crate::quick::MEDIA.lock().ok().and_then(|m| m.clone()).filter(|m| !m.title.is_empty());
    let r = (bw / 2 - s(10)).min((bh - s(82)) / 2).max(s(30)); // room under the record for title, artist and the bar
    let (cx, cy) = ((body.left + body.right) / 2, body.top + r + s(4));
    let vinyl = mix(rgb(16, 16, 20), p.text, 0.1);
    disc(dc, cx + s(3), cy + s(4), r, mix(p.bg, p.text, 0.12)); // the shadow under the record
    disc(dc, cx, cy, r, vinyl);
    for k in 0..4 {
        ring(dc, cx, cy, r - s(8) - k * s(9), r - s(8) - k * s(9), mix(vinyl, rgb(255, 255, 255), 0.14), 1);
    }
    // a light sheen across the grooves
    arc(dc, cx, cy, r - s(5), r - s(5), 200.0, 55.0, mix(vinyl, rgb(255, 255, 255), 0.35), s(3).max(2));
    let pos = m.as_ref().map_or(0, |m| if m.playing { m.pos + crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { m.pos });
    let angle = pos as f32 / 1000.0 * std::f32::consts::TAU * 0.55; // 33 rpm
    disc(dc, cx, cy, r / 3, acc);
    ring(dc, cx, cy, r / 3, r / 3, mix(acc, rgb(255, 255, 255), 0.35), 1);
    // the label's notch and dot are what the eye sees turning
    seg(dc, cx, cy, cx + (angle.cos() * (r / 3) as f32) as i32, cy + (angle.sin() * (r / 3) as f32) as i32, on_color(acc), s(3).max(2));
    disc(dc, cx + (angle.cos() * (r / 5) as f32) as i32, cy + (angle.sin() * (r / 5) as f32) as i32, s(4).max(3), on_color(acc));
    disc(dc, cx, cy, s(5).max(3), mix(p.bg, p.text, 0.3));
    // tonearm: pivot at the corner, needle on the outer groove while playing
    let (px, py) = (body.right - s(16), body.top + s(14));
    let drop: f32 = if m.as_ref().is_some_and(|m| m.playing) { 0.0 } else { -0.35 };
    let na = -0.7 + drop;
    let (nx, ny) = (cx + (na.cos() * (r - s(6)) as f32) as i32, cy + (na.sin() * (r - s(6)) as f32) as i32);
    seg(dc, px, py, nx, ny, mix(p.dim, p.text, 0.4), s(4).max(2));
    disc(dc, px, py, s(9), mix(p.bg, p.text, 0.25));
    disc(dc, px, py, s(4).max(3), acc);
    disc(dc, nx, ny, s(5).max(3), mix(p.dim, p.text, 0.4));
    let text_top = cy + r + s(10);
    match m {
        Some(m) => {
            line(dc, &m.title, RECT { top: text_top, bottom: text_top + s(26), ..body }, p.text, 16, 600, DT_CENTER);
            line(dc, &m.artist, RECT { top: text_top + s(26), bottom: text_top + s(46), ..body }, p.dim, 12, 400, DT_CENTER);
            if m.len > 0 {
                let part = (pos.clamp(0, m.len) as f32 / m.len as f32).clamp(0.0, 1.0);
                let bar = RECT { left: body.left + s(16), right: body.right - s(16), top: body.bottom - s(16), bottom: body.bottom - s(10) };
                fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
                fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * part) as i32, ..bar }, acc, s(3));
            }
        }
        None => {
            line(dc, t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음"), RECT { top: text_top, bottom: text_top + s(26), ..body }, p.dim, 14, 500, DT_CENTER);
            line(dc, t!("Музыка из любого приложения появится здесь", "Music from any app shows up here", ja: "どのアプリの音楽もここに表示されます", pt: "Música de qualquer app aparece aqui", zh: "任何应用的音乐都会显示在这里", cs: "Hudba z jakékoli aplikace se zobrazí zde", es: "La música de cualquier app aparece aquí", de: "Musik aus jeder App erscheint hier", fr: "La musique de toute app apparaît ici", tr: "Her uygulamanın müziği burada görünür", tw: "任何應用程式的音樂都會顯示在這裡", ko: "모든 앱의 음악이 여기에 표시됩니다"), RECT { top: text_top + s(26), bottom: text_top + s(48), ..body }, p.dim, 11, 400, DT_CENTER);
        }
    }
}

/// CPU and RAM as two satellites around a planet in the card's accent; the
/// busier the CPU, the faster its satellite goes round.
unsafe fn paint_orbit(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let (cpu, ram) = cpu_ram();
    for i in 0..22 {
        disc(dc, body.left + s(6) + scatter(i + 7, bw - s(12)), body.top + s(4) + scatter(i + 90, bh * 3 / 5), 1, mix(p.bg, p.text, 0.4));
    }
    let (cx, cy) = ((body.left + body.right) / 2, body.top + bh * 2 / 5);
    let (rx1, ry1, rx2, ry2) = (bw / 2 - s(14), s(52), bw / 2 - s(38), s(36));
    ring(dc, cx, cy, rx1, ry1, mix(p.bg, acc, 0.45), s(2).max(1));
    ring(dc, cx, cy, rx2, ry2, mix(p.bg, p.text, 0.3), 1);
    // the planet's own ring, behind it first and in front after
    arc(dc, cx, cy, s(52), s(15), 180.0, 180.0, mix(acc, p.text, 0.3), s(4).max(2));
    disc(dc, cx, cy, s(34), acc);
    disc(dc, cx - s(11), cy - s(12), s(13), mix(acc, rgb(255, 255, 255), 0.35));
    arc(dc, cx, cy, s(30), s(30), 25.0, 70.0, mix(acc, rgb(0, 0, 0), 0.18), s(5).max(2));
    arc(dc, cx, cy, s(52), s(15), 0.0, 180.0, mix(acc, p.text, 0.3), s(4).max(2));
    let secs = (crate::quick::wall_ms() % 3_600_000) as f32 / 1000.0; // an hour of phase, float-precise
    let sat = |angle: f32, rx: i32, ry: i32, c: u32| {
        let (x, y) = (cx + (angle.cos() * rx as f32) as i32, cy + (angle.sin() * ry as f32) as i32);
        fill(dc, RECT { left: x - s(13), right: x - s(5), top: y - s(3), bottom: y + s(3) }, mix(c, p.bg, 0.35), s(2)); // solar panel
        fill(dc, RECT { left: x + s(5), right: x + s(13), top: y - s(3), bottom: y + s(3) }, mix(c, p.bg, 0.35), s(2));
        disc(dc, x, y, s(6).max(4), c);
        disc(dc, x, y, s(2).max(2), on_color(c));
    };
    sat(secs * (0.25 + cpu as f32 / 90.0), rx1, ry1, acc);
    sat(-secs * (0.15 + ram as f32 / 220.0) + 2.4, rx2, ry2, mix(acc, p.text, 0.55));
    // the readings under the scene, as bars
    let rows = [("CPU", cpu, acc), ("RAM", ram, mix(acc, p.text, 0.45))];
    for (i, (name, pct, c)) in rows.iter().enumerate() {
        let top = body.bottom - s(58) + i as i32 * s(30);
        line(dc, &format!("{name} {pct}%"), RECT { left: body.left + s(4), right: body.left + s(92), top, bottom: top + s(24) }, p.text, 14, 600, DT_LEFT);
        let bar = RECT { left: body.left + s(96), right: body.right - s(4), top: top + s(8), bottom: top + s(15) };
        fill(dc, bar, mix(p.bg, p.text, 0.16), s(4));
        fill(dc, RECT { right: bar.left + (bar.right - bar.left) * (*pct as i32).clamp(0, 100) / 100, ..bar }, *c, s(4));
    }
}

/// The same photo folder as the Photo card, on instant-film paper: white
/// frame, fat bottom strip with the file's name as the caption, tape on top.
unsafe fn paint_polaroid(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let fw = bw.min(bh * 5 / 6);
    let fh = (fw * 6 / 5).min(bh);
    let (fx, fy) = ((body.left + body.right - fw) / 2, body.top + (bh - fh) / 2);
    let frame = RECT { left: fx, top: fy, right: fx + fw, bottom: fy + fh };
    fill(dc, RECT { left: fx + s(4), top: fy + s(5), right: fx + fw + s(4), bottom: fy + fh + s(5) }, mix(p.bg, p.text, 0.18), s(6));
    fill(dc, frame, rgb(250, 248, 242), s(6));
    let photo = RECT { left: fx + s(11), top: fy + s(11), right: fx + fw - s(11), bottom: fy + fh - s(48) };
    let caption = match draw_photo(dc, photo, DeskWidget::Polaroid) {
        Some(name) => name.rsplit_once('.').map_or(name.clone(), |(stem, _)| stem.to_string()),
        None => {
            // no picture yet: a little painted landscape holds the place
            fill(dc, photo, mix(rgb(140, 200, 245), p.bg, 0.15), s(4));
            disc(dc, photo.right - s(34), photo.top + s(30), s(15), rgb(255, 196, 64));
            cloud(dc, photo.left + s(48), photo.top + s(34), s(64), rgb(255, 255, 255));
            poly(dc, &[(photo.left, photo.bottom), (photo.left + (photo.right - photo.left) / 3, photo.top + (photo.bottom - photo.top) / 2), (photo.left + (photo.right - photo.left) * 2 / 3, photo.bottom)], mix(rgb(72, 150, 96), p.bg, 0.1));
            poly(dc, &[(photo.left + (photo.right - photo.left) / 3, photo.bottom), (photo.right - s(30), photo.top + (photo.bottom - photo.top) * 3 / 5), (photo.right, photo.bottom)], mix(rgb(52, 128, 84), p.bg, 0.1));
            let c = crate::widgets::cfg();
            if c.photo_dir.trim().is_empty() {
                t!("Укажите папку в настройках панели", "Set a folder in the bar settings", ja: "バーの設定でフォルダを指定", pt: "Defina uma pasta nas configurações da barra", zh: "在栏设置中指定文件夹", cs: "Nastavte složku v nastavení lišty", es: "Define una carpeta en los ajustes de la barra", de: "Ordner in den Leisten-Einstellungen festlegen", fr: "Définissez un dossier dans les réglages de la barre", tr: "Çubuk ayarlarında klasör belirleyin", tw: "在列設定中指定資料夾", ko: "바 설정에서 폴더를 지정하세요").to_string()
            } else {
                t!("В папке нет фото", "No photos in that folder", ja: "そのフォルダに写真がありません", pt: "Sem fotos nessa pasta", zh: "该文件夹中没有照片", cs: "V této složce nejsou fotky", es: "Sin fotos en esa carpeta", de: "Keine Fotos in diesem Ordner", fr: "Aucune photo dans ce dossier", tr: "Bu klasörde fotoğraf yok", tw: "該資料夾中沒有照片", ko: "해당 폴더에 사진이 없음").to_string()
            }
        }
    };
    // tape across the top, a pin in the accent through it
    fill(dc, RECT { left: fx + fw / 2 - s(34), right: fx + fw / 2 + s(34), top: fy - s(7), bottom: fy + s(9) }, mix(acc, rgb(255, 255, 255), 0.55), s(3));
    disc(dc, fx + fw / 2, fy + s(1), s(6).max(4), acc);
    disc(dc, fx + fw / 2 - s(2), fy - s(1), s(2).max(2), mix(acc, rgb(255, 255, 255), 0.5));
    let ink = rgb(66, 60, 54);
    line(dc, &caption, RECT { left: fx + s(12), right: fx + fw - s(12), top: fy + fh - s(46), bottom: fy + fh - s(20) }, ink, 14, 500, DT_CENTER);
    line(dc, &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear), RECT { left: fx + s(12), right: fx + fw - s(12), top: fy + fh - s(22), bottom: fy + fh - s(4) }, mix(ink, rgb(250, 248, 242), 0.4), 11, 400, DT_CENTER);
}

/// One leaf: an almond of points from its base along `angle`.
unsafe fn leaf(dc: HDC, x: i32, y: i32, len: i32, angle: f32, c: u32) {
    let (dx, dy) = (angle.cos(), angle.sin());
    let (px, py) = (-dy, dx);
    let mut pts = Vec::with_capacity(10);
    for i in 0..=5 {
        let f = i as f32 / 5.0;
        let w = (f * std::f32::consts::PI).sin() * len as f32 * 0.22;
        pts.push((x + (dx * len as f32 * f + px * w) as i32, y + (dy * len as f32 * f + py * w) as i32));
    }
    for i in (0..5).rev() {
        let f = i as f32 / 5.0;
        let w = (f * std::f32::consts::PI).sin() * len as f32 * 0.22;
        pts.push((x + (dx * len as f32 * f - px * w) as i32, y + (dy * len as f32 * f - py * w) as i32));
    }
    poly(dc, &pts, c);
    seg(dc, x, y, x + (dx * len as f32) as i32, y + (dy * len as f32) as i32, mix(c, rgb(255, 255, 255), 0.3), 1);
}

/// A potted plant that grows through the year: a sprout in January, tall and
/// flowering by summer, the same every day it is looked at.
unsafe fn paint_plant(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let bh = body.bottom - body.top;
    let age = winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
        - winrust_common::personal::days_from_civil(t.wYear as i32, 1, 1);
    let growth = (age as f32 / 180.0).clamp(0.06, 1.0);
    // sun and a cloud keep it company
    let (sx, sy) = (body.right - s(30), body.top + s(26));
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        seg(dc, sx + (a.cos() * s(15) as f32) as i32, sy + (a.sin() * s(15) as f32) as i32, sx + (a.cos() * s(21) as f32) as i32, sy + (a.sin() * s(21) as f32) as i32, rgb(255, 190, 64), s(3).max(2));
    }
    disc(dc, sx, sy, s(12), rgb(255, 196, 64));
    cloud(dc, body.left + s(42), body.top + s(28), s(58), mix(p.bg, p.text, 0.22));
    let cx = (body.left + body.right) / 2;
    let pot_top = body.bottom - s(64);
    let stem_h = (bh as f32 * (0.16 + growth * 0.42)) as i32;
    let green = mix(rgb(46, 160, 84), acc, 0.18);
    // the stem, leaning a little as it climbs
    let mut prev = (cx, pot_top);
    for i in 1..=5 {
        let f = i as f32 / 5.0;
        let at = (cx + ((f * 2.2).sin() * s(7) as f32 * growth) as i32, pot_top - (stem_h as f32 * f) as i32);
        seg(dc, prev.0, prev.1, at.0, at.1, mix(green, rgb(0, 0, 0), 0.15), s(4).max(2));
        prev = at;
    }
    let pairs = 1 + (growth * 5.0) as i32;
    for i in 0..pairs {
        let f = 0.25 + 0.7 * i as f32 / pairs.max(1) as f32;
        let (lx, ly) = (cx + ((f * 2.2).sin() * s(7) as f32 * growth) as i32, pot_top - (stem_h as f32 * f) as i32);
        let len = s(26) + (growth * s(30) as f32) as i32 - i * s(3);
        leaf(dc, lx, ly, len.max(s(16)), -0.5 - f * 0.5, green);
        leaf(dc, lx, ly - s(4), len.max(s(16)), std::f32::consts::PI + 0.5 + f * 0.5, mix(green, rgb(255, 255, 255), 0.12));
    }
    if growth > 0.7 {
        // in flower: petals in the accent around an amber heart
        for i in 0..6 {
            let a = i as f32 * std::f32::consts::TAU / 6.0;
            disc(dc, prev.0 + (a.cos() * s(11) as f32) as i32, prev.1 + (a.sin() * s(11) as f32) as i32, s(8), mix(acc, rgb(255, 255, 255), 0.2));
        }
        disc(dc, prev.0, prev.1, s(7), rgb(255, 190, 64));
    } else {
        disc(dc, prev.0, prev.1, s(6).max(4), mix(green, rgb(255, 255, 255), 0.25)); // the bud
    }
    // the pot
    let terra = mix(rgb(192, 102, 70), acc, 0.15);
    poly(dc, &[(cx - s(40), pot_top), (cx + s(40), pot_top), (cx + s(30), body.bottom - s(18)), (cx - s(30), body.bottom - s(18))], terra);
    fill(dc, RECT { left: cx - s(46), right: cx + s(46), top: pot_top - s(10), bottom: pot_top + s(4) }, mix(terra, rgb(255, 255, 255), 0.14), s(4));
    oval(dc, RECT { left: cx - s(40), right: cx + s(40), top: pot_top - s(13), bottom: pot_top - s(3) }, rgb(92, 66, 48));
    seg(dc, body.left + s(8), body.bottom - s(16), body.right - s(8), body.bottom - s(16), mix(p.bg, p.text, 0.25), s(2).max(1));
    // how far through its growing year it is
    let bar = RECT { left: body.left + s(10), right: body.right - s(64), top: body.bottom - s(11), bottom: body.bottom - s(5) };
    fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
    fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * growth) as i32, ..bar }, green, s(3));
    line(dc, &format!("{:.0}%", growth * 100.0), RECT { left: body.right - s(58), right: body.right - s(4), top: body.bottom - s(16), bottom: body.bottom }, p.dim, 12, 600, DT_RIGHT);
}

/// Fish, bubbles and weeds behind glass; the scene steps once a second, so
/// the fish swim and the bubbles rise without a busy timer.
unsafe fn paint_aquarium(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let sec = ((crate::quick::wall_ms() / 1000) % 86_400) as i32; // a day of phase; the epoch itself overflows the pace maths
    let water = mix(rgb(36, 128, 198), p.bg, 0.28);
    fill(dc, body, water, s(14));
    // light falling through the water
    for i in 0..3 {
        let x = body.left + bw * (i + 1) / 4;
        poly(dc, &[(x - s(16), body.top), (x + s(4), body.top), (x + s(26), body.bottom), (x + s(2), body.bottom)], mix(water, rgb(255, 255, 255), 0.1));
    }
    // sand, rocks and a little castle
    oval(dc, RECT { left: body.left - s(20), right: body.right + s(20), top: body.bottom - s(26), bottom: body.bottom + s(26) }, mix(rgb(232, 204, 150), p.bg, 0.2));
    let rock = mix(p.bg, p.text, 0.35);
    oval(dc, RECT { left: body.left + s(16), right: body.left + s(58), top: body.bottom - s(30), bottom: body.bottom - s(8) }, rock);
    let castle = mix(rgb(196, 150, 120), acc, 0.12);
    let (kx, ky) = (body.right - s(64), body.bottom - s(52));
    fill(dc, RECT { left: kx, right: kx + s(40), top: ky, bottom: body.bottom - s(10) }, castle, s(3));
    fill(dc, RECT { left: kx - s(8), right: kx + s(6), top: ky - s(14), bottom: body.bottom - s(10) }, castle, s(3));
    fill(dc, RECT { left: kx + s(34), right: kx + s(48), top: ky - s(14), bottom: body.bottom - s(10) }, castle, s(3));
    poly(dc, &[(kx - s(10), ky - s(14)), (kx - s(1), ky - s(28)), (kx + s(8), ky - s(14))], acc);
    poly(dc, &[(kx + s(32), ky - s(14)), (kx + s(41), ky - s(28)), (kx + s(50), ky - s(14))], acc);
    oval(dc, RECT { left: kx + s(13), right: kx + s(27), top: ky + s(16), bottom: body.bottom - s(8) }, mix(castle, rgb(0, 0, 0), 0.35));
    // weeds swaying on the same beat as the fish
    for i in 0..5 {
        let x = body.left + s(24) + i * bw / 6 + scatter(i as u32 + 3, s(18));
        let h = s(44) + scatter(i as u32 + 11, s(30));
        let sway = ((sec + i) % 4 - 2) * s(2);
        let green = mix(rgb(44, 168, 96), water, 0.25);
        seg(dc, x, body.bottom - s(12), x + sway, body.bottom - s(12) - h / 2, green, s(4).max(2));
        seg(dc, x + sway, body.bottom - s(12) - h / 2, x - sway, body.bottom - s(12) - h, green, s(3).max(2));
        leaf(dc, x + sway, body.bottom - s(12) - h / 2, s(18), -0.9, green);
    }
    // three fish, each on its own lane and pace, turning at the glass
    let lanes = [(0.3f32, 26i32, acc), (0.55, 18, rgb(255, 150, 64)), (0.72, 32, mix(acc, rgb(255, 255, 255), 0.45))];
    for (i, (lane, pace, c)) in lanes.iter().enumerate() {
        let span = (bw - s(70)).max(1);
        let run = (sec * pace + i as i32 * 97).rem_euclid(span * 2);
        let (x, dir) = if run < span { (body.left + s(35) + run, 1) } else { (body.right - s(35) - (run - span), -1) };
        let y = body.top + (bh as f32 * lane) as i32 + ((sec + i as i32 * 2) % 4 - 2) * s(2);
        let (fw, fh) = (s(34), s(18));
        poly(dc, &[(x - dir * fw / 2, y), (x - dir * (fw / 2 + s(13)), y - fh / 2), (x - dir * (fw / 2 + s(13)), y + fh / 2)], mix(*c, water, 0.25));
        oval(dc, RECT { left: x - fw / 2, right: x + fw / 2, top: y - fh / 2, bottom: y + fh / 2 }, *c);
        seg(dc, x - dir * s(2), y - fh / 2 + s(2), x - dir * s(2), y + fh / 2 - s(2), mix(*c, rgb(255, 255, 255), 0.45), s(3).max(2));
        disc(dc, x + dir * s(10), y - s(3), s(3).max(2), rgb(20, 24, 32));
        disc(dc, x + dir * s(11), y - s(4), 1, rgb(255, 255, 255));
    }
    // bubbles on their way up
    for i in 0..12 {
        let x = body.left + s(14) + scatter(i + 31, bw - s(28));
        let rise = (sec * (10 + scatter(i, 8)) + scatter(i + 51, bh)).rem_euclid(bh.max(1));
        let y = body.bottom - s(14) - rise;
        ring(dc, x, y, s(3) + scatter(i + 71, s(4)), s(3) + scatter(i + 71, s(4)), mix(water, rgb(255, 255, 255), 0.65), 1);
    }
    // the surface, and the glass over it all
    let mut prev = (body.left + s(4), body.top + s(7));
    for i in 1..=12 {
        let x = body.left + s(4) + (bw - s(8)) * i / 12;
        let y = body.top + s(7) + if (i + sec) % 2 == 0 { s(2) } else { -s(2) };
        seg(dc, prev.0, prev.1, x, y, mix(water, rgb(255, 255, 255), 0.55), s(2).max(1));
        prev = (x, y);
    }
    seg(dc, body.left + s(18), body.bottom - s(16), body.left + s(64), body.top + s(12), mix(water, rgb(255, 255, 255), 0.3), s(5).max(2));
}

/// The countdown as a launch: the rocket sits on its pad while the day is
/// far off, lifts as it nears, and is away on the day itself.
unsafe fn paint_rocket(dc: HDC, body: RECT, t: &SYSTEMTIME, acc: u32) {
    let p = pal();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    let cfg = crate::personal_ui::cfg();
    let label = if cfg.countdown_label.trim().is_empty() {
        t!("Событие", "Event", ja: "イベント", pt: "Evento", zh: "事件", cs: "Událost", es: "Evento", de: "Ereignis", fr: "Événement", tr: "Etkinlik", tw: "事件", ko: "이벤트").to_string()
    } else {
        cfg.countdown_label.clone()
    };
    let days = winrust_common::personal::parse_countdown_date(&cfg.countdown_date).map(|(y, m, d)| {
        winrust_common::personal::days_from_civil(y, m, d) - winrust_common::personal::days_from_civil(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
    });
    for i in 0..24 {
        disc(dc, body.left + s(6) + scatter(i + 13, bw - s(12)), body.top + s(4) + scatter(i + 61, bh * 3 / 4), 1, mix(p.bg, p.text, 0.45));
    }
    // the planet it is leaving, along the bottom
    oval(dc, RECT { left: body.left - bw / 3, right: body.right + bw / 3, top: body.bottom - s(34), bottom: body.bottom + s(90) }, mix(rgb(64, 140, 220), p.bg, 0.25));
    oval(dc, RECT { left: body.left + s(10), right: body.left + s(70), top: body.bottom - s(26), bottom: body.bottom - s(6) }, mix(rgb(64, 180, 110), p.bg, 0.2));
    let lift = match days {
        None => 0,
        Some(d) if d > 30 => 0,
        Some(d) if d > 7 => s(10),
        Some(d) if d > 0 => s(24),
        Some(0) => s(44),
        Some(_) => s(58),
    };
    let cx = body.left + bw / 3;
    let base = body.bottom - s(30) - lift;
    let top = base - s(118);
    if lift > 0 {
        // flame and smoke, flickering by the minute the card wakes on
        let flick = if t.wMinute & 1 == 0 { s(30) } else { s(22) };
        poly(dc, &[(cx - s(11), base), (cx + s(11), base), (cx, base + flick + s(16))], rgb(255, 122, 40));
        poly(dc, &[(cx - s(6), base), (cx + s(6), base), (cx, base + flick)], rgb(255, 205, 80));
        for i in 0..5 {
            disc(dc, cx - s(26) + i * s(13), body.bottom - s(26) + scatter(i as u32 + 5, s(8)), s(9) + scatter(i as u32 + 9, s(7)), mix(p.bg, p.text, 0.3));
        }
    }
    // fins, body, nose, window
    poly(dc, &[(cx - s(14), base - s(34)), (cx - s(30), base), (cx - s(12), base)], acc);
    poly(dc, &[(cx + s(14), base - s(34)), (cx + s(30), base), (cx + s(12), base)], acc);
    oval(dc, RECT { left: cx - s(19), right: cx + s(19), top, bottom: base }, mix(rgb(245, 246, 250), p.bg, 0.12));
    poly(dc, &[(cx - s(15), top + s(30)), (cx, top - s(2)), (cx + s(15), top + s(30))], acc);
    disc(dc, cx, top + s(52), s(10), mix(rgb(90, 180, 245), p.bg, 0.1));
    ring(dc, cx, top + s(52), s(10), s(10), mix(p.bg, p.text, 0.4), s(3).max(2));
    disc(dc, cx - s(3), top + s(49), s(3).max(2), rgb(255, 255, 255));
    fill(dc, RECT { left: cx - s(19), right: cx + s(19), top: base - s(16), bottom: base - s(9) }, acc, s(3));
    if lift == 0 {
        // the pad and its tower while it waits
        seg(dc, cx - s(34), body.bottom - s(28), cx + s(34), body.bottom - s(28), mix(p.bg, p.text, 0.4), s(4).max(2));
        seg(dc, cx + s(30), body.bottom - s(28), cx + s(30), top + s(36), mix(p.bg, p.text, 0.35), s(3).max(2));
        seg(dc, cx + s(30), top + s(52), cx + s(18), top + s(52), mix(p.bg, p.text, 0.35), s(3).max(2));
        disc(dc, cx + s(30), top + s(32), s(3).max(2), rgb(255, 90, 80));
    }
    // the count itself, beside the rocket
    let tx = body.left + bw * 3 / 5;
    let tw = body.right - tx;
    match days {
        Some(d) => {
            let big = if d > 0 {
                tf!("{} дн.", "{} days", ja: "{} 日", pt: "{} dias", zh: "{} 天", cs: "{} dní", es: "{} días", de: "{} Tage", fr: "{} jours", tr: "{} gün", tw: "{} 天", ko: "{}일", d)
            } else if d == 0 {
                t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Aujourd'hui", tr: "Bugün", tw: "今天", ko: "오늘").to_string()
            } else {
                tf!("{} дн. назад", "{} days ago", ja: "{} 日前", pt: "há {} dias", zh: "{} 天前", cs: "před {} dny", es: "hace {} días", de: "vor {} Tagen", fr: "il y a {} jours", tr: "{} gün önce", tw: "{} 天前", ko: "{}일 전", -d)
            };
            line(dc, &big, RECT { left: tx, right: body.right, top: body.top + s(24), bottom: body.top + s(62) }, p.text, 26, 600, DT_LEFT);
            line(dc, &label, RECT { left: tx, right: body.right, top: body.top + s(64), bottom: body.top + s(88) }, p.dim, 13, 500, DT_LEFT);
            line(dc, &cfg.countdown_date, RECT { left: tx, right: body.right, top: body.top + s(88), bottom: body.top + s(110) }, p.dim, 12, 400, DT_LEFT);
            // fuel: how much of the last ninety days is already burned
            let fuel = (1.0 - d.max(0) as f32 / 90.0).clamp(0.0, 1.0);
            let bar = RECT { left: tx, right: tx + tw, top: body.top + s(122), bottom: body.top + s(130) };
            fill(dc, bar, mix(p.bg, p.text, 0.16), s(4));
            fill(dc, RECT { right: bar.left + ((bar.right - bar.left) as f32 * fuel) as i32, ..bar }, acc, s(4));
        }
        None => {
            line(dc, &label, RECT { left: tx, right: body.right, top: body.top + s(24), bottom: body.top + s(52) }, p.text, 16, 600, DT_LEFT);
            line(dc, t!("Укажите дату в настройках", "Set a date in Settings", ja: "設定で日付を指定", pt: "Defina uma data nas Configurações", zh: "在设置中选择日期", cs: "Nastavte datum v Nastavení", es: "Elige una fecha en Configuración", de: "Datum in den Einstellungen wählen", fr: "Choisissez une date dans les Paramètres", tr: "Ayarlarda tarih seçin", tw: "在設定中選擇日期", ko: "설정에서 날짜 선택"), RECT { left: tx, right: body.right, top: body.top + s(54), bottom: body.top + s(96) }, p.dim, 12, 400, DT_LEFT);
        }
    }
}

/// The weather as a living scene: sun, cloud, falling rain or snow, storm
/// lightning, fog banks — from the same reading the Weather card shows.
unsafe fn paint_living_weather(dc: HDC, body: RECT, acc: u32) {
    let p = pal();
    let bw = body.right - body.left;
    let phase = ((crate::quick::wall_ms() / 2000) % 3600) as i32;
    let scene = RECT { right: body.left + bw * 3 / 5, ..body };
    let (sw, sh) = (scene.right - scene.left, scene.bottom - scene.top);
    let (cx, cy) = ((scene.left + scene.right) / 2, scene.top + sh / 3);
    let sun = |dc: HDC, x: i32, y: i32, r: i32| {
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0 + phase as f32 * 0.15;
            seg(dc, x + (a.cos() * (r + s(5)) as f32) as i32, y + (a.sin() * (r + s(5)) as f32) as i32, x + (a.cos() * (r + s(13)) as f32) as i32, y + (a.sin() * (r + s(13)) as f32) as i32, rgb(255, 190, 64), s(4).max(2));
        }
        disc(dc, x, y, r, rgb(255, 196, 64));
        disc(dc, x - r / 3, y - r / 3, r / 3, mix(rgb(255, 196, 64), rgb(255, 255, 255), 0.5));
    };
    let rain = |dc: HDC, n: u32, c: u32| {
        for i in 0..n {
            let x = scene.left + s(12) + scatter(i + 17, sw - s(24));
            let y = cy + s(30) + (scatter(i + 41, sh / 3) + phase * s(16)).rem_euclid((sh / 3).max(1));
            seg(dc, x, y, x - s(4), y + s(13), c, s(3).max(2));
        }
    };
    match crate::weather::current() {
        Some((w, stale)) => {
            let grey = mix(p.bg, p.text, 0.45);
            match w.code {
                0 => sun(dc, cx, cy + s(8), s(30)),
                1 | 2 => {
                    sun(dc, cx - s(26), cy - s(12), s(22));
                    cloud(dc, cx + s(16), cy + s(18), s(96), mix(grey, rgb(255, 255, 255), 0.35));
                }
                45 | 48 => {
                    cloud(dc, cx, cy - s(6), s(96), grey);
                    for i in 0..4 {
                        let y = cy + s(34) + i * s(16);
                        let drift = if (i + phase) % 2 == 0 { s(8) } else { -s(8) };
                        seg(dc, scene.left + s(14) + drift, y, scene.right - s(14) + drift, y, mix(grey, p.bg, 0.3), s(5).max(2));
                    }
                }
                51..=57 => {
                    cloud(dc, cx, cy, s(104), grey);
                    rain(dc, 10, mix(rgb(90, 170, 245), p.bg, 0.2));
                }
                61..=67 | 80..=82 => {
                    cloud(dc, cx, cy, s(112), mix(grey, rgb(0, 0, 0), 0.12));
                    rain(dc, 18, rgb(80, 165, 250));
                }
                71..=77 | 85 | 86 => {
                    cloud(dc, cx, cy, s(104), mix(grey, rgb(255, 255, 255), 0.3));
                    for i in 0..14 {
                        let x = scene.left + s(12) + scatter(i + 23, sw - s(24));
                        let y = cy + s(30) + (scatter(i + 43, sh / 3) + phase * s(9)).rem_euclid((sh / 3).max(1));
                        disc(dc, x, y, s(3).max(2), mix(rgb(255, 255, 255), p.bg, 0.15));
                        seg(dc, x - s(5), y, x + s(5), y, mix(rgb(200, 225, 250), p.bg, 0.2), 1);
                        seg(dc, x, y - s(5), x, y + s(5), mix(rgb(200, 225, 250), p.bg, 0.2), 1);
                    }
                }
                95 | 96 | 99 => {
                    cloud(dc, cx, cy, s(116), mix(grey, rgb(0, 0, 0), 0.3));
                    rain(dc, 12, rgb(80, 165, 250));
                    poly(dc, &[(cx + s(4), cy + s(26)), (cx - s(14), cy + s(62)), (cx - s(1), cy + s(62)), (cx - s(10), cy + s(96)), (cx + s(20), cy + s(54)), (cx + s(6), cy + s(54))], rgb(255, 205, 60));
                }
                _ => cloud(dc, cx, cy + s(6), s(104), grey),
            }
            // a ground line the weather lands on, in the accent
            seg(dc, scene.left + s(8), scene.bottom - s(8), scene.right - s(8), scene.bottom - s(8), mix(acc, p.bg, 0.35), s(3).max(2));
            let tx = scene.right + s(8);
            line(dc, &format!("{:.0}°", w.temp), RECT { left: tx, right: body.right, top: body.top + s(14), bottom: body.top + s(66) }, p.text, 42, 600, DT_LEFT);
            let label = crate::widgetcfg::weather_label(w.code);
            let sub = if stale { format!("{label} · {}", t!("данные устарели", "stale", ja: "古いデータ", pt: "desatualizado", zh: "数据已过期", cs: "zastaralé", es: "desactualizado", de: "veraltet", fr: "périmé", tr: "güncel değil", tw: "資料已過期", ko: "오래된 데이터")) } else { format!("{label} · {}", w.place) };
            line(dc, &sub, RECT { left: tx, right: body.right, top: body.top + s(70), bottom: body.top + s(104) }, p.dim, 13, 400, DT_LEFT);
        }
        None => {
            cloud(dc, cx, cy + s(6), s(104), mix(p.bg, p.text, 0.35));
            let c = crate::widgets::cfg();
            let msg = if weather_key(&c).is_none() {
                t!("Укажите город в настройках", "Set a city in Settings", ja: "設定で都市を指定", pt: "Defina uma cidade nas Configurações", zh: "在设置中选择城市", cs: "Nastavte město v Nastavení", es: "Elige una ciudad en Configuración", de: "Stadt in den Einstellungen wählen", fr: "Choisissez une ville dans les Paramètres", tr: "Ayarlarda şehir seçin", tw: "在設定中選擇城市", ko: "설정에서 도시 선택")
            } else {
                t!("Загрузка…", "Loading…", ja: "読み込み中…", pt: "Carregando…", zh: "加载中…", cs: "Načítání…", es: "Cargando…", de: "Laden…", fr: "Chargement…", tr: "Yükleniyor…", tw: "載入中…", ko: "불러오는 중…")
            };
            line(dc, msg, RECT { left: scene.right + s(8), right: body.right, top: body.top + s(30), bottom: body.top + s(80) }, p.dim, 13, 400, DT_LEFT);
        }
    }
}

// ---------- the pet ----------
//
// One cat or dog on a desktop card: who it is comes from the pet-* keys in
// personal.txt (Settings writes them), how it feels from its own state
// file beside the other widget files. The animation timer runs at 20 fps
// only while the pet moves on screen, 4 fps idle or asleep, and a second
// while hidden or fullscreen; switched off there is no window and no timer.
// Focus mode polls the foreground program once a second, only while a
// focus session is actually running.

thread_local! {
    static PET_CFG: RefCell<Option<(Option<(std::time::SystemTime, u64)>, PetConfig, winrust_common::pet::FocusConfig)>> = const { RefCell::new(None) };
    static PET_STATE: RefCell<Option<PetState>> = const { RefCell::new(None) };
    static PET_REACT: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) }; // eat, petted, play until (wall ms)
    static PET_SAVED_MS: Cell<u64> = const { Cell::new(0) };
    static PET_PAINT_MS: Cell<u32> = const { Cell::new(0) }; // last pet paint cost, feeds the duty stretch
    static PET_WATCH: RefCell<winrust_common::pet::FocusWatch> = RefCell::new(winrust_common::pet::FocusWatch::default());
    static PET_BUBBLE: RefCell<Option<(String, u64)>> = const { RefCell::new(None) }; // text, until wall ms
    static PET_LAST_FG_MS: Cell<u64> = const { Cell::new(0) };
    static PET_ALERT_UNTIL: Cell<u64> = const { Cell::new(0) };
    static PET_LAST_DISTRACTION: RefCell<String> = const { RefCell::new(String::new()) }; // exe to allow from the menu
    static PET_VOICE: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) }; // WAVs being played, kept alive
    /// The timer tick's one read of config + state, handed to the paint it
    /// invalidates so the frame does not re-read (and re-stat) them. Taken
    /// once by that paint; a care action or a config write clears it, and
    /// a paint with no fresh snapshot reads for itself.
    static PET_SNAP: RefCell<Option<(u64, PetConfig, PetState)>> = const { RefCell::new(None) };
}

/// The reaction windows as the painter and the timer both see them.
fn pet_reactions(now: u64) -> winrust_common::pet::Reactions {
    let (eat_until, petted_until, play_until) = PET_REACT.with(|v| v.get());
    let scolding = PET_WATCH.with_borrow(|w| w.scolding());
    winrust_common::pet::Reactions {
        eat_until_ms: eat_until,
        petted_until_ms: petted_until,
        play_until_ms: play_until,
        angry_until_ms: if scolding { now + 1 } else { 0 },
    }
}

/// Is the pet actually moving this frame? A repertoire act or a reaction
/// is motion; idle breathing/blinking and sleep are not, and neither is
/// a still pet under a still pointer. Hovering counts: the pupils follow
/// the pointer, and that should not lag at the idle rate.
fn pet_moving(act: winrust_common::pet::Act, hover: bool) -> bool {
    use winrust_common::pet::Act;
    hover || !matches!(act, Act::Idle | Act::Sleep)
}

/// The honest timer: 50 ms while the pet moves on screen, 250 ms idle or
/// asleep (breath and blink still read, at a fifth of the paints), 1 s
/// while hidden or behind a fullscreen window.
fn pet_interval(hidden: bool, moving: bool) -> u32 {
    if hidden {
        1000
    } else if moving {
        50
    } else {
        250
    }
}

/// What a pet timer tick repaints: the scene, name and need bars, with
/// headroom above the body (ears, hearts and the thought bubble rise
/// into the title strip) and a few pixels into the buttons (the last
/// need bar ends a hair below their top edge). The rest of the title
/// and buttons only changes with the theme, language or a click, which
/// invalidate the whole card anyway.
fn pet_dirty_rect(body: RECT, top: i32, bottom: i32) -> RECT {
    RECT { top, bottom, ..body }
}

/// The config + state for this paint: the timer's snapshot when it is
/// fresh, a direct read otherwise (first paint, click, menu, apply).
fn pet_snapshot() -> (PetConfig, PetState) {
    let now = crate::quick::wall_ms();
    let snap = PET_SNAP.with_borrow_mut(|s| s.take());
    match snap {
        Some((at, cfg, st)) if now.saturating_sub(at) < 1000 => (cfg, st),
        _ => (pet_cfg(), pet_state()),
    }
}

/// The pet-* keys, re-read only when personal.txt itself changed (the
/// once-a-second card sync asks every second; the file rarely moves).
fn pet_cfgs() -> (PetConfig, winrust_common::pet::FocusConfig) {
    let path = winrust_common::style::data_file("personal.txt");
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok().map(|t| (t, m.len())));
    PET_CFG.with_borrow_mut(|slot| {
        if let Some((was, cfg, focus)) = slot.as_ref() {
            if *was == stamp {
                return (cfg.clone(), focus.clone());
            }
        }
        let text = path.as_ref().map(|p| std::fs::read_to_string(p).unwrap_or_default()).unwrap_or_default();
        let cfg = PetConfig::from_personal_text(&text);
        let focus = winrust_common::pet::FocusConfig::from_personal_text(&text);
        *slot = Some((stamp, cfg.clone(), focus.clone()));
        (cfg, focus)
    })
}

fn pet_cfg() -> PetConfig {
    pet_cfgs().0
}

fn pet_focus_cfg() -> winrust_common::pet::FocusConfig {
    pet_cfgs().1
}

/// Replaces the given keys in personal.txt in place, leaving every other
/// line (other features, comments, hand edits) exactly as it was.
fn pet_write_personal(pairs: &[(&str, String)]) -> bool {
    use std::io::Write;
    let Some(path) = winrust_common::style::data_file("personal.txt") else { return false };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut done: Vec<&str> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let key = line.split_once('=').map(|(k, _)| k.trim().to_ascii_lowercase());
        match key.as_deref().and_then(|k| pairs.iter().find(|(pk, _)| *pk == k)) {
            Some((pk, value)) => {
                if !done.contains(pk) {
                    out.push(format!("{pk}={value}"));
                    done.push(pk);
                }
            }
            None => out.push(line.to_string()),
        }
    }
    for (pk, value) in pairs {
        if !done.contains(pk) {
            out.push(format!("{pk}={value}"));
        }
    }
    let body = out.join("\n") + "\n";
    let ok = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&path).and_then(|mut f| {
        f.write_all(body.as_bytes())?;
        f.sync_all()
    }).is_ok();
    if ok {
        PET_CFG.with_borrow_mut(|slot| *slot = None);
        PET_SNAP.with_borrow_mut(|slot| *slot = None);
        winrust_common::style::broadcast();
    }
    ok
}

fn pet_set_enabled(on: bool) {
    let mut cfg = pet_cfg();
    cfg.enabled = on;
    pet_write_personal(&cfg.to_pairs());
}

fn pet_state_file() -> PathBuf {
    appdata_file("topbar-pet.txt")
}

fn pet_now_unix() -> u64 {
    crate::quick::wall_ms() / 1000
}

/// The felt state, loaded once and decayed to now on every ask (decay is
/// arithmetic on the elapsed time, so asking often costs nothing).
fn pet_state() -> PetState {
    PET_STATE.with_borrow_mut(|slot| {
        let st = slot.get_or_insert_with(|| {
            let text = std::fs::read_to_string(pet_state_file()).unwrap_or_default();
            PetState::from_text(&text)
        });
        st.decay(pet_now_unix());
        *st
    })
}

fn pet_save() {
    pet_save_state(&pet_state());
}

fn pet_save_state(st: &PetState) {
    let path = pet_state_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("txt.tmp");
    if std::fs::write(&tmp, st.to_text()).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        PET_SAVED_MS.with(|v| v.set(crate::quick::wall_ms()));
    }
}

/// One care action: decay to now, apply, save at once (a crash or a
/// restart right after feeding must not un-feed the pet).
fn pet_care(f: impl FnOnce(&mut PetState)) {
    PET_SNAP.with_borrow_mut(|slot| *slot = None); // the next paint must see the care, not the tick before it
    PET_STATE.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Some(pet_state());
        }
        if let Some(st) = slot.as_mut() {
            st.decay(pet_now_unix());
            f(st);
        }
    });
    pet_save();
}

fn pet_react(eat: bool, petted: bool, play: bool) {
    let now = crate::quick::wall_ms();
    PET_REACT.with(|v| {
        let (e, p, pl) = v.get();
        v.set((
            if eat { now + 2_600 } else { e },
            if petted { now + 1_600 } else { p },
            if play { now + 3_200 } else { pl },
        ));
    });
    // a reaction is motion: wake the timer to the moving rate now, not
    // at the next idle tick up to 250 ms later (that tick re-judges)
    if let Some(hwnd) = card_hwnd(DeskWidget::Pet) {
        unsafe { pet_set_interval(hwnd, 50) };
    }
}

fn pet_bubble(text: String, ms: u64) {
    PET_BUBBLE.with_borrow_mut(|b| *b = Some((text, crate::quick::wall_ms() + ms)));
}

/// The synthesised voice, played from memory at its own quiet level. The
/// bytes stay in PET_VOICE until the next sound, long after this one ends
/// (the scold cooldown alone is ninety seconds).
unsafe fn pet_voice(wav: Vec<u8>) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    PET_VOICE.with_borrow_mut(|slot| {
        slot.push(wav);
        if slot.len() > 4 {
            slot.remove(0); // long finished: sounds are a cooldown apart
        }
        let bytes = slot.last().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
        let _ = PlaySoundW(windows::core::PCWSTR(bytes as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    });
}

/// The card body the paint uses, recomputed for hit testing: the same pad
/// and title strip, so a button is exactly where it is drawn.
unsafe fn pet_body(hwnd: HWND) -> RECT {
    let st = *crate::widgets::cfg().desk(DeskWidget::Pet);
    pet_body_of(hwnd, &st)
}

/// `pet_body` from a state the caller already read (the timer's tick).
unsafe fn pet_body_of(hwnd: HWND, st: &DeskState) -> RECT {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    PAINT_PCT.with(|v| v.set(card_pct(st)));
    let pad = if matches!(st.shape, 1 | 3) { s(26) } else { s(14) };
    RECT {
        left: cr.left + pad,
        right: cr.right - pad,
        top: cr.top + s(42),
        bottom: cr.bottom - if matches!(st.shape, 1 | 3) { s(24) } else { s(10) },
    }
}

/// The four care buttons along the card's foot, in paint order.
fn pet_buttons(body: RECT) -> [RECT; 4] {
    let top = body.bottom - s(38);
    let w = (body.right - body.left - s(18)) / 4;
    std::array::from_fn(|i| RECT {
        left: body.left + i as i32 * (w + s(6)),
        right: body.left + i as i32 * (w + s(6)) + w,
        top,
        bottom: body.bottom - s(2),
    })
}

/// Which care button a client point is on, if any: exactly the rects
/// paint draws, so a still press feeds and only a moved press drags.
fn pet_button_at(body: RECT, x: i32, y: i32) -> Option<usize> {
    pet_buttons(body).iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

unsafe fn pet_click(hwnd: HWND, x: i32, y: i32) {
    let at = pet_button_at(pet_body(hwnd), x, y);
    match at {
        Some(0) => pet_food_menu(hwnd, true),
        Some(1) => pet_food_menu(hwnd, false),
        Some(2) => {
            pet_care(|st| st.play());
            pet_react(false, false, true);
        }
        Some(3) => {
            let species = pet_cfg().species;
            pet_care(|st| st.bath(species));
            pet_react(false, true, false);
        }
        _ => {
            // a click on the pet itself is a stroke
            pet_care(|st| st.pet());
            pet_react(false, true, false);
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

/// The feed or drink menu at the pointer, the species' own list.
unsafe fn pet_food_menu(hwnd: HWND, food: bool) {
    let cfg = pet_cfg();
    let m = CreatePopupMenu();
    if m.is_null() {
        return;
    }
    if food {
        for (i, f) in winrust_common::pet::food_menu(cfg.species).iter().enumerate() {
            AppendMenuW(m, MF_STRING, 100 + i, wide(food_label(*f)).as_ptr());
        }
    } else {
        for (i, d) in winrust_common::pet::drink_menu(cfg.species).iter().enumerate() {
            AppendMenuW(m, MF_STRING, 110 + i, wide(drink_label(*d)).as_ptr());
        }
    }
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, hwnd, null_mut());
    DestroyMenu(m);
    if id != 0 {
        pet_menu_action(id as usize);
    }
}

/// Menu ids 100..: feed, drink, play, bath, comb, sleep/wake, allow the
/// scolded program. True when the id was the pet's.
fn pet_menu_action(id: usize) -> bool {
    let cfg = pet_cfg();
    match id {
        100..=109 => {
            let Some(food) = winrust_common::pet::food_menu(cfg.species).get(id - 100) else { return true };
            let food = *food;
            pet_care(|st| st.feed(food));
            pet_react(true, false, false);
        }
        110..=119 => {
            let Some(drink) = winrust_common::pet::drink_menu(cfg.species).get(id - 110) else { return true };
            let drink = *drink;
            pet_care(|st| st.drink(drink));
            pet_react(true, false, false);
        }
        120 => {
            pet_care(|st| st.play());
            pet_react(false, false, true);
        }
        121 => {
            pet_care(|st| st.bath(cfg.species));
            pet_react(false, true, false);
        }
        122 => pet_care(|st| st.toggle_sleep()),
        123 => {
            pet_care(|st| st.comb());
            pet_react(false, true, false);
        }
        124 => {
            // allow the program the pet last scolded for, by name, in the
            // same personal.txt list Settings shows
            let exe = PET_LAST_DISTRACTION.with_borrow(|v| v.clone());
            if !exe.is_empty() {
                let mut focus = pet_focus_cfg();
                focus.allow = focus.allow_more(&exe);
                pet_write_personal(&focus.to_pairs());
                pet_bubble(calm_label().to_string(), 4_000);
            }
        }
        _ => return false,
    }
    true
}

/// Arms the pet timer at `ms`, only when that changes: re-arming every
/// tick would restart the countdown it is supposed to measure.
unsafe fn pet_set_interval(hwnd: HWND, ms: u32) {
    let changed = CARDS.with_borrow_mut(|v| {
        v.iter_mut().find(|k| k.kind == DeskWidget::Pet).is_some_and(|k| std::mem::replace(&mut k.pet_ms, ms) != ms)
    });
    if changed {
        SetTimer(hwnd, 1, ms, None);
    }
}

/// The pet's timer, at the honest rate for what the pet is doing (see
/// `pet_interval`): focus watching only inside a session, the state
/// saved once a minute (actions save at once on their own), and only
/// the scene rect invalidated. Config and state are read once per tick
/// and handed to the paint as its snapshot, never re-read per shape.
unsafe fn pet_timer(hwnd: HWND) {
    let now = crate::quick::wall_ms();
    let hidden = IsWindowVisible(hwnd) == 0 || crate::fullscreen::quns_fullscreen();
    // the placed state apply() cached: this tick reads no config file for
    // the card's shape, and the paint it invalidates reads it once itself
    let Some(desk_st) = CARDS.with_borrow(|v| v.iter().find(|k| k.kind == DeskWidget::Pet).map(|k| k.desk)) else { return };
    // a scolding brings the card in front for a few seconds; afterwards
    // it goes back behind the icons exactly as its saved state says
    let alert = PET_ALERT_UNTIL.with(|v| v.get());
    if alert != 0 && now >= alert {
        PET_ALERT_UNTIL.with(|v| v.set(0));
        apply(DeskWidget::Pet, &desk_st);
    }
    if hidden {
        pet_set_interval(hwnd, pet_interval(true, false));
        // no scolding over a fullscreen game or a hidden card; the watch
        // keeps its memory and resumes when the pet can be seen again,
        // and no config or state is read for a pet nobody can see
        return;
    }
    let (cfg, focus) = pet_cfgs();
    pet_focus_poll(hwnd, now, &focus, cfg.species);
    let st = pet_state(); // decayed to now, so the bars move honestly
    if now.saturating_sub(PET_SAVED_MS.with(|v| v.get())) >= 60_000 {
        pet_save_state(&st);
    }
    let (act, _) = winrust_common::pet::front_act(now, cfg.species, st.asleep, st.needs.energy < 35.0, pet_reactions(now));
    let hover = cfg.eyes_follow && !st.asleep && {
        let mut pt: POINT = zeroed();
        let mut wr: RECT = zeroed();
        GetCursorPos(&mut pt);
        GetWindowRect(hwnd, &mut wr);
        pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom
    };
    // duty stretch: a paint costing over an eighth of the interval
    // doubles it (to x4); 18 ms at 50 ms was 36% of a core undegraded
    let base = pet_interval(false, pet_moving(act, hover));
    let cost = PET_PAINT_MS.with(|v| v.get());
    let mut interval = base;
    while cost * 8 > interval && interval < base * 4 {
        interval *= 2;
    }
    pet_set_interval(hwnd, interval);
    PET_SNAP.with_borrow_mut(|s| *s = Some((now, cfg, st)));
    let body = pet_body_of(hwnd, &desk_st); // also sets the paint scale s() reads
    let dirty = pet_dirty_rect(body, (body.top - s(52)).max(0), pet_buttons(body)[0].top + s(4));
    CARDS.with_borrow_mut(|v| {
        if let Some(k) = v.iter_mut().find(|k| k.kind == DeskWidget::Pet) {
            k.pet_skip = Some(rect_tuple(dirty));
        }
    });
    InvalidateRect(hwnd, &dirty, 0);
}

/// Once a second, and only while a focus session runs: who is in front,
/// and what the pet does about it. Outside a session this returns before
/// looking at any window at all.
unsafe fn pet_focus_poll(hwnd: HWND, now_ms: u64, focus: &winrust_common::pet::FocusConfig, species: Species) {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let minute = t.wHour * 60 + t.wMinute;
    let active = focus.active_at(pet_now_unix(), minute);
    if !active {
        if !focus.enabled {
            PET_WATCH.with_borrow_mut(|w| w.reset());
            return;
        }
        // one last observe, so a session that just ended earns its praise
        let event = PET_WATCH.with_borrow_mut(|w| w.observe(now_ms, false, &winrust_common::pet::FocusVerdict::Neutral));
        if event == winrust_common::pet::FocusEvent::Praise {
            pet_care(|st| {
                st.needs.happiness = (st.needs.happiness + 8.0).min(100.0);
            });
            pet_react(false, true, false);
            pet_bubble(praise_label().to_string(), 6_000);
            if focus.sound {
                pet_voice(winrust_common::pet::praise_wav());
            }
            InvalidateRect(hwnd, null(), 0);
        }
        return;
    }
    if now_ms.saturating_sub(PET_LAST_FG_MS.with(|v| v.get())) < 1_000 {
        return;
    }
    PET_LAST_FG_MS.with(|v| v.set(now_ms));
    let fg = GetForegroundWindow();
    let (exe, title) = if fg.is_null() || fg == hwnd {
        (String::new(), String::new())
    } else {
        let exe = crate::apps::exe_raw(fg);
        let mut b = [0u16; 256];
        let n = GetWindowTextW(fg, b.as_mut_ptr(), b.len() as i32).max(0) as usize;
        (exe, String::from_utf16_lossy(&b[..n]))
    };
    let verdict = winrust_common::pet::classify(focus, &exe, &title);
    if let winrust_common::pet::FocusVerdict::Distraction(_) = verdict {
        PET_LAST_DISTRACTION.with_borrow_mut(|v| *v = exe.clone());
    }
    let event = PET_WATCH.with_borrow_mut(|w| w.observe(now_ms, true, &verdict));
    match event {
        winrust_common::pet::FocusEvent::Scold(variant) => {
            let what = match &verdict {
                winrust_common::pet::FocusVerdict::Distraction(w) => w.clone(),
                _ => String::new(),
            };
            pet_bubble(scold_label(variant, &what), 8_000);
            if focus.sound {
                pet_voice(winrust_common::pet::scold_wav(species));
            }
            // in front, where it can be seen, until it calms or the alert ends
            PET_ALERT_UNTIL.with(|v| v.set(now_ms + 8_000));
            if !GetParent(hwnd).is_null() {
                let mut r: RECT = zeroed();
                GetWindowRect(hwnd, &mut r);
                SetParent(hwnd, null_mut());
                SetWindowPos(hwnd, HWND_TOPMOST, r.left, r.top, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
            } else {
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        winrust_common::pet::FocusEvent::Calm => {
            pet_bubble(calm_label().to_string(), 4_000);
            PET_ALERT_UNTIL.with(|v| v.set(now_ms)); // back behind the icons at once
            InvalidateRect(hwnd, null(), 0);
        }
        _ => {}
    }
}

fn feed_label() -> &'static str {
    t!("Покормить", "Feed", ja: "ごはんをあげる", pt: "Alimentar", zh: "喂食", cs: "Nakrmit", es: "Alimentar", de: "Füttern", fr: "Nourrir", tr: "Besle", tw: "餵食", ko: "먹이 주기")
}
fn drink_word() -> &'static str {
    t!("Напоить", "Give a drink", ja: "飲み物をあげる", pt: "Dar de beber", zh: "喂水", cs: "Dát napít", es: "Dar de beber", de: "Zu trinken geben", fr: "Donner à boire", tr: "Su ver", tw: "餵水", ko: "물 주기")
}
fn play_label() -> &'static str {
    t!("Играть", "Play", ja: "遊ぶ", pt: "Brincar", zh: "玩耍", cs: "Hrát si", es: "Jugar", de: "Spielen", fr: "Jouer", tr: "Oyna", tw: "玩耍", ko: "놀기")
}
fn bath_label() -> &'static str {
    t!("Купать", "Bathe", ja: "お風呂に入れる", pt: "Dar banho", zh: "洗澡", cs: "Vykoupat", es: "Bañar", de: "Baden", fr: "Baigner", tr: "Yıka", tw: "洗澡", ko: "목욕시키기")
}
fn comb_label() -> &'static str {
    t!("Причесать", "Comb", ja: "ブラッシング", pt: "Pentear", zh: "梳毛", cs: "Učesat", es: "Peinar", de: "Kämmen", fr: "Brosser", tr: "Tara", tw: "梳毛", ko: "빗질하기")
}
fn sleep_label() -> &'static str {
    t!("Уложить спать", "Put to sleep", ja: "寝かせる", pt: "Pôr para dormir", zh: "让它睡觉", cs: "Uložit ke spánku", es: "Acostar", de: "Schlafen legen", fr: "Coucher", tr: "Uyut", tw: "讓牠睡覺", ko: "재우기")
}
fn wake_label() -> &'static str {
    t!("Разбудить", "Wake up", ja: "起こす", pt: "Acordar", zh: "叫醒", cs: "Vzbudit", es: "Despertar", de: "Aufwecken", fr: "Réveiller", tr: "Uyandır", tw: "叫醒", ko: "깨우기")
}
fn allow_label() -> &'static str {
    t!("Разрешить эту программу при фокусе", "Allow this program during focus", ja: "集中中はこのプログラムを許可", pt: "Permitir este programa no foco", zh: "专注时允许此程序", cs: "Povolit tento program při soustředění", es: "Permitir este programa en concentración", de: "Dieses Programm bei Fokus erlauben", fr: "Autoriser ce programme en concentration", tr: "Odak sırasında bu programa izin ver", tw: "專注時允許此程式", ko: "집중 중 이 프로그램 허용")
}
fn species_label(species: Species) -> &'static str {
    match species {
        Species::Cat => t!("Кошка", "Cat", ja: "猫", pt: "Gato", zh: "猫", cs: "Kočka", es: "Gato", de: "Katze", fr: "Chat", tr: "Kedi", tw: "貓", ko: "고양이"),
        Species::Dog => t!("Собака", "Dog", ja: "犬", pt: "Cachorro", zh: "狗", cs: "Pes", es: "Perro", de: "Hund", fr: "Chien", tr: "Köpek", tw: "狗", ko: "강아지"),
    }
}
fn mood_label(mood: Mood) -> &'static str {
    match mood {
        Mood::Sleeping => t!("спит", "sleeping", ja: "寝ています", pt: "dormindo", zh: "正在睡觉", cs: "spí", es: "durmiendo", de: "schläft", fr: "dort", tr: "uyuyor", tw: "正在睡覺", ko: "자고 있어요"),
        Mood::Hungry => t!("голодный", "hungry", ja: "お腹が空いています", pt: "com fome", zh: "饿了", cs: "má hlad", es: "con hambre", de: "hungrig", fr: "a faim", tr: "aç", tw: "餓了", ko: "배고파요"),
        Mood::Sleepy => t!("сонный", "sleepy", ja: "眠そうです", pt: "com sono", zh: "困了", cs: "ospalý", es: "con sueño", de: "müde", fr: "somnolent", tr: "uykulu", tw: "睏了", ko: "졸려요"),
        Mood::Dirty => t!("грязный", "dirty", ja: "汚れています", pt: "sujo", zh: "脏了", cs: "špinavý", es: "sucio", de: "schmutzig", fr: "sale", tr: "kirli", tw: "髒了", ko: "더러워요"),
        Mood::Bored => t!("скучает", "bored", ja: "退屈しています", pt: "entediado", zh: "无聊", cs: "nudí se", es: "aburrido", de: "gelangweilt", fr: "s'ennuie", tr: "sıkılıyor", tw: "無聊", ko: "심심해요"),
        Mood::Content => t!("довольный", "content", ja: "満足しています", pt: "contente", zh: "满足", cs: "spokojený", es: "contento", de: "zufrieden", fr: "content", tr: "memnun", tw: "滿足", ko: "만족해요"),
        Mood::Happy => t!("счастливый", "happy", ja: "幸せです", pt: "feliz", zh: "开心", cs: "šťastný", es: "feliz", de: "glücklich", fr: "heureux", tr: "mutlu", tw: "開心", ko: "행복해요"),
    }
}
fn food_label(food: Food) -> &'static str {
    match food {
        Food::Fish => t!("Рыба", "Fish", ja: "魚", pt: "Peixe", zh: "鱼", cs: "Ryba", es: "Pescado", de: "Fisch", fr: "Poisson", tr: "Balık", tw: "魚", ko: "생선"),
        Food::Chicken => t!("Курица", "Chicken", ja: "鶏肉", pt: "Frango", zh: "鸡肉", cs: "Kuře", es: "Pollo", de: "Huhn", fr: "Poulet", tr: "Tavuk", tw: "雞肉", ko: "닭고기"),
        Food::CatTreat => t!("Лакомство", "Treat", ja: "おやつ", pt: "Petisco", zh: "零食", cs: "Pamlsek", es: "Premio", de: "Leckerli", fr: "Friandise", tr: "Ödül maması", tw: "零食", ko: "간식"),
        Food::Meat => t!("Мясо", "Meat", ja: "肉", pt: "Carne", zh: "肉", cs: "Maso", es: "Carne", de: "Fleisch", fr: "Viande", tr: "Et", tw: "肉", ko: "고기"),
        Food::Chew => t!("Жевательная косточка", "Chew stick", ja: "噛むおやつ", pt: "Osso de roer", zh: "咬胶", cs: "Žvýkací tyčinka", es: "Hueso para morder", de: "Kaustange", fr: "Bâton à mâcher", tr: "Çiğneme çubuğu", tw: "咬膠", ko: "개껌"),
        Food::Carrot => t!("Морковь", "Carrot", ja: "にんじん", pt: "Cenoura", zh: "胡萝卜", cs: "Mrkev", es: "Zanahoria", de: "Karotte", fr: "Carotte", tr: "Havuç", tw: "胡蘿蔔", ko: "당근"),
        Food::Kibble => t!("Сухой корм", "Kibble", ja: "ドライフード", pt: "Ração", zh: "干粮", cs: "Granule", es: "Croquetas", de: "Trockenfutter", fr: "Croquettes", tr: "Kuru mama", tw: "乾糧", ko: "사료"),
    }
}
fn drink_label(drink: Drink) -> &'static str {
    match drink {
        Drink::Water => t!("Вода", "Water", ja: "水", pt: "Água", zh: "水", cs: "Voda", es: "Agua", de: "Wasser", fr: "Eau", tr: "Su", tw: "水", ko: "물"),
        Drink::Milk => t!("Молоко", "Milk", ja: "ミルク", pt: "Leite", zh: "牛奶", cs: "Mléko", es: "Leche", de: "Milch", fr: "Lait", tr: "Süt", tw: "牛奶", ko: "우유"),
        Drink::Broth => t!("Бульон", "Broth", ja: "スープ", pt: "Caldo", zh: "肉汤", cs: "Vývar", es: "Caldo", de: "Brühe", fr: "Bouillon", tr: "Et suyu", tw: "肉湯", ko: "육수"),
    }
}
fn calm_label() -> &'static str {
    t!("Вот так. Продолжаем работу.", "That's better. Back to work.", ja: "その調子。仕事に戻りましょう。", pt: "Assim está melhor. De volta ao trabalho.", zh: "这样就好。继续工作吧。", cs: "Tak je to lepší. Zpátky k práci.", es: "Así está mejor. De vuelta al trabajo.", de: "So ist es besser. Weiter geht's.", fr: "C'est mieux. Au travail.", tr: "Böyle daha iyi. İşe dönelim.", tw: "這樣就好。繼續工作吧。", ko: "좋아요. 다시 일해요.")
}
fn praise_label() -> &'static str {
    t!("Сессия завершена. Отличная работа!", "Session complete. Great work!", ja: "セッション完了。よく頑張りました！", pt: "Sessão concluída. Ótimo trabalho!", zh: "专注完成。做得很好！", cs: "Relace hotová. Skvělá práce!", es: "Sesión completa. ¡Gran trabajo!", de: "Sitzung geschafft. Starke Arbeit!", fr: "Session terminée. Beau travail !", tr: "Oturum tamamlandı. Harika iş!", tw: "專注完成。做得很好！", ko: "세션 완료. 수고했어요!")
}
fn scold_label(variant: u32, what: &str) -> String {
    let what = if what.is_empty() { "…" } else { what };
    match variant % 4 {
        0 => tf!("Эй! Сейчас время фокуса, а не {what}.", "Hey! It's focus time, not {what} time.", ja: "ねえ！今は集中の時間、{what} の時間じゃないよ。", pt: "Ei! É hora de foco, não de {what}.", zh: "嘿！现在是专注时间，不是 {what} 时间。", cs: "Hej! Teď je čas soustředění, ne {what}.", es: "¡Oye! Es hora de concentrarse, no de {what}.", de: "Hey! Jetzt ist Fokuszeit, nicht {what}-Zeit.", fr: "Hé ! C'est l'heure de se concentrer, pas de {what}.", tr: "Hey! Şimdi odak zamanı, {what} zamanı değil.", tw: "嘿！現在是專注時間，不是 {what} 時間。", ko: "어이! 지금은 집중할 시간, {what} 시간이 아니에요."),
        1 => tf!("{what} подождёт. Вернёмся к делу?", "{what} can wait. Back to the task?", ja: "{what} は待てるよ。作業に戻ろう？", pt: "{what} pode esperar. Voltamos à tarefa?", zh: "{what} 可以等。回到任务上吧？", cs: "{what} počká. Zpátky k úkolu?", es: "{what} puede esperar. ¿Volvemos a la tarea?", de: "{what} kann warten. Zurück zur Aufgabe?", fr: "{what} peut attendre. On reprend la tâche ?", tr: "{what} bekleyebilir. Göreve dönelim mi?", tw: "{what} 可以等。回到任務上吧？", ko: "{what}은(는) 기다릴 수 있어요. 작업으로 돌아갈까요?"),
        2 => tf!("Я всё вижу. {what} — после сессии.", "I can see that. {what} comes after the session.", ja: "見えてるよ。{what} はセッションの後でね。", pt: "Estou vendo. {what} fica para depois da sessão.", zh: "我都看见了。{what} 等专注结束再说。", cs: "Vidím to. {what} až po relaci.", es: "Lo estoy viendo. {what} después de la sesión.", de: "Ich sehe das. {what} gibt es nach der Sitzung.", fr: "Je vois tout. {what}, ce sera après la session.", tr: "Görüyorum. {what} oturumdan sonra.", tw: "我都看見了。{what} 等專注結束再說。", ko: "다 보여요. {what}은(는) 세션 끝나고요."),
        _ => tf!("Ещё немного фокуса — и {what} твой.", "A little more focus, then {what} is yours.", ja: "あと少し集中したら {what} は自由だよ。", pt: "Só mais um pouco de foco e {what} é seu.", zh: "再专注一会儿，{what} 就归你了。", cs: "Ještě chvíli soustředění a {what} je tvůj.", es: "Un poco más de concentración y {what} es tuyo.", de: "Noch ein bisschen Fokus, dann gehört {what} dir.", fr: "Encore un peu de concentration et {what} est à toi.", tr: "Biraz daha odak, sonra {what} senin.", tw: "再專注一會兒，{what} 就歸你了。", ko: "조금만 더 집중하면 {what}은(는) 당신 거예요."),
    }
}

/// The fur as painted against the scene backdrop: a pale coat (cream or
/// white, kept from the cat theme) on Gerimis Cokelat's cream card read
/// as an empty card (run169) because the template brings the dog but the
/// fur is the owner's own. When fur and backdrop are too close in
/// luminance the coat steps away from it — darkened toward brown on a
/// light backdrop, lightened on a dark one — until the silhouette reads;
/// a coat that already contrasts is painted exactly as chosen.
fn pet_fur_readable(fur: u32, backdrop: u32) -> u32 {
    // colour distance, not luminance alone: the ginger cat's luminance
    // sits near the cream backdrop's but its hue reads clearly, while a
    // cream coat is near the backdrop in every channel and vanishes
    let dist = |a: u32, b: u32| {
        let d = |s: u32| ((a >> s) & 255) as f32 - ((b >> s) & 255) as f32;
        (d(0) * d(0) + d(8) * d(8) + d(16) * d(16)).sqrt()
    };
    let lum = |c: u32| 0.299 * (c & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * ((c >> 16) & 255) as f32;
    if dist(fur, backdrop) >= 56.0 {
        fur
    } else if lum(backdrop) > 128.0 {
        mix(fur, rgb(96, 58, 32), 0.55)
    } else {
        mix(fur, rgb(250, 240, 225), 0.55)
    }
}

/// The pet card: a vector-drawn cat or dog that breathes, blinks, wags,
/// stretches, yawns, curls up asleep, eats from a bowl, chases a ball,
/// leans into a stroke and glares when focus is broken — over its name,
/// mood, four need bars and the care buttons. No image, no glyph icon:
/// every shape is an oval, arc, segment or polygon in the fur's colours.
unsafe fn paint_pet(dc: HDC, hwnd: HWND, body: RECT, acc: u32) {
    let p = pal();
    let (cfg, st) = pet_snapshot(); // the tick's one read, not a fresh stat per frame
    let now = crate::quick::wall_ms();
    crate::pet_roam::note_scolding(PET_WATCH.with_borrow(|w| w.scolding()));
    let reactions = pet_reactions(now);
    let sleepy = st.needs.energy < 35.0;
    // the front repertoire: reactions win inside front_act, cycle acts
    // (groom/look/roll/sniff/beg/shake) ease in/out with the envelope so
    // the pet never pops between acts
    let (act, act_progress) = winrust_common::pet::front_act(now, cfg.species, st.asleep, sleepy, reactions);
    let act_amount = winrust_common::pet::envelope(act_progress, 0.22);
    use winrust_common::pet::Act;
    let pose = match act {
        Act::Sleep => Pose::Sleep,
        Act::Stretch => Pose::Stretch,
        Act::Eat => Pose::Eat,
        Act::Petted => Pose::Petted,
        Act::Play => Pose::Play,
        Act::Angry => Pose::Angry,
        Act::Yawn => Pose::Yawn,
        Act::Idle | Act::Groom | Act::Roll | Act::Look | Act::Sniff | Act::Beg | Act::Shake => Pose::Idle,
    };
    let (fr, fg, fb) = cfg.fur.rgb();
    // the scene backdrop the pet is read against (painted below), and
    // the coat stepped away from it when the two would melt together
    let backdrop = mix(p.bg, acc, 0.30);
    let fur = pet_fur_readable(rgb(fr, fg, fb), backdrop);
    let ink = PetInk {
        fur,
        dark: mix(fur, rgb(0, 0, 0), 0.30),
        light: mix(fur, rgb(255, 255, 255), 0.42),
        belly: mix(fur, rgb(255, 255, 255), 0.66),
        line: mix(fur, rgb(40, 24, 16), 0.45),
        ink: if fr as u32 + fg as u32 + fb as u32 > 420 { rgb(43, 36, 32) } else { rgb(245, 240, 235) },
        pink: rgb(244, 150, 165),
        acc,
        k: s(100) as f32 / 100.0,
    };

    let scene = RECT { bottom: body.bottom - s(104), ..body };
    let cx = (scene.left + scene.right) / 2;
    let ground = scene.bottom - s(10);
    // the scene panel behind the pet: a tinted ground the silhouette
    // reads against on any card surface, never a bare cream void
    fill_card(dc, scene, backdrop, s(18));
    ring_outline(dc, scene, s(18), mix(backdrop, p.text, 0.22));
    // the rug the pet sits on, and its soft shadow
    oval(dc, RECT { left: cx - s(92), right: cx + s(92), top: ground - s(12), bottom: ground + s(8) }, mix(acc, p.bg, 0.55));
    oval(dc, RECT { left: cx - s(58), right: cx + s(58), top: ground - s(8), bottom: ground + s(4) }, mix(p.bg, p.text, 0.18));

    let breath = winrust_common::pet::breath(now, st.asleep);
    let sway = winrust_common::pet::tail_sway(now, cfg.species, st.needs.happiness, st.asleep);
    // play (widget card only): the ball rolls on the ground and the
    // pet leans after it, one paw batting — no hop, no flying ball
    let (mut hop, mut shift) = (0i32, 0i32);
    let mut play_t = 0.0f32;
    if pose == Pose::Play {
        // reaction play counts down its window; cycle play uses progress
        let t = if now < reactions.play_until_ms { 1.0 - (reactions.play_until_ms.saturating_sub(now) as f32 / 3_200.0).clamp(0.0, 1.0) } else { act_progress };
        play_t = t;
        let (ball_dx, body_dx, _reach) = play_ball(t);
        shift = (body_dx * ink.k) as i32;
        hop = 0;
        let bx = cx + (ball_dx * ink.k) as i32;
        let by = ground - s(11);
        // ground shadow first, so the ball sits on the rug, not over it
        oval(dc, RECT { left: bx - s(13), right: bx + s(13), top: ground - s(4), bottom: ground + s(3) }, mix(p.bg, p.text, 0.20));
        disc(dc, bx, by, s(11), acc);
        arc(dc, bx, by, s(11), s(11), 200.0, 140.0, on_color(acc), s(3).max(2));
        arc(dc, bx, by, s(7), s(11), 20.0, 160.0, on_color(acc), s(2).max(2));
        if cfg.species == Species::Cat {
            // yarn tail trailing behind the roll direction, on the ground
            let dir = if ball_dx >= 0.0 { 1 } else { -1 };
            seg(dc, bx - dir * s(10), by + s(7), bx - dir * s(28), ground - s(2), acc, s(3).max(2));
            seg(dc, bx - dir * s(28), ground - s(2), bx - dir * s(42), ground - s(6), acc, s(3).max(2));
        }
    }
    let shake = if pose == Pose::Angry {
        ((now / 60) % 2) as i32 * s(3) - s(1)
    } else if act == Act::Shake {
        (((now as f32 / 55.0).sin() * s(5) as f32) * act_amount) as i32
    } else if act == Act::Roll {
        ((act_progress * std::f32::consts::TAU).sin() * s(26) as f32 * act_amount) as i32
    } else {
        0
    };
    let roll_hop = if act == Act::Roll { -((act_progress * std::f32::consts::PI).sin() * s(14) as f32 * act_amount) as i32 } else { 0 };
    let (px, py) = ((cx + shift + shake) as f32, (ground + hop + roll_hop) as f32);

    // pupils follow the pointer while awake, when the user allows it
    let (mut look_x, mut look_y) = (0.0f32, 0.0f32);
    if cfg.eyes_follow && !st.asleep {
        let mut pt: POINT = zeroed();
        let mut wr: RECT = zeroed();
        GetCursorPos(&mut pt);
        GetWindowRect(hwnd, &mut wr);
        let (dx, dy) = winrust_common::pet::eye_offset(pt.x - (wr.left + (wr.right - wr.left) / 2), pt.y - (wr.top + s(110)));
        look_x = dx;
        look_y = dy;
    }

    match pose {
        Pose::Sleep => {
            let (hx, hy) = pet_sleep(dc, &ink, cfg.species, px, py, breath, cfg.accessory);
            // rising Z letters, drawn as segments like everything else
            for i in 0..3u64 {
                let t = ((now / 700 + i) % 3) as i32;
                let (zx, zy, zs) = (hx as i32 + s(34) + t * s(12), hy as i32 - s(40) - t * s(16), s(6) + t * s(3));
                let c = mix(p.dim, p.bg, t as f32 * 0.3);
                seg(dc, zx - zs, zy - zs, zx + zs, zy - zs, c, s(3).max(2));
                seg(dc, zx + zs, zy - zs, zx - zs, zy + zs, c, s(3).max(2));
                seg(dc, zx - zs, zy + zs, zx + zs, zy + zs, c, s(3).max(2));
            }
        }
        Pose::Stretch => pet_stretch(dc, &ink, cfg.species, px, py, sway, cfg.accessory),
        _ => {
            pet_front(
                dc, &ink, cfg.species, px, py, pose, act, act_amount, st.mood(),
                winrust_common::pet::blink_amount(now), breath, sway,
                winrust_common::pet::head_tilt(now), winrust_common::pet::ear_twitch(now),
                (look_x, look_y), st.needs.cleanliness < 35.0, cfg.accessory, now,
                winrust_common::pet::emotion(&st, pose == Pose::Angry, pose == Pose::Petted), play_t,
            );
            let (hx, hy) = (px as i32, py as i32 - s(104));
            if pose == Pose::Eat {
                // the bowl, with dinner in it and crumbs escaping
                poly(dc, &[(hx - s(30), py as i32 - s(16)), (hx + s(30), py as i32 - s(16)), (hx + s(20), py as i32), (hx - s(20), py as i32)], acc);
                oval(dc, RECT { left: hx - s(30), right: hx + s(30), top: py as i32 - s(22), bottom: py as i32 - s(12) }, mix(acc, rgb(255, 255, 255), 0.25));
                for i in 0..5 {
                    disc(dc, hx - s(18) + i * s(9), py as i32 - s(18), s(4), rgb(196, 132, 74));
                }
                disc(dc, hx - s(38), py as i32 - s(4), s(3), rgb(196, 132, 74));
                disc(dc, hx + s(40), py as i32 - s(3), s(3), rgb(196, 132, 74));
            }
            if pose == Pose::Petted {
                for i in 0..3u64 {
                    let t = ((now / 450 + i) % 3) as i32;
                    pet_heart(dc, hx - s(34) + i as i32 * s(34), hy - s(52) - t * s(12), s(7) - t, rgb(236, 72, 110));
                }
            }
            if st.mood() == Mood::Hungry && pose == Pose::Idle {
                // a thought bubble with dinner in it
                disc(dc, hx + s(48), hy - s(40), s(5), mix(p.bg, p.text, 0.3));
                disc(dc, hx + s(60), hy - s(54), s(9), mix(p.bg, p.text, 0.3));
                oval(dc, RECT { left: hx + s(44), right: hx + s(92), top: hy - s(86), bottom: hy - s(54) }, mix(p.bg, p.text, 0.14));
                if cfg.species == Species::Cat {
                    oval(dc, RECT { left: hx + s(54), right: hx + s(78), top: hy - s(76), bottom: hy - s(64) }, rgb(110, 170, 220));
                    poly(dc, &[(hx + s(76), hy - s(70)), (hx + s(86), hy - s(78)), (hx + s(86), hy - s(62))], rgb(110, 170, 220));
                    disc(dc, hx + s(60), hy - s(71), s(2), rgb(255, 255, 255));
                } else {
                    seg(dc, hx + s(56), hy - s(64), hx + s(80), hy - s(76), rgb(240, 230, 210), s(7));
                    disc(dc, hx + s(54), hy - s(68), s(5), rgb(240, 230, 210));
                    disc(dc, hx + s(54), hy - s(60), s(5), rgb(240, 230, 210));
                    disc(dc, hx + s(82), hy - s(80), s(5), rgb(240, 230, 210));
                    disc(dc, hx + s(82), hy - s(72), s(5), rgb(240, 230, 210));
                }
            }
        }
    }

    // the speech bubble, while the pet has something to say
    let bubble = PET_BUBBLE.with_borrow(|b| b.clone().filter(|(_, until)| now < *until));
    if let Some((text, _)) = bubble {
        let r = RECT { left: body.left + s(4), right: body.right - s(4), top: scene.top, bottom: scene.top + s(44) };
        fill_card(dc, r, mix(p.bg, acc, 0.22), s(18));
        poly(dc, &[(cx - s(8), r.bottom - s(2)), (cx + s(8), r.bottom - s(2)), (cx, r.bottom + s(10))], mix(p.bg, acc, 0.22));
        line(dc, &text, RECT { left: r.left + s(10), right: r.right - s(10), ..r }, p.text, 12, 600, DT_CENTER);
    }

    // name and mood, then the four needs as bars
    let name = if cfg.name.trim().is_empty() { species_label(cfg.species).to_string() } else { cfg.name.clone() };
    line(
        dc,
        &format!("{name} · {}", mood_label(st.mood())),
        RECT { left: body.left, right: body.right, top: scene.bottom + s(2), bottom: scene.bottom + s(24) },
        p.text,
        14,
        600,
        DT_CENTER,
    );
    let needs = [
        (t!("Сытость", "Fullness", ja: "満腹", pt: "Saciedade", zh: "饱腹", cs: "Sytost", es: "Saciedad", de: "Sättigung", fr: "Satiété", tr: "Tokluk", tw: "飽腹", ko: "포만감"), st.needs.satiety),
        (t!("Энергия", "Energy", ja: "元気", pt: "Energia", zh: "精力", cs: "Energie", es: "Energía", de: "Energie", fr: "Énergie", tr: "Enerji", tw: "精力", ko: "에너지"), st.needs.energy),
        (t!("Радость", "Happiness", ja: "喜び", pt: "Felicidade", zh: "快乐", cs: "Radost", es: "Felicidad", de: "Freude", fr: "Bonheur", tr: "Mutluluk", tw: "快樂", ko: "행복"), st.needs.happiness),
        (t!("Чистота", "Cleanliness", ja: "清潔", pt: "Limpeza", zh: "清洁", cs: "Čistota", es: "Limpieza", de: "Sauberkeit", fr: "Propreté", tr: "Temizlik", tw: "清潔", ko: "청결"), st.needs.cleanliness),
    ];
    let col_w = (body.right - body.left - s(12)) / 2;
    for (i, (label, value)) in needs.iter().enumerate() {
        let x = body.left + (i % 2) as i32 * (col_w + s(12));
        let y = scene.bottom + s(28) + (i / 2) as i32 * s(20);
        line(dc, label, RECT { left: x, right: x + col_w, top: y, bottom: y + s(14) }, p.dim, 10, 500, DT_LEFT);
        let bar = RECT { left: x, right: x + col_w, top: y + s(14), bottom: y + s(19) };
        fill(dc, bar, mix(p.bg, p.text, 0.16), s(3));
        let fill_c = if *value < 30.0 { rgb(240, 160, 60) } else { acc };
        fill(dc, RECT { right: bar.left + (bar.right - bar.left) * (*value as i32).clamp(0, 100) / 100, ..bar }, fill_c, s(3));
    }

    // the care buttons: feed, drink, play, bathe
    let labels = [feed_label(), drink_word(), play_label(), bath_label()];
    for (r, label) in pet_buttons(body).into_iter().zip(labels) {
        fill_card(dc, r, mix(p.bg, p.hover, 0.65), s(14));
        line(dc, label, r, p.text, 11, 600, DT_CENTER);
    }
}

// ---------- the pet painter ----------
//
// Drawn from anatomy, not stacked circles: a sitting cat is a pear torso
// over wide haunches, front legs as two columns with toed paws, a head
// wider than tall with tall ears standing clear of it, almond eyes with a
// vertical pupil, whiskers, and a tail that wraps round to the front
// paws. The dog differs where dogs differ: floppy ears, a long muzzle
// with a big nose and tongue, round eyes, an eye patch, a wagging tail
// held out to the side. Every shape carries a darker outline of its own
// fur, so head, ears and legs read against the body instead of melting
// into one blob. Coordinates below are design units: x right from the
// pet's centre, y up from the ground it sits on; `k` scales them to the
// card. The mock renders this geometry was tuned against live in
// winrust-work/pet-mock (mock_pet.py mirrors these numbers).

type Pt = (f32, f32);

fn bez2(a: Pt, b: Pt, c: Pt) -> Vec<Pt> {
    (0..=8).map(|i| { let t = i as f32 / 8.0; let u = 1.0 - t;
        (u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0, u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1) }).collect()
}

fn bez3(a: Pt, b: Pt, c: Pt, d: Pt) -> Vec<Pt> {
    (0..=12).map(|i| { let t = i as f32 / 12.0; let u = 1.0 - t;
        (u * u * u * a.0 + 3.0 * u * u * t * b.0 + 3.0 * u * t * t * c.0 + t * t * t * d.0,
         u * u * u * a.1 + 3.0 * u * u * t * b.1 + 3.0 * u * t * t * c.1 + t * t * t * d.1) }).collect()
}

fn join(segs: Vec<Vec<Pt>>) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for seg in segs {
        out.extend(if out.is_empty() { &seg[..] } else { &seg[1..] });
    }
    out
}

/// A filled polygon, antialiased (the GDI `poly` is not, and ears showed it).
unsafe fn shape(dc: HDC, pts: &[Pt], c: u32) {
    let mut g: *mut GpGraphics = null_mut();
    if pts.len() < 3 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let p: Vec<windows_sys::Win32::Graphics::GdiPlus::PointF> =
        pts.iter().map(|&(x, y)| windows_sys::Win32::Graphics::GdiPlus::PointF { X: x, Y: y }).collect();
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb_of(c), &mut br);
    if !br.is_null() {
        windows_sys::Win32::Graphics::GdiPlus::GdipFillPolygon(g, br as *mut GpBrush, p.as_ptr(), p.len() as i32, FillModeAlternate);
        GdipDeleteBrush(br as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
}

fn argb_of(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// A round-capped, round-jointed thick line through sampled curve points:
/// tails, legs, whiskers and stripes are tubes, never straight sticks.
unsafe fn tube(dc: HDC, pts: &[Pt], c: u32, w: f32) {
    for pair in pts.windows(2) {
        seg(dc, pair[0].0.round() as i32, pair[0].1.round() as i32, pair[1].0.round() as i32, pair[1].1.round() as i32, c, (w.round() as i32).max(1));
    }
    if let Some(&(x, y)) = pts.first() {
        disc(dc, x.round() as i32, y.round() as i32, ((w / 2.0).round() as i32).max(1), c);
    }
    if let Some(&(x, y)) = pts.last() {
        disc(dc, x.round() as i32, y.round() as i32, ((w / 2.0).round() as i32).max(1), c);
    }
}

unsafe fn ell(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, c: u32) {
    oval(dc, RECT { left: (cx - rx).round() as i32, top: (cy - ry).round() as i32, right: (cx + rx).round() as i32, bottom: (cy + ry).round() as i32 }, c);
}

unsafe fn ell_o(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, c: u32, line: u32, ow: f32) {
    ell(dc, cx, cy, rx, ry, c);
    ring(dc, cx.round() as i32, cy.round() as i32, rx.round() as i32, ry.round() as i32, line, (ow.round() as i32).max(1));
}

/// A rotated ellipse (floppy ears, splayed hind paws) as a polygon.
unsafe fn rell(dc: HDC, cx: f32, cy: f32, rx: f32, ry: f32, deg: f32, c: u32, line: u32, ow: f32) {
    let a = deg.to_radians();
    let pts: Vec<Pt> = (0..28).map(|i| {
        let t = i as f32 / 28.0 * std::f32::consts::TAU;
        let (x, y) = (rx * t.cos(), ry * t.sin());
        (cx + x * a.cos() - y * a.sin(), cy + x * a.sin() + y * a.cos())
    }).collect();
    shape(dc, &pts, c);
    let mut closed = pts.clone();
    closed.push(pts[0]);
    tube(dc, &closed, line, ow);
}

unsafe fn shape_o(dc: HDC, pts: &[Pt], c: u32, line: u32, ow: f32) {
    shape(dc, pts, c);
    let mut closed = pts.to_vec();
    if let Some(&first) = pts.first() {
        closed.push(first);
    }
    tube(dc, &closed, line, ow);
}

/// The colours and scale one pet drawing uses.
#[derive(Clone, Copy)]
struct PetInk {
    fur: u32,
    dark: u32,
    light: u32,
    belly: u32,
    line: u32, // outline: the fur darkened toward brown-black
    ink: u32,
    pink: u32,
    acc: u32,
    k: f32,
}

impl PetInk {
    fn w(&self, v: f32) -> f32 {
        (v * self.k).max(1.0)
    }
}

/// Widget play geometry, pure: the ball rolls on the ground in front
/// of the card pet (never arcs over it), the body leans a little after
/// it, and only the paw on the ball's side reaches out to bat it while
/// the other front paw and both hind feet stay planted. Returns
/// (ball dx, body dx, bat reach 0..1) in design units from card centre.
/// The old drawing hopped the whole pet with both front paws lifted
/// while the ball flew elsewhere — legs and ball read as unrelated.
fn play_ball(t: f32) -> (f32, f32, f32) {
    let swing = (t.clamp(0.0, 1.0) * std::f32::consts::TAU).sin();
    (54.0 * swing, 16.0 * swing, swing.abs().powf(1.5))
}

/// The sitting pet from the front (idle and its reactions).
#[allow(clippy::too_many_arguments)]
unsafe fn pet_front(dc: HDC, ink: &PetInk, species: Species, px: f32, py: f32, pose: Pose, act: winrust_common::pet::Act, amount: f32, mood: Mood, blink: f32, breath: f32, sway: f32, tilt: f32, twitch: f32, look: (f32, f32), dirty: bool, accessory: Accessory, now: u64, emotion: Emotion, play_t: f32) {
    let k = ink.k;
    let x = |v: f32| px + v * k;
    let y = |v: f32| py - v * k; // v = height above the ground
    let p = |dx: f32, up: f32| (x(dx), y(up));
    let cat = species == Species::Cat;
    let angry = pose == Pose::Angry || emotion == Emotion::Angry;
    // the tail tells it too: still sulky, thumping annoyed, wide happy
    let sway = sway * match emotion {
        Emotion::Sulky => 0.22,
        Emotion::Angry => 0.3,
        Emotion::Annoyed => 0.55,
        Emotion::Happy => 1.45,
        _ => 1.0,
    };
    use winrust_common::pet::Act;
    let eat_bob = if pose == Pose::Eat { 7.0 + (now as f32 / 150.0).sin() * 3.5 } else { 0.0 };
    // act modifiers, all scaled by the envelope amount (causal in/out):
    // sniff dips the head, groom tilts it toward the raised paw, look
    // turns the face aside, beg lifts it, roll leans the whole face over
    let sniff_dip = if act == Act::Sniff { amount * (9.0 + (now as f32 / 180.0).sin() * 3.0) } else { 0.0 };
    // sulky turns the face away and down; angry leans it in
    let (emo_fx, emo_hy) = match emotion {
        Emotion::Sulky => (-13.0, -7.0),
        Emotion::Annoyed => (-5.0, -3.0),
        Emotion::Angry => (0.0, 2.0),
        _ => (0.0, 0.0),
    };
    let hy = 104.0 + breath * 1.5 - eat_bob - sniff_dip + emo_hy + if act == Act::Beg { amount * 4.0 } else { 0.0 };
    let fx = tilt * 4.0 + emo_fx + match act {
        Act::Groom => amount * 7.0,
        Act::Look => amount * 11.0,
        Act::Roll => amount * 6.0,
        Act::Shake => amount * (now as f32 / 55.0).sin() * 3.0,
        _ => 0.0,
    };
    let look = if act == Act::Look {
        (amount, look.1)
    } else {
        match emotion {
            Emotion::Sulky => (-0.85, -0.55),
            Emotion::Angry => (0.0, 0.15),
            Emotion::Annoyed => (0.0, -0.45),
            _ => look,
        }
    };

    // tail first, behind the body: the cat's curves out beside the
    // haunch and up, tip clear of the paws (a tail wrapped round the
    // front read as an ambiguous band); the dog's wags out to the side
    if cat {
        let tip = if angry {
            (62.0, 66.0)
        } else if emotion == Emotion::Sulky {
            (56.0 + sway * 3.0, 22.0)
        } else if emotion == Emotion::Annoyed {
            (58.0 + sway * 5.0, 34.0 + (now as f32 / 240.0).sin().abs() * 5.0)
        } else {
            (58.0 + sway * 5.0, 52.0 + sway * 6.0)
        };
        let pts = join(vec![
            bez3(p(30.0, 18.0), p(56.0, 12.0), p(64.0, 26.0), p(60.0, 40.0)),
            bez3(p(60.0, 40.0), p(57.0, 48.0), p(tip.0 - 3.0, tip.1 - 6.0), p(tip.0, tip.1)),
        ]);
        let tw = if angry { 18.0 } else { 13.0 };
        tube(dc, &pts, ink.line, ink.w(tw + 2.5));
        tube(dc, &pts, ink.fur, ink.w(tw));
        for t in [0.38f32, 0.58, 0.78] {
            let (rx, ry) = pts[(t * (pts.len() - 1) as f32) as usize];
            tube(dc, &[(rx - 2.0 * k, ry - 6.0 * k), (rx + 2.0 * k, ry + 5.0 * k)], ink.dark, ink.w(4.0));
        }
    } else {
        let drop = match emotion {
            Emotion::Sulky => 42.0,
            Emotion::Annoyed => 24.0,
            Emotion::Angry => -4.0,
            _ => 0.0,
        };
        let pts = bez3(p(36.0, 26.0), p(62.0, 34.0 - drop * 0.4), p(66.0 + sway * 10.0, 58.0 - drop), p(56.0 + sway * 14.0, 72.0 - drop));
        tube(dc, &pts, ink.line, ink.w(if angry { 17.5 } else { 14.5 }));
        tube(dc, &pts, ink.dark, ink.w(if angry { 15.0 } else { 12.0 }));
    }

    // haunches, pear torso (it swells a touch with the breath), chest
    ell_o(dc, x(0.0), y(27.0), 47.0 * k, 29.0 * k, ink.fur, ink.line, ink.w(1.6));
    ell_o(dc, x(0.0), y(54.0), (35.0 + breath * 1.5) * k, 40.0 * k, ink.fur, ink.line, ink.w(1.6));
    ell(dc, x(0.0), y(46.0), 19.0 * k, 29.0 * k, ink.belly);
    if cat {
        for side in [-1.0f32, 1.0] {
            for i in 0..3 {
                let up = 66.0 - i as f32 * 13.0;
                tube(dc, &bez2(p(side * 33.0, up), p(side * 27.0, up - 4.0), p(side * 21.0, up - 3.0)), ink.dark, ink.w(4.0));
            }
        }
    }
    if dirty {
        let dirt = mix(ink.fur, rgb(96, 78, 58), 0.55);
        ell(dc, x(-30.0), y(44.0), 7.0 * k, 6.0 * k, dirt);
        ell(dc, x(25.0), y(68.0), 6.0 * k, 5.0 * k, dirt);
        ell(dc, x(9.0), y(26.0), 5.0 * k, 4.0 * k, dirt);
    }

    // front legs: two columns ending in toed paws; hind paws are small
    // fur-coloured feet at the sides, toes forward — big pale soles
    // facing the viewer read as hands holding something.
    // Playing reaches one front paw to the ball on the ground; the
    // other front paw and both hind feet stay planted.
    for side in [-1.0f32, 1.0] {
        if act == Act::Roll {
            // on its back, all four legs up: each leg two outlined
            // segments (hip/shoulder, knee/elbow, paw) with the paw
            // ellipse overlapping the segment's end, paddling in
            // diagonal pairs (left front with right hind), lifted by
            // the envelope so they rise and settle, never pop
            let phase = if side < 0.0 { 0.0 } else { std::f32::consts::PI };
            let paddle = (now as f32 / 125.0 + phase).sin() * 5.0 * amount;
            let legs: [(Pt, Pt, Pt); 2] = [
                // hind: hip, knee out, paw up and out (against the front)
                ((side * 34.0, 24.0), (side * (40.0 + 7.0 * amount), 16.0 + 10.0 * amount), (side * (43.0 + 7.0 * amount), 6.0 + 26.0 * amount - paddle)),
                // front: shoulder, elbow out, paw up
                ((side * 11.0, 50.0), (side * (16.0 + 9.0 * amount), 34.0 + 8.0 * amount), (side * (11.0 + 9.0 * amount), 6.0 + 36.0 * amount + paddle)),
            ];
            for (hip, knee, paw) in legs {
                for (from, to, thick) in [(hip, knee, 14.0f32), (knee, paw, 11.5)] {
                    tube(dc, &[p(from.0, from.1), p(to.0, to.1)], ink.line, ink.w(thick + 2.6));
                    tube(dc, &[p(from.0, from.1), p(to.0, to.1)], ink.fur, ink.w(thick));
                }
                ell_o(dc, x(paw.0), y(paw.1), 11.0 * k, 7.0 * k, ink.light, ink.line, ink.w(1.6));
                for dx in [-3.5f32, 3.5] {
                    tube(dc, &[p(paw.0 + dx, paw.1 + 6.0), p(paw.0 + dx, paw.1 + 1.0)], ink.line, ink.w(1.6));
                }
            }
            continue;
        }
        rell(dc, x(side * 43.0), y(6.0), 12.0 * k, 5.5 * k, side * 10.0, ink.fur, ink.line, ink.w(1.6));
        for dx in [-4.0f32, 0.0, 4.0] {
            tube(dc, &[p(side * 43.0 + dx, 9.0), p(side * 43.0 + dx, 4.5)], ink.line, ink.w(1.4));
        }
        // play bats with ONE paw — the one on the ball's side, reaching
        // to the ball on the ground — while the other paw stays planted;
        // groom raises the right paw to the cheek; beg lifts both paws
        let (ball_dx, _body_dx, reach) = play_ball(play_t);
        let batting = pose == Pose::Play && side == ball_dx.signum().max(1.0) && reach > 0.08;
        let (paw_up, paw_x) = if batting {
            (6.0 + reach * 13.0, side * (11.0 + reach * 15.0))
        } else if act == Act::Groom && side > 0.0 {
            (6.0 + amount * 62.0, side * (11.0 + amount * 13.0))
        } else if act == Act::Beg {
            (6.0 + amount * 38.0, side * (11.0 + amount * 3.0))
        } else {
            (6.0, side * 11.0)
        };
        // two outlined segments (shoulder, elbow, paw) so the leg reads
        // as a leg at any angle — the old single tube with vertical side
        // lines turned into sticks whenever a paw lifted
        let elbow = (side * 13.0 + (paw_x - side * 11.0) * 0.45, 30.0 + (paw_up - 6.0) * 0.35);
        for (from, to, thick) in [((side * 11.0, 50.0), elbow, 15.0f32), (elbow, (paw_x, paw_up + 4.0), 12.5)] {
            tube(dc, &[p(from.0, from.1), p(to.0, to.1)], ink.line, ink.w(thick + 2.6));
            tube(dc, &[p(from.0, from.1), p(to.0, to.1)], ink.fur, ink.w(thick));
        }
        ell_o(dc, x(paw_x), y(paw_up), 11.0 * k, 6.5 * k, ink.light, ink.line, ink.w(1.6));
        for dx in [-3.5f32, 3.5] {
            tube(dc, &[p(paw_x + dx, paw_up + 5.0), p(paw_x + dx, paw_up)], ink.line, ink.w(1.6));
        }
    }

    // ears, behind the head: the cat's stand tall and clear of the skull
    // (flattened back when cross, one flicking now and then); the dog's
    // hang long beside its cheeks
    for side in [-1.0f32, 1.0] {
        if cat {
            let tw = if side < 0.0 { twitch * 3.0 } else { 0.0 };
            // angry: both flat; annoyed: one flat, one tall (kesel);
            // sulky: both drooping out and down
            let tip = match emotion {
                Emotion::Angry => (side * 45.0, hy + 20.0),
                Emotion::Annoyed if side > 0.0 => (side * 44.0, hy + 24.0),
                Emotion::Sulky => (side * 43.0, hy + 27.0),
                Emotion::Sleepy => (side * 33.0, hy + 42.0 - tw),
                _ => (side * 29.0, hy + 50.0 - tw),
            };
            let ear = join(vec![
                bez2(p(side * 35.0, hy + 14.0 - tw), p(side * 36.0, hy + 34.0 - tw), p(tip.0, tip.1)),
                bez2(p(tip.0, tip.1), p(side * 16.0, hy + 38.0 - tw), p(side * 7.0, hy + 27.0 - tw)),
            ]);
            shape_o(dc, &ear, ink.fur, ink.line, ink.w(1.6));
            if !angry && emotion != Emotion::Sulky {
                shape(dc, &[p(side * 29.0, hy + 20.0 - tw), p(side * 14.0, hy + 27.0 - tw), p(side * 26.0, hy + 42.0 - tw)], ink.pink);
            }
        } else {
            let (cx_e, up_e, deg) = match emotion {
                Emotion::Angry => (side * 38.0, hy + 8.0, side * -26.0),
                Emotion::Sulky => (side * 39.0, hy - 12.0, side * -4.0),
                Emotion::Annoyed => (side * 38.0, hy - 7.0, side * -16.0),
                Emotion::Happy => (side * 36.0, hy + 3.0, side * -16.0),
                _ => (side * 37.0, hy - 2.0, side * -10.0),
            };
            rell(dc, x(cx_e), y(up_e), 13.0 * k, 31.0 * k, deg, ink.dark, ink.line, ink.w(1.6));
        }
    }

    // head: wider than tall, cheek tufts on the cat, eye patch on the dog
    if cat {
        for side in [-1.0f32, 1.0] {
            shape_o(dc, &[p(side * 30.0, hy - 6.0), p(side * 44.0, hy - 16.0), p(side * 29.0, hy - 20.0)], ink.fur, ink.line, ink.w(1.6));
        }
    }
    ell_o(dc, x(0.0), y(hy), (if cat { 38.0 } else { 37.0 }) * k, (if cat { 32.0 } else { 33.0 }) * k, ink.fur, ink.line, ink.w(1.6));
    if cat {
        for dx in [-11.0f32, 0.0, 11.0] {
            tube(dc, &bez2(p(fx + dx, hy + 30.0), p(fx + dx * 0.92, hy + 25.0), p(fx + dx * 0.88, hy + 21.0)), ink.dark, ink.w(3.8));
        }
        for side in [-1.0f32, 1.0] {
            tube(dc, &bez2(p(side * 36.0, hy - 4.0), p(side * 31.0, hy - 6.0), p(side * 27.0, hy - 6.0)), ink.dark, ink.w(3.2));
        }
    } else {
        ell(dc, x(17.0), y(hy + 9.0), 15.0 * k, 16.0 * k, ink.dark);
    }

    // eyes: the cat's are almond with an amber iris and a vertical pupil,
    // the dog's round and dark with a brow dot; the lid travels with the
    // eased blink, shut in a happy arc while petted
    let shut = pose == Pose::Petted || pose == Pose::Yawn || (act == Act::Groom && amount > 0.55);
    for side in [-1.0f32, 1.0] {
        let ex = fx + side * if cat { 16.0 } else { 15.0 };
        let ey = hy + if cat { 3.0 } else { 6.0 };
        if !cat {
            ell(dc, x(ex), y(ey + 13.0), 4.5 * k, 3.0 * k, ink.belly);
        }
        if shut {
            arc(dc, x(ex).round() as i32, y(ey).round() as i32, (7.0 * k).round() as i32, (6.0 * k).round() as i32, 200.0, 140.0, ink.ink, (ink.w(2.6)).round() as i32);
        } else if blink > 0.85 {
            arc(dc, x(ex).round() as i32, y(ey + 2.0).round() as i32, (7.0 * k).round() as i32, (5.0 * k).round() as i32, 20.0, 140.0, ink.ink, (ink.w(2.6)).round() as i32);
        } else {
            // the lid carries the emotion, as in profile
            let lid = match emotion {
                Emotion::Angry => 0.55,
                Emotion::Annoyed => 0.5,
                Emotion::Sulky => 0.72,
                Emotion::Sleepy => 0.45,
                Emotion::Hungry => 1.12,
                _ => 1.0,
            };
            let (erx, ery) = if cat { (7.0, (8.5 * (1.0 - blink) + 0.8) * lid) } else { (6.0, (7.0 * (1.0 - blink) + 0.8) * lid) };
            let iris = if cat { rgb(214, 154, 44) } else { rgb(40, 28, 22) };
            ell_o(dc, x(ex), y(ey), erx * k, ery * k, iris, ink.line, ink.w(1.3));
            let (ox, oy) = (look.0 * 2.0, look.1 * 2.0);
            if cat {
                ell(dc, x(ex + ox), y(ey - oy), 2.1 * k, ery * 0.78 * k, rgb(30, 24, 20));
            }
            ell(dc, x(ex + ox + 2.4), y(ey - oy + ery * 0.42), 1.7 * k, 1.7 * k, rgb(255, 255, 255));
            if cat {
                arc(dc, x(ex).round() as i32, y(ey + 1.0).round() as i32, (8.5 * k).round() as i32, (9.5 * k).round() as i32, 200.0, 140.0, ink.line, (ink.w(2.2)).round() as i32);
            }
        }
        // brows: slashing in angry, flat annoyed, inner ends up sulky
        match emotion {
            Emotion::Angry => tube(dc, &[p(ex - side * 9.0, ey + 13.0), p(ex + side * 7.0, ey + 7.0)], ink.ink, ink.w(4.0)),
            Emotion::Annoyed => tube(dc, &[p(ex - 8.0, ey + 10.0), p(ex + 8.0, ey + 10.0)], ink.ink, ink.w(3.2)),
            Emotion::Sulky => tube(dc, &[p(ex - side * 8.0, ey + 13.0), p(ex + side * 8.0, ey + 8.0)], ink.ink, ink.w(3.2)),
            _ => {}
        }
    }

    // muzzle, nose, mouth, whiskers
    if cat {
        ell(dc, x(fx - 8.0), y(hy - 15.0), 10.5 * k, 7.5 * k, ink.belly);
        ell(dc, x(fx + 8.0), y(hy - 15.0), 10.5 * k, 7.5 * k, ink.belly);
        shape_o(dc, &[p(fx - 6.0, hy - 9.0), p(fx + 6.0, hy - 9.0), p(fx, hy - 16.0)], rgb(232, 110, 130), ink.line, ink.w(1.2));
        for side in [-1.0f32, 1.0] {
            for dy in [-5.0f32, 0.0, 5.0] {
                tube(dc, &bez2(p(fx + side * 13.0, hy - 13.0 - dy * 0.5), p(fx + side * 30.0, hy - 11.0 - dy), p(fx + side * 44.0, hy - 9.0 - dy * 1.7)), mix(ink.ink, ink.fur, 0.35), ink.w(1.5));
            }
        }
    } else {
        ell_o(dc, x(fx), y(hy - 16.0), 19.0 * k, 14.0 * k, ink.belly, ink.line, ink.w(1.2));
        ell(dc, x(fx), y(hy - 8.0), 9.5 * k, 7.0 * k, rgb(52, 40, 36));
        ell(dc, x(fx - 3.0), y(hy - 5.5), 3.0 * k, 2.0 * k, rgb(255, 255, 255));
    }
    match pose {
        Pose::Angry => {
            ell(dc, x(fx), y(hy - 26.0), 8.0 * k, 6.0 * k, rgb(120, 52, 52));
            shape(dc, &[p(fx - 6.0, hy - 21.0), p(fx - 2.0, hy - 21.0), p(fx - 4.0, hy - 27.0)], rgb(255, 255, 255));
            shape(dc, &[p(fx + 2.0, hy - 21.0), p(fx + 6.0, hy - 21.0), p(fx + 4.0, hy - 27.0)], rgb(255, 255, 255));
            // the anger vein, and steam at both ears
            for (dx, dy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                ring(dc, x(38.0 + dx * 5.0).round() as i32, y(hy + 32.0 - dy * 5.0).round() as i32, (5.0 * k).round() as i32, (5.0 * k).round() as i32, rgb(232, 72, 72), (ink.w(3.0)).round() as i32);
            }
            for side in [-1.0f32, 1.0] {
                let puff = ((now / 300) % 2) as f32;
                ell(dc, x(side * (44.0 + puff * 4.0)), y(hy + 28.0 + puff * 5.0), 6.0 * k, 6.0 * k, mix(ink.belly, ink.ink, 0.25));
            }
        }
        Pose::Yawn => {
            let open = ((now % 1_800) as f32 / 1_800.0 * std::f32::consts::PI).sin();
            ell(dc, x(fx), y(hy - 22.0 - open * 4.0), 7.0 * k, (2.0 + open * 6.0) * k, rgb(140, 70, 70));
            ell(dc, x(fx), y(hy - 24.0 - open * 5.0), 5.0 * k, (1.5 + open * 3.0) * k, ink.pink);
        }
        Pose::Eat => {
            ell(dc, x(fx), y(hy - 23.0), 6.0 * k, 4.0 * k, rgb(140, 70, 70));
        }
        _ => {
            if emotion == Emotion::Sulky {
                // a small pout, turned away with the face
                arc(dc, x(fx).round() as i32, y(hy - 27.0).round() as i32, (6.0 * k).round() as i32, (5.0 * k).round() as i32, 200.0, 140.0, ink.ink, (ink.w(2.4)).round() as i32);
            } else if emotion == Emotion::Hungry {
                ell_o(dc, x(fx), y(hy - 24.0), 4.5 * k, 5.5 * k, rgb(120, 52, 52), ink.line, ink.w(1.2));
            } else if emotion == Emotion::Annoyed || mood == Mood::Hungry || mood == Mood::Bored {
                tube(dc, &[p(fx - 7.0, hy - 24.0), p(fx + 7.0, hy - 24.0)], ink.ink, ink.w(2.6));
            } else {
                arc(dc, x(fx - 5.5).round() as i32, y(hy - 15.0).round() as i32, (5.5 * k).round() as i32, (5.0 * k).round() as i32, 15.0, 150.0, ink.ink, (ink.w(2.0)).round() as i32);
                arc(dc, x(fx + 5.5).round() as i32, y(hy - 15.0).round() as i32, (5.5 * k).round() as i32, (5.0 * k).round() as i32, 15.0, 150.0, ink.ink, (ink.w(2.0)).round() as i32);
                if !cat && matches!(emotion, Emotion::Happy | Emotion::Content) {
                    // the dog's tongue hangs out when it is content
                    let tongue = join(vec![
                        bez2(p(fx - 7.0, hy - 23.0), p(fx - 7.0, hy - 36.0), p(fx, hy - 38.0)),
                        bez2(p(fx, hy - 38.0), p(fx + 7.0, hy - 36.0), p(fx + 7.0, hy - 23.0)),
                    ]);
                    shape_o(dc, &tongue, rgb(240, 130, 150), ink.line, ink.w(1.2));
                    tube(dc, &[p(fx, hy - 26.0), p(fx, hy - 35.0)], rgb(205, 95, 118), ink.w(1.6));
                }
            }
        }
    }
    pet_accessory(dc, ink, accessory, px, py, hy, fx);
}

/// The curled-up sleeping pet, head resting on its paws, tail wrapped
/// round the front. Returns the head centre for the rising Z letters.
unsafe fn pet_sleep(dc: HDC, ink: &PetInk, species: Species, px: f32, py: f32, breath: f32, accessory: Accessory) -> Pt {
    let k = ink.k;
    let x = |v: f32| px + v * k;
    let y = |v: f32| py - v * k;
    let p = |dx: f32, up: f32| (x(dx), y(up));
    let cat = species == Species::Cat;
    let rise = breath * 2.0;
    ell_o(dc, x(0.0), y(27.0 + rise * 0.4), 63.0 * k, (30.0 + rise * 0.4) * k, ink.fur, ink.line, ink.w(1.6));
    if cat {
        for i in 0..3 {
            let dx = -6.0 + i as f32 * 24.0;
            tube(dc, &bez2(p(dx, 54.0 - i as f32 * 3.0 + rise), p(dx + 5.0, 44.0), p(dx + 3.0, 36.0)), ink.dark, ink.w(4.5));
        }
    } else {
        ell(dc, x(26.0), y(40.0), 15.0 * k, 12.0 * k, ink.dark);
    }
    arc(dc, x(34.0).round() as i32, y(30.0).round() as i32, (26.0 * k).round() as i32, (24.0 * k).round() as i32, 300.0, 170.0, ink.line, (ink.w(1.8)).round() as i32);
    // tail wraps the front, tip by the nose
    let pts = join(vec![
        bez3(p(56.0, 20.0), p(62.0, 4.0), p(30.0, 2.0), p(-6.0, 4.0)),
        bez3(p(-6.0, 4.0), p(-34.0, 5.0), p(-52.0, 10.0), p(-56.0, 20.0)),
    ]);
    tube(dc, &pts, ink.line, ink.w(14.5));
    tube(dc, &pts, ink.fur, ink.w(12.0));
    if cat {
        for t in [0.3f32, 0.5, 0.7, 0.88] {
            let (rx, ry) = pts[(t * (pts.len() - 1) as f32) as usize];
            tube(dc, &[(rx - k, ry - 6.0 * k), (rx + k, ry + 5.0 * k)], ink.dark, ink.w(4.0));
        }
    }
    ell_o(dc, x(-22.0), y(8.0), 20.0 * k, 7.0 * k, ink.light, ink.line, ink.w(1.6)); // front paws
    let (hx, hy) = (-40.0, 30.0 + rise * 0.5);
    if cat {
        shape_o(dc, &[p(hx + 6.0, hy + 18.0), p(hx + 20.0, hy + 14.0), p(hx + 14.0, hy + 32.0)], ink.dark, ink.line, ink.w(1.6)); // far ear
        shape_o(dc, &[p(hx - 20.0, hy + 12.0), p(hx - 2.0, hy + 18.0), p(hx - 16.0, hy + 38.0)], ink.fur, ink.line, ink.w(1.6));
        shape(dc, &[p(hx - 15.0, hy + 16.0), p(hx - 5.0, hy + 19.0), p(hx - 14.0, hy + 31.0)], ink.pink);
    }
    ell_o(dc, x(hx), y(hy), 27.0 * k, 22.0 * k, ink.fur, ink.line, ink.w(1.6));
    if cat {
        ell(dc, x(hx - 20.0), y(hy - 8.0), 9.0 * k, 6.5 * k, ink.belly);
        shape(dc, &[p(hx - 27.0, hy - 4.0), p(hx - 19.0, hy - 4.0), p(hx - 23.0, hy - 10.0)], rgb(232, 110, 130));
        for dy in [-3.0f32, 1.0] {
            tube(dc, &bez2(p(hx - 18.0, hy - 9.0 - dy), p(hx - 32.0, hy - 9.0 - dy * 1.6), p(hx - 44.0, hy - 8.0 - dy * 2.2)), mix(ink.ink, ink.fur, 0.35), ink.w(1.5));
        }
    } else {
        rell(dc, x(hx - 14.0), y(hy + 2.0), 11.0 * k, 24.0 * k, -14.0, ink.dark, ink.line, ink.w(1.6));
        ell_o(dc, x(hx - 20.0), y(hy - 8.0), 14.0 * k, 9.0 * k, ink.belly, ink.line, ink.w(1.2));
        ell(dc, x(hx - 32.0), y(hy - 5.0), 6.5 * k, 5.5 * k, rgb(52, 40, 36));
    }
    arc(dc, x(hx - 8.0).round() as i32, y(hy + 2.0).round() as i32, (7.0 * k).round() as i32, (5.5 * k).round() as i32, 15.0, 150.0, ink.ink, (ink.w(2.4)).round() as i32);
    pet_accessory(dc, ink, accessory, x(hx), py, hy, 0.0);
    p(hx, hy)
}

/// Front down, rump up, tail high: the whole body lengthens.
unsafe fn pet_stretch(dc: HDC, ink: &PetInk, species: Species, px: f32, py: f32, sway: f32, accessory: Accessory) {
    let k = ink.k;
    let x = |v: f32| px + v * k;
    let y = |v: f32| py - v * k;
    let p = |dx: f32, up: f32| (x(dx), y(up));
    let cat = species == Species::Cat;
    let tail = bez3(p(-44.0, 62.0), p(-70.0, 78.0), p(-76.0 + sway * 6.0, 108.0), p(-60.0 + sway * 9.0, 122.0));
    tube(dc, &tail, ink.line, ink.w(13.5));
    tube(dc, &tail, if cat { ink.fur } else { ink.dark }, ink.w(11.0));
    if cat {
        for t in [0.5f32, 0.72, 0.9] {
            let (rx, ry) = tail[(t * (tail.len() - 1) as f32) as usize];
            tube(dc, &[(rx - 5.0 * k, ry - 2.0 * k), (rx + 5.0 * k, ry + 2.0 * k)], ink.dark, ink.w(3.6));
        }
    }
    tube(dc, &[p(-34.0, 40.0), p(-34.0, 8.0)], ink.dark, ink.w(13.0)); // far hind leg
    let body = join(vec![
        bez3(p(-50.0, 66.0), p(-44.0, 82.0), p(-10.0, 76.0), p(22.0, 56.0)),
        bez3(p(22.0, 56.0), p(44.0, 44.0), p(46.0, 30.0), p(30.0, 24.0)),
        bez3(p(30.0, 24.0), p(-6.0, 20.0), p(-38.0, 30.0), p(-48.0, 48.0)),
        bez3(p(-48.0, 48.0), p(-52.0, 56.0), p(-52.0, 62.0), p(-50.0, 66.0)),
    ]);
    shape_o(dc, &body, ink.fur, ink.line, ink.w(1.6));
    if !cat {
        ell(dc, x(-24.0), y(56.0), 14.0 * k, 11.0 * k, ink.dark);
    }
    tube(dc, &[p(-40.0, 40.0), p(-40.0, 8.0)], ink.fur, ink.w(13.0));
    ell_o(dc, x(-38.0), y(5.0), 10.0 * k, 5.0 * k, ink.light, ink.line, ink.w(1.2));
    // front legs stretched forward along the ground
    for (dy, col) in [(7.0f32, ink.dark), (0.0, ink.fur)] {
        tube(dc, &[p(30.0, 30.0 - dy), p(62.0, 9.0 - dy * 0.4)], col, ink.w(11.0));
        ell_o(dc, x(68.0), y(6.0 - dy * 0.4), 10.0 * k, 5.0 * k, ink.light, ink.line, ink.w(1.2));
    }
    let (hx, hy) = (48.0, 48.0);
    if cat {
        shape_o(dc, &[p(hx - 14.0, hy + 10.0), p(hx + 2.0, hy + 15.0), p(hx - 8.0, hy + 34.0)], ink.fur, ink.line, ink.w(1.6));
        shape(dc, &[p(hx - 9.0, hy + 14.0), p(hx - 1.0, hy + 16.0), p(hx - 7.0, hy + 28.0)], ink.pink);
    }
    ell_o(dc, x(hx), y(hy), 22.0 * k, 19.0 * k, ink.fur, ink.line, ink.w(1.6));
    if cat {
        ell(dc, x(hx + 15.0), y(hy - 7.0), 11.0 * k, 8.0 * k, ink.belly);
        shape(dc, &[p(hx + 23.0, hy - 3.0), p(hx + 29.0, hy - 5.0), p(hx + 23.0, hy - 9.0)], rgb(232, 110, 130));
        for dy in [-3.0f32, 1.0, 5.0] {
            tube(dc, &bez2(p(hx + 18.0, hy - 8.0 - dy * 0.4), p(hx + 32.0, hy - 8.0 - dy), p(hx + 43.0, hy - 7.0 - dy * 1.5)), mix(ink.ink, ink.fur, 0.35), ink.w(1.5));
        }
    } else {
        rell(dc, x(hx - 10.0), y(hy + 2.0), 10.0 * k, 22.0 * k, 12.0, ink.dark, ink.line, ink.w(1.6));
        ell_o(dc, x(hx + 16.0), y(hy - 7.0), 15.0 * k, 9.0 * k, ink.belly, ink.line, ink.w(1.2));
        ell(dc, x(hx + 30.0), y(hy - 3.0), 6.5 * k, 5.5 * k, rgb(52, 40, 36));
    }
    arc(dc, x(hx + 7.0).round() as i32, y(hy + 3.0).round() as i32, (6.0 * k).round() as i32, (5.0 * k).round() as i32, 200.0, 140.0, ink.ink, (ink.w(2.4)).round() as i32);
    pet_accessory(dc, ink, accessory, x(hx), py, hy, 0.0);
}

/// Bow, collar, scarf or glasses, placed from the head centre height.
unsafe fn pet_accessory(dc: HDC, ink: &PetInk, accessory: Accessory, px: f32, py: f32, hy: f32, fx: f32) {
    let k = ink.k;
    let x = |v: f32| px + v * k;
    let y = |v: f32| py - v * k;
    let p = |dx: f32, up: f32| (x(dx), y(up));
    match accessory {
        Accessory::None => {}
        Accessory::Bow => {
            let (bx, by) = (fx + 27.0, hy + 34.0);
            shape_o(dc, &[p(bx, by), p(bx - 16.0, by + 9.0), p(bx - 16.0, by - 9.0)], rgb(236, 72, 110), ink.line, ink.w(1.2));
            shape_o(dc, &[p(bx, by), p(bx + 16.0, by + 9.0), p(bx + 16.0, by - 9.0)], rgb(236, 72, 110), ink.line, ink.w(1.2));
            ell(dc, x(bx), y(by), 5.0 * k, 5.0 * k, rgb(200, 40, 84));
        }
        Accessory::Collar => {
            arc(dc, x(fx).round() as i32, y(hy - 14.0).round() as i32, (26.0 * k).round() as i32, (16.0 * k).round() as i32, 25.0, 130.0, rgb(220, 60, 60), (ink.w(7.0)).round() as i32);
            ell(dc, x(fx), y(hy - 31.0), 6.0 * k, 6.0 * k, rgb(245, 190, 60));
            ell(dc, x(fx), y(hy - 31.0), 2.0 * k, 2.0 * k, rgb(180, 130, 30));
        }
        Accessory::Scarf => {
            ell_o(dc, x(fx), y(hy - 29.0), 28.0 * k, 9.0 * k, ink.acc, ink.line, ink.w(1.2));
            shape_o(dc, &[p(fx + 12.0, hy - 32.0), p(fx + 26.0, hy - 32.0), p(fx + 26.0, hy - 58.0), p(fx + 12.0, hy - 58.0)], ink.acc, ink.line, ink.w(1.2));
            tube(dc, &[p(fx + 12.0, hy - 52.0), p(fx + 26.0, hy - 52.0)], mix(ink.acc, rgb(255, 255, 255), 0.4), ink.w(3.0));
        }
        Accessory::Glasses => {
            for side in [-1.0f32, 1.0] {
                ring(dc, x(fx + side * 15.0).round() as i32, y(hy + 4.0).round() as i32, (12.0 * k).round() as i32, (12.0 * k).round() as i32, ink.ink, (ink.w(3.0)).round() as i32);
            }
            tube(dc, &[p(fx - 3.0, hy + 7.0), p(fx + 3.0, hy + 7.0)], ink.ink, ink.w(3.0));
        }
    }
}

/// A small vector heart: two lobes over a point.
unsafe fn pet_heart(dc: HDC, x: i32, y: i32, r: i32, c: u32) {
    disc(dc, x - r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    disc(dc, x + r / 2, y - r / 3, (r * 2 / 3).max(2), c);
    poly(dc, &[(x - r, y - r / 4), (x + r, y - r / 4), (x, y + r)], c);
}

#[cfg(test)]
mod drag_tests {
    use super::*;

    #[test]
    fn pale_fur_reads_on_a_cream_card() {
        // Gerimis Cokelat: cream card, backdrop a light tan, the owner's
        // cream/white coat kept from the cat theme must not melt into it
        let backdrop = mix(rgb(247, 239, 227), rgb(169, 116, 63), 0.30);
        let dist = |a: u32, b: u32| {
            let d = |s: u32| ((a >> s) & 255) as f32 - ((b >> s) & 255) as f32;
            (d(0) * d(0) + d(8) * d(8) + d(16) * d(16)).sqrt()
        };
        // cream melts into the backdrop and steps away; white already
        // reads against the tinted panel and stays as chosen
        let cream = pet_fur_readable(rgb(240, 219, 178), backdrop);
        assert_ne!(cream, rgb(240, 219, 178), "cream coat stepped away");
        assert!(dist(cream, backdrop) >= 56.0, "silhouette reads");
        assert_eq!(pet_fur_readable(rgb(242, 242, 240), backdrop), rgb(242, 242, 240));
        // a coat that already contrasts is painted exactly as chosen:
        // ginger cat on Senja cream, brown dog on Gerimis cream, black anywhere light
        assert_eq!(pet_fur_readable(rgb(232, 145, 62), backdrop), rgb(232, 145, 62));
        assert_eq!(pet_fur_readable(rgb(146, 96, 62), backdrop), rgb(146, 96, 62));
        assert_eq!(pet_fur_readable(rgb(58, 58, 66), backdrop), rgb(58, 58, 66));
        // and a dark coat on a dark backdrop lightens instead
        let dark = mix(rgb(30, 32, 44), rgb(90, 90, 120), 0.30);
        assert_ne!(pet_fur_readable(rgb(58, 58, 66), dark), rgb(58, 58, 66));
    }

    #[test]
    fn pet_buttons_click_and_the_rest_drags() {
        PAINT_PCT.with(|v| v.set(100));
        let body = RECT { left: 14, right: 274, top: 42, bottom: 300 };
        let buttons = pet_buttons(body);
        // every button's centre is a click on that button (feed first)
        for (i, r) in buttons.iter().enumerate() {
            assert_eq!(pet_button_at(body, (r.left + r.right) / 2, (r.top + r.bottom) / 2), Some(i));
        }
        // the scene, the needs bars and the gaps between buttons drag
        assert_eq!(pet_button_at(body, 144, 100), None);
        assert_eq!(pet_button_at(body, 144, buttons[0].top - 1), None);
        assert_eq!(pet_button_at(body, buttons[0].right, (buttons[0].top + buttons[0].bottom) / 2), None);
        assert_eq!(pet_button_at(body, body.left - 1, buttons[0].top), None);
    }

    #[test]
    fn body_press_clicks_until_it_moves() {
        // a still or shaky press is the click (feed/skip); past the
        // threshold on either axis the body drags the card
        assert!(!drag_started(0, 0, 6));
        assert!(!drag_started(6, -6, 6));
        assert!(drag_started(7, 0, 6));
        assert!(drag_started(0, -7, 6));
        // the note: title and frame drag, the EDIT itself never does
        let edit = RECT { left: 20, top: 50, right: 252, bottom: 182 };
        assert!(note_drag_at(48, edit, 130, 24)); // title strip
        assert!(note_drag_at(48, edit, 10, 100)); // left frame
        assert!(note_drag_at(48, edit, 256, 100)); // right frame
        assert!(note_drag_at(48, edit, 130, 186)); // bottom frame
        assert!(!note_drag_at(48, edit, 130, 100)); // typing/selection
        assert!(!note_drag_at(48, edit, 20, 50)); // EDIT corner is EDIT
    }

    #[test]
    fn rescue_knows_a_card_off_every_monitor() {
        let mons = [[0, 0, 1920, 1080], [-1920, 0, 0, 1080]];
        assert!(rect_on_any_monitor(&mons, RECT { left: 100, right: 360, top: 100, bottom: 300 }));
        assert!(rect_on_any_monitor(&mons, RECT { left: -200, right: 60, top: 100, bottom: 300 })); // straddling the seam
        assert!(rect_on_any_monitor(&mons, RECT { left: 1900, right: 2160, top: 100, bottom: 300 })); // partly off still shows
        assert!(!rect_on_any_monitor(&mons, RECT { left: 2000, right: 2260, top: 100, bottom: 300 }));
        assert!(!rect_on_any_monitor(&mons, RECT { left: 100, right: 360, top: 1200, bottom: 1400 }));
        assert!(!rect_on_any_monitor(&[], RECT { left: 0, right: 10, top: 0, bottom: 10 }));
    }

    #[test]
    fn drop_monitor_is_the_largest_overlap() {
        let mons = [[0, 0, 1920, 1080], [1920, 0, 3840, 1080]];
        // mostly on the right monitor, centre still on the left one
        let r = RECT { left: 1700, right: 2100, top: 100, bottom: 400 };
        assert_eq!(drop_monitor(&mons, r), 0); // 220 px left vs 180 px right
        let r = RECT { left: 1800, right: 2200, top: 100, bottom: 400 };
        assert_eq!(drop_monitor(&mons, r), 1); // 120 px left vs 280 px right
        let r = RECT { left: -500, right: -100, top: 100, bottom: 400 };
        assert_eq!(drop_monitor(&mons, r), 0); // off every monitor: first, never a panic
    }

    #[test]
    fn back_buffer_remade_only_on_size_or_dpi_change() {
        assert!(buffer_rebuild(None, 300, 310, 96)); // first paint has no buffer yet
        assert!(!buffer_rebuild(Some((300, 310, 96)), 300, 310, 96)); // repaint reuses it
        assert!(buffer_rebuild(Some((300, 310, 96)), 375, 310, 96)); // card scaled
        assert!(buffer_rebuild(Some((300, 310, 96)), 300, 388, 96));
        assert!(buffer_rebuild(Some((300, 310, 96)), 300, 310, 120)); // moved to a denser monitor
    }

    #[test]
    fn identical_pet_frame_skips_its_blit_and_nothing_else_does() {
        let dirty = RECT { left: 14, top: 42, right: 286, bottom: 262 };
        let armed = Some(rect_tuple(dirty));
        let px = [0xFF11_2233u32; 300 * 310];
        let hash = frame_hash(&px, 300, dirty);
        // the alpha byte is not the picture: GDI leaving it 0 or 255 is one frame
        let px0 = [0x0011_2233u32; 300 * 310];
        assert_eq!(frame_hash(&px0, 300, dirty), hash);
        let mut moved = px;
        moved[100 * 300 + 100] = 0xFF44_5566;
        assert_ne!(frame_hash(&moved, 300, dirty), hash);
        // armed, same rect, same frame: skip
        assert!(skip_blit(armed, dirty, true, rect_tuple(dirty), hash, hash));
        // a frame that moved blits
        assert!(!skip_blit(armed, dirty, true, rect_tuple(dirty), hash, hash ^ 1));
        // an unarmed paint (apply, click, exposure) always blits
        assert!(!skip_blit(None, dirty, true, rect_tuple(dirty), hash, hash));
        // a merged or full rect is not the rect the timer armed
        let full = RECT { left: 0, top: 0, right: 300, bottom: 310 };
        assert!(!skip_blit(armed, full, true, rect_tuple(dirty), hash, hash));
        // no frame blitted yet, or the stored hash is another rect's
        assert!(!skip_blit(armed, dirty, false, rect_tuple(dirty), hash, hash));
        assert!(!skip_blit(armed, dirty, true, rect_tuple(full), hash, hash));
    }

    #[test]
    fn key_fringe_snaps_to_the_exact_key() {
        assert!(key_fringe(KEY));
        assert!(key_fringe(0x00E8_40D8)); // antialiased corner over magenta
        assert!(!key_fringe(0x00F5_E6C8)); // cream card surface
        assert!(!key_fringe(0x00D8_7A3A)); // orange fur: blue stays low
        assert!(!key_fringe(0x007A_4FD8)); // violet accent: red stays low
        let mut px = vec![0x00E8_40D8, 0x00F5_E6C8];
        scrub_key_fringe(&mut px, 2, RECT { left: 0, top: 0, right: 2, bottom: 1 });
        assert_eq!(px, vec![KEY, 0x00F5_E6C8]);
    }

    #[test]
    fn pet_timer_rate_follows_the_pet() {
        use winrust_common::pet::Act;
        assert_eq!(pet_interval(true, true), 1000); // hidden or fullscreen, whatever it does
        assert_eq!(pet_interval(true, false), 1000);
        assert_eq!(pet_interval(false, true), 50); // moving on screen
        assert_eq!(pet_interval(false, false), 250); // idle or asleep
        assert!(pet_moving(Act::Play, false));
        assert!(pet_moving(Act::Groom, false));
        assert!(pet_moving(Act::Angry, false));
        assert!(!pet_moving(Act::Idle, false)); // breath and blink at the idle rate
        assert!(!pet_moving(Act::Sleep, false));
        assert!(pet_moving(Act::Idle, true)); // pupils follow the hovering pointer
    }

    #[test]
    fn play_ball_rolls_on_the_ground_and_one_paw_reaches_it() {
        // centre: ball in front, no reach, both paws planted
        let (ball, body, reach) = play_ball(0.0);
        assert_eq!((ball, body, reach), (0.0, 0.0, 0.0));
        // quarter cycle: ball fully to one side, body leans after it,
        // reach is full and the batting paw (11+15=26 from centre,
        // body shifted 16) overlaps the ball edge (54-11=43)
        let (ball, body, reach) = play_ball(0.25);
        assert!((ball - 54.0).abs() < 0.01 && (body - 16.0).abs() < 0.01 && (reach - 1.0).abs() < 0.01);
        assert!(body + 26.0 + 11.0 >= ball - 11.0, "paw must touch the ball");
        let (ball, body, _) = play_ball(0.75);
        assert!(ball < -53.0 && body < -15.0, "and mirrors to the other side");
    }

    #[test]
    fn pet_tick_repaints_inside_the_card_only() {
        PAINT_PCT.with(|v| v.set(100));
        let body = RECT { left: 14, right: 286, top: 42, bottom: 300 };
        let dirty = pet_dirty_rect(body, (body.top - s(52)).max(0), pet_buttons(body)[0].top + s(4));
        // scene, name and bars repaint, ears and hearts above the body
        // included; the buttons below stay out of the tick's rect
        assert_eq!((dirty.left, dirty.right), (body.left, body.right));
        assert!(dirty.top < body.top);
        assert!(dirty.bottom < body.bottom);
        assert!(dirty.bottom > pet_buttons(body)[0].top);
        assert!(dirty.left >= 0 && dirty.top >= 0 && dirty.right <= 300 && dirty.bottom <= 310);
    }
}
