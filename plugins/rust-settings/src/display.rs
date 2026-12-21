//! Displays: resolution, refresh rate, orientation through ChangeDisplaySettingsExW, scale and HDR through DisplayConfig, and the
//! multi-display parts (which display the rows act on, extend/duplicate/one screen only, which display is the main one).
//! A change is applied as a temporary mode first (CDS_FULLSCREEN: not saved, undone when the process ends); the caller keeps it
//! with `apply(.., true)` after the user confirms, or goes back with `revert()` (which also undoes a screen-mode change).
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    pub hz: u32,
}

thread_local! {
    static SEL: Cell<usize> = const { Cell::new(0) }; // which attached display the rows act on
    static PREV_TOPO: Cell<Option<i32>> = const { Cell::new(None) }; // the screen mode before a change that is not confirmed yet
    static PREV_SCALE: Cell<Option<i32>> = const { Cell::new(None) }; // the scale step before an unconfirmed scale change
}

type Name = [u16; 32];

/// Every display attached to the desktop: its GDI name and whether it is the main one.
fn attached() -> Vec<(Name, bool)> {
    let mut out = vec![];
    for i in 0..64 { // bounded: a driver that never says "no more" must not hang the page
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(null(), i, &mut dd, 0) } == 0 {
            break;
        }
        if dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0 {
            out.push((dd.DeviceName, dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0));
        }
    }
    out
}

/// The selected display (the first one when the selection points past the last, e.g. after unplugging).
fn selected() -> Option<(Name, bool)> {
    let a = attached();
    let n = a.len();
    a.into_iter().nth(SEL.get() % n.max(1))
}

/// Name for the Win32 calls: None (= the main display) for the main one, so a single-display PC behaves exactly as before.
fn dev() -> Option<Name> {
    selected().filter(|s| !s.1).map(|s| s.0)
}

fn dev_ptr(n: &Option<Name>) -> *const u16 {
    n.as_ref().map_or(null(), |n| n.as_ptr())
}

fn name_text(n: &[u16]) -> String {
    String::from_utf16_lossy(n).trim_end_matches('\0').to_string()
}

/// (number of the selected display, how many there are, its name, is it the main one)
pub fn monitor_info() -> Option<(usize, usize, String, bool)> {
    let total = attached().len();
    let (name, primary) = selected()?;
    let label = selected_path().and_then(|p| friendly_name(&p)).unwrap_or_default();
    // no EDID name (a laptop's own panel often has none): a plain name instead of "\\.\DISPLAY1"
    let fallback = || if primary && total == 1 { winrust_common::t!("Встроенный экран", "Built-in display", ja: "内蔵ディスプレイ", pt: "Tela integrada", zh: "内置显示器", es: "Pantalla integrada", de: "Integrierter Bildschirm", fr: "Écran intégré", tr: "Yerleşik ekran", tw: "內建顯示器").to_string() } else { winrust_common::tf!("Дисплей {}", "Display {}", ja: "ディスプレイ {}", pt: "Tela {}", zh: "显示器 {}", es: "Pantalla {}", de: "Bildschirm {}", fr: "Écran {}", tr: "Ekran {}", tw: "顯示器 {}", name_text(&name).trim_start_matches(r"\\.\DISPLAY")) };
    Some((SEL.get() % total.max(1) + 1, total, if label.is_empty() { fallback() } else { label }, primary))
}

/// "1 · DELL U2720Q" for each attached display, for a picker.
pub fn monitor_names() -> Vec<String> {
    let keep = SEL.get();
    let v = (0..attached().len()).map(|i| {
        SEL.set(i);
        monitor_info().map_or(format!("{}", i + 1), |m| format!("{} · {}", i + 1, m.2))
    }).collect();
    SEL.set(keep);
    v
}

/// The monitor device path of the selected display (see `winrust_common::bar_displays`); None for the main display.
pub fn selected_key() -> Option<String> {
    selected().filter(|s| !s.1).and_then(|s| winrust_common::bar_displays::monitor_key(&s.0))
}

pub fn select_monitor(i: usize) {
    SEL.set(i);
    SEL_ANY.store(i, std::sync::atomic::Ordering::Relaxed);
}

/// The selection for threads that are not the window's (the probe worker):
/// SEL itself is thread-local, so a worker reading it would always see 0.
static SEL_ANY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn blank() -> DEVMODEW {
    let mut d: DEVMODEW = unsafe { std::mem::zeroed() };
    d.dmSize = size_of::<DEVMODEW>() as u16;
    d
}

