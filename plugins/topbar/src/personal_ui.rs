//! Personalisation wiring (common::personal): scheduled theme, mood profile, accent from the
//! wallpaper, hot corners and the panic button. Everything is opt-in through
//! %ProgramData%\WinRust\personal.txt; with no file (or every switch off) this module writes
//! nothing and only re-checks the file's mtime on its 30 s timer.
use super::*;
use std::time::SystemTime;
use winrust_common::personal::{self, BarEffect, Corner, HotCornerAction, MoodProfile, PersonalConfig, Rgb};

pub(super) const TICK_TIMER: usize = 47; // 41..46 are the dock width, previews, glass, edge, host and resume timers
pub(super) const CORNER_TIMER: usize = 48; // only runs while hot corners or the panic button are on

static PANIC_ON: AtomicBool = AtomicBool::new(false); // read by the keyboard hook (run.rs), which must not touch files
/// macOS overlay chords live only while their switch is on (hook thread: atomic only).
/// Bit 0 Mission Control, 1 Launchpad, 2 Spotlight.
pub(super) static MAC_KEYS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

struct State {
    cfg: PersonalConfig,
    mtime: Option<SystemTime>,
    loaded: bool,
    dark_applied: Option<bool>,             // the scheduled phase last put on screen
    profile_applied: Option<MoodProfile>,   // the mood profile last put on screen
    wallpaper_seen: Option<(PathBuf, Option<SystemTime>)>,
    corner: Option<(Corner, u64, bool)>,    // corner the pointer rests in, since when, already fired
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        cfg: PersonalConfig::default(),
        mtime: None,
        loaded: false,
        dark_applied: None,
        profile_applied: None,
        wallpaper_seen: None,
        corner: None,
    });
}

/// Re-reads personal.txt when its mtime moved (a deleted file is the all-off default again).
/// What was already applied is forgotten only when the switch that applied
/// it changed: an unrelated edit (a manual theme/accent/material choice
/// during a mood, say) must not make the next tick re-apply the mood or
/// the scheduled phase over the user's hand.
fn reload() -> bool {
    let path = i18n::style::data_file("personal.txt");
    let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    STATE.with_borrow_mut(|st| {
        if st.loaded && st.mtime == mtime {
            return false;
        }
        // bounded: a planted giant file is not read whole on the tick
        let text = path.as_ref().and_then(|p| {
            use std::io::Read;
            if std::fs::metadata(p).map_or(true, |m| !m.is_file() || m.len() > 1024 * 1024) {
                return None;
            }
            let mut t = String::new();
            std::fs::File::open(p).ok()?.take(1024 * 1024).read_to_string(&mut t).ok()?;
            Some(t)
        });
        let cfg = text.map_or_else(PersonalConfig::default, |t| PersonalConfig::from_text(&t));
        if !st.loaded || cfg.mood_profile != st.cfg.mood_profile {
            st.profile_applied = None;
        }
        if !st.loaded || !cfg.scheduled_theme || !st.cfg.scheduled_theme {
            st.dark_applied = None;
        }
        if !st.loaded || !cfg.accent_from_wallpaper || !st.cfg.accent_from_wallpaper {
            st.wallpaper_seen = None;
        }
        st.cfg = cfg;
        st.mtime = mtime;
        st.loaded = true;
        st.corner = None;
        PANIC_ON.store(st.cfg.panic_button, Relaxed);
        crate::perf::set_enabled(st.cfg.perf_log);
        MAC_KEYS.store(
            (st.cfg.macos_mission_control as u8) | (st.cfg.macos_launchpad as u8) << 1 | (st.cfg.macos_spotlight as u8) << 2,
            Relaxed,
        );
        true
    })
}

/// The taskbar material for the shell state paint is in: Start open wins,
/// then any open (not minimized) window, else the desktop. Returns the
/// effect with its background opacity and tint strength, percent.
pub(super) fn bar_effect(start_open: bool, window_open: bool) -> (BarEffect, u8, u8) {
    STATE.with_borrow(|st| {
        let effect = if start_open {
            st.cfg.bar_effect_start
        } else if window_open {
            st.cfg.bar_effect_window
        } else {
            st.cfg.bar_effect_desktop
        };
        (effect, st.cfg.bar_effect_opacity_pct, st.cfg.bar_tint_pct)
    })
}

/// Any state has an effect: the bar then needs per-pixel alpha even at
/// 100 % bar opacity, so apply_opacity asks this.
pub(super) fn any_bar_effect() -> bool {
    STATE.with_borrow(|st| st.cfg.bar_effect_desktop != BarEffect::Off || st.cfg.bar_effect_window != BarEffect::Off || st.cfg.bar_effect_start != BarEffect::Off)
}

/// Any state runs a live-glass effect (Blur/Acrylic): the pill then
/// carries its window region against the accent ghost. Read on
/// placement paths, so no whole-config clone.
pub(super) fn any_glass_effect() -> bool {
    STATE.with_borrow(|st| [st.cfg.bar_effect_desktop, st.cfg.bar_effect_window, st.cfg.bar_effect_start].iter().any(|e| matches!(e, BarEffect::Blur | BarEffect::Acrylic)))
}

pub(super) fn cfg() -> PersonalConfig {
    STATE.with_borrow(|st| st.cfg.clone())
}

/// The chosen taskbar structure (Fokus 1C): read on layout/paint paths,
/// so no whole-config clone for one Copy field.
pub(super) fn taskbar_type() -> personal::TaskbarType {
    STATE.with_borrow(|st| st.cfg.taskbar_type)
}

/// The template's wide search field (`search-pill`, Glass carries it):
/// read on layout paths, so no whole-config clone for one bool.
pub(super) fn search_pill() -> bool {
    STATE.with_borrow(|st| st.cfg.search_pill)
}

/// The menu bar switch alone: surfaces follow their own keys, never the
/// style or the taskbar type (the Glass leak Fokus 1C removes).
pub(super) fn menu_bar_on() -> bool {
    STATE.with_borrow(|st| st.cfg.macos_menu_bar)
}

/// The panic shortcut is live only while the user switched it on (hook thread: atomic only).
pub(super) fn panic_on() -> bool {
    PANIC_ON.load(Relaxed)
}

/// Folder stacks for mac.rs: the configured folders that exist (first four), or
/// Downloads when none are configured. Empty while stacks are switched off,
/// and outside taskbar type A: the wide dock and the strip have no stack
/// cells, so the switch honestly does nothing there (Settings says so).
pub(super) fn stack_folders() -> Vec<PathBuf> {
    let cfg = cfg();
    if !cfg.macos_dock_stacks || cfg.taskbar_type != personal::TaskbarType::DockMenu {
        return Vec::new();
    }
    let mut folders: Vec<PathBuf> = cfg.stack_folders.iter().map(PathBuf::from).filter(|f| f.is_dir()).take(4).collect();
    if folders.is_empty() {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let downloads = PathBuf::from(home).join("Downloads");
            if downloads.is_dir() {
                folders.push(downloads);
            }
        }
    }
    folders
}