fn mode_of(d: &DEVMODEW) -> Mode {
    Mode { w: d.dmPelsWidth, h: d.dmPelsHeight, hz: d.dmDisplayFrequency }
}

/// The selected display's current settings, with its position.
fn current_dm() -> Option<DEVMODEW> {
    let mut d = blank();
    (unsafe { EnumDisplaySettingsW(dev_ptr(&dev()), ENUM_CURRENT_SETTINGS, &mut d) } != 0).then_some(d)
}

pub fn current() -> Option<Mode> {
    current_dm().map(|d| mode_of(&d))
}

/// Every 32-bit mode the display reports, once each.
pub fn modes() -> Vec<Mode> {
    let (mut out, name) = (vec![], dev());
    for i in 0..4096 { // bounded, like attached()
        let mut d = blank();
        if unsafe { EnumDisplaySettingsW(dev_ptr(&name), i, &mut d) } == 0 {
            break;
        }
        let m = mode_of(&d);
        if d.dmBitsPerPel == 32 && m.hz > 1 && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// The wanted rate when the resolution has it, else its highest.
fn pick_hz(avail: &[u32], want: u32) -> u32 {
    if avail.contains(&want) { want } else { avail.iter().copied().max().unwrap_or(want) }
}

fn rates(modes: &[Mode], w: u32, h: u32) -> Vec<u32> {
    let mut v: Vec<u32> = modes.iter().filter(|m| (m.w, m.h) == (w, h)).map(|m| m.hz).collect();
    v.sort_unstable();
    v
}

/// Every resolution the display has, largest first.
pub fn resolutions(modes: &[Mode]) -> Vec<(u32, u32)> {
    let mut res: Vec<(u32, u32)> = modes.iter().map(|m| (m.w, m.h)).collect();
    res.sort_unstable_by_key(|&(w, h)| std::cmp::Reverse((w as u64 * h as u64, w)));
    res.dedup();
    res
}

/// The mode for resolution `w` x `h`, keeping the current refresh rate when it exists there (else its highest).
pub fn with_res(modes: &[Mode], cur: Mode, w: u32, h: u32) -> Mode {
    Mode { w, h, hz: pick_hz(&rates(modes, w, h), cur.hz) }
}

/// The refresh rates of the current resolution, lowest first.
pub fn rates_at(modes: &[Mode], cur: Mode) -> Vec<u32> {
    rates(modes, cur.w, cur.h)
}

/// 0 = landscape, 1 = portrait (90), 2 = landscape flipped, 3 = portrait flipped.
pub fn orientation() -> Option<u32> {
    current_dm().map(|d| unsafe { d.Anonymous1.Anonymous2.dmDisplayOrientation })
}

/// Turns the display to orientation `o` (0..3, see `orientation`); `save` as in `apply`.
pub fn set_orientation(o: u32, save: bool) -> bool {
    let Some(mut d) = current_dm() else { return false };
    if (unsafe { d.Anonymous1.Anonymous2.dmDisplayOrientation } ^ o) & 1 == 1 {
        (d.dmPelsWidth, d.dmPelsHeight) = (d.dmPelsHeight, d.dmPelsWidth); // landscape <-> portrait swaps width and height
    }
    d.Anonymous1.Anonymous2.dmDisplayOrientation = o % 4;
    d.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYORIENTATION | DM_POSITION;
    change(&d, save)
}

/// The test run refuses a mode the driver cannot set before anything on the screen changes.
fn change(d: &DEVMODEW, save: bool) -> bool {
    let name = dev_ptr(&dev());
    unsafe {
        ChangeDisplaySettingsExW(name, d, null_mut(), CDS_TEST, null()) == DISP_CHANGE_SUCCESSFUL
            && ChangeDisplaySettingsExW(name, d, null_mut(), if save { CDS_UPDATEREGISTRY } else { CDS_FULLSCREEN }, null()) == DISP_CHANGE_SUCCESSFUL
    }
}

/// `save` = false: temporary; true: written to the registry (keeps after a restart; also confirms a screen-mode change).
/// The orientation and the position stay as they are now.
pub fn apply(m: Mode, save: bool) -> bool {
    if save {
        PREV_TOPO.set(None);
    }
    let Some(mut d) = current_dm() else { return false };
    (d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency, d.dmFields) = (m.w, m.h, m.hz, DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_DISPLAYORIENTATION | DM_POSITION);
    change(&d, save)
}

/// Back to the saved mode (and the screen mode / scale from before an unconfirmed change).
pub fn revert() {
    unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null()) };
    if let Some(t) = PREV_TOPO.take() {
        set_topology(t);
    }
    if let Some(rel) = PREV_SCALE.take() {
        set_scale_rel(rel);
    }
}