/// One key set in personal.txt text, every other line kept verbatim:
/// the model does not carry every key in the file (pet-*, island-tabs,
/// dock-*, retro-*, a newer build's keys), so a whole-file round trip
/// through it would delete choices it never owned.
fn set_personal_line(text: &str, key: &str, value: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        if line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key)) {
            if !done {
                out.push_str(&format!("{key}={value}\n"));
                done = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !done {
        out.push_str(&format!("{key}={value}\n"));
    }
    out
}

/// A desktop widget's own Hide menu: clears its personal switch in
/// personal.txt, one line only, so every other choice in the file —
/// theme, profile, pet, island tabs, unknown keys — survives exactly.
pub(super) fn hide_widget(kind: crate::widgetcfg::DeskWidget) {
    use crate::widgetcfg::DeskWidget;
    if kind == DeskWidget::Pet {
        return; // the pet's switch is its own pet-* keys; desk.rs clears those
    }
    let _ = reload();
    let cfg = cfg();
    let on = match kind {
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
        DeskWidget::Pet => return,
    };
    if !on {
        return;
    }
    if let Some(path) = i18n::style::data_file("personal.txt") {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let key = format!("widget-{}", kind.name());
        let written = set_personal_line(&text, &key, "0");
        if std::fs::write(&path, &written).is_ok() {
            STATE.with_borrow_mut(|st| {
                // in-memory model only; the file keeps every line, and
                // the applied markers stay, so hiding a widget during a
                // mood does not re-apply the mood over manual edits
                st.cfg = PersonalConfig::from_text(&written);
                st.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                st.loaded = true;
            });
            unsafe { desk::sync() };
        }
    }
}

/// Dock magnification for mac.rs: (max scale, radius px), None while switched off.
pub(super) fn magnification() -> Option<(f32, f32)> {
    STATE.with_borrow(|st| st.cfg.macos_dock_magnification.then(|| (st.cfg.dock_max_scale_pct as f32 / 100.0, st.cfg.dock_radius_px as f32)))
}

/// Enlarge-in-place magnification (neighbours stay) vs the wave.
pub(super) fn magnification_inplace() -> bool {
    STATE.with_borrow(|st| st.cfg.macos_dock_magnification && st.cfg.dock_magnification_inplace)
}

/// Writes `accent=RRGGBB` into colors.txt, keeping every other line (the oxid-settings
/// write_accent pattern), and tells the other windows. Already that colour: no write at all.
fn write_accent(c: Rgb) {
    let Some(p) = i18n::style::data_file("colors.txt") else { return };
    let old = std::fs::read_to_string(&p).unwrap_or_default();
    let want = format!("accent={:02X}{:02X}{:02X}", c.r, c.g, c.b);
    if old.lines().any(|l| l.trim().eq_ignore_ascii_case(&want)) {
        return;
    }
    let mut lines: Vec<String> = old.lines().filter(|l| !l.trim_start().starts_with("accent=") && !l.trim().is_empty()).map(str::to_string).collect();
    lines.push(want);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&p, lines.join("\n") + "\n").is_ok() {
        i18n::style::broadcast();
    }
}

/// The scheduled phase's theme: light is the glass look the schedule
/// has always applied, dark the forest one.
fn scheduled_theme_id(dark: bool) -> &'static str {
    if dark { "hutan-lumut" } else { "glass-terang" }
}

/// A mood profile's theme, the same ids Settings' mood template applies
/// (light moods the solid mint-segar, dark moods hutan-lumut): laying
/// the preset over the template must change nothing, and a mood must
/// never force glass — not the glass theme, style, opacity or icons.
fn mood_theme_id(dark: bool) -> &'static str {
    if dark { "hutan-lumut" } else { "mint-segar" }
}

fn apply_theme_id(id: &str) {
    if let Some(t) = i18n::theme_file::builtin(id) {
        let _ = i18n::theme_file::apply(&format!("builtin:{id}"), &t);
    }
}

fn apply_theme(dark: bool) {
    apply_theme_id(scheduled_theme_id(dark));
}

/// The mood half of the tick: the mood's own theme, then flat icons
/// (hutan-lumut's file names the glass set; the mood template settles
/// flat, and this must not undo it or profile-off would keep glass as
/// a supposed manual edit).
fn apply_mood_theme(dark: bool) {
    apply_theme_id(mood_theme_id(dark));
    let _ = winrust_common::icons::try_set_variant(0);
}

unsafe fn now_minute() -> u32 {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    t.wHour as u32 * 60 + t.wMinute as u32
}

/// The current wallpaper file (SPI_GETDESKWALLPAPER; Windows' transcoded copy as the fallback,
/// as oxid-settings reads it), None when there is none.
unsafe fn wallpaper_path() -> Option<PathBuf> {
    let mut buf = [0u16; 520];
    SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as _, 0);
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let path = String::from_utf16_lossy(&buf[..n]);
    if !path.is_empty() && PathBuf::from(&path).is_file() {
        return Some(PathBuf::from(path));
    }
    let fallback = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    fallback.is_file().then_some(fallback)
}

/// A grid of sampled pixels from an image file, decoded by GDI+ (lock bits, 32bpp ARGB).
unsafe fn sample_pixels(path: &std::path::Path) -> Option<Vec<Rgb>> {
    use windows_sys::Win32::Graphics::GdiPlus::{
        BitmapData, GdipBitmapLockBits, GdipBitmapUnlockBits, GdipCreateBitmapFromFile, GdipDisposeImage, GdipGetImageHeight, GdipGetImageWidth, GpBitmap, GpImage, ImageLockModeRead,
        Rect as GpRect,
    };
    let mut bmp: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut bmp) != 0 || bmp.is_null() {
        return None;
    }
    let (mut w, mut h) = (0u32, 0u32);
    GdipGetImageWidth(bmp as *mut GpImage, &mut w);
    GdipGetImageHeight(bmp as *mut GpImage, &mut h);
    let mut pixels = Vec::new();
    if w > 0 && h > 0 {
        let rect = GpRect { X: 0, Y: 0, Width: w as i32, Height: h as i32 };
        let mut data: BitmapData = zeroed();
        // PixelFormat32bppARGB, the same constant mac.rs uses for icon bitmaps
        if GdipBitmapLockBits(bmp, &rect, ImageLockModeRead as u32, 0x0026_200A, &mut data) == 0 && !data.Scan0.is_null() {
            let (sx, sy) = ((w / 48).max(1), (h / 27).max(1));
            let mut y = sy / 2;
            while y < h {
                let row = (data.Scan0 as *const u8).offset(y as isize * data.Stride as isize);
                let mut x = sx / 2;
                while x < w {
                    let px = *(row.add(x as usize * 4) as *const u32); // ARGB
                    if px >> 24 >= 128 {
                        pixels.push(Rgb::new((px >> 16) as u8, (px >> 8) as u8, px as u8));
                    }
                    x += sx;
                }
                y += sy;
            }
            GdipBitmapUnlockBits(bmp, &mut data);
        }
    }
    GdipDisposeImage(bmp as *mut GpImage);
    (!pixels.is_empty()).then_some(pixels)
}

/// Accent from the wallpaper, only when the wallpaper file (path or mtime) actually changed.
unsafe fn wallpaper_accent() {
    let Some(path) = wallpaper_path() else { return };
    let key = (path.clone(), std::fs::metadata(&path).and_then(|m| m.modified()).ok());
    if STATE.with_borrow(|st| st.wallpaper_seen.as_ref() == Some(&key)) {
        return;
    }
    STATE.with_borrow_mut(|st| st.wallpaper_seen = Some(key)); // marked before decoding: a broken file is not retried every tick
    let Some(pixels) = sample_pixels(&path) else { return };
    if let Some(accent) = personal::accent_from_pixels(&pixels, 4) {
        write_accent(personal::readable_accent(accent, Rgb::from_colorref(pal().bg), 0.3));
    }
}

thread_local! {
    static GLOW_CACHE: RefCell<Option<((PathBuf, Option<SystemTime>), Option<u32>)>> = const { RefCell::new(None) };
}

/// The wallpaper's dominant colour as a COLORREF, sampled only when the
/// wallpaper file (path or mtime) changed. Called only while the dock
/// glow is on, so off means zero sampling.
pub(super) fn wallpaper_dominant() -> Option<u32> {
    let path = unsafe { wallpaper_path() }?;
    let key = (path.clone(), std::fs::metadata(&path).and_then(|m| m.modified()).ok());
    GLOW_CACHE.with_borrow_mut(|slot| {
        if let Some((was, col)) = slot.as_ref() {
            if *was == key {
                return *col;
            }
        }
        let col = unsafe { sample_pixels(&path) }
            .and_then(|px| personal::accent_from_pixels(&px, 4))
            .map(|rgb| rgb.to_colorref());
        *slot = Some((key, col));
        col
    })
}

/// Loads personal.txt into the cache without applying anything, so the
/// bar's first place() already uses the real taskbar type/material/menu
/// switches instead of the all-default config (and then re-placing after
/// init, run177's invisible/wrong-shape first bar). Applying stays in
/// `init`/`tick`, once the bar window exists in its final place.
pub(super) fn preload() {
    let _ = reload();
}