/// Keeps the scale of a change the user confirmed: it is no longer put back by `revert`.
pub fn keep_scale() {
    PREV_SCALE.set(None);
}

/// Sets the scale of the selected display to the raw step `rel` (relative to the recommended scale).
fn set_scale_rel(rel: i32) -> bool {
    let Some(p) = selected_path() else { return false };
    let s = DpiSet { h: header(-4, size_of::<DpiSet>(), &p, false), rel };
    unsafe { DisplayConfigSetDeviceInfo(&s.h) == 0 }
}

/// Makes the selected display the main one: the others move so that it sits at (0, 0), as Windows' own Settings does.
pub fn make_primary() -> bool {
    let Some((name, primary)) = selected() else { return false };
    if primary {
        return false;
    }
    let get = |n: &Name| {
        let mut d = blank();
        (unsafe { EnumDisplaySettingsW(n.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } != 0).then_some(d)
    };
    let Some(me) = get(&name) else { return false };
    let (ox, oy) = unsafe { (me.Anonymous1.Anonymous2.dmPosition.x, me.Anonymous1.Anonymous2.dmPosition.y) };
    // moves that Windows refuses are found out first: queued (CDS_NORESET) changes cannot be taken back
    let mut moves = vec![];
    for (n, _) in attached() {
        let Some(mut d) = get(&n) else { return false };
        unsafe {
            d.Anonymous1.Anonymous2.dmPosition.x -= ox;
            d.Anonymous1.Anonymous2.dmPosition.y -= oy;
        }
        d.dmFields = DM_POSITION;
        let flags = CDS_UPDATEREGISTRY | CDS_NORESET | if n == name { CDS_SET_PRIMARY } else { 0 };
        if unsafe { ChangeDisplaySettingsExW(n.as_ptr(), &d, null_mut(), CDS_TEST, null()) } != DISP_CHANGE_SUCCESSFUL {
            return false;
        }
        moves.push((n, d, flags));
    }
    for (n, d, flags) in &moves {
        unsafe { ChangeDisplaySettingsExW(n.as_ptr(), d, null_mut(), *flags, null()) };
    }
    unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null()) == DISP_CHANGE_SUCCESSFUL }
}

// ---- scale and HDR of the selected display (DisplayConfig) ----
// HDR ("advanced color") is documented (Windows 10 1709+). The scale is not: types -3 / -4 of DisplayConfig(Get|Set)DeviceInfo are
// what Windows' own Settings app uses (stable since Windows 10 1607); the values are steps relative to the recommended scale.
use windows_sys::Win32::Devices::Display::*;

const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

fn header(ty: i32, size: usize, p: &DISPLAYCONFIG_PATH_INFO, target: bool) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    let (adapter, id) = if target { (p.targetInfo.adapterId, p.targetInfo.id) } else { (p.sourceInfo.adapterId, p.sourceInfo.id) };
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: ty, size: size as u32, adapterId: adapter, id }
}

/// The active DisplayConfig paths.
fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    paths_of(QDC_ONLY_ACTIVE_PATHS).map_or(vec![], |p| p.0)
}

/// The paths for `flags` and, for QDC_DATABASE_CURRENT, the current screen mode.
fn paths_of(flags: u32) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, i32)> {
    unsafe {
        // The topology can change between sizing and querying (a display
        // plugged in meanwhile): QueryDisplayConfig then answers
        // ERROR_INSUFFICIENT_BUFFER (122) with the new sizes, so size again
        // and retry once instead of trusting the first counts. Counts are
        // capped: a broken driver must not make this allocate without bound.
        for _ in 0..2 {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != 0 || np > 4096 || nm > 8192 {
                return None;
            }
            let mut paths = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); np as usize];
            let mut modes = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); nm as usize];
            let mut topo: DISPLAYCONFIG_TOPOLOGY_ID = 0;
            let topo_ptr = if flags == QDC_DATABASE_CURRENT { &mut topo as *mut _ } else { null_mut() };
            match QueryDisplayConfig(flags, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), topo_ptr) {
                0 => {
                    paths.truncate((np as usize).min(paths.len()));
                    return Some((paths, topo));
                }
                122 => continue,
                _ => return None,
            }
        }
        None
    }
}

/// The active path whose source is the selected display.
fn selected_path() -> Option<DISPLAYCONFIG_PATH_INFO> {
    let want = selected()?.0;
    active_paths().into_iter().find(|p| unsafe {
        let mut n: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
        n.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(), p, false);
        DisplayConfigGetDeviceInfo(&mut n.header) == 0 && n.viewGdiDeviceName == want
    })
}

#[repr(C)]
struct TargetName {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    technology: i32,
    manufacturer: u16,
    product: u16,
    connector: u32,
    friendly: [u16; 64],
    path: [u16; 128],
}

/// The monitor's own name from its EDID ("DELL U2720Q"), if it has one.
fn friendly_name(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut t: TargetName = unsafe { std::mem::zeroed() };
    t.h = header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size_of::<TargetName>(), p, true);
    (unsafe { DisplayConfigGetDeviceInfo(&mut t.h) } == 0).then(|| name_text(&t.friendly)).filter(|s| !s.is_empty())
}

/// How the displays work together: the four modes of Win+P.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topo {
    Extend,
    Duplicate,
    PcOnly,
    SecondOnly,
}

impl Topo {
    pub const ALL: [Topo; 4] = [Topo::Extend, Topo::Duplicate, Topo::PcOnly, Topo::SecondOnly];
    /// DISPLAYCONFIG_TOPOLOGY_* (also the SDC_TOPOLOGY_* flag value).
    fn id(self) -> i32 {
        match self {
            Topo::PcOnly => 1,
            Topo::Duplicate => 2,
            Topo::Extend => 4,
            Topo::SecondOnly => 8,
        }
    }
    fn of(id: i32) -> Option<Topo> {
        Topo::ALL.into_iter().find(|t| t.id() == id)
    }
}

pub fn topology() -> Option<Topo> {
    Topo::of(paths_of(QDC_DATABASE_CURRENT)?.1)
}

/// How many screens are plugged in and usable, whether or not they are switched on now.
pub fn connected() -> usize {
    let Some((paths, _)) = paths_of(QDC_ALL_PATHS) else { return 0 };
    let mut ids: Vec<(u32, i32, u32)> = paths.iter().filter(|p| p.targetInfo.targetAvailable != 0).map(|p| (p.targetInfo.adapterId.LowPart, p.targetInfo.adapterId.HighPart, p.targetInfo.id)).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

fn set_topology(id: i32) -> bool {
    unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | id as u32) == 0 }
}

/// Switches to screen mode `t`. The old mode is kept so that `revert()` can go back: the caller asks the user to confirm,
/// as with a resolution.
pub fn set_topology_to(t: Topo) -> bool {
    let (Some(cur), true) = (topology(), connected() > 1) else { return false };
    if cur == t {
        return false;
    }
    let ok = set_topology(t.id());
    if ok {
        PREV_TOPO.set(Some(cur.id()));
    }
    ok
}

#[repr(C)]
struct DpiGet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    cur: i32,
    max: i32,
}

#[repr(C)]
struct DpiSet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    rel: i32,
}

/// (minimum, current, maximum) step relative to the recommended scale.
fn dpi_steps(p: &DISPLAYCONFIG_PATH_INFO) -> Option<(i32, i32, i32)> {
    let mut g = DpiGet { h: header(-3, size_of::<DpiGet>(), p, false), min: 0, cur: 0, max: 0 };
    (unsafe { DisplayConfigGetDeviceInfo(&mut g.h) } == 0).then_some((g.min, g.cur, g.max))
}

/// The scale in percent for a step `rel` when the smallest step is `min` (the recommended one is step 0).
fn percent(min: i32, rel: i32) -> Option<u32> {
    SCALES.get(usize::try_from(rel - min).ok()?).copied()
}


/// Scale of the selected display in percent.
pub fn scale() -> Option<u32> {
    let (min, cur, _) = dpi_steps(&selected_path()?)?;
    percent(min, cur)
}

/// The scales the selected display offers in percent, and the index of the current one.
pub fn scales() -> Option<(Vec<u32>, usize)> {
    let (min, cur, max) = dpi_steps(&selected_path()?)?;
    Some(((min..=max).filter_map(|r| percent(min, r)).collect(), (cur - min).max(0) as usize))
}

/// Sets the scale to entry `i` of `scales()`. Windows applies it to open windows by itself. False when the scale is already
/// `i` or Windows refuses the change. The step in use before is remembered, so an unconfirmed choice can be undone.
pub fn set_scale_index(i: usize) -> bool {
    let Some(p) = selected_path() else { return false };
    let Some((min, cur, max)) = dpi_steps(&p) else { return false };
    let rel = (min + i as i32).min(max);
    if rel == cur {
        return false;
    }
    let s = DpiSet { h: header(-4, size_of::<DpiSet>(), &p, false), rel };
    if unsafe { DisplayConfigSetDeviceInfo(&s.h) } != 0 {
        return false;
    }
    if PREV_SCALE.get().is_none() {
        PREV_SCALE.set(Some(cur)); // keep the first step when the choice is changed again during the countdown
    }
    true
}