/// Starts the personalisation timers and applies whatever is switched on right away.
pub(super) unsafe fn init(hwnd: HWND) {
    tick(hwnd);
    SetTimer(hwnd, TICK_TIMER, 5_000, None); // one mtime check: a Settings toggle lands within seconds
}

/// Every 5 s: reload the config if it changed, then put the switched-on choices on screen.
/// Each feature writes only when its phase/profile/wallpaper actually changed.
pub(super) unsafe fn tick(hwnd: HWND) {
    crate::perf::tick(); // one atomic load while measurement logging is off
    // Settings presets write the island's option files and broadcast the style change,
    // which lands here: the island follows at once (and this 5 s tick is the safety net)
    if crate::reload_island_opts() {
        crate::island::update();
        InvalidateRect(hwnd, null(), 0); // the indicator / fit choice may have moved with it
    }
    let shape_before = (taskbar_type(), menu_bar_on());
    if reload() {
        // a Settings toggle lands now, not at the next repaint: the bar
        // material and the desk cards follow the file that just changed
        crate::settings::apply_opacity(hwnd);
        InvalidateRect(hwnd, null(), 0);
        if shape_before != (taskbar_type(), menu_bar_on()) {
            // the bar's shape or the reserved top strip moved: re-place
            // now (size, work area, second bars), not at some later tick
            place(hwnd);
        }
    }
    let cfg = cfg();
    if cfg.scheduled_theme {
        let dark = cfg.schedule.dark_at(now_minute());
        if STATE.with_borrow(|st| st.dark_applied) != Some(dark) {
            apply_theme(dark);
            STATE.with_borrow_mut(|st| st.dark_applied = Some(dark));
        }
    }
    match cfg.effective_preset() {
        Some(preset) => {
            if STATE.with_borrow(|st| st.profile_applied) != cfg.mood_profile {
                if !cfg.scheduled_theme {
                    apply_mood_theme(preset.dark);
                }
                write_accent(preset.accent);
                STATE.with_borrow_mut(|st| st.profile_applied = cfg.mood_profile);
            }
        }
        None => STATE.with_borrow_mut(|st| st.profile_applied = None),
    }
    if cfg.accent_from_wallpaper {
        wallpaper_accent();
    }
    if cfg.hot_corners || cfg.panic_button {
        SetTimer(hwnd, CORNER_TIMER, 200, None);
    } else {
        KillTimer(hwnd, CORNER_TIMER);
        STATE.with_borrow_mut(|st| st.corner = None);
    }
    // macOS surfaces + glass widgets follow the same config; each builds its window
    // only while switched on and destroys it when switched off (macui::sync, desk::sync)
    macui::sync(&cfg);
    desk::sync_if_changed();
    crate::widgetfree_ui::sync_if_changed();
    crate::pet_roam::sync();
    crate::morphbar::sync();
}