#[repr(C)]
struct ColorGet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 0 supported, bit 1 enabled, bit 2 wide colour enforced, bit 3 force disabled
    encoding: i32,
    bits: u32,
}

#[repr(C)]
struct ColorSet {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    enable: u32,
}

/// HDR of the selected display: None = it cannot do HDR (or advanced color is forced off), else on or off.
pub fn hdr() -> Option<bool> {
    let p = selected_path()?;
    let mut g = ColorGet { h: header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of::<ColorGet>(), &p, true), value: 0, encoding: 0, bits: 0 };
    if unsafe { DisplayConfigGetDeviceInfo(&mut g.h) } != 0 {
        return None;
    }
    hdr_state(g.value)
}

fn hdr_state(value: u32) -> Option<bool> {
    (value & 1 != 0 && value & 8 == 0).then_some(value & 2 != 0)
}

pub fn set_hdr(on: bool) -> bool {
    let Some(p) = selected_path() else { return false };
    let s = ColorSet { h: header(DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, size_of::<ColorSet>(), &p, true), enable: on as u32 };
    unsafe { DisplayConfigSetDeviceInfo(&s.h) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_steps_are_relative_to_the_recommended_one() {
        // a 1080p laptop: smallest step 100% (rel -1), recommended 125% (0), up to 200% (3)
        assert_eq!(percent(-1, -1), Some(100));
        assert_eq!(percent(-1, 0), Some(125));
        assert_eq!(percent(-1, 3), Some(200));
        assert_eq!(percent(-1, 99), None);
    }

    #[test]
    fn screen_modes_map_to_windows_ids() {
        for t in Topo::ALL {
            assert_eq!(Topo::of(t.id()), Some(t));
        }
        assert_eq!(Topo::of(0), None);
    }

    #[test]
    fn hdr_needs_support_and_no_force_disable() {
        assert_eq!(hdr_state(0), None);
        assert_eq!(hdr_state(1), Some(false));
        assert_eq!(hdr_state(3), Some(true));
        assert_eq!(hdr_state(1 | 8), None);
    }

    #[test]
    #[ignore = "reads this machine's display; run with --ignored --nocapture"]
    fn live_primary_display() {
        println!("scale {:?}, hdr {:?}, monitor {:?}, topology {:?}, connected {}", scale(), hdr(), monitor_info(), topology(), connected());
    }

    const fn m(w: u32, h: u32, hz: u32) -> Mode {
        Mode { w, h, hz }
    }
    const ALL: [Mode; 5] = [m(1920, 1080, 60), m(1920, 1080, 144), m(1280, 720, 60), m(2560, 1440, 60), m(2560, 1440, 120)];

    #[test]
    fn resolutions_largest_first_keeping_the_rate() {
        assert_eq!(resolutions(&ALL), vec![(2560, 1440), (1920, 1080), (1280, 720)]);
        assert_eq!(with_res(&ALL, m(2560, 1440, 120), 1920, 1080), m(1920, 1080, 144)); // no 120 Hz at 1080p: its highest
        assert_eq!(with_res(&ALL, m(1920, 1080, 60), 2560, 1440), m(2560, 1440, 60));
        assert!(resolutions(&[]).is_empty());
    }

    #[test]
    fn refresh_rates_of_the_current_resolution() {
        assert_eq!(rates_at(&ALL, m(1920, 1080, 60)), vec![60, 144]);
        assert_eq!(rates_at(&ALL, m(1280, 720, 60)), vec![60]);
    }
}

// ---- arrangement: where the displays sit next to each other ----

/// A display on the virtual desktop (desktop pixels).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mon {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
}

/// The attached displays in the order of the picker.
pub fn layout() -> Vec<Mon> {
    attached()
        .into_iter()
        .filter_map(|(n, primary)| {
            let mut d = blank();
            (unsafe { EnumDisplaySettingsW(n.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } != 0).then(|| {
                let p = unsafe { d.Anonymous1.Anonymous2.dmPosition };
                Mon { x: p.x, y: p.y, w: d.dmPelsWidth as i32, h: d.dmPelsHeight as i32, primary }
            })
        })
        .collect()
}

fn overlaps(a: (i32, i32, i32, i32), b: &Mon) -> bool {
    a.0 < b.x + b.w && a.0 + a.2 > b.x && a.1 < b.y + b.h && a.1 + a.3 > b.y
}

/// Where a display of size w x h dropped at (x, y) lands: flush against the nearest edge of another display (Windows refuses
/// gaps and overlaps), sliding along that edge as far as the drop was.
pub fn snap(x: i32, y: i32, w: i32, h: i32, others: &[Mon]) -> (i32, i32) {
    let mut best: Option<((i32, i32), i64)> = None;
    for o in others {
        let along_y = y.clamp(o.y - h + 1, o.y + o.h - 1);
        let along_x = x.clamp(o.x - w + 1, o.x + o.w - 1);
        for c in [(o.x + o.w, along_y), (o.x - w, along_y), (along_x, o.y + o.h), (along_x, o.y - h)] {
            if others.iter().any(|m| overlaps((c.0, c.1, w, h), m)) {
                continue;
            }
            let d = (c.0 - x) as i64 * (c.0 - x) as i64 + (c.1 - y) as i64 * (c.1 - y) as i64;
            if best.is_none_or(|b| d < b.1) {
                best = Some((c, d));
            }
        }
    }
    best.map_or((x, y), |b| b.0)
}

/// Moves display `i` so its corner is at (x, y) (already snapped); everything is shifted so the main display stays at (0, 0).
/// Tested first, then applied and saved. Returns false when Windows refuses.
pub fn move_monitor(i: usize, x: i32, y: i32) -> bool {
    let att = attached();
    let mut mons = layout();
    if i >= mons.len() || mons.len() != att.len() {
        return false;
    }
    (mons[i].x, mons[i].y) = (x, y);
    let Some(p) = mons.iter().find(|m| m.primary).copied() else { return false };
    let mut moves = vec![];
    for ((n, _), m) in att.iter().zip(&mons) {
        let mut d = blank();
        if unsafe { EnumDisplaySettingsW(n.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } == 0 {
            return false;
        }
        d.Anonymous1.Anonymous2.dmPosition.x = m.x - p.x;
        d.Anonymous1.Anonymous2.dmPosition.y = m.y - p.y;
        d.dmFields = DM_POSITION;
        if unsafe { ChangeDisplaySettingsExW(n.as_ptr(), &d, null_mut(), CDS_TEST, null()) } != DISP_CHANGE_SUCCESSFUL {
            return false;
        }
        moves.push((*n, d, m.primary));
    }
    for (n, d, primary) in &moves {
        unsafe { ChangeDisplaySettingsExW(n.as_ptr(), d, null_mut(), CDS_UPDATEREGISTRY | CDS_NORESET | if *primary { CDS_SET_PRIMARY } else { 0 }, null()) };
    }
    unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null()) == DISP_CHANGE_SUCCESSFUL }
}

#[cfg(test)]
mod arrange_tests {
    use super::*;

    fn m(x: i32, y: i32, w: i32, h: i32) -> Mon {
        Mon { x, y, w, h, primary: false }
    }

    #[test]
    fn a_dropped_display_lands_flush_against_the_nearest_edge() {
        let main = [m(0, 0, 1920, 1080)];
        assert_eq!(snap(1950, 100, 1280, 720, &main), (1920, 100)); // right of it, keeps its height offset
        assert_eq!(snap(-1300, -50, 1280, 720, &main), (-1280, -50)); // left
        assert_eq!(snap(300, 1200, 1280, 720, &main), (300, 1080)); // below
        assert_eq!(snap(100, 5000, 1280, 720, &main), (100, 1080)); // far away still touches it
        // dropped on top of it: pushed out to some edge
        let r = snap(1000, 400, 800, 600, &main);
        assert!(!overlaps((r.0, r.1, 800, 600), &main[0]));
    }
}

// ---- the page snapshot, read by a helper process ----
//
// Opening Display used to run every native read below on the window thread
// (EnumDisplayDevices/Settings, QueryDisplayConfig, the undocumented scale
// steps, advanced colour, EDID names), again on the 4 s refresh, and
// selected_index() even ran inside paint. On the owner's PC that page is
// where the window died (0xc0000005) and paint averaged 101 ms. Now one
// helper copy of this exe (`--display-probe <sel>`) does those reads and
// prints them; the window only parses the answer, keeps it as the snapshot
// rows/paint/choices are built from, and a fault or hang in a driver call
// costs the helper, never the window. Actions the user clicks (apply a
// mode, HDR, make main) still call Windows directly: they change state and
// their result is what the confirmation flow reads.