/// The 200 ms corner watch, running only while hot corners or the panic button are on.
/// A corner fires once after the pointer rests in it ~350 ms, then not again until it leaves.
pub(super) unsafe fn corner_tick(hwnd: HWND) {
    let _ = reload(); // switching the feature off stops this timer within one tick, not 30 s
    let cfg = cfg();
    if !cfg.hot_corners && !cfg.panic_button {
        KillTimer(hwnd, CORNER_TIMER);
        STATE.with_borrow_mut(|st| st.corner = None);
        return;
    }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // the monitor the pointer is on: every monitor has its own four corners
    let mon = crate::appmenu::monitors()
        .into_iter()
        .find(|m| pt.x >= m[0] && pt.x < m[2] && pt.y >= m[1] && pt.y < m[3])
        .unwrap_or([0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)]);
    let screen = personal::Rect::new(mon[0], mon[1], mon[2] - mon[0], mon[3] - mon[1]);
    let at = if FULLSCREEN.load(Relaxed) {
        None // a film/game owns the corners; nothing fires over it
    } else {
        personal::hot_corner_at(pt.x, pt.y, screen, cfg.hot_corner_margin.max(1))
    };
    let now = now_ms();
    let fire = STATE.with_borrow_mut(|st| match (at, st.corner) {
        (None, _) => {
            st.corner = None;
            None
        }
        (Some(c), Some((held, since, fired))) if held == c => {
            if !fired && now.saturating_sub(since) >= 350 {
                st.corner = Some((c, since, true));
                Some(c)
            } else {
                None
            }
        }
        (Some(c), _) => {
            st.corner = Some((c, now, false));
            None
        }
    });
    // each corner does what Settings assigned to it; a macOS action also needs its own
    // switch, and the panic button alone still arms the bottom-right desktop toggle
    if let Some(corner) = fire {
        let action = if cfg.hot_corners {
            cfg.hot_corner_action(corner)
        } else if corner == Corner::BottomRight && cfg.panic_button {
            HotCornerAction::Desktop
        } else {
            HotCornerAction::Off
        };
        match action {
            HotCornerAction::Off => {}
            HotCornerAction::Desktop => winrust_common::desktop::toggle(),
            HotCornerAction::Settings => match winrust_settings().map(|exe| i18n::launch::program(&exe.to_string_lossy())) {
                Some(true) => {}
                _ => bar_settings(),
            },
            HotCornerAction::Start => fly::toggle(fly::Kind::Start),
            HotCornerAction::MissionControl if cfg.macos_mission_control => macui::toggle_mission(),
            HotCornerAction::Launchpad if cfg.macos_launchpad => macui::toggle_launchpad(),
            HotCornerAction::Spotlight if cfg.macos_spotlight => macui::toggle_spotlight(),
            HotCornerAction::StageManager if cfg.macos_stage_manager => macui::toggle_stage(),
            _ => {}
        }
    }
}

/// Whether the shared look files moved since the last check (style, edge,
/// sizes, auto-hide, floating, alignment, cartoon theme): the 1 s tick's
/// safety net for a broadcast that could not reach this elevated bar.
/// The cartoon id is part of the look, not just paint: applying a pet
/// theme changes the reserved strip, so a palette-only change (same
/// style and switches) must still settle and re-place the bar instead
/// of waiting for the user to toggle Floating off and on. Each getter
/// re-reads its file at most once a second, so this costs no extra disk.
pub(super) fn look_changed() -> bool {
    use i18n::style as st;
    thread_local! {
        static LAST: std::cell::Cell<Option<(st::Style, st::Side, u8, u8, st::AutoHide, bool, bool, bool, Option<&'static str>)>> = const { std::cell::Cell::new(None) };
    }
    let now = (st::style(), st::side(), st::bar_size(), st::icon_size(), st::autohide_mode(), st::floating(), st::align_left(), st::start_left(), st::active_cartoon().map(|t| t.id));
    LAST.with(|last| {
        let changed = last.get().is_some_and(|was| was != now);
        last.set(Some(now));
        changed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mood_theme_is_never_the_glass_theme() {
        // the same ids Settings' mood template applies, so the tick
        // laying the preset over it changes nothing; the scheduled
        // phase keeps its own glass light theme
        assert_eq!(mood_theme_id(false), "mint-segar");
        assert_eq!(mood_theme_id(true), "hutan-lumut");
        assert_eq!(scheduled_theme_id(false), "glass-terang");
        assert_eq!(scheduled_theme_id(true), "hutan-lumut");
        for dark in [false, true] {
            let t = i18n::theme_file::builtin(mood_theme_id(dark)).expect("mood theme exists");
            assert_eq!(t.bar_style, i18n::style::Style::Normal, "mood style is solid, never glass");
            assert_eq!(t.opacity, 94);
        }
    }

    #[test]
    fn hiding_a_widget_keeps_every_other_line() {
        let text = "mood-profile=kerja\npet-enabled=1\nisland-tabs=1\nwidget-clock=1\nwidget-clock=1\nretro=meadow\nfuture-key=keep\n";
        let out = set_personal_line(text, "widget-clock", "0");
        assert_eq!(
            out,
            "mood-profile=kerja\npet-enabled=1\nisland-tabs=1\nwidget-clock=0\nretro=meadow\nfuture-key=keep\n"
        );
        // a key that was absent is appended, nothing else moves
        assert_eq!(set_personal_line("pet-enabled=1\n", "widget-music", "0"), "pet-enabled=1\nwidget-music=0\n");
    }
}