/// Everything the Display page shows, as the helper last read it.
#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub layout: Vec<Mon>,
    pub sel: usize,
    pub total: usize,
    pub name: String,
    pub primary: bool,
    pub topo: Option<Topo>,
    pub connected: usize,
    pub current: Option<Mode>,
    pub modes: Vec<Mode>,
    pub orientation: Option<u32>,
    pub scale: Option<u32>,
    pub scales: Option<(Vec<u32>, usize)>,
    pub hdr: Option<bool>,
    pub names: Vec<String>,
    pub selected_key: Option<String>,
}

static SNAP: std::sync::Mutex<Option<Snapshot>> = std::sync::Mutex::new(None);
static PROBE_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PROBE_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
static PROBE_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The last snapshot the helper left, if any. Paint and row building only
/// ever look this up; neither calls a display API.
pub fn snapshot() -> Option<Snapshot> {
    SNAP.lock().ok().and_then(|s| s.clone())
}

/// The selected display as the snapshot knows it (paint's arrangement mark).
pub fn snapshot_sel() -> usize {
    SNAP.lock().ok().and_then(|s| s.as_ref().map(|s| s.sel)).unwrap_or_else(|| SEL_ANY.load(std::sync::atomic::Ordering::Relaxed))
}

/// Asks the helper to read the displays again, in the background. Plain
/// calls are coalesced (the 4 s page refresh, a landing snapshot asking
/// again); `force` (the page opened, the selection changed, a display
/// change was confirmed) always reads, queueing one more read behind a
/// running one instead of dropping it.
pub fn refresh_async(force: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if !force {
        if PROBE_BUSY.load(Relaxed) {
            return;
        }
        if PROBE_AT.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(3000))) {
            return;
        }
    }
    if PROBE_BUSY.swap(true, Relaxed) {
        PROBE_PENDING.store(true, Relaxed);
        return;
    }
    let sel = SEL_ANY.load(Relaxed);
    let spawned = std::thread::Builder::new().name("display-probe".into()).spawn(move || {
        let mut sel = sel;
        loop {
            if let Ok(mut at) = PROBE_AT.lock() {
                *at = Some(std::time::Instant::now());
            }
            if let Some(snap) = probe(sel) {
                if let Ok(mut slot) = SNAP.lock() {
                    *slot = Some(snap);
                }
                let hwnd = crate::MAIN.load(Relaxed) as windows_sys::Win32::Foundation::HWND;
                if !hwnd.is_null() {
                    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd, crate::WM_DISPLAY, 0, 0) };
                }
            }
            if !PROBE_PENDING.swap(false, Relaxed) {
                break;
            }
            sel = SEL_ANY.load(Relaxed); // the selection may have moved while probing
        }
        PROBE_BUSY.store(false, Relaxed);
    });
    if spawned.is_err() {
        PROBE_BUSY.store(false, Relaxed);
    }
}

/// One helper run: its printed snapshot, or None when it hung (killed at
/// 3 s), faulted in a driver call, or answered nonsense. The old snapshot
/// stays on screen then; the next refresh tries again.
fn probe(sel: usize) -> Option<Snapshot> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().ok()?;
    let mut child = std::process::Command::new(exe)
        .arg("--display-probe")
        .arg(sel.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut text = String::new();
        let _ = out.by_ref().take(256 * 1024).read_to_string(&mut text);
        let _ = tx.send(text);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(text) => {
            let _ = child.wait();
            parse_snapshot(&text)
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('%', "%25").replace('\n', "%0A").replace('\r', "%0D").replace('\t', "%09")
}

fn unesc(s: &str) -> String {
    s.replace("%09", "\t").replace("%0D", "\r").replace("%0A", "\n").replace("%25", "%")
}

/// The helper itself (`rust-settings.exe --display-probe <sel>`): the only
/// place the page's native reads run. Prints one `key=value` line each.
pub fn run_probe(sel: usize) -> i32 {
    SEL.set(sel);
    let info = monitor_info();
    let (n, total, name, primary) = info.clone().unwrap_or((1, 0, String::new(), false));
    let mut out = String::new();
    let mut kv = |k: &str, v: String| {
        out.push_str(k);
        out.push('=');
        out.push_str(&v);
        out.push('\n');
    };
    kv("sel", (n - 1).to_string());
    kv("total", total.to_string());
    kv("name", esc(&name));
    kv("primary", (primary as u8).to_string());
    kv("connected", connected().to_string());
    kv("topo", topology().map_or("-1".into(), |t| t.id().to_string()));
    kv("layout", layout().iter().map(|m| format!("{},{},{},{},{}", m.x, m.y, m.w, m.h, m.primary as u8)).collect::<Vec<_>>().join(";"));
    kv("current", current().map_or(String::new(), |m| format!("{},{},{}", m.w, m.h, m.hz)));
    kv("modes", modes().iter().take(512).map(|m| format!("{},{},{}", m.w, m.h, m.hz)).collect::<Vec<_>>().join(";"));
    kv("orientation", orientation().map_or("-1".into(), |o| o.to_string()));
    kv("scale", scale().map_or(String::new(), |p| p.to_string()));
    kv("scales", scales().map_or(String::new(), |(v, i)| format!("{}:{}", v.iter().map(u32::to_string).collect::<Vec<_>>().join(","), i)));
    kv("hdr", hdr().map_or("-1".into(), |on| (on as i32).to_string()));
    kv("names", monitor_names().iter().map(|s| esc(s)).collect::<Vec<_>>().join("\t"));
    kv("key", esc(selected_key().as_deref().unwrap_or("")));
    print!("{out}");
    0
}

/// A helper answer back into a snapshot. Anything malformed is refused
/// whole: half a snapshot would show values from two different moments.
fn parse_snapshot(text: &str) -> Option<Snapshot> {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')));
    let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
    let mode = |v: &str| {
        let mut f = v.split(',');
        Some(Mode { w: f.next()?.parse().ok()?, h: f.next()?.parse().ok()?, hz: f.next()?.parse().ok()? })
    };
    let mut snap = Snapshot {
        sel: usize::try_from(num("sel")?).ok()?,
        total: usize::try_from(num("total")?).ok()?,
        name: unesc(get("name")?),
        primary: num("primary")? != 0,
        connected: usize::try_from(num("connected")?).ok()?,
        topo: Topo::of(i32::try_from(num("topo")?).ok()?),
        orientation: u32::try_from(num("orientation")?).ok(),
        scale: get("scale").and_then(|v| v.parse().ok()),
        hdr: match num("hdr")? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        ..Snapshot::default()
    };
    snap.layout = get("layout")?
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let f: Vec<i64> = s.split(',').filter_map(|v| v.parse().ok()).collect();
            (f.len() == 5).then(|| Mon { x: f[0] as i32, y: f[1] as i32, w: f[2] as i32, h: f[3] as i32, primary: f[4] != 0 })
        })
        .collect::<Option<Vec<_>>>()?;
    if snap.layout.len() > 64 {
        return None;
    }
    snap.current = get("current").filter(|v| !v.is_empty()).and_then(mode);
    snap.modes = get("modes")?.split(';').filter(|s| !s.is_empty()).take(512).filter_map(mode).collect();
    snap.scales = get("scales").filter(|v| !v.is_empty()).and_then(|v| {
        let (list, i) = v.split_once(':')?;
        Some((list.split(',').filter_map(|p| p.parse().ok()).collect::<Vec<u32>>(), i.parse().ok()?))
    });
    snap.names = get("names").map_or(vec![], |v| if v.is_empty() { vec![] } else { v.split('\t').map(unesc).collect() });
    snap.selected_key = get("key").map(unesc).filter(|k| !k.is_empty());
    Some(snap)
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn a_probe_answer_round_trips_and_junk_is_refused() {
        let text = "sel=1\ntotal=2\nname=DELL%09U2720Q\nprimary=0\nconnected=2\ntopo=4\nlayout=0,0,1920,1080,1;1920,0,1280,1024,0\ncurrent=1280,1024,60\nmodes=1280,1024,60;1024,768,75\norientation=0\nscale=125\nscales=100,125,150:1\nhdr=-1\nnames=1 %C2%B7 A\t2 %C2%B7 B\nkey=\n";
        let snap = parse_snapshot(text).unwrap();
        assert_eq!((snap.sel, snap.total, snap.connected), (1, 2, 2));
        assert_eq!(snap.name, "DELL\tU2720Q");
        assert_eq!(snap.topo, Some(Topo::Extend));
        assert_eq!(snap.layout.len(), 2);
        assert_eq!(snap.current, Some(Mode { w: 1280, h: 1024, hz: 60 }));
        assert_eq!(snap.scales, Some((vec![100, 125, 150], 1)));
        assert_eq!(snap.hdr, None);
        assert_eq!(snap.names.len(), 2);
        assert!(parse_snapshot("sel=x\n").is_none());
        assert!(parse_snapshot("").is_none());
    }
}
