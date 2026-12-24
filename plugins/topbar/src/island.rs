//! topbar: the island, a small black pill in the middle of the top of the primary screen that stays out of the way.
//! At rest it is a tiny dim line (or nothing, or a pill with the clock: the setting), and clicks go through it.
//! It grows by itself only to say that something changed, for a second or two and still click-through:
//! the volume, the brightness, Caps Lock, the sound output, the charger, a new track, a reminder, a timer that ran out.
//! It opens when the pointer rests on the top edge of the screen over it: the track with its position and
//! previous / play-pause / next, or the time and date, and four buttons (mute, next sound output, screenshot, timer).
//! A click keeps it open (a second click lets it go), a right click closes it. It hides while a fullscreen app runs.
//!
//! Live activities share the pill by priority (`choose_activity`): work in progress first (a file job —
//! copy, move, pack, extract, delete — a TeleDrive transfer, or a browser download still growing in
//! Downloads), then the timer the user set, an auto backup copying, playing music, the last notification,
//! a Windows update waiting for a restart, and a system warning (low battery, memory nearly full). The
//! compact pill shows the top one with its percent and progress (a moving segment while the source does
//! not know a percent yet); the open island adds a strip of activity rows under its usual content, in the
//! same priority order and capped at seven, each row clickable back to its source, and the spring grows
//! or shrinks the island as rows come and go. The explorer publishes its top TeleDrive transfer and its
//! auto backup to `%APPDATA%\WinRust\island-activity.txt` and its running file job to
//! `island-filejob.txt` beside it (one `kind|title|pct|until_unix_ms` line each, pct empty while unknown;
//! both read at most once a second, and not at all while their show switch is off); Downloads is scanned
//! at most every two seconds for a partial file still changing size, and the update key is asked at most
//! every ten seconds (`mac::update_waits`). With the island off its timer is dead and none of this runs.
//!
//! The window is layered with per-pixel alpha (UpdateLayeredWindow): GDI draws the content on an opaque canvas,
//! GDI+ draws the pill's anti-aliased outline as a mask, and the mask becomes the alpha, so the corners stay smooth at
//! any size (a window region would be jagged).
//!
//! With the tab frame on (`island-tabs`, default on; `island-tab-order` picks and orders the tabs) the open
//! island is the frame at the bottom of this file: Music, Prayer (offline, Kemenag criteria), Today
//! (holidays, Hijriah, agenda, tasks, weather), Timer/Pomodoro/stopwatch, Tools (screen recorder, file shelf, clipboard,
//! send-to-phone over the LAN with a QR link, backup, update), Control and System. The pure rules live in
//! `winrust_common::island_tabs`; a tab left out of the order runs nothing, and `island-tabs=0` restores
//! the open island exactly as described above. Per-app exceptions (`island-tab-exceptions`) make the
//! island retreat and refuse hover over the named programs; fullscreen still hides it outright.
//!
//! Personalisation (`personal_ui::cfg()`, the `island_*` fields) is snapshotted into `Prefs` at most four times a
//! second, never cloned per frame. Every default is the behaviour above: centred, 100 %, solid theme colours, the
//! spring, no face, every activity shown, transfer-first priority, hidden over fullscreen, a nub over a maximized
//! window, and a strip click that opens what the row is about. Size is real layout scaling, not a stretched bitmap:
//! this module's own `sc()` multiplies the bar's DPI scale by `island_size_pct`, so layout, fonts, buttons and hit
//! testing all scale together while the spring still works in unscaled logical px.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};

const CLASS: &str = "topbar_island";
const TIMER: usize = 1;
const SNIP_TIMER: usize = 2; // the screenshot starts once the island is off the screen
const FRAME_MS: u32 = 16; // vsync-ish; the spring integrates real dt, so a late tick does not slow the motion

thread_local! {
    /// The interval the timer is currently armed with. Re-arming the
    /// same interval every tick resets its phase and makes frame times
    /// jitter against vsync; arm only on change.
    static ARMED: Cell<u32> = const { Cell::new(0) };
    static BUDGET: RefCell<winrust_common::pet::AdaptiveTimer> = RefCell::new(winrust_common::pet::AdaptiveTimer::default());
}

unsafe fn arm_timer(h: HWND, ms: u32) {
    if ARMED.replace(ms) != ms {
        SetTimer(h, TIMER, ms, None);
    }
}
/// Arm now regardless (an event wants the next frame immediately).
unsafe fn arm_timer_now(h: HWND, ms: u32) {
    ARMED.set(ms);
    SetTimer(h, TIMER, ms, None);
}
fn budget_log(level: u8, cost_ms: u32, interval: u32) {
    let msg = wide(&format!("winrust island frame budget: level {level}, frame {cost_ms} ms, interval {interval} ms\n"));
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(msg.as_ptr()) };
}
const WATCH_MS: u32 = 100; // at rest: the pointer, the volume and the timer are looked at this often; nothing is drawn
const POLL_MS: u64 = 1500; // an open island reads the media at least this often, whatever moves (the events below are faster)
const POLL_REST_MS: u64 = 6000; // a closed one only as a net under those events: each read costs some 10 ms of processor
const DWELL_MS: u64 = 240; // the pointer rests on the edge this long before the island opens: passing by does nothing
const GRACE_MS: u64 = 220; // and may leave an open island this long without closing it
const IDLE_MS: u64 = 5000; // a pointer that lies still on the open island this long closes it: a player hides the pointer where it was left
const PIN_MS: u64 = 10_000; // a click keeps it open this long after the pointer last moved on it, or left
const WM_MEDIA: u32 = WM_APP + 41; // a media event came in: show it now
const WM_KEYS: u32 = WM_APP + 42; // from the keyboard hook: wp 0 = a volume key, 1 = Caps Lock went down
const WM_CAPS: u32 = WM_APP + 43; // Caps Lock after that key: wp 1 = on

// sizes in logical px (width, height)
const NUB: (f32, f32) = (36.0, 4.0); // at rest
const COMPACT: (f32, f32) = (92.0, 24.0); // the clock (when asked for), a running timer
const COMPACT_WIDE: (f32, f32) = (172.0, 24.0); // the clock pill while music plays: the equalizer and the title
const COMPACT_ACT: (f32, f32) = (232.0, 24.0); // a live activity: its glyph, a short title, progress
const HUD: (f32, f32) = (196.0, 28.0); // a change, shown for a moment
const EXPANDED: (f32, f32) = (340.0, 106.0); // with a player: track, position, controls (plus the activity strip below)
const EXPANDED_IDLE: (f32, f32) = (340.0, 82.0); // nothing playing: the time, the buttons, the date (plus the strip)
const STRIP_ROW: f32 = 26.0; // one activity row under the open island's usual content
const NOTE_FRESH_MS: u64 = 45_000; // a notification holds the compact pill this long; the strip keeps it for the session
const DL_LIVE_MS: u64 = 20_000; // a partial download counts as running while it changed size (or was written) this recently
const TOP_GAP: f32 = 5.0; // above a floating island
const NOTCH_EXTRA: f32 = 4.0; // a notch is a little taller: its top half sits under the screen edge
const NUB_ALPHA: f32 = 0.5;
const FACE_W: f32 = 20.0; // extra compact width the expression face takes at the left

const STRIP_MAX: usize = 7; // activity rows under the open island; the lowest priority ones drop first

/// The `island_*` personalisation fields, clamped to their contract ranges. Defaults are the
/// island as it always was, so an absent or untouched personal.txt changes nothing.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Prefs {
    pos: u8,        // 0 centre, 1 left, 2 right
    size_pct: u8,   // 80..=130
    material: u8,   // 0 solid, 1 glass, 2 tinted, 3 clear
    color: u8,      // 0 theme, 1 blue, 2 pink, 3 green, 4 amber, 5 violet, 6 mono
    anim: u8,       // 0 spring, 1 smooth, 2 instant
    expr: bool,     // the little vector face in the compact pill and the open island
    show_transfer: bool,
    show_music: bool,
    show_timer: bool,
    show_notes: bool,
    show_system: bool,
    priority: u8,   // 0 transfer, 1 music, 2 timer, 3 notes first
    fullscreen: u8, // 0 hide, 1 show over a fullscreen app
    maximized: u8,  // 0 nub, 1 full pill, 2 hide over a maximized window
    click: u8,      // a strip row: 0 open, 1 expand only, 2 nothing
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            pos: 0, size_pct: 100, material: 0, color: 0, anim: 0, expr: false,
            show_transfer: true, show_music: true, show_timer: true, show_notes: true, show_system: true,
            priority: 0, fullscreen: 0, maximized: 0, click: 0,
        }
    }
}

impl Prefs {
    fn from_cfg(c: &winrust_common::personal::PersonalConfig) -> Prefs {
        Prefs {
            pos: c.island_position.min(2),
            size_pct: c.island_size_pct.clamp(80, 130),
            material: c.island_material.min(3),
            color: c.island_color.min(6),
            anim: c.island_animation.min(2),
            expr: c.island_expression,
            show_transfer: c.island_show_transfer,
            show_music: c.island_show_music,
            show_timer: c.island_show_timer,
            show_notes: c.island_show_notes,
            show_system: c.island_show_system,
            priority: c.island_priority.min(3),
            fullscreen: c.island_fullscreen.min(1),
            maximized: c.island_maximized.min(2),
            click: c.island_click.min(2),
        }
    }
    fn scale(self) -> f32 {
        self.size_pct as f32 / 100.0
    }
}

thread_local! {
    /// `island_size_pct` as a factor, kept apart from the state so `sc()` can read it while the
    /// state is borrowed. Written only by refresh_prefs, on the bar's thread.
    static SIZE_SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// The island's own scale: the bar's DPI scale times the size setting. Shadowing the glob-imported
/// `geometry::sc` here is the whole size feature — every layout, font, button and hit rect in this
/// file goes through it, so they scale together; the spring's logical px do not change.
fn sc(v: i32) -> i32 {
    crate::geometry::sc((v as f32 * SIZE_SCALE.get()).round() as i32)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Size {
    Hidden,
    Nub,
    Compact,
    Hud,
    Expanded,
}

/// What the open island's buttons do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Btn {
    Seek,
    Prev,
    Play,
    Next,
    Mute,
    Output,
    Shot,
    Timer,
    Date,       // the date under the clock: opens the month
    Strip(u8),  // an activity row of the open island, by its place in the strip
    Tab(u8),    // a header chip of the tab frame, by its place in the configured order
    Act(u16),   // a row action button of the tab frame (see tab_action)
}

/// What a live activity is. Work in progress: a file job (copy, move, pack, extract, delete) and
/// TeleDrive up / down, both published by the explorer, and a browser download still growing in
/// Downloads. Then the timer, an auto backup copying (also the explorer's), music, the last
/// notification, a Windows update waiting for a restart, and the system row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ActKind {
    Copy,
    Move,
    Pack,
    Extract,
    Delete,
    Upload,
    Download,
    LocalDownload,
    Record,
    Timer,
    Backup,
    Music,
    Note,
    Update,
    System,
}

impl ActKind {
    /// Lower wins the compact pill: work in progress > timer > backup > music > last notification >
    /// update waiting > system. A backup is background work nobody asked to watch, so it never takes
    /// the pill from a job, a transfer or the timer; an update waits quietly below anything fresh.
    fn rank(self) -> u8 {
        match self {
            ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete
            | ActKind::Upload | ActKind::Download | ActKind::LocalDownload | ActKind::Record => 0,
            ActKind::Timer => 1,
            ActKind::Backup => 2,
            ActKind::Music => 3,
            ActKind::Note => 4,
            ActKind::Update => 5,
            ActKind::System => 6,
        }
    }
    /// Its drawn icon (vecicon): one shape per kind, never a font glyph.
    fn icon(self) -> VecIcon {
        match self {
            ActKind::Copy => VecIcon::Copy,
            ActKind::Move => VecIcon::Cut,
            ActKind::Pack => VecIcon::Pack,
            ActKind::Extract => VecIcon::Extract,
            ActKind::Delete => VecIcon::Trash,
            ActKind::Upload => VecIcon::Up,
            ActKind::Download | ActKind::LocalDownload => VecIcon::Down,
            ActKind::Record => VecIcon::Record,
            ActKind::Timer => VecIcon::Timer,
            ActKind::Backup => VecIcon::Backup,
            ActKind::Music => VecIcon::Note,
            ActKind::Note => VecIcon::Bell,
            ActKind::Update => VecIcon::Update,
            ActKind::System => VecIcon::Gauge,
        }
    }
    /// Work in progress (and the timer, which the user asked for) holds the pill even over a maximized
    /// window; a backup, music, a notification, an update and a system warning get out of its way
    /// like the clock does.
    fn strong(self) -> bool {
        self.rank() <= 1
    }
    /// The source is doing something whose percent may not be known yet (scanning a tree, unpacking
    /// a 7z, a partial download): the pill and the row show a moving segment instead of a filled bar.
    fn loading(self) -> bool {
        // a recording's length is not a percent either, but its clock is the
        // detail line; a moving segment would say "unknown", which is wrong
        (self.rank() == 0 && self != ActKind::Record) || self == ActKind::Backup
    }
    /// A file job of the explorer: its row opens the job's own progress dialog.
    fn file_job(self) -> bool {
        matches!(self, ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete)
    }
    /// The rank under a priority preset (`island_priority`): the chosen kind jumps the queue and
    /// everything else keeps the default order behind it. Preset 0 (transfer) is the default order
    /// itself, and the system warning has no preset, so it stays last under every one. Pure.
    fn rank_preset(self, preset: u8) -> (u8, u8) {
        let first = match preset {
            1 => self == ActKind::Music,
            2 => self == ActKind::Timer,
            3 => self == ActKind::Note,
            _ => false, // 0: transfer already leads the default order
        };
        (u8::from(!first), self.rank())
    }
    /// Whether the show switches let this kind into the pill and the strip at all. File jobs and a
    /// backup are file transfers, an update is a system event: they follow the switches that already
    /// exist for those, so no setting changes its meaning. Pure.
    fn shown(self, p: Prefs) -> bool {
        match self {
            ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete
            | ActKind::Upload | ActKind::Download | ActKind::LocalDownload | ActKind::Backup => p.show_transfer,
            ActKind::Timer => p.show_timer,
            ActKind::Music => p.show_music,
            ActKind::Note => p.show_notes,
            ActKind::Update | ActKind::System => p.show_system,
            // the user started it and must always be able to see it running:
            // no show switch hides a recording indicator
            ActKind::Record => true,
        }
    }
}

/// One live activity as the pill and the strip show it: a short title, a detail at the right
/// (a percent, a size, the time left) and progress where the source knows it.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Activity {
    kind: ActKind,
    title: String,
    detail: String,
    pct: Option<u32>,
    /// The QR receive card (its thumbnail and cancel/open/resend verb
    /// come from the receive state, not from a file-job source).
    recv: bool,
}

/// The activity the compact pill shows: the highest priority, the first of equals. Pure.
#[cfg(test)]
pub(crate) fn choose_activity(cands: &[Activity]) -> Option<&Activity> {
    choose_activity_preset(cands, 0)
}

/// The same choice under a priority preset (`island_priority`). Pure.
pub(crate) fn choose_activity_preset(cands: &[Activity], preset: u8) -> Option<&Activity> {
    // first of equals wins (min_by_key would hand back the last): TeleDrive before a local download
    cands.iter().reduce(|best, a| if a.kind.rank_preset(preset) < best.kind.rank_preset(preset) { a } else { best })
}

/// A change the island shows for a moment: an icon with a level (0..100) or, when the level is -1, a line of text.
struct Hud {
    icon: VecIcon,
    text: String,
    level: i32,
    until: u64,
}

struct State {
    hwnd: HWND,
    // the animated shape: current and velocity of width and height, logical px
    w: f32,
    h: f32,
    vw: f32,
    vh: f32,
    alpha: f32,       // the line at rest is dim, the rest opaque; 0 = off, hidden, or a fullscreen app
    hover: bool,      // the pointer opened it (after resting on the edge) and is still there
    pinned: bool,     // a click keeps it open, for PIN_MS
    block: bool,      // a right click or a still pointer closed it: it stays closed until the pointer has left
    enter: u64,       // when the pointer came into the island's zone (0: it is not there)
    left: u64,        // when it left
    pt: (i32, i32),   // where the pointer was last seen on the island
    moved: u64,       // and when it last moved there
    hot: Option<Btn>, // the button under the pointer
    hud: Option<Hud>,
    track: String, // the last title seen, to notice a new one
    phase: f32,    // the equalizer's animation clock
    shown: bool,
    through: bool,   // clicks go through the window (always, unless it is open)
    dirty: bool,     // something it shows changed: draw at the next step
    last_frame: u64, // the tick of the last animation step: the spring runs on real time
    last_draw: u64,
    last_poll: u64,
    last_watch: u64,
    last_top: u64,
    burst: u64,     // a volume key was pressed: look often until this tick
    timer_end: u64, // the tick the timer runs out at, 0 = no timer
    sleep: winrust_common::sleep_timer::SleepTimer, // the sleep timer model; timer_end mirrors its deadline while it runs
    // live activities: the sources, and what the pill / strip last showed of them
    cloud: Vec<Activity>,                // TeleDrive's top transfer and its auto backup, from the activity file
    filejob: Option<Activity>,           // the explorer's running file job, from its own file beside it
    download: Option<Activity>,          // a partial file still growing in Downloads
    agent: Option<Activity>,             // coding-agent activity file (winrust-agent), opt-in
    note: Option<(String, u64)>,         // the last notification (or reminder) and when it came
    ram: Option<u32>,                    // memory load, percent
    update: bool,                        // a Windows update waits for a restart (mac::update_waits)
    top: Option<Activity>,               // the compact pill's activity, rebuilt every step
    strip: Vec<Activity>,                // the open island's activity rows, rebuilt every step
    prefs: Prefs,                        // the island_* snapshot (refresh_prefs, at most 4x a second)
    prefs_at: u64,                       // when it was last read from personal_ui::cfg()
    last_act_file: u64,                  // the activity file (and RAM) are read at most once a second
    last_dl_scan: u64,                   // Downloads is scanned at most every two seconds
    dl_seen: Vec<(PathBuf, u64, u64)>, // partial downloads: (path, size, tick it last changed; 0 = never seen changing)
    // what watch() saw last, to notice a change
    vol: Option<(i32, bool)>,
    out: String,
    ac: Option<bool>,
    bright: Option<i32>,
    no_lcd: bool,
    last_bright: u64,
}

thread_local! {
    static ST: RefCell<State> = const { RefCell::new(State {
        hwnd: null_mut(), w: 0.0, h: 0.0, vw: 0.0, vh: 0.0, alpha: 0.0, hover: false, pinned: false, block: false, enter: 0, left: 0, pt: (0, 0), moved: 0,
        hot: None, hud: None, track: String::new(), phase: 0.0, shown: false, through: true, dirty: false, last_frame: 0, last_draw: 0,
        last_poll: 0, last_watch: 0, last_top: 0, burst: 0, timer_end: 0, sleep: winrust_common::sleep_timer::SleepTimer::new(), vol: None, out: String::new(), ac: None, bright: None,
        no_lcd: false, last_bright: 0, cloud: Vec::new(), filejob: None, download: None, agent: None, note: None, ram: None, update: false, top: None, strip: Vec::new(),
        last_act_file: 0, last_dl_scan: 0, dl_seen: Vec::new(), prefs: Prefs { pos: 0, size_pct: 100, material: 0, color: 0, anim: 0, expr: false, show_transfer: true, show_music: true, show_timer: true, show_notes: true, show_system: true, priority: 0, fullscreen: 0, maximized: 0, click: 0 }, prefs_at: 0,
    }) };
}
thread_local! {
    static DATE_W: Cell<i32> = const { Cell::new(0) }; // how wide the open island last drew its date line, window px (0: not drawn)
}
static POLLING: AtomicBool = AtomicBool::new(false);
static HWND_ISL: AtomicIsize = AtomicIsize::new(0); // for the media events' threads and the keyboard hook

impl State {
    fn flash(&mut self, icon: VecIcon, text: String, level: i32, ms: u64) {
        self.hud = Some(Hud { icon, text, level, until: now() + ms });
        self.dirty = true;
    }
}

fn on() -> bool {
    crate::opt(Opt::Island) != 0
}
fn prefs() -> Prefs {
    ST.with_borrow(|s| s.prefs)
}
/// Re-reads the island_* fields at most four times a second (cfg() clones the whole config, so
/// never per frame): a Settings toggle lands within a quarter second, and a change redraws at once.
fn refresh_prefs(t: u64) {
    let due = ST.with_borrow(|s| s.prefs_at == 0 || t.saturating_sub(s.prefs_at) >= 250);
    if !due {
        return;
    }
    let p = Prefs::from_cfg(&crate::personal_ui::cfg());
    ST.with_borrow_mut(|s| {
        s.prefs_at = t;
        if s.prefs != p {
            s.prefs = p;
            s.dirty = true;
        }
    });
    SIZE_SCALE.set(p.scale());
}
/// The window's left edge for its position: centred, or inset from the left / right screen edge
/// by `margin` px (the render and the pointer zone share this, so they cannot disagree). Pure.
fn island_x(screen_w: i32, w: i32, pos: u8, margin: i32) -> i32 {
    match pos {
        1 => margin,
        2 => screen_w - w - margin,
        _ => (screen_w - w) / 2,
    }
    .clamp(0, (screen_w - w).max(0))
}
/// The centre x of the resting island, for the pointer zone and the maximized check.
unsafe fn zone_cx() -> i32 {
    let w = sc(NUB.0.round() as i32);
    island_x(GetSystemMetrics(SM_CXSCREEN), w, prefs().pos, sc(12)) + w / 2
}
fn notch() -> bool {
    crate::opt(Opt::IslandNotch) != 0
}
/// What is left at rest: 0 the line, 1 nothing, 2 a pill with the clock.
fn rest_mode() -> u32 {
    crate::opt(Opt::IslandRest).min(2)
}
/// It shows changes by itself.
fn hud_on() -> bool {
    on() && crate::opt(Opt::IslandQuiet) == 0
}
fn media() -> Option<crate::quick::Media> {
    // Cloning Media (title/artist/app strings) every 16 ms frame was
    // pure churn: cache the clone, refresh only when the session's
    // identity or play state changed, or its position went stale.
    thread_local! { static CACHE: RefCell<Option<crate::quick::Media>> = const { RefCell::new(None) }; }
    let fresh = crate::quick::MEDIA.lock().ok().and_then(|m| {
        let cur = m.as_ref()?;
        let stale = CACHE.with_borrow(|c| match c.as_ref() {
            None => true,
            Some(old) => {
                old.title != cur.title || old.artist != cur.artist || old.playing != cur.playing || old.len != cur.len
                    || cur.at.saturating_sub(old.at) >= 1000
            }
        });
        stale.then(|| cur.clone())
    });
    if let Some(m) = fresh {
        CACHE.with_borrow_mut(|c| *c = Some(m));
    } else if crate::quick::MEDIA.lock().ok().is_some_and(|m| m.is_none()) {
        CACHE.with_borrow_mut(|c| *c = None);
    }
    CACHE.with_borrow(|c| c.clone())
}
fn now() -> u64 {
    unsafe { GetTickCount64() }
}

/// A fullscreen game, video or presentation, as Windows itself reports it (QUNS_BUSY / D3D fullscreen / presentation).
/// Not the bar's own rule: a maximized app must never hide the island.
/// Asked at most twice a second (it is not free, and every animation frame wants it).
unsafe fn fullscreen_app() -> bool {
    // the bar's own look at the window in front comes first: Windows' answer below needs Explorer's taskbar, which is
    // not there under WinRust (it then says nothing at all, and the island stood over videos and games)
    if FULLSCREEN.load(Relaxed) {
        return true;
    }
    thread_local! { static FS: Cell<(u64, bool)> = const { Cell::new((0, false)) }; }
    let (at, v) = FS.get();
    if now().saturating_sub(at) < 500 {
        return v;
    }
    let v = crate::quns_fullscreen();
    FS.set((now(), v));
    v
}

/// Does the open island stay open? `over`: the pointer is on it; `quiet`: ms since the pointer last moved there, or
/// since it left; `pinned`: a click asked to keep it. Nothing keeps it open for good.
pub(crate) fn stays_open(over: bool, quiet: u64, pinned: bool) -> bool {
    quiet < if pinned { PIN_MS } else if over { IDLE_MS } else { GRACE_MS }
}

/// Which size the island wants now. Pure, so the rules have tests. `open`: the pointer opened it or a click keeps it
/// open; `hud`: it has a change to show; `rest`: the setting (rest_mode); `covered`: a maximized window is under it.
/// `strong` / `weak`: the top live activity holds the pill over a maximized window, or gets out of its way.
/// `maximized`: 0 the nub rule above, 1 the full pill stays over a maximized window, 2 nothing rests there at all
/// (a deliberate hover still opens it and a change still flashes: those are the user's own doing, not resting).
pub(crate) fn target(open: bool, hud: bool, rest: u32, strong: bool, weak: bool, covered: bool, maximized: u8) -> Size {
    if open {
        Size::Expanded
    } else if hud {
        Size::Hud
    } else if covered && maximized == 2 {
        Size::Hidden
    } else if strong || (weak && (!covered || maximized == 1)) {
        Size::Compact // a live activity: a transfer or the timer the user asked for, music, a fresh notification
    } else {
        match rest {
            1 => Size::Hidden,
            2 if !covered || maximized == 1 => Size::Compact,
            _ => Size::Nub, // also the clock pill over a maximized window: it would sit on the title bar or the tabs
        }
    }
}

fn dims(s: Size, compact_w: f32, has_media: bool, strip_rows: usize) -> (f32, f32) {
    let (w, h) = match s {
        Size::Hidden => (NUB.0, 2.0),
        Size::Nub => NUB,
        Size::Compact => (compact_w, COMPACT.1),
        Size::Hud => HUD,
        Size::Expanded if has_media => (EXPANDED.0, EXPANDED.1 + strip_rows as f32 * STRIP_ROW),
        Size::Expanded => (EXPANDED_IDLE.0, EXPANDED_IDLE.1 + strip_rows as f32 * STRIP_ROW),
    };
    // the notch's extra height is for what it shows; the line at rest stays as thin as it is
    (w, h + if notch() && !matches!(s, Size::Hidden | Size::Nub) { NOTCH_EXTRA } else { 0.0 })
}

/// One step of a critically-damped-ish spring toward `to` (Apple's island overshoots a touch: so does this).
pub(crate) fn spring(x: f32, v: f32, to: f32, dt: f32) -> (f32, f32) {
    spring_damped(x, v, to, dt, 700.0, 48.0) // stiffness: open / close in about a quarter second; damping: a hint of overshoot
}

fn spring_damped(mut x: f32, mut v: f32, to: f32, dt: f32, k: f32, d: f32) -> (f32, f32) {
    // small fixed sub-steps: a late frame (50 ms) must not make the spring blow up
    let n = (dt / 0.004).ceil().max(1.0) as u32;
    let h = dt / n as f32;
    for _ in 0..n {
        v += (k * (to - x) - d * v) * h;
        x += v * h;
    }
    (x, v)
}

/// One animation step under `island_animation`: 0 the spring above, 1 smooth (softer and
/// overdamped, so it glides in without overshooting), 2 instant (there, no motion at all). Pure.
pub(crate) fn anim_step(x: f32, v: f32, to: f32, dt: f32, anim: u8) -> (f32, f32) {
    match anim {
        1 => spring_damped(x, v, to, dt, 320.0, 42.0), // damping past critical (2*sqrt(320) = 35.8): no overshoot
        2 => (to, 0.0),
        _ => spring(x, v, to, dt),
    }
}

/// The window's top-left y in screen px: under a bar at the top, else at the screen edge (a notch touches it).
unsafe fn top_y() -> i32 {
    edge_y() + if notch() { 0 } else { sc(TOP_GAP as i32) }
}

/// The y the island's zone starts at: the screen's top edge, or the lower edge of a bar that is there.
unsafe fn edge_y() -> i32 {
    if at_top() { bar_h() } else { 0 }
}

/// The open island's buttons, in window px. With a player: its position line and previous, play / pause, next at the
/// left of the bottom row. Always: mute, the next sound output, a screenshot and the timer (wider while it runs: it
/// shows the time left) at the right, in the bottom row with a player and beside the clock without one. Without a player
/// the date line under the clock (`date_w` px wide, 0 when it is not drawn) opens the month; it stops short of the battery.
/// `strip_h` is the activity strip's height at the very bottom: everything above it keeps its old place.
pub(crate) fn buttons(w: i32, h: i32, has_media: bool, timer: bool, date_w: i32, strip_h: i32) -> Vec<(RECT, Btn)> {
    let mut v = Vec::with_capacity(9);
    let base = h - strip_h; // the bottom of the usual content, above the strip
    if !has_media && date_w > 0 {
        let cy = base - sc(19);
        v.push((RECT { left: sc(9), top: cy - sc(12), right: (sc(25) + date_w).min(w - sc(104)), bottom: cy + sc(12) }, Btn::Date));
    }
    let cy = base - sc(if has_media { 22 } else { 57 });
    let sq = |x: i32, d: i32| RECT { left: x, top: cy - d / 2, right: x + d, bottom: cy - d / 2 + d };
    if has_media {
        v.push((RECT { left: sc(14), top: base - sc(53), right: w - sc(14), bottom: base - sc(39) }, Btn::Seek));
        v.push((sq(sc(14), sc(26)), Btn::Prev));
        v.push((sq(sc(46), sc(30)), Btn::Play));
        v.push((sq(sc(82), sc(26)), Btn::Next));
    }
    let tw = sc(if timer { 54 } else { 26 });
    let mut x = w - sc(14) - tw;
    v.push((RECT { left: x, top: cy - sc(13), right: x + tw, bottom: cy - sc(13) + sc(26) }, Btn::Timer));
    for b in [Btn::Shot, Btn::Output, Btn::Mute] {
        x -= sc(32);
        v.push((sq(x, sc(26)), b));
    }
    v
}

/// The activity strip's rows at the open island's bottom, in window px: one per row, inset
/// from the sides, the last row clear of the pill's rounded bottom.
pub(crate) fn strip_rects(w: i32, h: i32, rows: usize) -> Vec<RECT> {
    let rh = sc(STRIP_ROW as i32);
    (0..rows)
        .map(|i| {
            let top = h - rh * (rows - i) as i32;
            RECT { left: sc(10), top: top + sc(1), right: w - sc(10), bottom: top + rh - sc(1) }
        })
        .collect()
}

/// How far below the island's top the month from its date starts, logical px: clear of the clock pill at rest.
fn month_gap() -> i32 {
    (COMPACT.1 + if notch() { NOTCH_EXTRA } else { 0.0 }) as i32 + 10
}

/// The open island is tall enough for its buttons (they appear once it has grown).
fn has_controls(h: i32) -> bool {
    h > sc(68)
}

fn hit(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn mmss(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// Where the track is now: a playing one has moved on since its position was read.
fn pos_now(m: &crate::quick::Media) -> i64 {
    let on = if m.playing { crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { 0 };
    (m.pos + on).clamp(0, m.len.max(0))
}

// ---------- live activities: sources, then what the pill and the strip show ----------

fn downloading_text() -> &'static str {
    t!("Загрузка", "Downloading", ja: "ダウンロード中", pt: "Baixando", zh: "正在下载", cs: "Stahování", es: "Descargando", de: "Wird heruntergeladen", fr: "Téléchargement", tr: "İndiriliyor", tw: "正在下載", ko: "다운로드 중")
}
fn uploading_text() -> &'static str {
    t!("Отправка", "Uploading", ja: "アップロード中", pt: "Enviando", zh: "正在上传", cs: "Nahrávání", es: "Subiendo", de: "Wird hochgeladen", fr: "Envoi", tr: "Yükleniyor", tw: "正在上傳", ko: "업로드 중")
}
fn timer_text() -> &'static str {
    t!("Таймер", "Timer", ja: "タイマー", pt: "Temporizador", zh: "计时器", cs: "Časovač", es: "Temporizador", de: "Timer", fr: "Minuteur", tr: "Zamanlayıcı", tw: "計時器", ko: "타이머")
}

/// A published activity's name when the writer sent none: the work itself, in the explorer's own
/// words for it. The writers name their work already, so this is only the tolerant fallback.
fn kind_text(kind: ActKind) -> &'static str {
    match kind {
        ActKind::Copy => t!("Копирование", "Copying", ja: "コピー中", pt: "Copiando", zh: "正在复制", cs: "Kopírování", es: "Copiando", de: "Kopieren", fr: "Copie", tr: "Kopyalanıyor", tw: "正在複製", ko: "복사 중"),
        ActKind::Move => t!("Перемещение", "Moving", ja: "移動中", pt: "Movendo", zh: "正在移动", cs: "Přesouvání", es: "Moviendo", de: "Verschieben", fr: "Déplacement", tr: "Taşınıyor", tw: "正在移動", ko: "이동 중"),
        ActKind::Pack => t!("Упаковка", "Packing", ja: "圧縮中", pt: "Compactando", zh: "正在压缩", cs: "Balení", es: "Comprimiendo", de: "Packen", fr: "Création de l’archive", tr: "Paketleniyor", tw: "正在壓縮", ko: "압축 중"),
        ActKind::Extract => t!("Распаковка", "Extracting", ja: "展開中", pt: "Extraindo", zh: "正在解压", cs: "Rozbalování", es: "Extrayendo", de: "Entpacken", fr: "Extraction", tr: "Çıkarılıyor", tw: "正在解壓縮", ko: "압축 푸는 중"),
        ActKind::Delete => t!("Удаление", "Deleting", ja: "削除中", pt: "Excluindo", zh: "正在删除", cs: "Mazání", es: "Eliminando", de: "Löschen", fr: "Suppression", tr: "Siliniyor", tw: "正在刪除", ko: "삭제 중"),
        ActKind::Upload => uploading_text(),
        ActKind::Download | ActKind::LocalDownload => downloading_text(),
        ActKind::Backup => t!("Автокопия папок", "Auto backup", ja: "自動バックアップ", pt: "Cópia automática", zh: "自动备份", cs: "Automatická záloha", es: "Copia automática", de: "Automatische Sicherung", fr: "Sauvegarde automatique", tr: "Otomatik yedek", tw: "自動備份", ko: "자동 백업"),
        ActKind::Timer => timer_text(),
        ActKind::Update => t!("Обновление готово", "Update ready", ja: "更新の準備ができました", pt: "Atualização pronta", zh: "更新已就绪", cs: "Aktualizace je připravená", es: "Actualización lista", de: "Update bereit", fr: "Mise à jour prête", tr: "Güncelleme hazır", tw: "更新已就緒", ko: "업데이트 준비됨"),
        ActKind::Record => t!("Запись экрана", "Screen recording", ja: "画面録画", pt: "Gravação de tela", zh: "屏幕录制", cs: "Nahrávání obrazovky", es: "Grabación de pantalla", de: "Bildschirmaufnahme", fr: "Enregistrement d'écran", tr: "Ekran kaydı", tw: "螢幕錄製", ko: "화면 녹화"),
        ActKind::Music | ActKind::Note | ActKind::System => "",
    }
}

fn update_detail() -> &'static str {
    t!("Нужна перезагрузка", "Restart to finish", ja: "再起動して完了", pt: "Reinicie para terminar", zh: "重启以完成", cs: "Restartujte pro dokončení", es: "Reinicia para terminar", de: "Neustart zum Abschließen", fr: "Redémarrez pour terminer", tr: "Bitirmek için yeniden başlat", tw: "重新啟動以完成", ko: "다시 시작해 완료")
}

/// What clicking an activity row does, shown while the pointer rests on it.
fn strip_label(a: &Activity) -> String {
    match a.kind {
        ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete => t!("Открыть ход работы", "Open progress", ja: "進行状況を開く", pt: "Abrir o progresso", zh: "打开进度", cs: "Otevřít průběh", es: "Abrir el progreso", de: "Fortschritt öffnen", fr: "Ouvrir la progression", tr: "İlerlemeyi aç", tw: "開啟進度", ko: "진행 상황 열기").to_string(),
        ActKind::Upload | ActKind::Download => t!("Открыть TeleDrive", "Open TeleDrive", ja: "TeleDrive を開く", pt: "Abrir o TeleDrive", zh: "打开 TeleDrive", cs: "Otevřít TeleDrive", es: "Abrir TeleDrive", de: "TeleDrive öffnen", fr: "Ouvrir TeleDrive", tr: "TeleDrive'ı aç", tw: "開啟 TeleDrive", ko: "TeleDrive 열기").to_string(),
        ActKind::Backup => t!("Открыть автокопию", "Open auto backup", ja: "自動バックアップを開く", pt: "Abrir a cópia automática", zh: "打开自动备份", cs: "Otevřít automatickou zálohu", es: "Abrir la copia automática", de: "Automatische Sicherung öffnen", fr: "Ouvrir la sauvegarde automatique", tr: "Otomatik yedeği aç", tw: "開啟自動備份", ko: "자동 백업 열기").to_string(),
        ActKind::Update => t!("Открыть Центр обновления", "Open Windows Update", ja: "Windows Update を開く", pt: "Abrir o Windows Update", zh: "打开 Windows 更新", cs: "Otevřít Windows Update", es: "Abrir Windows Update", de: "Windows Update öffnen", fr: "Ouvrir Windows Update", tr: "Windows Update'i aç", tw: "開啟 Windows Update", ko: "Windows 업데이트 열기").to_string(),
        ActKind::LocalDownload => t!("Открыть папку загрузок", "Open Downloads", ja: "ダウンロードを開く", pt: "Abrir Downloads", zh: "打开下载文件夹", cs: "Otevřít Stažené soubory", es: "Abrir Descargas", de: "Downloads öffnen", fr: "Ouvrir Téléchargements", tr: "İndirilenler'i aç", tw: "開啟下載資料夾", ko: "다운로드 열기").to_string(),
        ActKind::Note => t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知", cs: "Oznámení", es: "Notificaciones", de: "Benachrichtigungen", fr: "Notifications", tr: "Bildirimler", tw: "通知", ko: "알림").to_string(),
        ActKind::Timer => t!("+5 мин", "+5 min", ja: "+5 分", pt: "+5 min", zh: "+5 分钟", cs: "+5 min", es: "+5 min", de: "+5 Min.", fr: "+5 min", tr: "+5 dk", tw: "+5 分鐘", ko: "+5분").to_string(),
        ActKind::System => t!("Быстрые настройки", "Quick settings", ja: "クイック設定", pt: "Configurações rápidas", zh: "快速设置", cs: "Rychlá nastavení", es: "Configuración rápida", de: "Schnelleinstellungen", fr: "Paramètres rapides", tr: "Hızlı ayarlar", tw: "快速設定", ko: "빠른 설정").to_string(),
        ActKind::Music => a.title.clone(),
        ActKind::Record => t!("Остановить запись", "Stop recording", ja: "録画を停止", pt: "Parar a gravação", zh: "停止录制", cs: "Zastavit nahrávání", es: "Detener la grabación", de: "Aufnahme stoppen", fr: "Arrêter l'enregistrement", tr: "Kaydı durdur", tw: "停止錄製", ko: "녹화 중지").to_string(),
    }
}

/// One published activity line, `kind|title|pct|until_unix_ms` (the explorer writes it while the
/// work runs; an empty pct is a percent not known yet). Tolerant: a title may itself hold `|`,
/// anything malformed or past its deadline is no activity at all. Pure.
fn parse_activity_line(line: &str, now_unix_ms: u64) -> Option<Activity> {
    let (kind, rest) = line.trim().split_once('|')?;
    let (rest, until) = rest.rsplit_once('|')?;
    if until.trim().parse::<u64>().ok()? <= now_unix_ms {
        return None; // expired: the writer stopped saying it is alive
    }
    let (title, pct) = match rest.rsplit_once('|') {
        Some((title, pct)) => (title, pct.trim().parse::<u32>().ok().map(|p| p.min(100))),
        None => (rest, None),
    };
    let kind = match kind.trim() {
        "copy" => ActKind::Copy,
        "move" => ActKind::Move,
        "pack" => ActKind::Pack,
        "extract" => ActKind::Extract,
        "delete" => ActKind::Delete,
        "upload" => ActKind::Upload,
        "download" => ActKind::Download,
        "backup" => ActKind::Backup,
        _ => return None,
    };
    let title = title.trim();
    let title = if title.is_empty() { kind_text(kind) } else { title };
    // a percent at the right, or the work's own word while it is unknown; a file job's title
    // already says the work ("Copying · big.iso"), so its right side stays clear for the bar
    let detail = match pct {
        Some(p) => format!("{p}%"),
        None if kind.file_job() => String::new(),
        None => kind_text(kind).to_string(),
    };
    Some(Activity { kind, title: title.to_string(), detail, pct, recv: false })
}

/// A published activity file: a line per activity (TeleDrive's transfer and its backup share one
/// file; the file job has its own, so the writers never overwrite each other). The first line of a
/// kind stands, a planted file cannot flood the strip. Pure.
pub(crate) fn parse_activity_lines(text: &str, now_unix_ms: u64) -> Vec<Activity> {
    let mut out: Vec<Activity> = Vec::new();
    for line in text.lines().take(8) {
        if let Some(a) = parse_activity_line(line, now_unix_ms) {
            if !out.iter().any(|b| b.kind == a.kind) {
                out.push(a);
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn parse_activity_file(text: &str, now_unix_ms: u64) -> Option<Activity> {
    parse_activity_lines(text, now_unix_ms).into_iter().next()
}

/// The moving segment of a loading bar: a third of the track, sliding through it and wrapping,
/// clamped inside. `phase` is the island's animation clock in seconds. Pure.
pub(crate) fn loading_segment(x0: i32, x1: i32, phase: f32) -> (i32, i32) {
    let w = (x1 - x0).max(0) as f32;
    let seg = w / 3.0;
    let at = x0 as f32 + ((phase * 0.55).fract() * (w + seg) - seg);
    ((at.max(x0 as f32)) as i32, ((at + seg).min(x1 as f32)) as i32)
}

/// The name a partial download will have when it lands, when `name` is one: Chrome's
/// `.crdownload`, Firefox's `.part`, Safari-style `.download`. Pure.
pub(crate) fn partial_title(name: &str) -> Option<String> {
    let low = name.to_lowercase();
    for ext in [".crdownload", ".download", ".part"] {
        if low.ends_with(ext) && name.len() > ext.len() {
            return Some(name[..name.len() - ext.len()].to_string());
        }
    }
    None
}

/// A partial download is running while it was seen changing size, or was written, recently:
/// a stale `.part` from last week is litter, not an activity. Pure.
pub(crate) fn download_live(changed_ago_ms: Option<u64>, written_ago_ms: Option<u64>) -> bool {
    changed_ago_ms.is_some_and(|a| a <= DL_LIVE_MS) || written_ago_ms.is_some_and(|a| a <= DL_LIVE_MS)
}

/// A size the pill can show: `812 KB`, `3.4 MB`. Pure.
pub(crate) fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Memory load in percent, the same reading the bar's RAM widget shows.
fn ram_pct() -> Option<u32> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.dwMemoryLoad)
}

/// The system row: battery and RAM as they are. It only claims the compact pill as a warning
/// (battery low off the charger, memory nearly full); the strip always shows it.
fn system_activity(ram: Option<u32>) -> (Activity, bool) {
    let (pct, ac) = BAT.get();
    let warn = ((0..=20).contains(&pct) && !ac) || ram.is_some_and(|r| r >= 85);
    let title = match (pct >= 0, ram) {
        (true, Some(r)) => format!("{pct}% · RAM {r}%"),
        (true, None) => format!("{pct}%"),
        (false, Some(r)) => format!("RAM {r}%"),
        (false, None) => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템").to_string(),
    };
    (Activity { kind: ActKind::System, title, detail: String::new(), pct: ram, recv: false }, warn)
}

/// Scans Downloads for a partial file still growing (the caller keeps this to every two
/// seconds, and only names that look partial are stat'ed). The most recently active one wins.
fn scan_downloads(s: &mut State, t: u64) -> Option<Activity> {
    let dir = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    let mut best: Option<(u64, u64, Activity)> = None; // (last activity tick, size, activity)
    let mut seen: Vec<(PathBuf, u64, u64)> = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten().take(4096) {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(title) = partial_title(&name) else { continue };
        let Ok(md) = e.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let (path, size) = (e.path(), md.len());
        let changed = match s.dl_seen.iter().find(|(p, _, _)| *p == path) {
            Some(&(_, old, at)) if old == size => at,
            Some(_) => t, // it grew since the last scan: it is running
            None => 0,    // first sight: only a fresh write says it is running
        };
        seen.push((path, size, changed));
        let written_ago = md.modified().ok().and_then(|m| m.elapsed().ok()).map(|d| d.as_millis() as u64);
        let changed_ago = (changed != 0).then(|| t.saturating_sub(changed));
        if download_live(changed_ago, written_ago) {
            let at = changed.max(t.saturating_sub(written_ago.unwrap_or(u64::MAX)));
            let act = Activity { kind: ActKind::LocalDownload, title, detail: fmt_size(size), pct: None, recv: false };
            if best.as_ref().is_none_or(|(bat, bsize, _)| (at, size) > (*bat, *bsize)) {
                best = Some((at, size, act));
            }
        }
    }
    s.dl_seen = seen; // landed or deleted partials are forgotten
    best.map(|(_, _, a)| a)
}

/// One published activity file, bounded: a planted giant file is not read whole once a second.
fn read_activity_file(name: &str) -> Vec<Activity> {
    let path = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WinRust").join(name);
    let text = std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() <= 64 * 1024).and_then(|_| std::fs::read_to_string(&path).ok());
    text.as_deref().map_or_else(Vec::new, |x| parse_activity_lines(x, unix_ms()))
}

/// Refreshes the activity sources on their own slow clocks: the published files and RAM at most
/// once a second, the Downloads scan at most every two, the update key at most every ten (its own
/// cache). A source whose show switch is off is not read at all. Nothing here polls hard, and with
/// the island off its timer is dead, so none of this runs at all.
/// One personal.txt value (Settings writes it; absent = empty = off).
static REMINDER_LEAD_MIN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn personal_value(key: &str) -> String {
    i18n::style::data_file("personal.txt")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| t.lines().filter_map(|l| l.split_once('='))
            .rfind(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_string()))
        .unwrap_or_default()
}

/// Newest unanswered coding-agent permission request (winrust-agent
/// writes agent-permission-<id>.txt; the decision file answers it).
/// Expired requests read as nothing: the agent falls back to its own
/// prompt, never to an allow.
fn read_agent_permission() -> Option<winrust_common::agent_activity::PermissionRequest> {
    if personal_value("agent-activity") != "1" {
        return None;
    }
    let base = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WinRust").join("agent");
    let mut best: Option<winrust_common::agent_activity::PermissionRequest> = None;
    for entry in std::fs::read_dir(&base).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("agent-permission-") || !name.ends_with(".txt") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        if text.len() > 128 * 1024 {
            continue;
        }
        if let Some(req) = winrust_common::agent_activity::permission_from_text(&text) {
            let answered = base.join(winrust_common::agent_activity::decision_file_name(&req.id)).is_file();
            let fresh = unix_ms().saturating_sub(req.asked_at_ms) <= req.timeout_ms.max(1);
            if !answered && fresh && best.as_ref().is_none_or(|b| req.asked_at_ms > b.asked_at_ms) {
                best = Some(req);
            }
        }
    }
    best
}

fn decide_agent(decision: winrust_common::agent_activity::Decision) {
    let Some(req) = read_agent_permission() else { return };
    // risky commands never get Always (the model locks it; honour here)
    let decision = if decision == winrust_common::agent_activity::Decision::AlwaysAllow
        && req.risk.risk == winrust_common::agent_activity::Risk::Risky {
        winrust_common::agent_activity::Decision::AllowOnce
    } else {
        decision
    };
    let base = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WinRust").join("agent");
    let _ = std::fs::create_dir_all(&base);
    let text = winrust_common::agent_activity::decision_to_text(&req.id, decision, unix_ms());
    match std::fs::write(base.join(winrust_common::agent_activity::decision_file_name(&req.id)), text) {
        Ok(()) => set_status(format!("{}: {}", req.tool, req.summary)),
        Err(e) => set_status(format!("{e}")),
    }
}

/// Newest coding-agent activity file, when the Settings switch is on.
/// Stale files read as nothing (the model decides), never as live work.
fn read_agent_activity() -> Option<Activity> {
    let base = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("WinRust");
    if personal_value("agent-activity") != "1" {
        return None;
    }
    let mut best: Option<(u64, winrust_common::agent_activity::AgentEvent)> = None;
    for entry in std::fs::read_dir(base.join("agent")).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("agent-activity-") || !name.ends_with(".txt") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        if text.len() > 64 * 1024 {
            continue;
        }
        if let Some(ev) = winrust_common::agent_activity::event_from_text(&text) {
            if best.as_ref().is_none_or(|(at, _)| ev.at_ms > *at) {
                best = Some((ev.at_ms, ev));
            }
        }
    }
    let (_, ev) = best?;
    if unix_ms().saturating_sub(ev.at_ms) > winrust_common::agent_activity::STALE_AFTER_MS {
        return None;
    }
    Some(Activity {
        kind: ActKind::Note,
        title: ev.summary(),
        detail: match &ev.quota {
            Some(q) => format!("{} · {}%", ev.detail, q.used_pct),
            None => ev.detail.clone(),
        },
        pct: ev.fraction().map(|f| (f * 100.0).round() as u32),
        recv: false,
    })
}

fn refresh_activities(t: u64) {
    ST.with_borrow_mut(|s| {
        if s.last_act_file == 0 || t.saturating_sub(s.last_act_file) >= 1000 {
            s.last_act_file = t;
            let (cloud, filejob) = if s.prefs.show_transfer {
                (read_activity_file("island-activity.txt"), read_activity_file("island-filejob.txt").into_iter().next())
            } else {
                (Vec::new(), None)
            };
            if s.cloud != cloud {
                s.cloud = cloud;
                s.dirty = true;
            }
            if s.filejob != filejob {
                s.filejob = filejob;
                s.dirty = true;
            }
            REMINDER_LEAD_MIN.store(personal_value("reminder-lead-min").parse().unwrap_or(0), Relaxed);
            let agent = read_agent_activity();
            if s.agent != agent {
                s.agent = agent;
                s.dirty = true;
            }
            let (ram, update) = if s.prefs.show_system { (ram_pct(), crate::mac::update_waits()) } else { (None, false) };
            if s.ram != ram {
                s.ram = ram;
                s.dirty = true;
            }
            if s.update != update {
                s.update = update;
                s.dirty = true;
            }
        }
        if s.last_dl_scan == 0 || t.saturating_sub(s.last_dl_scan) >= 2000 {
            s.last_dl_scan = t;
            let download = if s.prefs.show_transfer { scan_downloads(s, t) } else { s.dl_seen.clear(); None };
            if s.download != download {
                s.download = download;
                s.dirty = true;
            }
        }
    });
}

/// What the compact pill and the open strip show now, from the sources and the player. Both follow
/// the one priority order (`ActKind::rank`, under the preset); of equals the source order below
/// stands (the file job the user just started, then TeleDrive, then a browser download). The strip
/// keeps the last notification for the session and the system row, capped at STRIP_MAX rows with the
/// lowest priority dropping first; the pill's notification and system warning are the fresh /
/// noteworthy ones only, and a waiting update holds the pill only when nothing fresher does.
fn build_activities(s: &State, m: Option<&crate::quick::Media>, t: u64, p: Prefs) -> (Option<Activity>, Vec<Activity>) {
    let timer = (s.timer_end != 0).then(|| Activity {
        kind: ActKind::Timer,
        title: timer_text().to_string(),
        detail: mmss(s.timer_end.saturating_sub(t) as i64 + 999),
        pct: None,
        recv: false,
    });
    let music = m.filter(|m| m.playing).map(|m| Activity {
        kind: ActKind::Music,
        title: m.title.clone(),
        detail: m.artist.clone(),
        pct: (m.len > 0).then(|| (pos_now(m) * 100 / m.len).clamp(0, 100) as u32),
        recv: false,
    });
    let note = s.note.as_ref().map(|(text, _)| Activity { kind: ActKind::Note, title: text.clone(), detail: String::new(), pct: None, recv: false });
    let rec = crate::record::status();
    let recording = rec.recording.then(|| Activity {
        kind: ActKind::Record,
        title: format!("REC {}", winrust_common::record::fmt_elapsed(t.saturating_sub(rec.started_tick))),
        detail: format!("{}x{}", rec.width, rec.height),
        pct: None,
        recv: false,
    });
    let note_fresh = s.note.as_ref().is_some_and(|(_, at)| t.saturating_sub(*at) <= NOTE_FRESH_MS);
    // QR receive card (send_server writes the shared receive state;
    // progress while bytes land, the saved image's thumbnail once done,
    // click = cancel / open / resend by state) and the reminder lead
    // banner (Settings reminder-lead-min; the common reminders model
    // decides due-ness from the calendar store's next occurrence).
    let recv = receive_snapshot();
    let receive = recv.state.shows(t.saturating_sub(recv.at)).then(|| Activity {
        kind: ActKind::Download,
        title: receive_title(recv.state),
        detail: if recv.name.is_empty() { recv.state.pct().map_or_else(String::new, |p| format!("{p}%")) } else { recv.name.clone() },
        pct: recv.state.pct().map(u32::from),
        recv: true,
    });
    let lead_min: i64 = REMINDER_LEAD_MIN.load(Relaxed);
    let reminder_due = (lead_min > 0).then(|| {
        let n = crate::rem::now();
        crate::rem::on_day((n.0, n.1, n.2)).into_iter()
            .filter(|r| {
                let mins = (r.at.3 * 60 + r.at.4) - (n.3 * 60 + n.4);
                (0..=lead_min as i32).contains(&mins)
            })
            .min_by_key(|r| r.at)
            .map(|r| Activity {
                kind: ActKind::Note,
                title: r.text.clone(),
                detail: format!("{:02}:{:02}", r.at.3, r.at.4),
                pct: None,
                recv: false,
            })
    }).flatten();
    let (system, warn) = system_activity(s.ram);
    let update = s.update.then(|| Activity {
        kind: ActKind::Update,
        title: kind_text(ActKind::Update).to_string(),
        detail: update_detail().to_string(),
        pct: None,
        recv: false,
    });
    // the show switches filter here, once: a hidden kind reaches neither the pill nor the strip
    // (the timer still rings and the player still opens; only the activity rows go)
    let mut cands: Vec<Activity> = Vec::with_capacity(9);
    cands.extend(s.filejob.iter().cloned());
    cands.extend(s.cloud.iter().cloned());
    cands.extend(s.download.iter().cloned());
    cands.extend(s.agent.iter().cloned());
    cands.extend(receive.iter().cloned());
    cands.extend(reminder_due.iter().cloned());
    cands.extend(recording.iter().cloned());
    cands.extend(timer.iter().cloned());
    cands.extend(music);
    if note_fresh {
        cands.extend(note.iter().cloned());
    }
    cands.extend(update.iter().cloned());
    if warn {
        cands.push(system.clone());
    }
    cands.retain(|a| a.kind.shown(p));
    let top = choose_activity_preset(&cands, p.priority).cloned();
    let mut strip: Vec<Activity> = Vec::with_capacity(8);
    strip.extend(s.filejob.iter().cloned());
    strip.extend(s.cloud.iter().cloned());
    strip.extend(s.download.iter().cloned());
    strip.extend(s.agent.iter().cloned());
    strip.extend(receive);
    strip.extend(reminder_due);
    strip.extend(recording);
    strip.extend(timer);
    strip.extend(note);
    strip.extend(update);
    strip.push(system);
    strip.retain(|a| a.kind.shown(p));
    // one order for pill and strip (stable: equals keep their source order), lowest priority cut
    strip.sort_by_key(|a| a.kind.rank_preset(p.priority));
    strip.truncate(STRIP_MAX);
    (top, strip)
}

/// Creates the window once (on the bar's thread) and shows or hides it for the setting. Safe to call any time.
pub(crate) unsafe fn update() {
    if ST.with_borrow(|s| s.hwnd.is_null()) {
        if !on() {
            return; // nothing to make until it is switched on
        }
        let hi = GetModuleHandleW(null());
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
        // click-through until it is opened: at rest and while it shows a change it must never take a click
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let h = CreateWindowExW(ex, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
        if h.is_null() {
            return;
        }
        ST.with_borrow_mut(|s| {
            s.hwnd = h;
            HWND_ISL.store(h as isize, Relaxed);
            (s.w, s.h) = (NUB.0 * 0.5, 2.0); // grows in from a dot
        });
        // files dropped on the open tab frame land on the Tools shelf; the
        // message filter lets an elevated bar hear drops from ordinary apps
        DragAcceptFiles(h, 1);
        // the guide message too: Settings (unelevated) sends Try now here
        for msg in [WM_DROPFILES, 0x49 /* WM_COPYGLOBALDATA */, guide_msg()] {
            ChangeWindowMessageFilterEx(h, msg, MSGFLT_ALLOW, null_mut());
        }
    }
    refresh_prefs(now());
    poll_media();
    watch_media();
    let h = ST.with_borrow_mut(|s| {
        s.dirty = true;
        s.hwnd
    });
    arm_timer_now(h, FRAME_MS); // step() fades it in or out and slows the timer when it rests
}

/// Reads the media session on a worker thread (WinRT calls wait); one at a time.
fn poll_media() {
    if POLLING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        crate::quick::read_media();
        POLLING.store(false, Relaxed);
    });
}

/// Windows' media events: a new track, play / pause, or another player taking over are read and shown at once
/// (the poll alone showed them up to a second and a half late). The handlers run on WinRT's threads.
fn watch_media() {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        use windows::Foundation::TypedEventHandler;
        use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager};
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let Ok(mgr) = Manager::RequestAsync().and_then(|a| a.join()) else {
            WATCHING.store(false, Relaxed);
            return; // the poll still works
        };
        fn refresh() {
            crate::quick::read_media();
            let h = HWND_ISL.load(Relaxed) as HWND;
            if !h.is_null() {
                unsafe { PostMessageW(h, WM_MEDIA, 0, 0) };
            }
        }
        // the session whose events we hear, with its two tokens; swapped when another player becomes current
        static CUR: std::sync::Mutex<Option<(Session, i64, i64)>> = std::sync::Mutex::new(None);
        fn hook(m: &Manager) {
            let mut cur = CUR.lock().unwrap();
            if let Some((old, a, b)) = cur.take() {
                let _ = old.RemoveMediaPropertiesChanged(a);
                let _ = old.RemovePlaybackInfoChanged(b);
            }
            if let Some(s) = crate::quick::preferred_session(m) {
                let a = s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| {
                    refresh();
                    Ok(())
                }));
                let b = s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| {
                    refresh();
                    Ok(())
                }));
                *cur = Some((s, a.unwrap_or(0), b.unwrap_or(0)));
            }
        }
        hook(&mgr);
        let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(|m: windows::core::Ref<Manager>, _| {
            if let Some(m) = m.as_ref() {
                hook(m);
            }
            refresh();
            Ok(())
        }));
        loop {
            std::thread::park(); // keeps the manager, and with it the subscription, alive
            let _ = &mgr;
        }
    });
}

/// A maximized window is under the island (on this screen, in front). Our own menus and the bar do not count:
/// the answer stays what it was while one of them has the focus.
unsafe fn covered() -> bool {
    thread_local! { static LAST: Cell<(u64, bool)> = const { Cell::new((0, false)) }; }
    let (at, was) = LAST.get();
    if at != 0 && now().saturating_sub(at) < 100 {
        return was; // foreground geometry at 10 Hz is plenty; per-frame was Win32 churn
    }
    let fg = GetForegroundWindow();
    let mut pid = 0;
    GetWindowThreadProcessId(fg, &mut pid);
    if fg.is_null() || pid == std::process::id() {
        return was;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(fg, &mut r);
    let cx = zone_cx(); // under the island where it actually rests, not always the screen's middle
    let v = IsZoomed(fg) != 0 && r.left <= cx && r.right > cx && r.top <= top_y() && r.bottom > top_y() + sc(16);
    LAST.set((now(), v));
    v
}

/// A line the island shows for a few seconds. Does nothing while the island, or its showing of changes, is off,
/// and on any thread but the bar's.
fn announce(icon: VecIcon, text: &str, ms: u64) {
    if !hud_on() {
        return;
    }
    let h = ST.with_borrow_mut(|s| {
        if !s.hwnd.is_null() {
            s.flash(icon, text.to_string(), -1, ms);
        }
        s.hwnd
    });
    if !h.is_null() {
        unsafe { arm_timer_now(h, FRAME_MS) };
    }
}

/// The last notification (or reminder) is kept for the strip, and holds the compact pill
/// while it is fresh — also while the island is quiet: opening it still shows what came in.
fn keep_note(line: &str) {
    if on() && !line.trim().is_empty() {
        ST.with_borrow_mut(|s| {
            s.note = Some((line.to_string(), now()));
            s.dirty = true;
        });
    }
}

/// A reminder fell due.
pub(crate) fn remind(text: &str) {
    keep_note(text);
    announce(VecIcon::Bell, text, 6000);
}

/// A notification came in (the bar shows them itself when Explorer is not there to).
/// With the tab frame on: a one-time code in the text is kept in memory only
/// for the Today tab's copy button (never written anywhere), and while the
/// microphone is in use (meeting mode) the note is kept for the strip but
/// does not flash over the call.
pub(crate) fn note(app: &str, text: &str) {
    if !prefs().show_notes {
        return;
    }
    let line = if text.is_empty() { app.to_string() } else { format!("{app}: {}", text.lines().next().unwrap_or("")) };
    keep_note(&line);
    if tabs_on() {
        let cfg = tab_cfg();
        if cfg.otp_copy {
            if let Some(code) = tabs::find_otp(text) {
                TAB.with_borrow_mut(|s| s.otp = Some((code, now() + 300_000)));
            }
        }
        if cfg.meeting_mode && TAB.with_borrow(|s| s.meeting) {
            return; // in a call: the strip has it, the pill stays quiet
        }
    }
    announce(VecIcon::Bell, &line, 4000);
}

/// From the keyboard hook's thread: a volume key (0) or Caps Lock (1) went down.
pub(crate) fn keys(kind: usize) {
    let h = HWND_ISL.load(Relaxed) as HWND;
    if !h.is_null() {
        unsafe { PostMessageW(h, WM_KEYS, kind, 0) };
    }
}

/// What the sleep timer will do, in the UI language (Settings writes
/// `sleep-timer-action`; pause is the default).
fn sleep_action_label(action: winrust_common::sleep_timer::SleepAction) -> &'static str {
    use winrust_common::sleep_timer::SleepAction;
    match action {
        SleepAction::PauseMusic => t!("пауза музыки", "pause music", ja: "音楽を一時停止", pt: "pausar a música", zh: "暂停音乐", cs: "pozastavit hudbu", es: "pausar la música", de: "Musik pausieren", fr: "mettre la musique en pause", tr: "müziği duraklat", tw: "暫停音樂", ko: "음악 일시정지", id: "jeda musik"),
        SleepAction::Lock => t!("блокировка экрана", "lock the screen", ja: "画面をロック", pt: "bloquear a tela", zh: "锁定屏幕", cs: "zamknout obrazovku", es: "bloquear la pantalla", de: "Bildschirm sperren", fr: "verrouiller l'écran", tr: "ekranı kilitle", tw: "鎖定螢幕", ko: "화면 잠금", id: "kunci layar"),
        SleepAction::PauseAndLock => t!("пауза музыки и блокировка", "pause music and lock", ja: "音楽を止めてロック", pt: "pausar a música e bloquear", zh: "暂停音乐并锁定", cs: "pozastavit hudbu a zamknout", es: "pausar la música y bloquear", de: "Musik pausieren und sperren", fr: "pause et verrouillage", tr: "müziği duraklat ve kilitle", tw: "暫停音樂並鎖定", ko: "음악 일시정지 후 잠금", id: "jeda musik lalu kunci layar"),
    }
}

/// "+5 min" on the timer: extends the sleep timer when one runs (its
/// warning re-arms), else the plain countdown, capped as before.
fn timer_add_5(s: &mut State) {
    let t = now();
    if s.sleep.is_active() {
        s.sleep.extend(t, 5);
        s.timer_end = t + s.sleep.remaining_ms(t);
    } else {
        s.timer_end = if s.timer_end == 0 { t + 300_000 } else { (s.timer_end + 300_000).min(t + 7_200_000) };
    }
}

/// The sleep timer reaching zero does the thing, not just a beep:
/// pause is the explicit media pause, lock is the same workstation
/// lock the power menu uses.
fn sleep_fire(action: winrust_common::sleep_timer::SleepAction) {
    if action.pauses_music() {
        crate::quick::media(5); // explicit pause, never a toggle
    }
    if action.locks() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("rundll32.exe").args(["user32.dll,LockWorkStation"]).creation_flags(0x0800_0000).spawn();
    }
}

/// Looks for what the island shows by itself: the volume, the sound output, the charger, the brightness, the timer.
/// Cheap (no drawing, nothing asked of another process but the screen's brightness twice a second), called about
/// ten times a second.
unsafe fn watch(t: u64) {
    // the sleep timer first: warn in its last minute, execute at zero.
    // While it runs, timer_end mirrors its deadline, so the plain
    // "timer finished" ring below must not also fire for it.
    use winrust_common::sleep_timer::SleepEvent;
    let sleep_event = ST.with_borrow_mut(|s| {
        let event = s.sleep.tick(t);
        match event {
            Some(SleepEvent::Warn { .. }) => {
                let text = format!("{}: {} · {}", t!("Таймер сна скоро сработает", "Sleep timer fires soon", ja: "スリープタイマーがまもなく作動します", pt: "O timer de sono dispara em breve", zh: "睡眠定时即将触发", cs: "Časovač spánku brzy spustí akci", es: "El temporizador de sueño actúa pronto", de: "Schlaf-Timer löst gleich aus", fr: "La minuterie de sommeil agit bientôt", tr: "Uyku zamanlayıcı birazdan çalışacak", tw: "睡眠定時即將觸發", ko: "수면 타이머가 곧 실행됩니다", id: "Timer tidur segera berjalan"), sleep_action_label(s.sleep.action()), t!("правый клик по таймеру — отмена", "right-click the timer to cancel", ja: "タイマーを右クリックで取消", pt: "clique direito no timer para cancelar", zh: "右键计时器可取消", cs: "pravý klik na časovač zruší", es: "clic derecho en el temporizador para cancelar", de: "Rechtsklick auf den Timer bricht ab", fr: "clic droit sur le minuteur pour annuler", tr: "iptal için zamanlayıcıya sağ tıklayın", tw: "右鍵計時器可取消", ko: "취소하려면 타이머를 우클릭", id: "klik kanan timer untuk batal"));
                s.flash(VecIcon::Timer, text, -1, 8000);
            }
            Some(SleepEvent::Fire { action }) => {
                s.timer_end = 0;
                let text = format!("{}: {}", t!("Таймер сна сработал", "Sleep timer fired", ja: "スリープタイマーが作動しました", pt: "Timer de sono disparou", zh: "睡眠定时已触发", cs: "Časovač spánku spustil akci", es: "Temporizador de sueño actuó", de: "Schlaf-Timer ausgelöst", fr: "Minuterie de sommeil déclenchée", tr: "Uyku zamanlayıcı çalıştı", tw: "睡眠定時已觸發", ko: "수면 타이머 실행됨", id: "Timer tidur berjalan"), sleep_action_label(action));
                s.flash(VecIcon::Timer, text, -1, 6000);
            }
            None => {}
        }
        event
    });
    if let Some(SleepEvent::Fire { action }) = sleep_event {
        sleep_fire(action);
    }
    let rang = ST.with_borrow_mut(|s| {
        let rang = s.timer_end != 0 && t >= s.timer_end;
        if rang {
            s.timer_end = 0;
            s.flash(VecIcon::Timer, t!("Таймер закончился", "Timer finished", ja: "タイマー終了", pt: "Temporizador concluído", zh: "计时结束", cs: "Časovač skončil", es: "Temporizador terminado", de: "Timer beendet", fr: "Minuteur terminé", tr: "Zamanlayıcı bitti", tw: "計時結束", ko: "타이머 종료").to_string(), -1, 6000);
        }
        rang
    });
    if rang {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0x40);
    }
    refresh_activities(t); // also while quiet: the open island's strip stays true
    tab_tick(t, ST.with_borrow(|s| s.hover || s.pinned));
    if !hud_on() {
        return;
    }
    // The bar reads the volume once a second and whenever it changes it itself: that copy costs nothing. Asking the
    // sound device takes 5 ms, so it is asked only in the half second after a volume key, when the answer is news.
    if ST.with_borrow(|s| t < s.burst) {
        read_volume();
    }
    let vol = Some(VOL.get()).filter(|v| v.0 >= 0);
    let name = OUTPUT_NAME.with_borrow(Clone::clone);
    let (pct, ac) = BAT.get();
    let bright = ST.with_borrow(|s| !s.no_lcd && t.saturating_sub(s.last_bright) >= 500).then(crate::fly::brightness_fast);
    let hud = hud_mode();
    let explorer_up = EXPLORER_UP.load(Relaxed);
    ST.with_borrow_mut(|s| {
        let open = s.hover || s.pinned; // an open island shows these in its own buttons
        if let Some(v) = vol {
            if s.out != name {
                if !s.out.is_empty() && !name.is_empty() && !open {
                    s.flash(VecIcon::Output, name.clone(), -1, 2400);
                }
                s.out = name;
            } else if s.vol.is_some_and(|old| old != v) && !open
                && winrust_common::hud::own_flash(hud, winrust_common::hud::HudKind::Volume, explorer_up, s.burst != 0 && t <= s.burst + 1500)
            {
                if v.1 {
                    s.flash(VecIcon::SpeakerMute, t!("Без звука", "Muted", ja: "ミュート中", pt: "Sem som", zh: "已静音", cs: "Ztlumeno", es: "Silenciado", de: "Stumm", fr: "Muet", tr: "Sessizde", tw: "已靜音", ko: "음소거됨").to_string(), -1, 1600);
                } else {
                    s.flash(speaker_icon(v.0, false), String::new(), v.0, 1600);
                }
            }
            s.vol = Some(v);
        }
        let plugged = pct >= 0 && s.ac.is_some_and(|a| a != ac);
        if plugged && !open {
            let what = if ac { t!("Заряжается", "Charging", ja: "充電中", pt: "Carregando", zh: "充电中", cs: "Nabíjí se", es: "Cargando", de: "Wird geladen", fr: "En charge", tr: "Şarj oluyor", tw: "充電中", ko: "충전 중") } else { t!("От батареи", "On battery", ja: "バッテリー駆動", pt: "Na bateria", zh: "使用电池", cs: "Na baterii", es: "Con batería", de: "Akku", fr: "Sur batterie", tr: "Pilde", tw: "使用電池", ko: "배터리 사용 중") };
            s.flash(if ac { VecIcon::BatteryCharge } else { VecIcon::Battery }, format!("{what} {pct}%"), -1, 2400);
        }
        if pct >= 0 {
            s.ac = Some(ac);
        }
        if let Some(b) = bright {
            s.last_bright = t;
            match b {
                // the panel has one brightness on the charger and one on the battery: plugging in is not a change of it
                Some(b) => {
                    if s.bright.is_some_and(|old| old != b) && !open && !plugged
                        && winrust_common::hud::own_flash(hud, winrust_common::hud::HudKind::Brightness, explorer_up, false)
                    {
                        s.flash(VecIcon::Sun, String::new(), b, 1600);
                    }
                    s.bright = Some(b);
                }
                None => s.no_lcd = true, // no such panel: do not ask again
            }
        }
    });
}

/// One frame: the spring, the fade, the window's place, the drawing; returns whether anything still moves.
unsafe fn step(fs: bool) -> bool {
    let m = media();
    let playing = m.as_ref().is_some_and(|m| m.playing);
    let t = now();
    refresh_prefs(t);
    let fs = fs && prefs().fullscreen == 0; // island_fullscreen=1: it stays over the film or game
    // a program on the retreat list counts as covering the island: at rest it
    // is the nub again, never the clock pill over that app's tabs
    let cov = covered() || TAB.with_borrow(|s| s.except_fg);
    let show = hud_on();
    let (hwnd, moving, draw) = ST.with_borrow_mut(|s| {
        // a new track is named for a moment
        let title = m.as_ref().map(|m| m.title.clone()).unwrap_or_default();
        if !title.is_empty() && title != s.track && !s.track.is_empty() && show && s.prefs.show_music && !(s.hover || s.pinned) {
            s.flash(VecIcon::Note, title.clone(), -1, 2600);
        }
        s.track = title;
        if s.hud.as_ref().is_some_and(|h| t >= h.until) {
            s.hud = None;
            s.dirty = true;
        }
        // the live activities: the pill's top one and the open island's strip. Quiet keeps the
        // pill from popping up by itself (the timer the user set still shows, as before), but
        // an island already showing the clock pill names the top activity instead of the time.
        // Rebuilt at most four times a second (it allocates strings and
        // rows): the spring needs 60 fps, the activity list does not.
        // A dirty flag (new note, media event, prefs change) rebuilds now.
        thread_local! { static LAST_BUILD: Cell<u64> = const { Cell::new(0) }; }
        let rebuild = s.dirty || t.saturating_sub(LAST_BUILD.get()) >= 250;
        let (top, strip) = if rebuild {
            LAST_BUILD.set(t);
            build_activities(s, m.as_ref(), t, s.prefs)
        } else {
            (s.top.clone(), s.strip.clone())
        };
        let act_changed = s.top != top || s.strip != strip;
        let (strong, weak) = match top.as_ref().filter(|_| show) {
            Some(a) if a.kind.strong() => (true, false),
            Some(_) => (false, true),
            None => (s.timer_end != 0 && s.prefs.show_timer, false), // a hidden timer does not hold the pill either
        };
        s.top = top;
        s.strip = strip;
        let size = target(s.hover || s.pinned, s.hud.is_some(), rest_mode(), strong, weak, cov, s.prefs.maximized);
        let compact_w = match s.top.as_ref().map(|a| a.kind) {
            Some(ActKind::Music) => COMPACT_WIDE.0,
            Some(ActKind::Timer) | None => COMPACT.0,
            Some(_) => COMPACT_ACT.0,
        } + if s.prefs.expr { FACE_W } else { 0.0 }; // room for the face at the pill's left
        let wide = s.top.as_ref().is_some_and(|a| a.kind == ActKind::Music);
        if act_changed && !matches!(size, Size::Nub | Size::Hidden) {
            s.dirty = true; // a percent ticking under the line at rest redraws nothing
        }
        // the tab frame replaces the open island's content (and its strip:
        // the activities still own the compact pill, the frame owns the open)
        let (tw, th) = if size == Size::Expanded && tabs_on() {
            let (fw, fh) = tab_frame_now();
            (fw, fh + if notch() { NOTCH_EXTRA } else { 0.0 })
        } else {
            dims(size, compact_w, m.is_some(), s.strip.len())
        };
        // real elapsed time: a late WM_TIMER must not slow the animation down (clamped after a rest)
        let dt = (t.saturating_sub(s.last_frame) as f32 / 1000.0).clamp(0.004, 0.05);
        s.last_frame = t;
        (s.w, s.vw) = anim_step(s.w, s.vw, tw, dt, s.prefs.anim);
        (s.h, s.vh) = anim_step(s.h, s.vh, th, dt, s.prefs.anim);
        let ta = match size {
            _ if !on() || fs => 0.0,
            Size::Hidden => 0.0,
            Size::Nub => NUB_ALPHA,
            _ => 1.0,
        };
        // the fade follows the animation choice too: instant means instant, smooth glides.
        // By elapsed time, not per frame: a fixed fraction per tick made
        // the fade speed depend on the timer cadence (framey in/out).
        s.alpha = match s.prefs.anim {
            2 => ta,
            1 => s.alpha + (ta - s.alpha) * (1.0 - (-dt * 9.0).exp()),
            _ => s.alpha + (ta - s.alpha) * (1.0 - (-dt * 16.0).exp()),
        };
        if (s.alpha - ta).abs() < 0.01 {
            s.alpha = ta;
        }
        // the loading segment of work whose percent is not known yet, where it is actually on show:
        // the compact pill's top activity, or a strip row of the open island
        let loading = s.alpha > 0.0 && ((size == Size::Compact && s.top.as_ref().is_some_and(|a| a.pct.is_none() && a.kind.loading()))
            || (size == Size::Expanded && s.strip.iter().any(|a| a.pct.is_none() && a.kind.loading())));
        if playing || loading {
            s.phase += dt;
        }
        let settled = (s.w - tw).abs() < 0.3 && (s.h - th).abs() < 0.3 && s.vw.abs() < 1.0 && s.vh.abs() < 1.0 && s.alpha == ta;
        if settled {
            (s.w, s.h, s.vw, s.vh) = (tw, th, 0.0, 0.0);
        }
        // the equalizer moves in the clock pill while music plays, and so does a loading segment;
        // an open island is drawn while the pointer is on it anyway
        // music on show (the open island, or the Music tab) keeps its equalizer/progress moving;
        // another tab over playing music does not redraw for a progress bar nobody sees
        let music_shown = playing && size == Size::Expanded && (!tabs_on() || cur_tab() == Tab::Music);
        let animating = !settled || loading || music_shown || (wide && size == Size::Compact && s.alpha > 0.0);
        // at rest the clock and the countdown are drawn once a second; the line never changes (drawn again now and
        // then all the same: the colours or the screen's scale may have)
        let every = if matches!(size, Size::Nub | Size::Hidden) { 10_000 } else { 1000 };
        // hover alone does not redraw: it re-rendered the whole frame (and rebuilt every tab
        // row) at the hover cadence even with nothing changed, which flickered. A hover/hot
        // change marks dirty in the timer proc; live values refresh on the 1 s tick.
        let draw = animating || s.dirty || t.saturating_sub(s.last_draw) >= every;
        if draw {
            s.last_draw = t;
            s.dirty = false;
        }
        (s.hwnd, animating, draw)
    });
    let alpha = ST.with_borrow(|s| s.alpha);
    if alpha <= 0.0 {
        if ST.with_borrow(|s| s.shown) {
            ShowWindow(hwnd, SW_HIDE);
            ST.with_borrow_mut(|s| s.shown = false);
        }
        return moving;
    }
    if draw {
        render(hwnd, m.as_ref());
    }
    moving
}

/// Today's next reminder, as "18:00 call mum".
fn next_reminder() -> Option<String> {
    let n = crate::rem::now();
    crate::rem::on_day((n.0, n.1, n.2)).into_iter().filter(|r| r.at > n).min_by_key(|r| r.at).map(|r| format!("{:02}:{:02} {}", r.at.3, r.at.4, r.text))
}

/// The accent a colour choice names, None for the theme's own. Mono is a neutral light grey:
/// the island goes black-and-white, text and all. Pure.
fn color_accent(color: u8, white: u32, dim: u32) -> Option<u32> {
    Some(match color {
        1 => rgb(59, 130, 246),  // blue
        2 => rgb(236, 72, 153),  // pink
        3 => rgb(34, 197, 94),   // green
        4 => rgb(245, 158, 11),  // amber
        5 => rgb(139, 92, 246),  // violet
        6 => mix(white, dim, 0.35),
        _ => return None, // 0: the theme
    })
}

/// Ink that stays readable on a chosen accent (the play button's glyph): dark on a light accent,
/// white on a dark one. The theme accent keeps its own on_accent(). Pure.
fn ink_on(accent: u32) -> u32 {
    let (r, g, b) = (accent & 255, accent >> 8 & 255, accent >> 16 & 255); // COLORREF is 0x00BBGGRR
    if (r * 299 + g * 587 + b * 114) / 1000 > 150 { rgb(20, 20, 24) } else { rgb(255, 255, 255) }
}

/// Material + colour over the theme's (bg, line, accent): the colours to draw with and the
/// background's own alpha factor (0..=255; text and controls stay opaque, only the pill's
/// background goes see-through). Solid + theme is the identity. Pure.
fn look(p: Prefs, bg: u32, line: u32, accent: u32, white: u32, dim: u32) -> (u32, u32, u32, u8) {
    let accent = color_accent(p.color, white, dim).unwrap_or(accent);
    // the material's tint, border and background alpha are the shared glass
    // tokens (common::style::glass); the pill's own colours stay local, so
    // the macOS style's near-black pill and mono keep their exact shades
    let surface = i18n::style::glass_surface(i18n::style::GlassMaterial::from_index(p.material), p.color != 0, line, white, accent);
    let mut bg = mix(bg, accent, surface.tint_mix);
    if p.color == 6 {
        bg = mix(bg, rgb(24, 24, 28), 0.45); // mono: a neutral dark pill whatever the theme
    }
    (bg, surface.border, accent, surface.alpha)
}

/// What the little face is doing, from the activity it sits beside. Pure.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Face {
    Calm,  // nothing in particular: the clock, idle
    Happy, // music playing
    Focus, // a transfer or the timer: brows down, mouth flat
    Alert, // a notification or a system warning: wide eyes, small o mouth
}

fn face_for(kind: Option<ActKind>, playing: bool) -> Face {
    match kind {
        Some(ActKind::Music) => Face::Happy,
        Some(ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete
            | ActKind::Upload | ActKind::Download | ActKind::LocalDownload | ActKind::Record | ActKind::Timer | ActKind::Backup) => Face::Focus,
        Some(ActKind::Note | ActKind::Update | ActKind::System) => Face::Alert,
        None if playing => Face::Happy,
        None => Face::Calm,
    }
}

/// The expression: two eyes and a mouth as plain vector shapes (GDI+ ellipses and arcs, no emoji,
/// no font glyph), centred on (cx, cy) with radius r, in window px. It blinks now and then while
/// calm or focused; the redraws the island already does are enough to catch it.
unsafe fn draw_face(dc: HDC, cx: i32, cy: i32, r: i32, face: Face, ink: u32, accent: u32) {
    let (cx, cy, r) = (cx as f32, cy as f32, r as f32);
    let argb = |c: u32| 0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255);
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+: two dot eyes and a mouth of three dots, still a face
        let d = (r * 0.34).max(2.0) as i32;
        for s in [-1, 1] {
            let ex = cx as i32 + s * (r * 0.4) as i32;
            round_fill(dc, RECT { left: ex - d / 2, top: cy as i32 - d, right: ex - d / 2 + d, bottom: cy as i32 }, ink, d as f32);
        }
        let my = cy as i32 + (r * 0.42) as i32;
        round_fill(dc, RECT { left: cx as i32 - d / 2, top: my - d / 2, right: cx as i32 - d / 2 + d, bottom: my - d / 2 + d }, ink, d as f32);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb(ink), &mut br);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(argb(ink), (r * 0.17).max(1.4), UnitPixel, &mut pen);
    if !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
    }
    // Tepi eyes: blink/gaze/mood from the common model, drawn as vector
    let mood = match face { Face::Happy => winrust_common::tepi_glass::EyeMood::Music, Face::Alert => winrust_common::tepi_glass::EyeMood::Alert, _ => winrust_common::tepi_glass::EyeMood::Idle };
    let eyes = winrust_common::tepi_glass::eyes(now(), mood, None, None, false);
    let blink = matches!(face, Face::Calm | Face::Focus) && eyes.openness[0] < 0.35;
    let (ex, ey) = (r * 0.4, cy - r * 0.18);
    for s in [-1.0f32, 1.0] {
        let x = cx + s * ex;
        match face {
            Face::Happy => {
                // ^ ^ eyes: the top half of a small circle
                if !pen.is_null() {
                    GdipDrawArc(g, pen, x - r * 0.24, ey - r * 0.24, r * 0.48, r * 0.48, 180.0, 180.0);
                }
            }
            _ if blink => {
                if !pen.is_null() {
                    GdipDrawLine(g, pen, x - r * 0.2, ey, x + r * 0.2, ey);
                }
            }
            _ => {
                let (ew, eh) = if face == Face::Alert { (r * 0.34, r * 0.42) } else { (r * 0.26, r * 0.38) };
                if !br.is_null() {
                    GdipFillEllipse(g, br as *mut GpBrush, x - ew / 2.0, ey - eh / 2.0, ew, eh);
                }
            }
        }
        if face == Face::Focus && !pen.is_null() {
            // brows angled down toward the middle
            GdipDrawLine(g, pen, x - s * r * 0.26, ey - r * 0.42, x + s * r * 0.26, ey - r * 0.58);
        }
    }
    if !pen.is_null() {
        match face {
            Face::Happy => {
                GdipDrawArc(g, pen, cx - r * 0.5, cy - r * 0.08, r, r * 0.85, 15.0, 150.0); // a wide smile
                let mut cheek: *mut GpSolidFill = null_mut();
                GdipCreateSolidFill(argb(accent), &mut cheek);
                if !cheek.is_null() {
                    for s in [-1.0f32, 1.0] {
                        GdipFillEllipse(g, cheek as *mut GpBrush, cx + s * r * 0.78 - r * 0.14, cy + r * 0.12, r * 0.28, r * 0.2);
                    }
                    GdipDeleteBrush(cheek as *mut GpBrush);
                }
            }
            Face::Calm => { GdipDrawArc(g, pen, cx - r * 0.36, cy, r * 0.72, r * 0.6, 30.0, 120.0); }
            Face::Focus => { GdipDrawLine(g, pen, cx - r * 0.3, cy + r * 0.45, cx + r * 0.3, cy + r * 0.45); }
            Face::Alert => { GdipDrawArc(g, pen, cx - r * 0.2, cy + r * 0.22, r * 0.4, r * 0.46, 0.0, 360.0); }
        };
    }
    if !pen.is_null() {
        GdipDeletePen(pen);
    }
    if !br.is_null() {
        GdipDeleteBrush(br as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
}

/// Draws the island into a 32-bit top-down DIB and hands it to the layered window.
unsafe fn render(hwnd: HWND, m: Option<&crate::quick::Media>) {
    let (lw, lh, alpha, phase, hot, timer_end) = ST.with_borrow(|s| (s.w, s.h, s.alpha, s.phase, s.hot, s.timer_end));
    let hud = ST.with_borrow(|s| s.hud.as_ref().map(|h| (h.icon, h.text.clone(), h.level)));
    let (top_act, strip) = ST.with_borrow(|s| (s.top.clone(), s.strip.clone()));
    let pr = prefs();
    let (w, h) = (sc(lw.round() as i32).max(2), sc(lh.round() as i32).max(2));
    let sx = island_x(GetSystemMetrics(SM_CXSCREEN), w, pr.pos, sc(12));
    let sy = top_y();

    // Cached surface: DC, DIB, mask and bg-factor buffers are made once
    // per size and reused. Recreating them every 16 ms frame was the
    // island's allocator/GDI churn while it moved.
    struct Surf {
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u32,
        w: i32,
        h: i32,
        mask: Vec<u8>,
        bg_factor: Vec<u8>,
    }
    thread_local! { static SURF: RefCell<Option<Surf>> = const { RefCell::new(None) }; }
    let screen = GetDC(null_mut());
    let (dc, bits, mut mask, mut bg_factor) = SURF.with_borrow_mut(|slot| {
        let stale = slot.as_ref().is_none_or(|s| s.w != w || s.h != h || s.dc.is_null());
        if stale {
            if let Some(old) = slot.take() {
                SelectObject(old.dc, old.old);
                DeleteObject(old.bmp);
                DeleteDC(old.dc);
            }
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                return (null_mut(), null_mut(), Vec::new(), Vec::new());
            }
            let old = SelectObject(dc, bmp);
            *slot = Some(Surf { dc, bmp, old, bits: bits as *mut u32, w, h, mask: Vec::new(), bg_factor: Vec::new() });
        }
        let s = slot.as_mut().unwrap();
        (s.dc, s.bits, std::mem::take(&mut s.mask), std::mem::take(&mut s.bg_factor))
    });
    if dc.is_null() {
        ReleaseDC(null_mut(), screen);
        return;
    }
    let px = std::slice::from_raw_parts_mut(bits, (w * h) as usize);

    // 1. the mask: the pill (or the notch, its top corners square under the screen edge) in white, anti-aliased
    px.fill(0);
    let radius = (h as f32).min(sc(if notch() { 40 } else { 52 }) as f32); // corner diameter: a capsule while small, soft corners when open
    pill_mask(dc, w, h, radius, notch());
    mask.clear();
    mask.extend(px.iter().map(|p| (p >> 8 & 0xFF) as u8)); // green channel = coverage

    // 2. the content: a cartoon theme's island is the solid cartoon
    // surface with its outline, never glass (the animal theme is a
    // whole cartoon UI, not a tint on glass); black in the macOS
    // style, else the bar's colours
    let p = pal();
    let cartoon = i18n::style::cartoon_tokens();
    let (bg, line, white, dim, accent) = if let Some(t) = cartoon {
        (t.surface, t.outline, t.pal.text, t.pal.dim, t.paw)
    } else if crate::mac() {
        (rgb(6, 6, 8), rgb(46, 46, 50), rgb(255, 255, 255), rgb(152, 152, 160), p.accent)
    } else {
        (p.bg, p.line, p.text, p.dim, p.accent)
    };
    let (white, dim) = if pr.color == 6 && cartoon.is_none() { (rgb(245, 245, 248), rgb(172, 172, 180)) } else { (white, dim) }; // mono's pill is dark on any theme
    // the chosen material and colour over that — except under a
    // cartoon theme, where the island stays the opaque cartoon
    // surface with its one outline whatever material/colour pair an
    // older template or a manual edit left behind. The manual values
    // are not rewritten; they apply again when the theme goes off.
    let (bg, line, accent, bg_alpha) = match cartoon {
        Some(t) => (t.surface, t.outline, accent, 255),
        None => look(pr, bg, line, accent, white, dim),
    };
    // the line at rest is a neutral grey, seen on a light and on a dark screen alike; it turns into the pill as it grows
    // (a cartoon outline stays itself at rest: it is the shape's edge)
    let grown = ((lh - NUB.1) / (COMPACT.1 - NUB.1)).clamp(0.0, 1.0);
    let (bg, line) = (mix(mix(bg, white, 0.5), bg, grown), mix(mix(bg, white, 0.5), line, grown));
    let wash = |k: f32| mix(bg, white, k);
    let dib = |c: u32| (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255); // COLORREF -> DIB pixel
    px.fill(dib(line));
    // one rim only: a single scaled hairline, never outline+inset double edge
    let inset = sc(1).max(1) as f32;
    let (iy, ih) = if notch() { (0.0, h as f32 - inset) } else { (inset, h as f32 - 2.0 * inset) };
    gp_rounded(dc, inset, iy, w as f32 - 2.0 * inset, ih, (radius - 2.0 * inset).max(1.0), notch(), 0xFF00_0000 | dib(bg));
    // which pixels are still plain background: only those take the material's alpha, so glass and
    // clear fade the pill, not its text (anti-aliased text edges blend over the bg and stay opaque)
    bg_factor.clear();
    if bg_alpha != 255 {
        let (bg_px, line_px) = (dib(bg), dib(line));
        bg_factor.extend(px.iter().map(|&q| if q == bg_px || q == line_px { bg_alpha } else { 255 }));
    } // solid: empty map, the final pass skips it
    SetBkMode(dc, TRANSPARENT as i32);
    let fonts = island_fonts();
    let top_pad = if notch() { sc(NOTCH_EXTRA as i32) } else { 0 };
    let mid = top_pad + (h - top_pad) / 2;
    let (time, _) = clock_texts();
    let timer = timer_end != 0;
    let left_ms = timer_end.saturating_sub(now()) as i64 + 999;
    // the compact pill's face sits at its left and the content shifts right by FACE_W (the pill
    // grew by that much in step()); a HUD flash keeps its old layout, face or not
    let fx = if pr.expr && hud.is_none() { sc(FACE_W as i32) } else { 0 };
    // the tab frame only once the spring has (nearly) brought the shape to the frame's size:
    // drawing it from lh > 53 squeezed seven chips and thirteen rows into a half-grown pill,
    // which read as truncated tabs and glitching rows for the whole opening motion
    let (fw, fh) = tab_frame_now();
    if tabs_on() && lw >= fw * 0.88 && lh >= fh * 0.88 {
        render_tabs(dc, w, h, top_pad, &fonts, bg, white, dim, accent, hot, m);
    } else if lh > (COMPACT.1 + EXPANDED_IDLE.1) / 2.0 && !tabs_on() {
        // open
        let y = |v: i32| top_pad + sc(v);
        let strip_h = strip.len() as i32 * sc(STRIP_ROW as i32);
        let base = h - strip_h; // the usual content sits above the activity strip
        let btns = buttons(w, h, m.is_some(), timer, DATE_W.get(), strip_h);
        let muted = VOL.get().1;
        // what the button under the pointer does, in the place of the second line
        let label: Option<String> = match hot {
            Some(Btn::Seek) => m.filter(|m| m.len > 0).map(|m| format!("{} / {}", mmss(pos_now(m)), mmss(m.len))),
            Some(Btn::Mute) => Some(if muted { t!("Включить звук", "Unmute", ja: "ミュート解除", pt: "Ativar som", zh: "取消静音", cs: "Zrušit ztlumení", es: "Activar sonido", de: "Ton an", fr: "Réactiver le son", tr: "Sesi aç", tw: "取消靜音", ko: "음소거 해제") } else { t!("Выключить звук", "Mute", ja: "ミュート", pt: "Silenciar", zh: "静音", cs: "Ztlumit", es: "Silenciar", de: "Stumm", fr: "Couper le son", tr: "Sessize al", tw: "靜音", ko: "음소거") }.to_string()),
            Some(Btn::Output) => Some(OUTPUT_NAME.with_borrow(|n| if n.is_empty() { t!("Устройство звука", "Sound output", ja: "サウンド出力", pt: "Saída de som", zh: "声音输出", cs: "Výstup zvuku", es: "Salida de sonido", de: "Tonausgabe", fr: "Sortie audio", tr: "Ses çıkışı", tw: "聲音輸出", ko: "사운드 출력").to_string() } else { n.clone() })),
            Some(Btn::Shot) => Some(t!("Снимок экрана", "Screenshot", ja: "スクリーンショット", pt: "Captura de tela", zh: "截图", cs: "Snímek obrazovky", es: "Captura de pantalla", de: "Screenshot", fr: "Capture d'écran", tr: "Ekran görüntüsü", tw: "截圖", ko: "스크린샷").to_string()),
            Some(Btn::Timer) if timer => Some(t!("+5 мин, правый клик — стоп", "+5 min, right click stops", ja: "+5分、右クリックで停止", pt: "+5 min, clique direito para parar", zh: "+5 分钟，右键停止", cs: "+5 min, pravý klik zastaví", es: "+5 min, clic derecho detiene", de: "+5 Min., Rechtsklick stoppt", fr: "+5 min, clic droit pour arrêter", tr: "+5 dk, sağ tık durdurur", tw: "+5 分鐘，右鍵停止", ko: "+5분, 우클릭으로 중지").to_string()),
            Some(Btn::Timer) => Some(t!("Таймер: 5 мин", "Timer: 5 min", ja: "タイマー: 5分", pt: "Temporizador: 5 min", zh: "计时器：5 分钟", cs: "Časovač: 5 min", es: "Temporizador: 5 min", de: "Timer: 5 Min.", fr: "Minuteur : 5 min", tr: "Zamanlayıcı: 5 dk", tw: "計時器：5 分鐘", ko: "타이머: 5분").to_string()),
            // the label says what a click does under island_click, not what it used to do
            Some(Btn::Strip(i)) => match pr.click {
                1 => Some(t!("Останется открытым", "Stays open", ja: "開いたまま", pt: "Fica aberto", zh: "保持打开", cs: "Zůstane otevřené", es: "Permanece abierto", de: "Bleibt offen", fr: "Reste ouvert", tr: "Açık kalır", tw: "保持開啟", ko: "열린 상태 유지").to_string()),
                2 => None,
                _ => strip.get(i as usize).map(strip_label),
            },
            _ => None,
        };
        let face = face_for(top_act.as_ref().map(|a| a.kind), m.is_some_and(|m| m.playing));
        match m {
            Some(m) => {
                // top row: a tile in the accent's tint, title over artist, the equalizer while it plays
                let art = RECT { left: sc(14), top: y(12), right: sc(50), bottom: y(48) };
                round_fill(dc, art, mix(bg, accent, 0.28), sc(18) as f32);
                if !m.cover.as_ref().is_some_and(|c| crate::quick::draw_cover(dc, c, art, sc(9))) {
                    draw_vec_icon(dc, VecIcon::Note, (art.left + art.right) / 2, (art.top + art.bottom) / 2, sc(20), accent);
                }
                let right = w - sc(if m.playing { 44 } else { 16 }) - if pr.expr { sc(26) } else { 0 };
                SelectObject(dc, fonts.title);
                let title = if m.title.is_empty() { t!("Без названия", "Untitled", ja: "タイトルなし", pt: "Sem título", zh: "无标题", es: "Sin título", de: "Ohne Titel", fr: "Sans titre", tr: "Başlıksız", tw: "未命名", cs: "Bez názvu", ko: "제목 없음") } else { &m.title };
                text(dc, title, RECT { left: sc(60), top: y(12), right, bottom: y(31) }, white, DT_LEFT);
                SelectObject(dc, fonts.small);
                text(dc, label.as_deref().unwrap_or(&m.artist), RECT { left: sc(60), top: y(31), right, bottom: y(47) }, dim, DT_LEFT);
                if m.playing {
                    equalizer(dc, w - sc(36) - if pr.expr { sc(26) } else { 0 }, y(30), phase, accent);
                }
                if pr.expr {
                    draw_face(dc, w - sc(21), y(30), sc(10), face, white, accent);
                }
            }
            None => {
                // nothing playing: a big clock beside the buttons
                let end = btns.iter().filter(|(_, b)| *b != Btn::Date).map(|(r, _)| r.left).min().unwrap_or(w) - sc(6);
                SelectObject(dc, fonts.big);
                text(dc, &time, RECT { left: sc(16), top: y(8), right: end - if pr.expr { sc(26) } else { 0 }, bottom: y(42) }, white, DT_LEFT);
                if pr.expr {
                    draw_face(dc, end - sc(13), y(25), sc(10), face, white, accent);
                }
                // under them: the date and today's next reminder, the battery at the right
                let cy = base - sc(19);
                SelectObject(dc, fonts.small);
                match label {
                    Some(l) => text(dc, &l, RECT { left: sc(17), top: cy - sc(10), right: w - sc(16), bottom: cy + sc(10) }, dim, DT_LEFT),
                    None => {
                        let (pct, ac) = BAT.get();
                        let line2 = match next_reminder() {
                            Some(r) => format!("{}   {r}", long_date()),
                            None => long_date(),
                        };
                        let right = w - sc(if pct >= 0 { 92 } else { 16 });
                        DATE_W.set(text_size(dc, fonts.small, &line2).0.min(right - sc(17)));
                        // the date opens the month: under the pointer it lights up like a button
                        let date_hot = hot == Some(Btn::Date);
                        if let Some((r, _)) = btns.iter().find(|(_, b)| *b == Btn::Date).filter(|_| date_hot && has_controls(h)) {
                            round_fill(dc, *r, wash(0.16), (r.bottom - r.top) as f32);
                        }
                        text(dc, &line2, RECT { left: sc(17), top: cy - sc(10), right, bottom: cy + sc(10) }, if date_hot { white } else { dim }, DT_LEFT);
                        if pct >= 0 {
                            let bat_c = if ac { i18n::style::GOOD } else if pct <= 15 { i18n::style::BAD } else { dim };
                            battery(dc, RECT { left: w - sc(100), top: cy - sc(10), right: w - sc(16), bottom: cy + sc(10) }, pct, ac, bat_c, dim, bg, &fonts);
                        }
                    }
                }
            }
        }
        if has_controls(h) {
            for (r, b) in &btns {
                let d = (r.bottom - r.top) as f32;
                let is_hot = hot == Some(*b);
                SelectObject(dc, fonts.glyph);
                match b {
                    Btn::Date => {} // drawn with the date line above
                    Btn::Seek => {
                        let Some(m) = m.filter(|m| m.len > 0) else { continue };
                        let (cy, th) = ((r.top + r.bottom) / 2, sc(if is_hot { 5 } else { 3 }).max(2));
                        let bar = RECT { left: r.left, top: cy - th / 2, right: r.right, bottom: cy - th / 2 + th };
                        round_fill(dc, bar, wash(0.18), th as f32);
                        let x = r.left + ((r.right - r.left) as i64 * pos_now(m) / m.len) as i32;
                        round_fill(dc, RECT { right: x.max(r.left + th), ..bar }, if is_hot { accent } else { wash(0.85) }, th as f32);
                    }
                    Btn::Play => {
                        round_fill(dc, *r, if is_hot { mix(accent, white, 0.15) } else { accent }, d);
                        let icon = if m.is_some_and(|m| m.playing) { VecIcon::Pause } else { VecIcon::Play };
                        draw_vec_icon(dc, icon, (r.left + r.right) / 2, (r.top + r.bottom) / 2, sc(16), if pr.color == 0 { on_accent() } else { ink_on(accent) });
                    }
                    Btn::Prev | Btn::Next => {
                        if is_hot {
                            round_fill(dc, *r, wash(0.16), d);
                        }
                        let icon = if *b == Btn::Prev { VecIcon::Prev } else { VecIcon::Next };
                        draw_vec_icon(dc, icon, (r.left + r.right) / 2, (r.top + r.bottom) / 2, sc(16), white);
                    }
                    Btn::Timer if timer => {
                        round_fill(dc, *r, mix(bg, accent, if is_hot { 0.6 } else { 0.45 }), d);
                        SelectObject(dc, fonts.semi);
                        text(dc, &mmss(left_ms), *r, white, DT_CENTER);
                    }
                    _ => {
                        let lit = *b == Btn::Mute && muted;
                        round_fill(dc, *r, if lit { mix(bg, accent, if is_hot { 0.6 } else { 0.45 }) } else { wash(if is_hot { 0.22 } else { 0.11 }) }, d);
                        let icon = match b {
                            Btn::Mute if muted => VecIcon::SpeakerMute,
                            Btn::Mute => VecIcon::Speaker,
                            Btn::Output => VecIcon::Output,
                            Btn::Shot => VecIcon::Camera,
                            _ => VecIcon::Clock,
                        };
                        draw_vec_icon(dc, icon, (r.left + r.right) / 2, (r.top + r.bottom) / 2, sc(16), white);
                    }
                }
            }
        }
        // the activity strip: transfer, last notification, timer, system — each row a button.
        // It fades in with the spring: while the island is still growing the rows are not there yet.
        let base_h = if m.is_some() { EXPANDED.1 } else { EXPANDED_IDLE.1 } + if notch() { NOTCH_EXTRA } else { 0.0 };
        let fade = ((lh - base_h) / (strip.len().max(1) as f32 * STRIP_ROW)).clamp(0.0, 1.0);
        if fade > 0.0 {
            for (i, (r, a)) in strip_rects(w, h, strip.len()).into_iter().zip(strip.iter()).enumerate() {
                let is_hot = hot == Some(Btn::Strip(i as u8)) && pr.click != 2; // a row that does nothing does not light up
                if is_hot {
                    round_fill(dc, r, mix(bg, wash(0.16), fade), (r.bottom - r.top) as f32);
                }
                // the QR receive card previews the saved image itself;
                // every other row keeps its vector icon
                let thumb_x = if a.recv && receive_thumb().is_some_and(|c| {
                    let side = (r.bottom - r.top - sc(6)).clamp(sc(16), sc(24));
                    let thumb = RECT { left: r.left + sc(5), top: (r.top + r.bottom - side) / 2, right: r.left + sc(5) + side, bottom: (r.top + r.bottom + side) / 2 };
                    round_fill(dc, thumb, mix(bg, accent, 0.28), sc(5) as f32);
                    crate::quick::draw_cover(dc, &c, thumb, sc(5))
                }) {
                    sc(34)
                } else {
                    draw_vec_icon(dc, a.kind.icon(), r.left + sc(17), (r.top + r.bottom) / 2, sc(17), mix(bg, accent, fade));
                    sc(32)
                };
                let detail_w = if a.detail.is_empty() { 0 } else { sc(88) };
                SelectObject(dc, fonts.semi);
                text(dc, &a.title, RECT { left: r.left + thumb_x, right: r.right - detail_w - sc(6), ..r }, mix(bg, white, fade), DT_LEFT);
                if !a.detail.is_empty() {
                    SelectObject(dc, fonts.small);
                    text(dc, &a.detail, RECT { left: r.right - detail_w, right: r.right - sc(8), ..r }, mix(bg, dim, fade), DT_RIGHT);
                }
                if a.pct.is_some() || a.kind.loading() {
                    // progress along the row's bottom edge, clear of the text
                    let th = sc(3).max(2);
                    let bar = RECT { left: r.left + thumb_x, top: r.bottom - th, right: r.right - sc(8), bottom: r.bottom };
                    progress_bar(dc, bar, mix(bg, wash(0.18), fade), mix(bg, accent, fade), a, phase);
                }
            }
        }
    } else if h > sc(16) {
        if let Some((icon, line1, level)) = hud {
            // a change: its drawn icon, then a level or a line of text
            draw_vec_icon(dc, icon, sc(21), mid, sc(19), white);
            if level >= 0 {
                let (x0, x1, th) = (sc(38), w - sc(48), sc(4).max(2));
                let bar = RECT { left: x0, top: mid - th / 2, right: x1, bottom: mid - th / 2 + th };
                round_fill(dc, bar, wash(0.2), th as f32);
                if level > 0 {
                    round_fill(dc, RECT { right: (x0 + (x1 - x0) * level.min(100) / 100).max(x0 + th), ..bar }, white, th as f32);
                }
                SelectObject(dc, fonts.small);
                text(dc, &format!("{level}%"), RECT { left: w - sc(46), top: top_pad, right: w - sc(12), bottom: h }, dim, DT_RIGHT);
            } else {
                SelectObject(dc, fonts.semi);
                text(dc, &line1, RECT { left: sc(38), top: top_pad, right: w - sc(14), bottom: h }, white, DT_LEFT);
            }
        } else if top_act.as_ref().is_some_and(|a| a.kind == ActKind::Timer) {
            draw_vec_icon(dc, VecIcon::Timer, fx + sc(20), mid, sc(17), accent);
            SelectObject(dc, fonts.semi);
            text(dc, &mmss(left_ms), RECT { left: fx + sc(30), top: top_pad, right: w - sc(10), bottom: h }, white, DT_CENTER);
        } else if let Some(m) = m.filter(|m| m.playing).filter(|_| top_act.as_ref().is_some_and(|a| a.kind == ActKind::Music)) {
            // music is the top activity: the equalizer on the left, the title on the right
            equalizer(dc, fx + sc(12), mid, phase, accent);
            SelectObject(dc, fonts.small);
            text(dc, &m.title, RECT { left: fx + sc(38), top: top_pad, right: w - sc(12), bottom: h }, white, DT_LEFT);
        } else if let Some(a) = top_act.as_ref() {
            // the top live activity: its glyph (or the received image's
            // thumbnail), a short title, the detail, progress under it
            let thumb_x = if a.recv && receive_thumb().is_some_and(|c| {
                let side = sc(22);
                let thumb = RECT { left: fx + sc(7), top: mid - side / 2, right: fx + sc(7) + side, bottom: mid + side / 2 };
                round_fill(dc, thumb, mix(bg, accent, 0.28), sc(6) as f32);
                crate::quick::draw_cover(dc, &c, thumb, sc(6))
            }) {
                sc(36)
            } else {
                draw_vec_icon(dc, a.kind.icon(), fx + sc(20), mid, sc(17), accent);
                sc(34)
            };
            let detail_w = if a.detail.is_empty() { 0 } else { sc(76) };
            let text_bottom = if a.pct.is_some() || a.kind.loading() { h - sc(3) } else { h };
            SelectObject(dc, fonts.semi);
            text(dc, &a.title, RECT { left: fx + thumb_x, top: top_pad, right: w - detail_w - sc(6), bottom: text_bottom }, white, DT_LEFT);
            if !a.detail.is_empty() {
                SelectObject(dc, fonts.small);
                text(dc, &a.detail, RECT { left: w - detail_w, top: top_pad, right: w - sc(10), bottom: text_bottom }, dim, DT_RIGHT);
            }
            if a.pct.is_some() || a.kind.loading() {
                let th = sc(3).max(2);
                let bar = RECT { left: fx + thumb_x, top: h - th - sc(2), right: w - sc(12), bottom: h - sc(2) };
                progress_bar(dc, bar, wash(0.18), accent, a, phase);
                // Tepi edge progress: the same percent runs along the
                // pill's own rim (one shape, no extra popup/bar)
                if let Some(pct) = a.pct {
                    for (ex, ey) in winrust_common::tepi_glass::progress_edge(1.0, top_pad as f32 + 1.0, (w - 2) as f32, (h - top_pad - 2) as f32, ((h - top_pad) / 2) as f32, pct as f32 / 100.0) {
                        let d = sc(3).max(2);
                        round_fill(dc, RECT { left: ex as i32 - d / 2, top: ey as i32 - d / 2, right: ex as i32 - d / 2 + d, bottom: ey as i32 - d / 2 + d }, accent, d as f32);
                    }
                }
            }
        } else {
            SelectObject(dc, fonts.semi);
            text(dc, &time, RECT { left: fx, top: top_pad, right: w, bottom: h }, white, DT_CENTER);
        }
        if fx > 0 {
            draw_face(dc, sc(12), mid, sc(7), face_for(top_act.as_ref().map(|a| a.kind), m.is_some_and(|m| m.playing)), white, accent);
        }
    }

    // 3. coverage -> premultiplied alpha; GDI left alpha 0 everywhere, so it is set from the mask alone
    // the bar's transparency too; not in the macOS style, whose island is solid whatever the dock is made of
    // (a chosen glass/clear material still fades the background itself, via bg_factor)
    let see = if crate::mac() { 100 } else { i18n::style::bar_opacity() };
    let a_all = (alpha.clamp(0.0, 1.0) * 255.0 * see as f32 / 100.0) as u32;
    for (i, (p, &c)) in px.iter_mut().zip(mask.iter()).enumerate() {
        let a = c as u32 * a_all / 255 * bg_factor.get(i).copied().unwrap_or(255) as u32 / 255;
        let (r, g, b) = ((*p >> 16 & 255) * a / 255, (*p >> 8 & 255) * a / 255, (*p & 255) * a / 255);
        *p = a << 24 | r << 16 | g << 8 | b;
    }

    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let (dst, size, src) = (POINT { x: sx, y: sy }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
    UpdateLayeredWindow(hwnd, screen, &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
    if !ST.with_borrow(|s| s.shown) {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        ST.with_borrow_mut(|s| s.shown = true);
    }
    // hand the buffers back to the cached surface for the next frame
    SURF.with_borrow_mut(|slot| {
        if let Some(s) = slot.as_mut() {
            s.mask = mask;
            s.bg_factor = bg_factor;
        }
    });
    ReleaseDC(null_mut(), screen);
}

/// The drawn battery and its percent, right-aligned in `r`.
#[allow(clippy::too_many_arguments)]
unsafe fn battery(dc: HDC, r: RECT, pct: i32, ac: bool, glyph_c: u32, text_c: u32, bg: u32, fonts: &Fonts) {
    SelectObject(dc, fonts.small);
    let pr = RECT { left: r.right - sc(40), ..r };
    text(dc, &format!("{pct}%"), pr, text_c, DT_RIGHT);
    draw_battery(dc, pr.left - sc(16), (r.top + r.bottom) / 2, sc(26), sc(13), pct, ac, glyph_c, bg);
}

/// "Sun, 13 Dec" in the user's language.
unsafe fn long_date() -> String {
    let t = display_now();
    let mut b = [0u16; 64];
    let n = GetDateFormatW(0x0400, 0, &t, wide("ddd, d MMM").as_ptr(), b.as_mut_ptr(), 64).max(1) as usize - 1;
    String::from_utf16_lossy(&b[..n])
}

/// Four bars that bounce out of step, centred on `mid`, starting at `x`.
unsafe fn equalizer(dc: HDC, x: i32, mid: i32, phase: f32, c: u32) {
    let (bw, gap, maxh) = (sc(3).max(2), sc(2).max(1), sc(14) as f32);
    for i in 0..4 {
        let k = (phase * (5.0 + i as f32 * 1.7) + i as f32 * 1.3).sin() * 0.5 + 0.5;
        let bh = (maxh * (0.3 + 0.7 * k)).round() as i32;
        let bx = x + i * (bw + gap);
        round_fill(dc, RECT { left: bx, top: mid - bh / 2, right: bx + bw, bottom: mid - bh / 2 + bh }, c, bw as f32);
    }
}

/// An activity's progress along `bar`: filled to its percent, or a segment sliding through the
/// track while the percent is not known yet and the work is loading.
unsafe fn progress_bar(dc: HDC, bar: RECT, track: u32, fill: u32, a: &Activity, phase: f32) {
    let th = (bar.bottom - bar.top) as f32;
    round_fill(dc, bar, track, th);
    let (x0, x1) = (bar.left, bar.right);
    let (l, r) = match a.pct {
        Some(p) if p > 0 => (x0, (x0 + (x1 - x0) * p.min(100) as i32 / 100).max(x0 + th as i32)),
        Some(_) => return,
        None if a.kind.loading() => loading_segment(x0, x1, phase),
        None => return,
    };
    if r > l {
        round_fill(dc, RECT { left: l, right: r, ..bar }, fill, th);
    }
}

/// An anti-aliased rounded rectangle in `c` (GDI+), whatever the style: the island is always round.
unsafe fn round_fill(dc: HDC, r: RECT, c: u32, d: f32) {
    let argb = 0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255);
    gp_rounded(dc, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, d, false, argb);
}

/// The pill's shape in white on black: `d` is the corner diameter; a notch keeps square top corners.
unsafe fn pill_mask(dc: HDC, w: i32, h: i32, d: f32, square_top: bool) {
    gp_rounded(dc, 0.0, 0.0, w as f32, h as f32, d, square_top, 0xFFFF_FFFF);
}

unsafe fn gp_rounded(dc: HDC, x: f32, y: f32, w: f32, h: f32, d: f32, square_top: bool, argb: u32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+: a plain GDI round rect (jagged, but there)
        let b = CreateSolidBrush((argb >> 16 & 255) | (argb & 0xFF00) | (argb & 255) << 16);
        let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
        RoundRect(dc, x as i32, y as i32, (x + w) as i32 + 1, (y + h) as i32 + 1, d as i32, d as i32);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let d = d.min(w).min(h).max(0.5);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if square_top {
        // straight across the top edge, round at the bottom
        windows_sys::Win32::Graphics::GdiPlus::GdipAddPathLine(path, x, y, x + w, y);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    } else {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    }
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

struct Fonts {
    big: HFONT,
    semi: HFONT,
    title: HFONT,
    small: HFONT,
    glyph: HFONT,
}

thread_local! {
    static FONTS: RefCell<Option<(Fonts, u32)>> = const { RefCell::new(None) };
}

/// The island's fonts, made again when the scale changes (the screen's, or island_size_pct's:
/// the font sizes go through this module's sc(), so they follow the size setting too).
unsafe fn island_fonts() -> Fonts {
    let key = SCALE.get().to_bits() ^ SIZE_SCALE.get().to_bits().rotate_left(16);
    FONTS.with_borrow_mut(|f| {
        if f.as_ref().is_none_or(|(_, k)| *k != key) {
            if let Some((old, _)) = f.take() {
                for h in [old.big, old.semi, old.title, old.small, old.glyph] {
                    DeleteObject(h);
                }
            }
            // always the system sans (Segoe UI Variable / Segoe UI): the island looks modern in every style, colours still follow it
            let (face, gface) = (wide(winrust_common::style::sans_face()), wide(winrust_common::style::icon_face()));
            let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
            *f = Some((Fonts { big: font(&face, 24, 600), semi: font(&face, 12, 600), title: font(&face, 13, 600), small: font(&face, 11, 400), glyph: font(&gface, 13, 400) }, key));
        }
        let (x, _) = f.as_ref().unwrap();
        Fonts { big: x.big, semi: x.semi, title: x.title, small: x.small, glyph: x.glyph }
    })
}

/// The pointer over the island, in window px. An open island keeps a margin around it and the strip up to the screen
/// edge. A closed one that shows something (a change, the clock, a countdown) takes its own rectangle and that strip;
/// the line at rest, or nothing at all, takes a short stretch of the very edge of the screen: the place a pointer
/// thrown at the top of the screen lands in, and nothing else is there.
unsafe fn pointer_in(hwnd: HWND, open: bool) -> Option<(i32, i32)> {
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    let edge = edge_y();
    let (shown, tall) = ST.with_borrow(|s| (s.shown, s.h >= 16.0));
    let mut r: RECT = zeroed();
    if shown {
        GetWindowRect(hwnd, &mut r);
    }
    if shown && (open || tall) {
        let m = if open { sc(8) } else { 0 };
        return (p.x >= r.left - m && p.x < r.right + m && p.y >= edge && p.y < r.bottom + m).then(|| (p.x - r.left, p.y - r.top));
    }
    let cx = zone_cx(); // the stretch of edge over where the island rests: centre, left or right
    ((p.x - cx).abs() <= sc(28) && p.y >= edge && p.y < edge + sc(3).max(2)).then_some((-1, -1))
}

/// Clicks go through the island (on) or reach it (off).
unsafe fn set_through(h: HWND, on: bool) {
    if ST.with_borrow_mut(|s| std::mem::replace(&mut s.through, on)) != on {
        crate::tepi_glass::set_click_through(h, on);
    }
}

/// The sound goes to the next output in the list (with two of them: to the other one).
fn next_output() {
    let d = winrust_common::audio::devices(false);
    if d.len() > 1 {
        let cur = d.iter().position(|x| x.default).unwrap_or(0);
        winrust_common::audio::set_default(&d[(cur + 1) % d.len()].id);
    }
}

/// The button of the open island at this window point.
unsafe fn button_at(x: i32, y: i32) -> Option<(RECT, Btn)> {
    if tabs_on() {
        return tab_button_at(x, y);
    }
    let (w, hh, timer, rows, lh) = ST.with_borrow(|s| (sc(s.w as i32), sc(s.h as i32), s.timer_end != 0, s.strip.len(), s.h));
    if !has_controls(hh) {
        return None;
    }
    let strip_h = rows as i32 * sc(STRIP_ROW as i32);
    // the strip is clickable once the spring has (nearly) brought it in, not while it is still a sliver
    if lh > EXPANDED_IDLE.1 + STRIP_ROW / 2.0 {
        if let Some((i, r)) = strip_rects(w, hh, rows).into_iter().enumerate().find(|(_, r)| hit(r, x, y)) {
            return Some((r, Btn::Strip(i as u8)));
        }
    }
    buttons(w, hh, media().is_some(), timer, DATE_W.get(), strip_h).into_iter().find(|(r, _)| hit(r, x, y))
}

/// A click on an activity row does the thing the row is about, and the island folds away
/// (the timer row just adds its five minutes and stays). Under island_click=1 it only keeps the
/// island open (expand-only: no action, not even the timer's +5), and under 2 it does nothing.
unsafe fn strip_click(i: u8) {
    match prefs().click {
        1 => {
            ST.with_borrow_mut(|s| s.pinned = true);
            return;
        }
        2 => return,
        _ => {}
    }
    let Some(act) = ST.with_borrow(|s| s.strip.get(i as usize).cloned()) else { return };
    let kind = act.kind;
    if act.recv {
        // the receive card's one verb by state: cancel while it lands,
        // open the saved image, resend after a cancel/refusal
        match receive_snapshot().state.verb() {
            Some("cancel") => cancel_receive(),
            Some("resend") => resend_receive(),
            Some("open") => {
                ST.with_borrow_mut(|s| {
                    (s.hover, s.pinned, s.block) = (false, false, true);
                    s.hud = None;
                });
                open_received();
            }
            _ => {}
        }
        return;
    }
    if kind == ActKind::Record {
        // the pill is the recording indicator; its row is also the stop
        // button, so a recording can end without reopening the Tools tab
        let _ = crate::record::toggle(&record_cfg());
        return;
    }
    if kind == ActKind::Timer {
        ST.with_borrow_mut(timer_add_5);
        return;
    }
    ST.with_borrow_mut(|s| {
        (s.hover, s.pinned, s.block) = (false, false, true);
        s.hud = None;
    });
    match kind {
        // the calendar flyout carries the notifications under it
        ActKind::Note => crate::fly::toggle(crate::fly::Kind::Cal),
        ActKind::LocalDownload => {
            if let Some(home) = std::env::var_os("USERPROFILE") {
                open(&wide(&PathBuf::from(home).join("Downloads").to_string_lossy()));
            }
        }
        ActKind::Copy | ActKind::Move | ActKind::Pack | ActKind::Extract | ActKind::Delete => {
            // the job's own progress dialog (the explorer's RxProgress window) comes to the front,
            // with its pause and cancel; gone already, the file manager itself opens
            let dlg = FindWindowW(wide("RxProgress").as_ptr(), null());
            if !dlg.is_null() {
                AllowSetForegroundWindow(u32::MAX);
                ShowWindow(dlg, SW_RESTORE);
                SetForegroundWindow(dlg);
            } else if let Some(rx) = crate::file_manager::replacement() {
                AllowSetForegroundWindow(u32::MAX);
                winrust_common::launch::executable_args(&rx, &["--new-window"]);
            }
        }
        ActKind::Upload | ActKind::Download | ActKind::Backup => {
            // TeleDrive lives in the rust explorer at its ::cloud address (the backup place for a
            // backup); without it, Downloads
            let at = if kind == ActKind::Backup { r"::cloud\backup" } else { "::cloud" };
            match crate::file_manager::replacement() {
                Some(rx) => {
                    AllowSetForegroundWindow(u32::MAX);
                    winrust_common::launch::executable_args(&rx, &[at, "--new-window"]);
                }
                None => {
                    if let Some(home) = std::env::var_os("USERPROFILE") {
                        open(&wide(&PathBuf::from(home).join("Downloads").to_string_lossy()));
                    }
                }
            }
        }
        ActKind::Update => open(&wide("ms-settings:windowsupdate")),
        ActKind::System => crate::fly::toggle(crate::fly::Kind::Quick),
        ActKind::Timer | ActKind::Music | ActKind::Record => {} // Record stops above, before the island closes
    }
}

/// The Settings guide's Try now message (`help_guide::GUIDE_ISLAND_MSG`):
/// wparam is a tab index in `Tab::ALL` order, or usize::MAX to just open.
fn guide_msg() -> u32 {
    static MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let cached = MSG.load(Relaxed);
    if cached != 0 {
        return cached;
    }
    let m = unsafe { RegisterWindowMessageW(wide(winrust_common::help_guide::GUIDE_ISLAND_MSG).as_ptr()) };
    MSG.store(m, Relaxed);
    m
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == guide_msg() && msg != 0 {
        // open on the asked tab (when the user's order carries it) and
        // stay open long enough to be looked at, like a click pin
        if let Some(tab) = tabs::Tab::ALL.get(wp) {
            if tab_cfg().order.contains(tab) {
                TAB.with_borrow_mut(|s| s.tab = *tab);
            }
        }
        ST.with_borrow_mut(|s| {
            (s.pinned, s.block, s.dirty) = (true, false, true);
            (s.moved, s.left) = (now(), now());
        });
        arm_timer_now(h, FRAME_MS);
        return 0;
    }
    match msg {
        WM_TIMER if wp == TIMER => {
            let t = now();
            refresh_prefs(t);
            // island_fullscreen=1 keeps it over a fullscreen app, pointer and all; 0 is the old rule
            let fs = fullscreen_app() && prefs().fullscreen == 0;
            // The pointer is asked for, not waited for: the window takes no mouse messages while clicks go through it.
            let was_open = ST.with_borrow(|s| s.hover || s.pinned);
            // a program on the retreat list: no hover-open over it at all
            // (the browser-with-many-tabs complaint); flashes still show
            let except = TAB.with_borrow(|s| s.except_fg) && !was_open;
            let over = if on() && !fs && !except { pointer_in(h, was_open) } else { None };
            let hot = over.filter(|_| was_open).and_then(|(x, y)| button_at(x, y)).map(|(_, b)| b);
            // a pressed button is a drag (a window carried to the top edge) or a click meant for what is under the line
            // (a click on the open island never gets here as one: it is open already)
            let pressed = GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0;
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let (changed, waiting, open) = ST.with_borrow_mut(|s| {
                if fs {
                    // a game or a video has the screen: shut, and not open again when it ends
                    (s.hover, s.pinned, s.hud) = (false, false, None);
                }
                match over {
                    Some(_) => {
                        s.left = 0;
                        if s.enter == 0 {
                            s.enter = t; // the rest starts
                            s.moved = t;
                        }
                        if s.pt != (pt.x, pt.y) {
                            (s.pt, s.moved) = ((pt.x, pt.y), t);
                        }
                        if pressed && !s.hover && !s.pinned {
                            s.block = true; // that click was for the tab or title bar under the line: not until the pointer has left
                        }
                    }
                    None => {
                        (s.enter, s.block) = (0, false);
                        if s.left == 0 {
                            s.left = t;
                        }
                    }
                }
                let quiet = t.saturating_sub(if over.is_some() { s.moved } else { s.left });
                if s.pinned && !stays_open(over.is_some(), quiet, true) {
                    s.pinned = false;
                }
                let hover = if s.hover {
                    let stays = !s.block && stays_open(over.is_some(), quiet, s.pinned && over.is_some());
                    if !stays && over.is_some() {
                        s.block = true; // closed under a pointer that lies there: not again until it has left
                    }
                    stays
                } else {
                    over.is_some() && !s.block && !pressed && t.saturating_sub(s.enter) >= DWELL_MS
                };
                let c = s.hover != hover || s.hot != hot;
                (s.hover, s.hot) = (hover, hot);
                (c, over.is_some() && !hover && !s.block, hover || s.pinned)
            });
            if changed {
                ST.with_borrow_mut(|s| s.dirty = true); // hover/hot moved: one redraw, not a hover-cadence stream
            }
            set_through(h, !open);
            tab_keys(open);
            if ST.with_borrow(|s| t.saturating_sub(s.last_watch) >= 80) {
                ST.with_borrow_mut(|s| s.last_watch = t);
                watch(t);
            }
            let frame_t0 = now();
            let perf_span = crate::perf::span(winrust_common::perf::Surface::Island);
            let moving = step(fs) || changed;
            // only a frame that actually moved/painted counts; rest ticks are not frames
            if moving || changed {
                drop(perf_span);
            } else if let Some(span) = perf_span {
                span.discard();
            }
            let frame_cost = now().saturating_sub(frame_t0) as u32;
            // full frame rate only while the shape moves; the equalizer alone gets 20 fps; at rest ten looks a second
            let (hover, alpha, burst) = ST.with_borrow(|s| (s.hover, s.alpha, t < s.burst));
            let shape_moves = ST.with_borrow(|s| s.vw.abs() > 1.0 || s.vh.abs() > 1.0 || (s.alpha > 0.0 && s.alpha < 1.0 && s.alpha != NUB_ALPHA));
            let ms = if shape_moves || changed {
                FRAME_MS
            } else if waiting || burst {
                FRAME_MS * 2 // the pointer rests on the edge, or the volume is about to change
            } else if moving {
                50 // only the equalizer moves
            } else if hover {
                FRAME_MS * 4 // watching the pointer over the buttons
            } else {
                if ST.with_borrow_mut(|s| {
                    let due = t.saturating_sub(s.last_top) >= 1000;
                    if due {
                        s.last_top = t;
                    }
                    due
                }) {
                    retop(h);
                }
                WATCH_MS
            };
            // the media is read on time whatever moves: the equalizer's 50 ms ticks used to skip the poll for good
            if ST.with_borrow(|s| t.saturating_sub(s.last_poll) >= if s.hover || s.pinned { POLL_MS } else { POLL_REST_MS }) {
                ST.with_borrow_mut(|s| s.last_poll = t);
                poll_media();
            }
            if !on() && alpha == 0.0 {
                KillTimer(h, TIMER); // switched off: nothing runs until update() is called again
                ARMED.set(0);
            } else {
                // frame budget: if step+render keeps overrunning, the
                // cadence steps down instead of queueing late ticks
                // (the spring is dt-based, so motion stays correct)
                let (ms, changed_level) = if ms == FRAME_MS {
                    BUDGET.with_borrow_mut(|b| b.interval(ms, frame_cost))
                } else {
                    (ms, false)
                };
                if changed_level {
                    budget_log(BUDGET.with_borrow(|b| b.level), frame_cost, ms);
                }
                arm_timer(h, ms);
            }
            0
        }
        WM_TIMER if wp == SNIP_TIMER => {
            KillTimer(h, SNIP_TIMER);
            PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 1, 0); // follow the PrtSc capture preference
            0
        }
        WM_MEDIA => {
            ST.with_borrow_mut(|s| s.dirty = true);
            arm_timer_now(h, FRAME_MS); // the new track at once
            0
        }
        WM_KEYS => {
            if hud_on() {
                if wp == 1 {
                    // Caps Lock switches after the hook has let the key through. A thread's own picture of the keys is
                    // taken when its queue is made, so a fresh thread reads the new state for certain.
                    let hw = h as isize;
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                        PostMessageW(hw as HWND, WM_CAPS, (GetKeyState(0x14) & 1) as usize, 0);
                    });
                } else {
                    ST.with_borrow_mut(|s| s.burst = now() + 500);
                    arm_timer_now(h, FRAME_MS * 2);
                }
            }
            0
        }
        WM_CAPS => {
            if hud_on() {
                ST.with_borrow_mut(|s| s.flash(VecIcon::Keys, if wp == 1 { t!("Caps Lock включён", "Caps Lock on", ja: "Caps Lock オン", pt: "Caps Lock ligado", zh: "Caps Lock 已开启", cs: "Caps Lock zapnutý", es: "Bloq Mayús activado", de: "Feststelltaste an", fr: "Verr. maj. activé", tr: "Caps Lock açık", tw: "Caps Lock 已開啟", ko: "Caps Lock 켜짐") } else { t!("Caps Lock выключен", "Caps Lock off", ja: "Caps Lock オフ", pt: "Caps Lock desligado", zh: "Caps Lock 已关闭", cs: "Caps Lock vypnutý", es: "Bloq Mayús desactivado", de: "Feststelltaste aus", fr: "Verr. maj. désactivé", tr: "Caps Lock kapalı", tw: "Caps Lock 已關閉", ko: "Caps Lock 꺼짐") }.to_string(), -1, 1500));
                arm_timer_now(h, FRAME_MS);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16 & 0xFFFF) as i16 as i32);
            match button_at(x, y) {
                Some((_, Btn::Tab(i))) => {
                    if let Some(tab) = tab_cfg().order.get(i as usize) {
                        TAB.with_borrow_mut(|s| s.tab = *tab);
                    }
                }
                Some((_, Btn::Act(act))) => tab_action(act),
                Some((_, Btn::Prev)) => crate::quick::media(0),
                Some((_, Btn::Play)) => crate::quick::media(1),
                Some((_, Btn::Next)) => crate::quick::media(2),
                Some((r, Btn::Seek)) => crate::quick::seek(((x - r.left) as f32 / (r.right - r.left).max(1) as f32).clamp(0.0, 1.0)),
                Some((_, Btn::Mute)) => {
                    toggle_mute();
                    ST.with_borrow_mut(|s| s.vol = None); // its own doing: nothing to announce
                }
                Some((_, Btn::Output)) => next_output(),
                Some((_, Btn::Shot)) => {
                    // out of the picture first: the screen is copied as it is
                    ST.with_borrow_mut(|s| {
                        (s.hover, s.pinned, s.block, s.alpha, s.shown) = (false, false, true, 0.0, false);
                        s.hud = None;
                    });
                    ShowWindow(h, SW_HIDE);
                    SetTimer(h, SNIP_TIMER, 120, None);
                }
                Some((_, Btn::Timer)) => ST.with_borrow_mut(timer_add_5),
                Some((_, Btn::Strip(i))) => strip_click(i),
                Some((_, Btn::Date)) => {
                    // the island folds away, and the month opens under where it rests (the line or the clock pill)
                    ST.with_borrow_mut(|s| {
                        (s.hover, s.pinned, s.block) = (false, false, true);
                        s.hud = None;
                    });
                    let mut r: RECT = zeroed();
                    GetWindowRect(h, &mut r);
                    crate::fly::toggle_month((r.left + r.right) / 2, top_y() + sc(month_gap()));
                }
                None => ST.with_borrow_mut(|s| s.pinned = !s.pinned),
            }
            ST.with_borrow_mut(|s| (s.dirty, s.moved) = (true, now())); // a click is the pointer at work, like a move
            arm_timer_now(h, FRAME_MS);
            0
        }
        WM_RBUTTONUP => {
            ST.with_borrow_mut(|s| {
                if s.hot == Some(Btn::Timer) && s.timer_end != 0 {
                    s.timer_end = 0; // on the running timer: stop it (and the sleep timer with it)
                    s.sleep.cancel();
                } else {
                    (s.hover, s.pinned, s.block) = (false, false, true); // anywhere else: close
                    s.hud = None;
                }
                s.dirty = true;
            });
            arm_timer_now(h, FRAME_MS);
            0
        }
        WM_MOUSEWHEEL => {
            // scroll over the open Music tab is the volume (the compact pill
            // is click-through, so the wheel only ever reaches the open frame)
            if tabs_on() && cur_tab() == Tab::Music && ST.with_borrow(|s| s.hover || s.pinned) {
                let delta = (wp >> 16) as i16 as i32;
                let (vol, _) = VOL.get();
                if vol >= 0 && delta != 0 {
                    set_volume((vol + if delta > 0 { 2 } else { -2 }).clamp(0, 100));
                    ST.with_borrow_mut(|s| {
                        s.vol = None; // its own doing: no HUD echo
                        s.dirty = true;
                    });
                }
            }
            0
        }
        WM_DROPFILES => {
            // files dropped on the open frame land on the Tools shelf. The
            // bar runs elevated, so Windows may refuse drags from ordinary
            // apps; the clipboard button on the Tools tab is the other way in.
            let paths = crate::pins::dropped_files(wp as HDROP);
            if !paths.is_empty() {
                shelf_add(paths);
                TAB.with_borrow_mut(|s| s.tab = Tab::Tools);
                set_status(t!("Добавлено на полку", "Added to the shelf", ja: "棚に追加しました", pt: "Adicionado à prateleira", zh: "已添加到暂存架", cs: "Přidáno na polici", es: "Añadido al estante", de: "Zum Regal hinzugefügt", fr: "Ajouté à l'étagère", tr: "Rafa eklendi", tw: "已加入暫存架", ko: "선반에 추가됨").to_string());
            }
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Wakes the island for a change it should show at once (fullscreen came or went); does nothing while it is off.
pub(crate) unsafe fn wake() {
    let h = ST.with_borrow(|s| s.hwnd);
    if !h.is_null() {
        retop(h);
        arm_timer_now(h, FRAME_MS);
    }
}

/// Another app may have put itself in the top band: take the top again (no move, no size, no activation).
unsafe fn retop(h: HWND) {
    if ST.with_borrow(|s| s.shown) {
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_when_asked_and_shows_changes_small() {
        for rest in 0..3 {
            assert_eq!(target(true, false, rest, false, false, false, 0), Size::Expanded);
            assert_eq!(target(true, true, rest, true, true, true, 0), Size::Expanded);
            assert_eq!(target(false, true, rest, false, false, true, 0), Size::Hud);
            assert_eq!(target(false, false, rest, true, false, true, 0), Size::Compact); // a transfer / the timer, even over a maximized window
            assert_eq!(target(false, false, rest, false, true, false, 0), Size::Compact); // music / a fresh notification / a system warning
            assert_eq!(target(false, false, rest, false, true, true, 0), if rest == 1 { Size::Hidden } else { Size::Nub }); // those get out of a maximized window's way
        }
    }

    #[test]
    fn at_rest_it_is_a_line_nothing_or_the_clock() {
        assert_eq!(target(false, false, 0, false, false, false, 0), Size::Nub);
        assert_eq!(target(false, false, 1, false, false, false, 0), Size::Hidden);
        assert_eq!(target(false, false, 2, false, false, false, 0), Size::Compact);
        // the clock gets out of a maximized window's way
        assert_eq!(target(false, false, 2, false, false, true, 0), Size::Nub);
        assert_eq!(target(false, false, 1, false, false, true, 0), Size::Hidden);
    }

    #[test]
    fn nothing_keeps_it_open_for_good() {
        assert!(stays_open(true, 1000, false)); // the pointer is at work on it
        assert!(!stays_open(true, IDLE_MS, false)); // the pointer was left lying on it
        assert!(stays_open(false, 100, false) && !stays_open(false, GRACE_MS, false)); // the pointer left
        for over in [false, true] {
            assert!(stays_open(over, IDLE_MS, true)); // a click keeps it longer
            assert!(!stays_open(over, PIN_MS, true)); // but not for good
        }
    }

    #[test]
    fn the_line_at_rest_is_tiny() {
        assert!(NUB.0 <= 40.0 && NUB.1 <= 4.0 && NUB_ALPHA <= 0.5);
    }

    #[test]
    fn spring_settles_on_the_target() {
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut peak = 0.0f32;
        for _ in 0..120 {
            (x, v) = spring(x, v, 100.0, 1.0 / 60.0);
            peak = peak.max(x);
        }
        assert!((x - 100.0).abs() < 0.5, "x = {x}");
        assert!(peak < 110.0, "overshoots too much: {peak}");
    }

    #[test]
    fn buttons_sit_inside_the_open_island_and_apart() {
        for (size, has_media) in [(EXPANDED, true), (EXPANDED_IDLE, false)] {
            for rows in [0usize, 1, 5] {
                for (timer, date_w) in [(false, 0), (true, 0), (false, sc(140)), (true, sc(400))] {
                    let (w, h) = (sc(size.0 as i32), sc(size.1 as i32) + rows as i32 * sc(STRIP_ROW as i32));
                    let strip_h = rows as i32 * sc(STRIP_ROW as i32);
                    let mut b = buttons(w, h, has_media, timer, date_w, strip_h);
                    let n_btns = b.len();
                    b.extend(strip_rects(w, h, rows).into_iter().enumerate().map(|(i, r)| (r, Btn::Strip(i as u8))));
                    // the date is a button only without a player, and only once it has been drawn
                    assert_eq!(n_btns, if has_media { 8 } else if date_w > 0 { 5 } else { 4 });
                    assert_eq!(b.len(), n_btns + rows);
                    assert!(b.iter().all(|(r, _)| r.left >= 0 && r.right <= w && r.top >= 0 && r.bottom <= h && r.left < r.right));
                    for (i, (a, _)) in b.iter().enumerate() {
                        for (c, _) in &b[i + 1..] {
                            assert!(a.right <= c.left || c.right <= a.left || a.bottom <= c.top || c.bottom <= a.top, "{timer} {has_media}");
                        }
                    }
                }
            }
        }
    }


    #[test]
    fn tab_icons_are_distinct_drawn_shapes_at_one_stroke() {
        // every tab gets its own vector icon, never a shared glyph
        let icons: Vec<VecIcon> = tabs::Tab::ALL.iter().map(|t| tab_icon(*t)).collect();
        for (i, a) in icons.iter().enumerate() {
            assert!(!icons[i + 1..].contains(a), "{a:?} repeats");
        }
        // one stroke weight, growing with the icon and clamped at both ends
        assert_eq!(icon_stroke(8.0), 1.3);
        assert!(icon_stroke(15.0) > icon_stroke(8.0));
        assert_eq!(icon_stroke(64.0), 2.6);
    }

    #[test]
    fn tab_frame_is_capped_and_fits_small_screens() {
        assert_eq!(tab_frame_dims(1920, 1080, 1.0), (380.0, 320.0), "the cap, not the old 460x384 slab");
        assert_eq!(tab_frame_dims(3840, 2160, 2.0), (380.0, 320.0), "DPI does not inflate the logical frame");
        let (w, h) = tab_frame_dims(1024, 600, 1.0);
        assert!(w <= 380.0 && h <= 312.0, "small screen: {w}x{h}");
        let (w, h) = tab_frame_dims(1366, 768, 1.25);
        assert!(w <= 380.0 && h < 320.0, "scaled laptop: {w}x{h}");
        // seven chips share the frame: each label must fit its chip whole
        for tab in tabs::Tab::ALL {
            assert!(tab_label(tab).chars().count() <= 8, "{tab:?} label {:?} is too long for a chip", tab_label(tab));
        }
    }

    #[test]
    fn maximized_modes_are_nub_full_or_hidden() {
        // 1 full: weak activities and the clock pill stay whole over a maximized window
        assert_eq!(target(false, false, 0, false, true, true, 1), Size::Compact);
        assert_eq!(target(false, false, 2, false, false, true, 1), Size::Compact);
        assert_eq!(target(false, false, 1, false, false, true, 1), Size::Hidden); // rest=nothing still rests as nothing
        // 2 hide: nothing rests there, not even a strong transfer; a hover or a flash still shows
        assert_eq!(target(false, false, 0, true, false, true, 2), Size::Hidden);
        assert_eq!(target(false, false, 2, false, true, true, 2), Size::Hidden);
        assert_eq!(target(true, false, 0, false, false, true, 2), Size::Expanded);
        assert_eq!(target(false, true, 0, false, false, true, 2), Size::Hud);
        // neither mode changes anything away from a maximized window
        for mode in 0..3 {
            assert_eq!(target(false, false, 2, false, false, false, mode), Size::Compact);
            assert_eq!(target(false, false, 0, true, false, false, mode), Size::Compact);
        }
    }

    #[test]
    fn priority_presets_put_their_kind_first_and_keep_the_rest_in_order() {
        let all = [
            act(ActKind::System, "sys"),
            act(ActKind::Note, "note"),
            act(ActKind::Music, "song"),
            act(ActKind::Timer, "timer"),
            act(ActKind::Upload, "photo.jpg"),
            act(ActKind::LocalDownload, "file.zip"),
        ];
        let order = |preset: u8| {
            let mut rest: Vec<Activity> = all.to_vec();
            let mut out = Vec::new();
            while let Some(top) = choose_activity_preset(&rest, preset) {
                out.push(top.title.clone());
                let at = rest.iter().position(|a| a.title == out[out.len() - 1]).unwrap();
                rest.remove(at);
            }
            out
        };
        assert_eq!(order(0), ["photo.jpg", "file.zip", "timer", "song", "note", "sys"]); // transfer: the default
        assert_eq!(order(1), ["song", "photo.jpg", "file.zip", "timer", "note", "sys"]); // music first
        assert_eq!(order(2), ["timer", "photo.jpg", "file.zip", "song", "note", "sys"]); // timer first
        assert_eq!(order(3), ["note", "photo.jpg", "file.zip", "timer", "song", "sys"]); // notes first, system always last
    }

    #[test]
    fn show_switches_filter_each_kind() {
        let kinds = [ActKind::Copy, ActKind::Move, ActKind::Pack, ActKind::Extract, ActKind::Delete, ActKind::Upload, ActKind::Download, ActKind::LocalDownload, ActKind::Timer, ActKind::Backup, ActKind::Music, ActKind::Note, ActKind::Update, ActKind::System];
        assert!(kinds.iter().all(|k| k.shown(Prefs::default()))); // default shows everything, as before
        let off = Prefs { show_transfer: false, show_music: false, show_timer: false, show_notes: false, show_system: false, ..Prefs::default() };
        assert!(kinds.iter().all(|k| !k.shown(off)));
        // one switch off hides only its own kind (both transfer sources share theirs)
        let no_music = Prefs { show_music: false, ..Prefs::default() };
        assert!(!ActKind::Music.shown(no_music) && ActKind::Timer.shown(no_music) && ActKind::Upload.shown(no_music));
        let no_transfer = Prefs { show_transfer: false, ..Prefs::default() };
        assert!(!ActKind::Upload.shown(no_transfer) && !ActKind::LocalDownload.shown(no_transfer) && ActKind::Note.shown(no_transfer));
        // file jobs and a backup follow the transfer switch, an update the system one
        assert!(!ActKind::Copy.shown(no_transfer) && !ActKind::Extract.shown(no_transfer) && !ActKind::Backup.shown(no_transfer));
        let no_system = Prefs { show_system: false, ..Prefs::default() };
        assert!(!ActKind::Update.shown(no_system) && !ActKind::System.shown(no_system) && ActKind::Copy.shown(no_system));
        // and a filtered-out winner hands the pill to the next in line
        let cands: Vec<Activity> = [act(ActKind::Upload, "up"), act(ActKind::Music, "song")].into_iter().filter(|a| a.kind.shown(no_transfer)).collect();
        assert_eq!(choose_activity(&cands).unwrap().title, "song");
    }

    #[test]
    fn prefs_default_is_the_old_island_and_values_clamp() {
        let d = Prefs::default();
        assert_eq!((d.pos, d.size_pct, d.material, d.color, d.anim, d.priority, d.fullscreen, d.maximized, d.click), (0, 100, 0, 0, 0, 0, 0, 0, 0));
        assert!(!d.expr && d.show_transfer && d.show_music && d.show_timer && d.show_notes && d.show_system);
        assert_eq!(d.scale(), 1.0);
        let mut c = winrust_common::personal::PersonalConfig::default();
        c.island_position = 9;
        c.island_size_pct = 200;
        c.island_material = 9;
        c.island_color = 9;
        c.island_animation = 9;
        c.island_priority = 9;
        c.island_fullscreen = 9;
        c.island_maximized = 9;
        c.island_click = 9;
        let p = Prefs::from_cfg(&c);
        assert_eq!((p.pos, p.size_pct, p.material, p.color, p.anim, p.priority, p.fullscreen, p.maximized, p.click), (2, 130, 3, 6, 2, 3, 1, 2, 2));
        c.island_size_pct = 10;
        assert_eq!(Prefs::from_cfg(&c).size_pct, 80);
    }

    #[test]
    fn position_is_centre_left_or_right_and_stays_on_screen() {
        assert_eq!(island_x(1920, 340, 0, 12), 790);
        assert_eq!(island_x(1920, 340, 1, 12), 12);
        assert_eq!(island_x(1920, 340, 2, 12), 1568);
        assert_eq!(island_x(300, 340, 2, 12), 0); // wider than the screen: pinned to the edge, never off it
        assert_eq!(island_x(1920, 340, 7, 12), 790); // unknown reads as centre (Prefs clamps it anyway)
    }

    #[test]
    fn smooth_never_overshoots_and_instant_is_there() {
        assert_eq!(anim_step(0.0, 5.0, 100.0, 1.0 / 60.0, 2), (100.0, 0.0));
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut peak = 0.0f32;
        for _ in 0..240 {
            (x, v) = anim_step(x, v, 100.0, 1.0 / 60.0, 1);
            peak = peak.max(x);
        }
        assert!(peak <= 100.01, "smooth overshot: {peak}");
        assert!((x - 100.0).abs() < 0.5, "x = {x}");
    }

    #[test]
    fn material_and_colour_look() {
        let (bg, line, accent, white, dim) = (rgb(10, 10, 12), rgb(40, 40, 44), rgb(0, 120, 215), rgb(255, 255, 255), rgb(150, 150, 160));
        // solid + theme is the identity, fully opaque
        assert_eq!(look(Prefs::default(), bg, line, accent, white, dim), (bg, line, accent, 255));
        let glass = look(Prefs { material: 1, ..Prefs::default() }, bg, line, accent, white, dim);
        assert_eq!(glass.3, 168); // the shared glass token alpha (common::style::glass)
        let clear = look(Prefs { material: 3, ..Prefs::default() }, bg, line, accent, white, dim);
        assert!(clear.3 < glass.3, "clear is more see-through than glass");
        // a chosen colour replaces the accent and tints the pill; tinted tints harder than solid
        let pink = look(Prefs { color: 2, ..Prefs::default() }, bg, line, accent, white, dim);
        assert_eq!(pink.2, rgb(236, 72, 153));
        assert_ne!(pink.0, bg);
        let pink_tinted = look(Prefs { color: 2, material: 2, ..Prefs::default() }, bg, line, accent, white, dim);
        assert_ne!(pink_tinted.0, pink.0);
        assert_eq!(pink_tinted.3, 224);
        // mono: a grey accent, and ink flips with the accent's lightness
        assert_eq!(color_accent(0, white, dim), None);
        assert_eq!(ink_on(rgb(245, 158, 11)), rgb(20, 20, 24)); // amber takes dark ink
        assert_eq!(ink_on(rgb(59, 130, 246)), rgb(255, 255, 255)); // blue takes white
    }

    #[test]
    fn the_face_follows_the_activity() {
        assert_eq!(face_for(Some(ActKind::Music), false), Face::Happy);
        assert_eq!(face_for(Some(ActKind::Upload), true), Face::Focus); // the top activity wins over the music behind it
        assert_eq!(face_for(Some(ActKind::Timer), false), Face::Focus);
        assert_eq!(face_for(Some(ActKind::Extract), false), Face::Focus);
        assert_eq!(face_for(Some(ActKind::Backup), false), Face::Focus);
        assert_eq!(face_for(Some(ActKind::Note), false), Face::Alert);
        assert_eq!(face_for(Some(ActKind::Update), false), Face::Alert);
        assert_eq!(face_for(Some(ActKind::System), false), Face::Alert);
        assert_eq!(face_for(None, true), Face::Happy);
        assert_eq!(face_for(None, false), Face::Calm);
    }

    fn act(kind: ActKind, title: &str) -> Activity {
        Activity { kind, title: title.to_string(), detail: String::new(), pct: None, recv: false }
    }

    #[test]
    fn activity_priority_is_work_timer_backup_music_note_update_system() {
        // in build_activities' source order: the file job, TeleDrive (transfer, then backup),
        // a browser download, the timer, music, a fresh note, a waiting update, the system warning
        let all = [
            act(ActKind::System, "sys"),
            act(ActKind::Update, "update"),
            act(ActKind::Note, "note"),
            act(ActKind::Music, "song"),
            act(ActKind::Backup, "backup"),
            act(ActKind::Timer, "timer"),
            act(ActKind::Extract, "extract"),
            act(ActKind::Upload, "photo.jpg"),
            act(ActKind::LocalDownload, "file.zip"),
        ];
        // peeling the winner off walks the whole priority order; of equal work the first stands
        let mut rest: Vec<Activity> = all.to_vec();
        for want in ["extract", "photo.jpg", "file.zip", "timer", "backup", "song", "note", "update", "sys"] {
            let top = choose_activity(&rest).unwrap();
            assert_eq!(top.title, want);
            let at = rest.iter().position(|a| a.title == want).unwrap();
            rest.remove(at);
        }
        assert!(choose_activity(&[]).is_none());
        // of two transfers the first candidate stands, whichever way round they arrive
        assert_eq!(choose_activity(&[act(ActKind::Upload, "up"), act(ActKind::LocalDownload, "down")]).unwrap().title, "up");
        assert_eq!(choose_activity(&[act(ActKind::LocalDownload, "down"), act(ActKind::Upload, "up")]).unwrap().title, "down");
        assert!(ActKind::Copy.strong() && ActKind::Upload.strong() && ActKind::Timer.strong());
        assert!(!ActKind::Backup.strong() && !ActKind::Music.strong() && !ActKind::Update.strong() && !ActKind::System.strong());
        assert!(ActKind::Extract.loading() && ActKind::Backup.loading() && !ActKind::Update.loading() && !ActKind::Music.loading());
    }

    #[test]
    fn teledrive_activity_file_is_tolerant_and_expires() {
        let a = parse_activity_file("upload|holiday | final.mp4|42|2000\n", 1000).unwrap();
        assert_eq!((a.kind, a.title.as_str(), a.detail.as_str(), a.pct), (ActKind::Upload, "holiday | final.mp4", "42%", Some(42)));
        let a = parse_activity_file("download|a.zip|250|2000", 1000).unwrap();
        assert_eq!(a.pct, Some(100)); // clamped, not trusted
        assert!(parse_activity_file("download|a.zip|10|1000", 1000).is_none()); // deadline reached: gone
        assert!(parse_activity_file("download|a.zip|10|999", 1000).is_none());
        assert!(parse_activity_file("", 1000).is_none());
        assert!(parse_activity_file("junk", 1000).is_none());
        assert!(parse_activity_file("sideways|a.zip|10|2000", 1000).is_none());
        assert!(parse_activity_file("download|a.zip|10|soon", 1000).is_none());
        let a = parse_activity_file("download||x|2000", 1000).unwrap(); // no title, no percent: still an activity
        assert_eq!((a.pct, a.title.is_empty(), a.detail.is_empty()), (None, false, false));
        // every published kind, a percent not known yet, and a file job's clear right side
        for (tag, kind) in [("copy", ActKind::Copy), ("move", ActKind::Move), ("pack", ActKind::Pack), ("extract", ActKind::Extract), ("delete", ActKind::Delete), ("backup", ActKind::Backup)] {
            let a = parse_activity_file(&format!("{tag}|work||2000"), 1000).unwrap();
            assert_eq!((a.kind, a.pct), (kind, None), "{tag}");
            assert_eq!(a.detail.is_empty(), kind.file_job(), "{tag}");
        }
        // a file holds a line per activity; an expired or repeated kind does not come back
        let many = parse_activity_lines("upload|a.zip|10|2000\nbackup|docs|40|2000\nupload|b.zip|90|2000\ncopy|old||999\njunk\n", 1000);
        assert_eq!(many.iter().map(|a| (a.kind, a.pct)).collect::<Vec<_>>(), [(ActKind::Upload, Some(10)), (ActKind::Backup, Some(40))]);
    }

    #[test]
    fn loading_segment_slides_inside_its_track() {
        for phase in [0.0, 0.4, 0.9, 1.7, 12.3] {
            let (l, r) = loading_segment(10, 110, phase);
            assert!((10..=110).contains(&l) && (10..=110).contains(&r) && l <= r, "{phase}: {l}..{r}");
        }
        assert_eq!(loading_segment(10, 10, 0.5), (10, 10)); // no track, no segment
        assert_ne!(loading_segment(0, 90, 0.2), loading_segment(0, 90, 0.8)); // it moves
    }

    #[test]
    fn partial_downloads_are_named_and_only_live_while_growing() {
        assert_eq!(partial_title("setup.exe.crdownload").as_deref(), Some("setup.exe"));
        assert_eq!(partial_title("movie.MKV.PART").as_deref(), Some("movie.MKV"));
        assert_eq!(partial_title("archive.zip.download").as_deref(), Some("archive.zip"));
        assert_eq!(partial_title("done.zip"), None);
        assert_eq!(partial_title(".part"), None);
        assert!(download_live(Some(0), None));
        assert!(download_live(None, Some(DL_LIVE_MS)));
        assert!(!download_live(Some(DL_LIVE_MS + 1), Some(DL_LIVE_MS + 1))); // stale litter
        assert!(!download_live(None, None));
        assert_eq!(fmt_size(812), "812 B");
        assert_eq!(fmt_size(3_600_000), "3.4 MB");
        assert_eq!(fmt_size(2_200_000_000), "2.0 GB");
    }

    #[test]
    fn minutes_and_seconds() {
        assert_eq!((mmss(0), mmss(59_999), mmss(600_000), mmss(-5)), ("0:00".into(), "0:59".into(), "10:00".into(), "0:00".into()));
    }
}

// ---------- the tab frame (Slice C) ----------
//
// Hover opens the frame (the island's own hover, unchanged); the header chips
// switch tabs by click, Ctrl+Tab / Ctrl+1..7 while it is open, and the wheel
// over the Music tab is the volume. Which tabs exist and in what order is
// configuration (`island-tab-order` in personal.txt, read directly here until
// PersonalConfig grows the fields; the pure rules live in
// winrust_common::island_tabs). A tab left out of the order is off and runs
// nothing: no prayer computation, no agenda read, no LAN listener. With
// `island-tabs=0` the open island is exactly what it was before the frame.

use winrust_common::island_tabs as tabs;
use tabs::Tab;

const TAB_FRAME: (f32, f32) = (380.0, 320.0); // the open island with the tab frame, logical px (was a 460x384 slab)
const TAB_HEAD: i32 = 44; // header chips row height, logical px: icon over its short label
const TAB_ROW: i32 = 24; // one body row at most, logical px (denser when a tab has many rows: tab_row_h)
const TAB_ROWS_MAX: usize = 9;

/// The tab frame's size on a screen of `screen_w` x `screen_h` device px at island scale
/// `scale` (DPI x island_size_pct): at most TAB_FRAME, never wider than the screen less a
/// margin, never taller than about half the screen. Pure.
fn tab_frame_dims(screen_w: i32, screen_h: i32, scale: f32) -> (f32, f32) {
    let s = scale.max(0.5);
    let w = TAB_FRAME.0.min(screen_w as f32 / s - 24.0).max(300.0);
    let h = TAB_FRAME.1.min(screen_h as f32 / s * 0.52).max(240.0);
    (w, h)
}

/// The frame size in force now (the primary screen, the island's own scale).
unsafe fn tab_frame_now() -> (f32, f32) {
    tab_frame_dims(GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), crate::display_scale() * SIZE_SCALE.get())
}

struct TabState {
    cfg: tabs::TabConfig,
    hud_mode: winrust_common::hud::HudMode, // island-hud: who shows volume/brightness
    record_cfg: winrust_common::record::RecordConfig, // island-record-*: the recorder's shape
    cfg_at: u64,                 // when personal.txt was last checked for the tab keys
    cfg_stamp: (u64, u64),       // its (mtime secs, len) then
    tab: Tab,
    pomo: tabs::Pomodoro,
    pomo_loaded: bool,
    sw: tabs::Stopwatch,
    shelf: Vec<String>,          // file paths the user parked on the island
    shelf_loaded: bool,
    send_url: String,            // empty: the LAN send session is off (no listener)
    send_qr: Option<tabs::Qr>,
    otp: Option<(String, u64)>,  // a spotted code and when it stops being shown; memory only
    lyrics_for: String,          // "artist|title" the cached lyrics belong to
    lyrics: Vec<tabs::LyricLine>,
    today_at: u64,               // agenda + tasks cache
    agenda: Vec<tabs::AgendaItem>,
    tasks: Vec<tabs::TaskItem>,
    sys_at: u64,                 // system sample cache
    cpu: Option<u32>,
    disk_rw: Option<(u64, u64)>, // bytes a second, read / written
    prev_cpu: (u64, u64),        // (idle, total) 100 ns units at the last sample
    prev_disk: (u64, u64, u64),  // (read, written, tick) at the last sample
    prayer_day: i64,             // day count the notified mask belongs to
    prayer_mask: u16,            // which of today's prayers already announced
    meeting: bool,               // the microphone is in use right now
    meeting_at: u64,
    except_fg: bool,             // the foreground program is on the retreat list
    except_at: u64,
    keys_prev: u8,               // Ctrl+Tab / arrows / digits seen down last poll
    status: String,              // the frame's footer line (last action's honest result)
}

impl Default for TabState {
    fn default() -> TabState {
        TabState {
            cfg: tabs::TabConfig::default(), hud_mode: winrust_common::hud::HudMode::default(),
            record_cfg: winrust_common::record::RecordConfig::default(), cfg_at: 0, cfg_stamp: (0, 0), tab: Tab::Music,
            pomo: tabs::Pomodoro::default(), pomo_loaded: false, sw: tabs::Stopwatch::default(),
            shelf: Vec::new(), shelf_loaded: false, send_url: String::new(), send_qr: None, otp: None,
            lyrics_for: String::new(), lyrics: Vec::new(), today_at: 0, agenda: Vec::new(), tasks: Vec::new(),
            sys_at: 0, cpu: None, disk_rw: None, prev_cpu: (0, 0), prev_disk: (0, 0, 0),
            prayer_day: 0, prayer_mask: 0, meeting: false, meeting_at: 0, except_fg: false, except_at: 0,
            keys_prev: 0, status: String::new(),
        }
    }
}

thread_local! {
    static TAB: RefCell<TabState> = RefCell::new(TabState::default());
}

fn tab_cfg() -> tabs::TabConfig {
    TAB.with_borrow(|s| s.cfg.clone())
}
/// `island-hud` as last read from personal.txt (the popups' volume OSD
/// asks too, so the bar never shows two of its own HUDs either).
pub(crate) fn hud_mode() -> winrust_common::hud::HudMode {
    TAB.with_borrow(|s| s.hud_mode)
}
fn record_cfg() -> winrust_common::record::RecordConfig {
    TAB.with_borrow(|s| s.record_cfg.clone())
}
fn tabs_on() -> bool {
    on() && TAB.with_borrow(|s| s.cfg.tabs_on && !s.cfg.order.is_empty())
}
fn cur_tab() -> Tab {
    TAB.with_borrow(|s| if s.cfg.order.contains(&s.tab) { s.tab } else { s.cfg.order.first().copied().unwrap_or(Tab::Music) })
}

/// Re-reads the tab keys from personal.txt when the file moved (checked at
/// most twice a second, like the prefs snapshot). The keys live in the same
/// file Settings writes; until PersonalConfig carries them, a Settings save
/// that rewrites the file can drop them, which the parent hook fixes.
fn refresh_tab_cfg(t: u64) {
    let due = TAB.with_borrow(|s| s.cfg_at == 0 || t.saturating_sub(s.cfg_at) >= 500);
    if !due {
        return;
    }
    let path = i18n::style::data_file("personal.txt");
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| {
        (m.modified().ok().and_then(|x| x.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()), m.len())
    }).unwrap_or((0, 0));
    TAB.with_borrow_mut(|s| {
        s.cfg_at = t;
        if stamp != s.cfg_stamp {
            s.cfg_stamp = stamp;
            let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
            s.cfg = tabs::parse_tab_config(&text);
            s.hud_mode = winrust_common::hud::parse_hud_mode(&text);
            s.record_cfg = winrust_common::record::parse_record_config(&text);
            if !s.cfg.order.contains(&s.tab) {
                s.tab = s.cfg.order.first().copied().unwrap_or(Tab::Music);
            }
        }
    });
}

/// Writes one key into personal.txt (replace or append), the same file the
/// tab keys are read from. Used by the frame's own toggles.
fn set_personal_key(key: &str, value: &str) {
    let Some(path) = i18n::style::data_file("personal.txt") else { return };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        if line.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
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
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, out);
    TAB.with_borrow_mut(|s| s.cfg_stamp = (0, 0)); // re-read on the next refresh
}

/// Local date and time: (year, month, day, hour, minute, second).
fn local_now() -> (i32, u32, u32, u32, u32, u32) {
    let t = unsafe { display_now() };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
}

fn appdata_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("WinRust").join(name))
}

/// The chip label: short enough to fit a seventh of the frame under its icon in every
/// language (the full names truncated to "Pray..."/"Con..."/"Syst..." even at 460 wide,
/// because the label shared the chip with the icon: 62 - 24 - 2 = 36 px for "Prayer").
fn tab_label(tab: Tab) -> &'static str {
    match tab {
        Tab::Music => t!("Музыка", "Music", ja: "音楽", pt: "Música", zh: "音乐", cs: "Hudba", es: "Música", de: "Musik", fr: "Musique", tr: "Müzik", tw: "音樂", ko: "음악"),
        Tab::Prayer => t!("Молитва", "Prayer", ja: "礼拝", pt: "Oração", zh: "礼拜", cs: "Modlit.", es: "Rezo", de: "Gebet", fr: "Prière", tr: "Namaz", tw: "禮拜", ko: "기도"),
        Tab::Today => t!("Сегодня", "Today", ja: "今日", pt: "Hoje", zh: "今天", cs: "Dnes", es: "Hoy", de: "Heute", fr: "Auj.", tr: "Bugün", tw: "今天", ko: "오늘"),
        Tab::Timer => t!("Таймер", "Timer", ja: "タイマー", pt: "Timer", zh: "计时器", cs: "Časovač", es: "Tiempo", de: "Timer", fr: "Minut.", tr: "Zaman", tw: "計時器", ko: "타이머"),
        Tab::Tools => t!("Инстр.", "Tools", ja: "ツール", pt: "Ferram.", zh: "工具", cs: "Nástroj", es: "Herram.", de: "Tools", fr: "Outils", tr: "Araçlar", tw: "工具", ko: "도구"),
        Tab::Control => t!("Управ.", "Control", ja: "制御", pt: "Control", zh: "控制", cs: "Ovlád.", es: "Control", de: "Steuer.", fr: "Contr.", tr: "Kontrol", tw: "控制", ko: "제어"),
        Tab::System => t!("Система", "System", ja: "システム", pt: "Sistema", zh: "系统", cs: "Systém", es: "Sistema", de: "System", fr: "Système", tr: "Sistem", tw: "系統", ko: "시스템"),
    }
}

fn tab_icon(tab: Tab) -> VecIcon {
    match tab {
        Tab::Music => VecIcon::Note,
        Tab::Prayer => VecIcon::Sun, // the day's prayer arc
        Tab::Today => VecIcon::Calendar,
        Tab::Timer => VecIcon::Clock,
        Tab::Tools => VecIcon::Wrench,
        Tab::Control => VecIcon::Sliders,
        Tab::System => VecIcon::Chip,
    }
}

/// One body row of a tab: a label, a value at the right, an optional button
/// (its text and action id), whether it is the lit/current row, and an
/// optional progress fraction drawn under it.
struct Row {
    label: String,
    value: String,
    btn: Option<(String, u16)>,
    /// A vector icon before the label (the music row's note), and one in
    /// place of the button's text (play / pause / track / screenshot).
    icon: Option<VecIcon>,
    btn_icon: Option<VecIcon>,
    /// The track's real cover before the label (the music row), when the
    /// session gave one; the vector note stands in when it did not.
    cover: bool,
    /// The QR-received image's real thumbnail before the label.
    thumb: bool,
    lit: bool,
    bar: Option<f32>,
    /// Label colour override (diff lines); None = the usual ink.
    tone: Option<u32>,
}

impl Row {
    fn new(label: String, value: String) -> Row {
        Row { label, value, btn: None, icon: None, btn_icon: None, cover: false, thumb: false, lit: false, bar: None, tone: None }
    }
    fn btn(mut self, text: &str, act: u16) -> Row {
        self.btn = Some((text.to_string(), act));
        self
    }
    fn btn_icon(mut self, icon: VecIcon, act: u16) -> Row {
        self.btn = Some((String::new(), act));
        self.btn_icon = Some(icon);
        self
    }
    fn icon(mut self, icon: VecIcon) -> Row {
        self.icon = Some(icon);
        self
    }
    fn cover(mut self, on: bool) -> Row {
        self.cover = on;
        self
    }
    fn thumb(mut self, on: bool) -> Row {
        self.thumb = on;
        self
    }
    fn lit(mut self) -> Row {
        self.lit = true;
        self
    }
    fn tone(mut self, color: u32) -> Row {
        self.tone = Some(color);
        self
    }
}

fn on_off(b: bool) -> &'static str {
    if b {
        t!("Вкл", "On", ja: "オン", pt: "Ligado", zh: "开", cs: "Zap", es: "Sí", de: "An", fr: "Oui", tr: "Açık", tw: "開", ko: "켬")
    } else {
        t!("Выкл", "Off", ja: "オフ", pt: "Desligado", zh: "关", cs: "Vyp", es: "No", de: "Aus", fr: "Non", tr: "Kapalı", tw: "關", ko: "끔")
    }
}

fn toggle_text() -> &'static str {
    t!("Переключить", "Toggle", ja: "切替", pt: "Alternar", zh: "切换", cs: "Přepnout", es: "Cambiar", de: "Umschalten", fr: "Basculer", tr: "Değiştir", tw: "切換", ko: "전환")
}

/// The rows of the current tab. Pure painting data: the painter and the hit
/// test both build it, so a button is exactly where it is drawn. File-backed
/// parts (agenda, tasks, shelf, lyrics) come from caches refreshed in
/// `tab_tick`, never read per frame.
fn tab_rows(m: Option<&crate::quick::Media>) -> Vec<Row> {
    match cur_tab() {
        Tab::Music => music_rows(m),
        Tab::Prayer => prayer_rows(),
        Tab::Today => today_rows(),
        Tab::Timer => timer_rows(),
        Tab::Tools => tools_rows(),
        Tab::Control => control_rows(),
        Tab::System => system_rows(),
    }
}

fn music_rows(m: Option<&crate::quick::Media>) -> Vec<Row> {
    let mut rows = Vec::new();
    match m {
        Some(m) => {
            // The cover is the session's own thumbnail (quick.rs decodes
            // and caches it by track); without one the drawn note on the
            // accent tint stands in — never fake artwork.
            rows.push(Row::new(if m.title.is_empty() { t!("Без названия", "Untitled", ja: "タイトルなし", pt: "Sem título", zh: "无标题", cs: "Bez názvu", es: "Sin título", de: "Ohne Titel", fr: "Sans titre", tr: "Başlıksız", tw: "未命名", ko: "제목 없음").to_string() } else { m.title.clone() }, m.artist.clone()).icon(VecIcon::Note).cover(m.cover.is_some()).lit());
            let (pos, len) = (pos_now(m), m.len);
            let mut prog = Row::new(
                format!("{} / {}", mmss(pos), mmss(len)),
                if m.playing { t!("Играет", "Playing", ja: "再生中", pt: "Tocando", zh: "正在播放", cs: "Přehrává se", es: "Reproduciendo", de: "Wird abgespielt", fr: "Lecture en cours", tr: "Çalıyor", tw: "正在播放", ko: "재생 중").to_string() } else { t!("Пауза", "Paused", ja: "一時停止中", pt: "Pausado", zh: "已暂停", cs: "Pozastaveno", es: "En pausa", de: "Angehalten", fr: "En pause", tr: "Duraklatıldı", tw: "已暫停", ko: "일시 중지됨").to_string() },
            )
            .btn_icon(if m.playing { VecIcon::Pause } else { VecIcon::Play }, 102);
            prog.bar = (len > 0).then(|| (pos as f32 / len as f32).clamp(0.0, 1.0));
            rows.push(prog);
            rows.push(Row::new(t!("Трек", "Track", ja: "トラック", pt: "Faixa", zh: "曲目", cs: "Skladba", es: "Pista", de: "Titel", fr: "Piste", tr: "Parça", tw: "曲目", ko: "트랙").to_string(), String::new()).btn_icon(VecIcon::Prev, 101));
            rows.push(Row::new(t!("Следующий трек", "Next track", ja: "次のトラック", pt: "Próxima faixa", zh: "下一首", cs: "Další skladba", es: "Pista siguiente", de: "Nächster Titel", fr: "Piste suivante", tr: "Sonraki parça", tw: "下一首", ko: "다음 트랙").to_string(), String::new()).btn_icon(VecIcon::Next, 103));
            rows.push(Row::new(t!("Перемотка", "Seek", ja: "シーク", pt: "Avançar/voltar", zh: "快进/快退", cs: "Posun", es: "Avance/retroceso", de: "Spulen", fr: "Avance/retour", tr: "İleri/geri sar", tw: "快轉/倒轉", ko: "탐색").to_string(), "-10 / +10".to_string()).btn("-10", 104));
            rows.push(Row::new(String::new(), String::new()).btn("+10", 105));
            // lyrics from a local .lrc, or an honest empty
            let (cur_line, next_line) = TAB.with_borrow(|s| {
                let at = tabs::lyric_at(&s.lyrics, pos);
                let cur = at.map(|i| s.lyrics[i].text.clone());
                let next = at.and_then(|i| s.lyrics.get(i + 1)).map(|l| l.text.clone());
                (cur, next)
            });
            match cur_line {
                Some(line) => {
                    rows.push(Row::new(line, t!("Текст песни", "Lyrics", ja: "歌詞", pt: "Letra", zh: "歌词", cs: "Text písně", es: "Letra", de: "Songtext", fr: "Paroles", tr: "Şarkı sözü", tw: "歌詞", ko: "가사").to_string()).lit());
                    if let Some(n) = next_line {
                        rows.push(Row::new(n, String::new()));
                    }
                }
                None => rows.push(Row::new(
                    crate::lyricwall::lyrics_empty_text().to_string(),
                    String::new(),
                )),
            }
        }
        None => rows.push(Row::new(t!("Ничего не играет", "Nothing playing", ja: "再生中のものはありません", pt: "Nada tocando", zh: "没有正在播放", cs: "Nic nehraje", es: "Nada en reproducción", de: "Nichts spielt", fr: "Rien en lecture", tr: "Çalan bir şey yok", tw: "沒有正在播放", ko: "재생 중인 항목 없음").to_string(), String::new())),
    }
    let (vol, muted) = VOL.get();
    rows.push(
        Row::new(t!("Громкость", "Volume", ja: "音量", pt: "Volume", zh: "音量", cs: "Hlasitost", es: "Volumen", de: "Lautstärke", fr: "Volume", tr: "Ses düzeyi", tw: "音量", ko: "볼륨").to_string(), if vol < 0 { "—".to_string() } else if muted { t!("Без звука", "Muted", ja: "ミュート中", pt: "Sem som", zh: "已静音", cs: "Ztlumeno", es: "Silenciado", de: "Stumm", fr: "Muet", tr: "Sessizde", tw: "已靜音", ko: "음소거됨").to_string() } else { format!("{vol}%") })
            .btn("-", 106),
    );
    rows.push(Row::new(String::new(), String::new()).btn("+", 107));
    rows.truncate(TAB_ROWS_MAX);
    rows
}

fn prayer_name(key: &str) -> &'static str {
    // The names of the day's prayers as the user knows them; they are proper
    // names, shown as-is in every language.
    match key {
        "imsak" => "Imsak",
        "fajr" => "Subuh",
        "sunrise" => "Terbit",
        "dhuha" => "Dhuha",
        "dhuhr" => "Dzuhur",
        "asr" => "Ashar",
        "maghrib" => "Maghrib",
        _ => "Isya",
    }
}

fn prayer_rows() -> Vec<Row> {
    let cfg = tab_cfg();
    let (y, mo, d, hh, mm, ss) = local_now();
    let mut rows = Vec::new();
    let place = if cfg.city_is_default {
        format!("{} ({})", cfg.city, t!("по умолчанию", "built-in", ja: "既定", pt: "padrão", zh: "默认", cs: "výchozí", es: "predeterminado", de: "Standard", fr: "par défaut", tr: "varsayılan", tw: "預設", ko: "기본"))
    } else {
        cfg.city.clone()
    };
    rows.push(Row::new(t!("Место", "Place", ja: "場所", pt: "Local", zh: "地点", cs: "Místo", es: "Lugar", de: "Ort", fr: "Lieu", tr: "Konum", tw: "地點", ko: "장소").to_string(), place));
    let today = tabs::prayer_day(y, mo, d, cfg.lat, cfg.lon, cfg.tz_hours);
    let tomorrow = {
        let (ty, tm, td) = tabs::civil_from_days(tabs::days_from_civil(y, mo, d) + 1);
        tabs::prayer_day(ty, tm, td, cfg.lat, cfg.lon, cfg.tz_hours)
    };
    match (today, tomorrow) {
        (Some(p), Some(tm)) => {
            let now_min = hh as f64 * 60.0 + mm as f64 + ss as f64 / 60.0;
            let (next_key, _, away) = p.next_after(tm, now_min);
            for (k, t) in p.list() {
                let mut row = Row::new(prayer_name(k).to_string(), tabs::hhmm(t));
                if k == next_key {
                    row = row.lit();
                }
                if k == "maghrib" {
                    row.value = format!("{} · {}", tabs::hhmm(t), t!("разговение", "buka puasa", ja: "断食明け", pt: "quebra do jejum", zh: "开斋", cs: "přerušení půstu", es: "ruptura del ayuno", de: "Fastenbrechen", fr: "rupture du jeûne", tr: "iftar", tw: "開齋", ko: "이프타르"));
                }
                rows.push(row);
            }
            let away_txt = if away >= 60.0 {
                format!("{} {} {:02} {}", away as i32 / 60, t!("ч", "h", ja: "時間", pt: "h", zh: "小时", cs: "h", es: "h", de: "Std.", fr: "h", tr: "sa", tw: "小時", ko: "시간"), away as i32 % 60, t!("мин", "min", ja: "分", pt: "min", zh: "分钟", cs: "min", es: "min", de: "Min.", fr: "min", tr: "dk", tw: "分鐘", ko: "분"))
            } else {
                format!("{} {}", away.ceil() as i32, t!("мин", "min", ja: "分", pt: "min", zh: "分钟", cs: "min", es: "min", de: "Min.", fr: "min", tr: "dk", tw: "分鐘", ko: "분"))
            };
            rows.push(Row::new(format!("{}: {}", t!("Следующая", "Next", ja: "次", pt: "Próxima", zh: "下一次", cs: "Další", es: "Siguiente", de: "Nächste", fr: "Prochaine", tr: "Sonraki", tw: "下一次", ko: "다음"), prayer_name(next_key)), away_txt).lit());
        }
        _ => rows.push(Row::new(t!("Солнце не достигает угла в этот день", "The sun never reaches the angle today", ja: "今日は太陽がその角度に達しません", pt: "O sol não atinge o ângulo hoje", zh: "今天太阳达不到该角度", cs: "Slunce dnes úhlu nedosáhne", es: "El sol no alcanza el ángulo hoy", de: "Die Sonne erreicht den Winkel heute nicht", fr: "Le soleil n'atteint pas l'angle aujourd'hui", tr: "Güneş bugün açıya ulaşmıyor", tw: "今天太陽達不到該角度", ko: "오늘은 태양이 그 각도에 닿지 않습니다").to_string(), String::new())),
    }
    rows.push(
        Row::new(t!("Напоминание о молитве", "Prayer reminder", ja: "祈りのリマインダー", pt: "Lembrete de oração", zh: "祈祷提醒", cs: "Připomínka modlitby", es: "Recordatorio de oración", de: "Gebetserinnerung", fr: "Rappel de prière", tr: "Namaz hatırlatıcısı", tw: "祈禱提醒", ko: "기도 알림").to_string(), on_off(cfg.prayer_notify).to_string()).btn(toggle_text(), 202),
    );
    let adzan_value = if cfg.adzan_path.is_empty() {
        t!("файл не задан", "no file set", ja: "ファイル未設定", pt: "nenhum arquivo definido", zh: "未设置文件", cs: "soubor není nastaven", es: "sin archivo", de: "keine Datei festgelegt", fr: "aucun fichier défini", tr: "dosya ayarlanmadı", tw: "未設定檔案", ko: "파일이 설정되지 않음").to_string()
    } else if cfg.adzan_on {
        on_off(true).to_string()
    } else {
        on_off(false).to_string()
    };
    rows.push(Row::new("Adzan".to_string(), adzan_value).btn(if cfg.adzan_path.is_empty() { toggle_text() } else { t!("Слушать", "Play", ja: "遊ぶ", pt: "Brincar", zh: "玩耍", cs: "Hrát si", es: "Jugar", de: "Spielen", fr: "Jouer", tr: "Oyna", tw: "玩耍", ko: "놀기") }, 201));
    rows.truncate(TAB_ROWS_MAX + 2);
    rows
}

fn holiday_name(key: &str) -> String {
    // Indonesian national-holiday names are proper names of the days; the
    // joint-leave marker is localized by the caller.
    match key {
        "new-year" => "Tahun Baru Masehi",
        "isra-miraj" => "Isra Mikraj Nabi Muhammad SAW",
        "imlek" => "Tahun Baru Imlek",
        "nyepi" => "Hari Suci Nyepi",
        "idulfitri" => "Idulfitri",
        "good-friday" => "Wafat Yesus Kristus",
        "easter" => "Kebangkitan Yesus Kristus (Paskah)",
        "labour" => "Hari Buruh Internasional",
        "ascension" => "Kenaikan Yesus Kristus",
        "iduladha" => "Iduladha",
        "waisak" => "Hari Raya Waisak",
        "pancasila" => "Hari Lahir Pancasila",
        "islamic-new-year" => "1 Muharam Tahun Baru Islam",
        "independence" => "Proklamasi Kemerdekaan",
        "maulid" => "Maulid Nabi Muhammad SAW",
        "christmas" => "Kelahiran Yesus Kristus",
        _ => key,
    }
    .to_string()
}

fn today_rows() -> Vec<Row> {
    let (y, mo, d, hh, mm, _) = local_now();
    let mut rows = Vec::new();
    let (hy, hm, hd) = tabs::hijri_from_civil(y, mo, d);
    rows.push(Row::new(
        format!("{:02}:{:02} · {}", hh, mm, long_date_text()),
        format!("{hd} {} {hy} H", tabs::HIJRI_MONTHS[(hm - 1) as usize]),
    ).lit());
    match tabs::holiday_on(y, mo, d) {
        Some((key, joint)) => rows.push(Row::new(
            holiday_name(key),
            if joint { t!("совместный выходной", "cuti bersama", ja: "共同休暇", pt: "feriado coletivo", zh: "共同假期", cs: "společné volno", es: "festivo colectivo", de: "kollektiver Feiertag", fr: "jour férié collectif", tr: "toplu tatil", tw: "共同假期", ko: "공동 휴일").to_string() } else { t!("государственный выходной", "libur nasional", ja: "国民の祝日", pt: "feriado nacional", zh: "全国假日", cs: "státní svátek", es: "festivo nacional", de: "nationaler Feiertag", fr: "jour férié national", tr: "ulusal tatil", tw: "全國假日", ko: "공휴일").to_string() },
        ).lit()),
        None => {
            if let Some((away, date, key, joint)) = tabs::next_holiday(y, mo, d) {
                rows.push(Row::new(
                    format!("{}: {}", t!("Ближайший выходной", "Next holiday", ja: "次の祝日", pt: "Próximo feriado", zh: "下一个假日", cs: "Další svátek", es: "Próximo festivo", de: "Nächster Feiertag", fr: "Prochain jour férié", tr: "Sonraki tatil", tw: "下一個假日", ko: "다음 공휴일"), holiday_name(key)),
                    format!("{:02}-{:02} · {} {} {}", date.2, date.1, away, t!("дн.", "days", ja: "日", pt: "dias", zh: "天", cs: "dní", es: "días", de: "Tage", fr: "jours", tr: "gün", tw: "天", ko: "일"), if joint { "(cuti bersama)" } else { "" }),
                ));
            }
        }
    }
    if !tabs::holiday_table_covers(y) {
        rows.push(Row::new(
            t!("Таблица праздников: 2026–2027, дальше только фиксированные и Пасха", "Holiday table covers 2026–2027; beyond that only fixed dates and Easter", ja: "祝日表は2026–2027年まで。それ以降は固定日とイースターのみ", pt: "A tabela de feriados cobre 2026–2027; depois só datas fixas e a Páscoa", zh: "假日表涵盖 2026–2027 年；之后仅固定日期和复活节", cs: "Tabulka svátků pokrývá 2026–2027; dál jen pevná data a Velikonoce", es: "La tabla de festivos cubre 2026–2027; después solo fechas fijas y Pascua", de: "Feiertagstabelle gilt 2026–2027; danach nur feste Daten und Ostern", fr: "Le tableau des jours fériés couvre 2026–2027 ; ensuite dates fixes et Pâques", tr: "Tatil tablosu 2026–2027'yi kapsar; sonrası yalnızca sabit tarihler ve Paskalya", tw: "假日表涵蓋 2026–2027 年；之後僅固定日期和復活節", ko: "공휴일 표는 2026–2027년까지이며 이후에는 고정 날짜와 부활절만 표시됩니다").to_string(),
            String::new(),
        ));
    }
    // weather from the existing source; no place set = said plainly, no fetch
    match crate::weather::current() {
        Some((w, stale)) => rows.push(Row::new(
            format!("{:.0}° {}", w.temp, crate::widgetcfg::weather_label(w.code)),
            format!("{}{}", w.place, if stale { " · stale" } else { "" }),
        )),
        None => rows.push(Row::new(t!("Погода не задана (место в виджетах)", "Weather place not set (in Widgets)", ja: "天気の場所が未設定（ウィジェット内）", pt: "Local do tempo não definido (em Widgets)", zh: "未设置天气地点（在小组件中）", cs: "Místo počasí není nastaveno (ve Widgetech)", es: "Lugar del tiempo no definido (en Widgets)", de: "Wetterort nicht festgelegt (in Widgets)", fr: "Lieu météo non défini (dans Widgets)", tr: "Hava durumu konumu ayarlanmadı (Widget'lar içinde)", tw: "未設定天氣地點（在小工具中）", ko: "날씨 장소가 설정되지 않음(위젯에서)").to_string(), String::new())),
    }
    // a spotted one-time code: shown, copyable, never stored
    let otp = TAB.with_borrow(|s| s.otp.as_ref().filter(|(_, until)| now() < *until).map(|(c, _)| c.clone()));
    if let Some(code) = otp {
        rows.push(Row::new(format!("{}: {code}", t!("Код", "Code", ja: "コード", pt: "Código", zh: "代码", cs: "Kód", es: "Código", de: "Code", fr: "Code", tr: "Kod", tw: "代碼", ko: "코드")), String::new()).btn(t!("Копировать", "Copy", ja: "コピー", pt: "Copiar", zh: "复制", cs: "Kopírovat", es: "Copiar", de: "Kopieren", fr: "Copier", tr: "Kopyala", tw: "複製", ko: "복사"), 390).lit());
    }
    let (agenda, tasks) = TAB.with_borrow(|s| (s.agenda.clone(), s.tasks.clone()));
    if agenda.is_empty() {
        rows.push(Row::new(t!("Расписания на сегодня нет (.ics)", "No agenda today (.ics)", ja: "今日の予定なし (.ics)", pt: "Sem agenda hoje (.ics)", zh: "今天没有日程 (.ics)", cs: "Dnes žádný program (.ics)", es: "Sin agenda hoy (.ics)", de: "Heute keine Termine (.ics)", fr: "Aucun agenda aujourd'hui (.ics)", tr: "Bugün program yok (.ics)", tw: "今天沒有行程 (.ics)", ko: "오늘 일정 없음 (.ics)").to_string(), String::new()));
    } else {
        for (i, item) in agenda.iter().take(3).enumerate() {
            let when = match item.start_min {
                Some(s) => tabs::hhmm(s),
                None => t!("весь день", "all day", ja: "終日", pt: "o dia todo", zh: "全天", cs: "celý den", es: "todo el día", de: "ganztägig", fr: "toute la journée", tr: "tüm gün", tw: "全天", ko: "종일").to_string(),
            };
            let mut row = Row::new(format!("{when}  {}", item.title), item.tz.clone().unwrap_or_default());
            if item.join.is_some() {
                row = row.btn(t!("Присоединиться", "Join", ja: "参加", pt: "Participar", zh: "加入", cs: "Připojit se", es: "Unirse", de: "Beitreten", fr: "Rejoindre", tr: "Katıl", tw: "加入", ko: "참여"), 301 + i as u16);
            }
            rows.push(row);
        }
        if agenda.len() > 3 {
            rows.push(Row::new(format!("+{} {}", agenda.len() - 3, t!("ещё", "more", ja: "件以上", pt: "mais", zh: "更多", cs: "další", es: "más", de: "weitere", fr: "de plus", tr: "daha", tw: "更多", ko: "더 있음")), String::new()));
        }
    }
    if tasks.is_empty() {
        rows.push(Row::new(t!("Задач нет (файл задач)", "No tasks (tasks file)", ja: "タスクなし（タスクファイル）", pt: "Sem tarefas (arquivo de tarefas)", zh: "没有任务（任务文件）", cs: "Žádné úkoly (soubor úkolů)", es: "Sin tareas (archivo de tareas)", de: "Keine Aufgaben (Aufgabendatei)", fr: "Aucune tâche (fichier de tâches)", tr: "Görev yok (görev dosyası)", tw: "沒有任務（任務檔案）", ko: "작업 없음(작업 파일)").to_string(), String::new()));
    } else {
        for (i, task) in tasks.iter().take(3).enumerate() {
            let mut row = Row::new(format!("{} {}", if task.done { "[x]" } else { "[ ]" }, task.text), String::new()).btn(toggle_text(), 340 + i as u16);
            if task.done {
                row = row.lit();
            }
            rows.push(row);
        }
        if tasks.len() > 3 {
            rows.push(Row::new(format!("+{} {}", tasks.len() - 3, t!("ещё", "more", ja: "件以上", pt: "mais", zh: "更多", cs: "další", es: "más", de: "weitere", fr: "de plus", tr: "daha", tw: "更多", ko: "더 있음")), String::new()));
        }
    }
    rows.truncate(TAB_ROWS_MAX + 2);
    rows
}

fn long_date_text() -> String {
    unsafe { long_date() }
}

fn timer_rows() -> Vec<Row> {
    let t = now();
    let timer_end = ST.with_borrow(|s| s.timer_end);
    let mut rows = Vec::new();
    let left = timer_end.saturating_sub(t);
    rows.push(Row::new(
        timer_text().to_string(),
        if timer_end == 0 { "—".to_string() } else { tabs::fmt_hms(left + 999) },
    ).btn("5", 401));
    rows.push(Row::new(String::new(), String::new()).btn("10", 402));
    rows.push(Row::new(String::new(), String::new()).btn("15", 403));
    rows.push(Row::new(String::new(), String::new()).btn("25", 404));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Стоп", "Stop", ja: "停止", pt: "Parar", zh: "停止", cs: "Zastavit", es: "Detener", de: "Stopp", fr: "Arrêter", tr: "Durdur", tw: "停止", ko: "중지"), 405));
    let (pomo, sw) = TAB.with_borrow(|s| (s.pomo, s.sw.clone()));
    let phase = match pomo.phase {
        tabs::PomoPhase::Focus => t!("Фокус", "Focus", ja: "集中", pt: "Foco", zh: "专注", cs: "Soustředění", es: "Concentración", de: "Fokus", fr: "Concentration", tr: "Odak", tw: "專注", ko: "집중"),
        tabs::PomoPhase::Break => t!("Перерыв", "Break", ja: "休憩", pt: "Pausa", zh: "休息", cs: "Přestávka", es: "Descanso", de: "Pause", fr: "Pause", tr: "Mola", tw: "休息", ko: "휴식"),
        tabs::PomoPhase::LongBreak => t!("Длинный перерыв", "Long break", ja: "長い休憩", pt: "Pausa longa", zh: "长休息", cs: "Dlouhá přestávka", es: "Descanso largo", de: "Lange Pause", fr: "Longue pause", tr: "Uzun mola", tw: "長休息", ko: "긴 휴식"),
    };
    rows.push(Row::new(
        format!("Pomodoro · {phase}"),
        format!("{} · {}/{}", tabs::fmt_hms(pomo.left(t) + 999), pomo.done_focus % pomo.rounds.max(1), pomo.rounds),
    ).btn(if pomo.running() { t!("Пауза", "Pause", ja: "一時停止", pt: "Pausar", zh: "暂停", cs: "Pozastavit", es: "Pausar", de: "Pause", fr: "Pause", tr: "Duraklat", tw: "暫停", ko: "일시 중지") } else { t!("Старт", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작") }, 410));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Сброс", "Reset", ja: "リセット", pt: "Redefinir", zh: "重置", cs: "Resetovat", es: "Restablecer", de: "Zurücksetzen", fr: "Réinitialiser", tr: "Sıfırla", tw: "重設", ko: "초기화"), 411));
    rows.push(Row::new(
        t!("Секундомер", "Stopwatch", ja: "ストップウォッチ", pt: "Cronômetro", zh: "秒表", cs: "Stopky", es: "Cronómetro", de: "Stoppuhr", fr: "Chronomètre", tr: "Kronometre", tw: "碼錶", ko: "스톱워치").to_string(),
        tabs::fmt_hms(sw.elapsed(t)),
    ).btn(if sw.running() { t!("Пауза", "Pause", ja: "一時停止", pt: "Pausar", zh: "暂停", cs: "Pozastavit", es: "Pausar", de: "Pause", fr: "Pause", tr: "Duraklat", tw: "暫停", ko: "일시 중지") } else { t!("Старт", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작") }, 420));
    rows.push(Row::new(String::new(), sw.laps.last().map(|l| tabs::fmt_hms(*l)).unwrap_or_default()).btn(t!("Круг", "Lap", ja: "ラップ", pt: "Volta", zh: "计圈", cs: "Mezičas", es: "Vuelta", de: "Runde", fr: "Tour", tr: "Tur", tw: "計圈", ko: "랩"), 421));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Сброс", "Reset", ja: "リセット", pt: "Redefinir", zh: "重置", cs: "Resetovat", es: "Restablecer", de: "Zurücksetzen", fr: "Réinitialiser", tr: "Sıfırla", tw: "重設", ko: "초기화"), 422));
    rows.truncate(TAB_ROWS_MAX + 2);
    rows
}

fn tools_rows() -> Vec<Row> {
    let (shelf, send_url) = TAB.with_borrow(|s| (s.shelf.clone(), s.send_url.clone()));
    let mut rows = Vec::new();
    // the recorder first: a full shelf must not truncate it out of the tab.
    // Its limits are the value line, before the press, not a surprise after.
    let rec = crate::record::status();
    let rcfg = record_cfg();
    let no_audio = t!("без звука", "no audio", ja: "音声なし", pt: "sem áudio", zh: "无音频", cs: "bez zvuku", es: "sin audio", de: "ohne Ton", fr: "sans audio", tr: "ses yok", tw: "無音訊", ko: "오디오 없음");
    let rec_value = if rec.recording {
        format!("REC {} · {}x{} · {} fps · {no_audio}", winrust_common::record::fmt_elapsed(now().saturating_sub(rec.started_tick)), rec.width, rec.height, rec.fps)
    } else {
        match &rec.error {
            Some(crate::record::RecordError::Limit) => t!("остановлено на пределе, файл сохранён", "stopped at the limit, file saved", ja: "上限で停止、ファイル保存済み", pt: "parou no limite, arquivo salvo", zh: "已达上限停止，文件已保存", cs: "zastaveno na limitu, soubor uložen", es: "detenido en el límite, archivo guardado", de: "am Limit gestoppt, Datei gespeichert", fr: "arrêté à la limite, fichier enregistré", tr: "sınırda durdu, dosya kaydedildi", tw: "已達上限停止，檔案已儲存", ko: "한계에서 중지됨, 파일 저장됨").to_string(),
            Some(crate::record::RecordError::Failed(e)) => e.clone(),
            None => format!("MJPEG AVI · {} fps · \u{2264}{}px · {no_audio}", rcfg.fps, rcfg.max_width),
        }
    };
    let mut rec_row = Row::new(
        t!("Запись экрана", "Screen recording", ja: "画面録画", pt: "Gravação de tela", zh: "屏幕录制", cs: "Nahrávání obrazovky", es: "Grabación de pantalla", de: "Bildschirmaufnahme", fr: "Enregistrement d'écran", tr: "Ekran kaydı", tw: "螢幕錄製", ko: "화면 녹화").to_string(),
        rec_value,
    )
    .icon(VecIcon::Record)
    .btn(if rec.recording { t!("Стоп", "Stop", ja: "停止", pt: "Parar", zh: "停止", cs: "Zastavit", es: "Detener", de: "Stopp", fr: "Arrêter", tr: "Durdur", tw: "停止", ko: "중지") } else { t!("Старт", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작") }, 510);
    if rec.recording {
        rec_row = rec_row.lit();
    }
    rows.push(rec_row);
    // Tepi compress: first shelf photo/PDF to the Settings target,
    // beside the original, never over it (common compress_target).
    let target_kb: u64 = personal_value("compress-target-kb").parse().unwrap_or(500);
    rows.push(Row::new(
        t!("Сжать фото/PDF с полки", "Compress shelf photo/PDF", ja: "棚の写真/PDFを圧縮", pt: "Comprimir foto/PDF da prateleira", zh: "压缩暂存架照片/PDF", cs: "Komprimovat foto/PDF z police", es: "Comprimir foto/PDF del estante", de: "Foto/PDF vom Regal komprimieren", fr: "Compresser photo/PDF de l'étagère", tr: "Raftaki foto/PDF'yi sıkıştır", tw: "壓縮暫存架照片/PDF", ko: "선반 사진/PDF 압축", id: "Kompres foto/PDF di rak").to_string(),
        format!("{target_kb} KB"),
    ).btn(t!("Сжать", "Compress", ja: "圧縮", pt: "Comprimir", zh: "压缩", cs: "Komprimovat", es: "Comprimir", de: "Komprimieren", fr: "Compresser", tr: "Sıkıştır", tw: "壓縮", ko: "압축", id: "Kompres"), 511));
    // Coding-agent permission: the whole request, the decision rows first
    // (never truncated away), then its first diff lines coloured inline and the full diff one button away (Allow /
    // Always / Deny write the decision file winrust-agent waits on).
    if let Some(req) = read_agent_permission() {
        use winrust_common::agent_activity::DiffKind;
        rows.push(Row::new(
            format!("{} · {}", req.tool, req.summary),
            req.command.clone(),
        ).btn(t!("Разрешить", "Allow", ja: "許可", pt: "Permitir", zh: "允许", cs: "Povolit", es: "Permitir", de: "Erlauben", fr: "Autoriser", tr: "İzin ver", tw: "允許", ko: "허용", id: "Izinkan"), 530).lit());
        rows.push(Row::new(String::new(), String::new())
            .btn(t!("Всегда", "Always", ja: "常に許可", pt: "Sempre", zh: "总是允许", cs: "Vždy", es: "Siempre", de: "Immer", fr: "Toujours", tr: "Her zaman", tw: "總是允許", ko: "항상 허용", id: "Selalu"), 531));
        rows.push(Row::new(String::new(), String::new())
            .btn(t!("Запретить", "Deny", ja: "拒否", pt: "Negar", zh: "拒绝", cs: "Odmítnout", es: "Denegar", de: "Ablehnen", fr: "Refuser", tr: "Reddet", tw: "拒絕", ko: "거부", id: "Tolak"), 532));
        for line in req.diff.iter().take(4) {
            let tone = match line.kind {
                DiffKind::Add => rgb(46, 160, 67),
                DiffKind::Del => rgb(207, 34, 46),
                DiffKind::Context => rgb(140, 140, 150),
            };
            rows.push(Row::new(format!("{} {}", line.sign(), line.text), String::new()).tone(tone));
        }
        if req.diff.len() > 4 {
            rows.push(Row::new(
                format!("+{} {}", req.diff.len() - 4, t!("строк diff", "more diff lines", ja: "行の diff がさらに", pt: "linhas de diff a mais", zh: "行 diff", cs: "dalších řádků diffu", es: "líneas de diff más", de: "weitere Diff-Zeilen", fr: "lignes de diff de plus", tr: "diff satırı daha", tw: "行 diff", ko: "줄의 diff 더 있음", id: "baris diff lagi")),
                String::new(),
            ).btn("Diff", 533));
        }
    }
    if shelf.is_empty() {
        rows.push(Row::new(t!("Полка пуста: перетащите файл или добавьте из буфера", "Shelf empty: drop a file or add from the clipboard", ja: "棚は空です：ファイルをドロップするかクリップボードから追加", pt: "Prateleira vazia: solte um arquivo ou adicione da área de transferência", zh: "暂存架为空：拖入文件或从剪贴板添加", cs: "Police je prázdná: přetáhněte soubor nebo přidejte ze schránky", es: "Estante vacío: suelta un archivo o añade desde el portapapeles", de: "Regal leer: Datei ablegen oder aus der Zwischenablage hinzufügen", fr: "Étagère vide : déposez un fichier ou ajoutez depuis le presse-papiers", tr: "Raf boş: dosya bırakın veya panodan ekleyin", tw: "暫存架為空：拖入檔案或從剪貼簿加入", ko: "선반이 비어 있습니다: 파일을 놓거나 클립보드에서 추가하세요").to_string(), String::new()));
    } else {
        for (i, path) in shelf.iter().take(4).enumerate() {
            let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
            let size = std::fs::metadata(path).map(|m| fmt_size(m.len())).unwrap_or_else(|_| t!("нет файла", "missing", ja: "ファイルなし", pt: "ausente", zh: "文件缺失", cs: "chybí", es: "ausente", de: "fehlt", fr: "manquant", tr: "eksik", tw: "檔案缺失", ko: "파일 없음").to_string());
            rows.push(Row::new(name.to_string(), size).btn(t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", cs: "Otevřít", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기"), 520 + i as u16));
            rows.push(Row::new(String::new(), String::new()).btn(t!("Убрать", "Remove", ja: "削除", pt: "Remover", zh: "移除", cs: "Odebrat", es: "Quitar", de: "Entfernen", fr: "Retirer", tr: "Kaldır", tw: "移除", ko: "제거"), 560 + i as u16));
        }
        if shelf.len() > 4 {
            rows.push(Row::new(format!("+{} {}", shelf.len() - 4, t!("ещё", "more", ja: "件以上", pt: "mais", zh: "更多", cs: "další", es: "más", de: "weitere", fr: "de plus", tr: "daha", tw: "更多", ko: "더 있음")), String::new()));
        }
    }
    rows.push(Row::new(t!("Добавить из буфера обмена", "Add from clipboard", ja: "クリップボードから追加", pt: "Adicionar da área de transferência", zh: "从剪贴板添加", cs: "Přidat ze schránky", es: "Añadir desde el portapapeles", de: "Aus Zwischenablage hinzufügen", fr: "Ajouter depuis le presse-papiers", tr: "Panodan ekle", tw: "從剪貼簿加入", ko: "클립보드에서 추가").to_string(), String::new()).btn("+", 501));
    rows.push(Row::new(t!("Отправить на телефон (Wi-Fi)", "Send to phone (Wi-Fi)", ja: "スマホへ送信 (Wi-Fi)", pt: "Enviar ao telefone (Wi-Fi)", zh: "发送到手机 (Wi-Fi)", cs: "Odeslat do telefonu (Wi-Fi)", es: "Enviar al teléfono (Wi-Fi)", de: "Ans Handy senden (Wi-Fi)", fr: "Envoyer au téléphone (Wi-Fi)", tr: "Telefona gönder (Wi-Fi)", tw: "傳送到手機 (Wi-Fi)", ko: "휴대폰으로 보내기 (Wi-Fi)").to_string(), if send_url.is_empty() { on_off(false).to_string() } else { send_url.clone() })
        .btn(if send_url.is_empty() { t!("Старт", "Start", ja: "スタート", pt: "Iniciar", zh: "开始", cs: "Start", es: "Inicio", de: "Start", fr: "Démarrer", tr: "Başlat", tw: "開始", ko: "시작") } else { t!("Стоп", "Stop", ja: "停止", pt: "Parar", zh: "停止", cs: "Zastavit", es: "Detener", de: "Stopp", fr: "Arrêter", tr: "Durdur", tw: "停止", ko: "중지") }, 503));
    // per-file send progress: while the phone downloads, and for a
    // few seconds after, the file's own row with its percent and bar
    let send = send_snapshot();
    if send.state == 1 || (send.state != 0 && now().saturating_sub(send.at) < 8000) {
        let title = match send.state {
            1 => t!("Отправка на телефон", "Sending to phone", ja: "スマホへ送信中", pt: "Enviando ao telefone", zh: "正在发送到手机", cs: "Odesílání do telefonu", es: "Enviando al teléfono", de: "Senden ans Handy", fr: "Envoi vers le téléphone", tr: "Telefona gönderiliyor", tw: "正在傳送到手機", ko: "휴대폰으로 보내는 중", id: "Mengirim ke HP"),
            2 => t!("Отправлено на телефон", "Sent to phone", ja: "スマホへ送信しました", pt: "Enviado ao telefone", zh: "已发送到手机", cs: "Odesláno do telefonu", es: "Enviado al teléfono", de: "Ans Handy gesendet", fr: "Envoyé au téléphone", tr: "Telefona gönderildi", tw: "已傳送到手機", ko: "휴대폰으로 보냄", id: "Terkirim ke HP"),
            _ => t!("Отправка не удалась", "Sending failed", ja: "送信に失敗しました", pt: "O envio falhou", zh: "发送失败", cs: "Odeslání se nezdařilo", es: "El envío falló", de: "Senden fehlgeschlagen", fr: "L'envoi a échoué", tr: "Gönderim başarısız", tw: "傳送失敗", ko: "보내기 실패", id: "Pengiriman gagal"),
        };
        let mut row = Row::new(format!("{title}: {}", send.name), format!("{}%", send.pct));
        row.bar = Some(send.pct as f32 / 100.0);
        if send.state == 1 {
            row = row.lit();
        }
        rows.push(row);
    }
    // QR receive card: progress + cancel while an upload lands, the
    // saved image's thumbnail + Open (and send-another) once done,
    // resend after a cancel/refusal. The state is the shared one the
    // pill/strip read, so every surface agrees.
    let recv = receive_snapshot();
    if recv.state.shows(now().saturating_sub(recv.at)) {
        use winrust_common::tepi_glass::ReceiveState;
        let value = match recv.state {
            ReceiveState::Receiving { pct } => format!("{pct}%"),
            _ if !recv.name.is_empty() => recv.name.clone(),
            _ => String::new(),
        };
        let (verb, act) = match recv.state.verb() {
            Some("cancel") => (t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소", id: "Batal"), 512),
            Some("open") => (t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", cs: "Otevřít", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기", id: "Buka"), 513),
            _ => (t!("Ещё раз", "Resend", ja: "再送", pt: "Reenviar", zh: "重新发送", cs: "Poslat znovu", es: "Reenviar", de: "Erneut senden", fr: "Renvoyer", tr: "Tekrar gönder", tw: "重新傳送", ko: "다시 보내기", id: "Kirim lagi"), 514),
        };
        let mut row = Row::new(receive_title(recv.state), value).thumb(recv.state.has_thumb()).btn(verb, act);
        if matches!(recv.state, ReceiveState::Receiving { .. } | ReceiveState::Done) {
            row = row.lit();
        }
        rows.push(row);
        if recv.state == ReceiveState::Done {
            rows.push(Row::new(String::new(), String::new())
                .btn(t!("Отправить ещё", "Send another", ja: "もう1つ送る", pt: "Enviar outro", zh: "再发送一个", cs: "Poslat další", es: "Enviar otro", de: "Noch eins senden", fr: "En envoyer un autre", tr: "Bir tane daha gönder", tw: "再傳送一個", ko: "하나 더 보내기", id: "Kirim lagi"), 514));
        }
        if let ReceiveState::Receiving { pct } = recv.state {
            if let Some(r) = rows.last_mut() {
                r.bar = Some(f32::from(pct) / 100.0);
            }
        }
    }
    rows.push(Row::new(t!("Снимок экрана", "Screenshot", ja: "スクリーンショット", pt: "Captura de tela", zh: "截图", cs: "Snímek obrazovky", es: "Captura de pantalla", de: "Screenshot", fr: "Capture d'écran", tr: "Ekran görüntüsü", tw: "截圖", ko: "스크린샷").to_string(), String::new()).btn_icon(VecIcon::Camera, 504));
    rows.push(Row::new(t!("История буфера обмена", "Clipboard history", ja: "クリップボード履歴", pt: "Histórico da área de transferência", zh: "剪贴板历史", cs: "Historie schránky", es: "Historial del portapapeles", de: "Zwischenablageverlauf", fr: "Historique du presse-papiers", tr: "Pano geçmişi", tw: "剪貼簿記錄", ko: "클립보드 기록").to_string(), String::new()).btn(t!("Открыть", "Open", ja: "開く", pt: "Abrir", zh: "打开", cs: "Otevřít", es: "Abrir", de: "Öffnen", fr: "Ouvrir", tr: "Aç", tw: "開啟", ko: "열기"), 505));
    rows.push(Row::new(t!("Резервная копия настроек", "Settings backup", ja: "設定のバックアップ", pt: "Backup das configurações", zh: "设置备份", cs: "Záloha nastavení", es: "Copia de ajustes", de: "Einstellungen sichern", fr: "Sauvegarde des réglages", tr: "Ayar yedeği", tw: "設定備份", ko: "설정 백업").to_string(), String::new()).btn(t!("Экспорт", "Export", ja: "エクスポート", pt: "Exportar", zh: "导出", cs: "Exportovat", es: "Exportar", de: "Exportieren", fr: "Exporter", tr: "Dışa aktar", tw: "匯出", ko: "내보내기"), 506));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Импорт", "Import", ja: "インポート", pt: "Importar", zh: "导入", cs: "Importovat", es: "Importar", de: "Importieren", fr: "Importer", tr: "İçe aktar", tw: "匯入", ko: "가져오기"), 507));
    let cfg = tab_cfg();
    rows.push(Row::new(
        t!("Обновление приложения", "App update", ja: "アプリの更新", pt: "Atualização do app", zh: "应用更新", cs: "Aktualizace aplikace", es: "Actualización de la app", de: "App-Update", fr: "Mise à jour de l'app", tr: "Uygulama güncellemesi", tw: "應用程式更新", ko: "앱 업데이트").to_string(),
        if cfg.update_url.is_empty() { update_not_set_text().to_string() } else { update_status() },
    ).btn(t!("Проверить", "Check", ja: "確認", pt: "Verificar", zh: "检查", cs: "Zkontrolovat", es: "Comprobar", de: "Prüfen", fr: "Vérifier", tr: "Denetle", tw: "檢查", ko: "확인"), 508));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Установить", "Install", ja: "インストール", pt: "Instalar", zh: "安装", cs: "Instalovat", es: "Instalar", de: "Installieren", fr: "Installer", tr: "Yükle", tw: "安裝", ko: "설치"), 509));
    rows.truncate(TAB_ROWS_MAX + 8);
    rows
}

fn control_rows() -> Vec<Row> {
    let cfg = tab_cfg();
    let mut rows = Vec::new();
    // Wi-Fi state has no getter in quick.rs (only availability), so the row
    // offers explicit On/Off instead of pretending to know the state.
    let wifi_value = if crate::quick::has_wifi() {
        match crate::net() {
            crate::Link::Wifi(q) => format!("Wi-Fi {q}%"),
            crate::Link::NoInternet(_) => t!("без интернета", "no internet", ja: "インターネットなし", pt: "sem internet", zh: "无网络", cs: "bez internetu", es: "sin internet", de: "kein Internet", fr: "pas d'internet", tr: "internet yok", tw: "無網路", ko: "인터넷 없음").to_string(),
            crate::Link::Cable => t!("кабель", "cable", ja: "ケーブル", pt: "cabo", zh: "有线", cs: "kabel", es: "cable", de: "Kabel", fr: "câble", tr: "kablo", tw: "有線", ko: "케이블").to_string(),
            crate::Link::Offline => t!("нет сети", "offline", ja: "オフライン", pt: "offline", zh: "离线", cs: "offline", es: "sin conexión", de: "offline", fr: "hors ligne", tr: "çevrimdışı", tw: "離線", ko: "오프라인").to_string(),
        }
    } else {
        t!("нет адаптера", "no adapter", ja: "アダプターなし", pt: "sem adaptador", zh: "无适配器", cs: "žádný adaptér", es: "sin adaptador", de: "kein Adapter", fr: "aucun adaptateur", tr: "bağdaştırıcı yok", tw: "無配接器", ko: "어댑터 없음").to_string()
    };
    rows.push(Row::new("Wi-Fi".to_string(), wifi_value).btn(on_off(true), 601));
    rows.push(Row::new(String::new(), String::new()).btn(on_off(false), 602));
    rows.push(Row::new("Bluetooth".to_string(), match crate::quick::bluetooth() {
        Some(b) => on_off(b).to_string(),
        None => t!("нет адаптера", "no adapter", ja: "アダプターなし", pt: "sem adaptador", zh: "无适配器", cs: "žádný adaptér", es: "sin adaptador", de: "kein Adapter", fr: "aucun adaptateur", tr: "bağdaştırıcı yok", tw: "無配接器", ko: "어댑터 없음").to_string(),
    }).btn(toggle_text(), 603));
    rows.push(Row::new(t!("Тёмная тема", "Dark mode", ja: "ダークモード", pt: "Modo escuro", zh: "深色模式", cs: "Tmavý režim", es: "Modo oscuro", de: "Dunkelmodus", fr: "Mode sombre", tr: "Koyu mod", tw: "深色模式", ko: "다크 모드").to_string(), on_off(dark_mode()).to_string()).btn(toggle_text(), 604));
    let (vol, muted) = VOL.get();
    rows.push(Row::new(t!("Без звука", "Silent (mute)", ja: "サイレント（ミュート）", pt: "Silencioso (mudo)", zh: "静音", cs: "Ticho (ztlumit)", es: "Silencio (mute)", de: "Stumm", fr: "Silencieux (muet)", tr: "Sessiz (mute)", tw: "靜音", ko: "무음").to_string(), on_off(muted).to_string()).btn(toggle_text(), 605));
    rows.push(Row::new(t!("Громкость", "Volume", ja: "音量", pt: "Volume", zh: "音量", cs: "Hlasitost", es: "Volumen", de: "Lautstärke", fr: "Volume", tr: "Ses düzeyi", tw: "音量", ko: "볼륨").to_string(), if vol < 0 { "—".to_string() } else { format!("{vol}%") }).btn("-", 608));
    rows.push(Row::new(String::new(), String::new()).btn("+", 609));
    rows.push(Row::new(t!("Яркость", "Brightness", ja: "明るさ", pt: "Brilho", zh: "亮度", cs: "Jas", es: "Brillo", de: "Helligkeit", fr: "Luminosité", tr: "Parlaklık", tw: "亮度", ko: "밝기").to_string(), match crate::fly::brightness_fast() {
        Some(b) => format!("{b}%"),
        None => t!("нет панели", "no panel", ja: "パネルなし", pt: "sem painel", zh: "无面板", cs: "žádný panel", es: "sin panel", de: "kein Panel", fr: "aucun panneau", tr: "panel yok", tw: "無面板", ko: "패널 없음").to_string(),
    }).btn("-", 610));
    rows.push(Row::new(String::new(), String::new()).btn("+", 611));
    rows.push(Row::new(t!("Ночной свет", "Night light", ja: "夜間モード", pt: "Luz noturna", zh: "夜间模式", cs: "Noční světlo", es: "Luz nocturna", de: "Nachtlicht", fr: "Éclairage nocturne", tr: "Gece ışığı", tw: "夜間模式", ko: "야간 모드").to_string(), match crate::quick::night_light() {
        Some(b) => on_off(b).to_string(),
        None => t!("недоступно", "unavailable", ja: "利用不可", pt: "indisponível", zh: "不可用", cs: "nedostupné", es: "no disponible", de: "nicht verfügbar", fr: "indisponible", tr: "kullanılamıyor", tw: "無法使用", ko: "사용 불가").to_string(),
    }).btn(toggle_text(), 606));
    rows.push(Row::new(t!("Экономия энергии", "Energy saver", ja: "省電力", pt: "Economia de energia", zh: "节能模式", cs: "Úspora energie", es: "Ahorro de energía", de: "Energiesparen", fr: "Économie d'énergie", tr: "Enerji tasarrufu", tw: "節能模式", ko: "절전 모드").to_string(), on_off(crate::quick::energy_saver()).to_string()).btn(toggle_text(), 607));
    let meeting = TAB.with_borrow(|s| s.meeting);
    rows.push(Row::new(
        t!("Режим совещания (микрофон)", "Meeting mode (microphone)", ja: "会議モード（マイク）", pt: "Modo reunião (microfone)", zh: "会议模式（麦克风）", cs: "Režim schůzky (mikrofon)", es: "Modo reunión (micrófono)", de: "Besprechungsmodus (Mikrofon)", fr: "Mode réunion (micro)", tr: "Toplantı modu (mikrofon)", tw: "會議模式（麥克風）", ko: "회의 모드(마이크)").to_string(),
        format!("{} · {}", on_off(cfg.meeting_mode), if meeting { t!("микрофон занят", "mic in use", ja: "マイク使用中", pt: "microfone em uso", zh: "麦克风使用中", cs: "mikrofon se používá", es: "micrófono en uso", de: "Mikrofon aktiv", fr: "micro en cours", tr: "mikrofon kullanımda", tw: "麥克風使用中", ko: "마이크 사용 중") } else { t!("микрофон свободен", "mic free", ja: "マイク空き", pt: "microfone livre", zh: "麦克风空闲", cs: "mikrofon volný", es: "micrófono libre", de: "Mikrofon frei", fr: "micro libre", tr: "mikrofon boşta", tw: "麥克風閒置", ko: "마이크 사용 가능") }),
    ).btn(toggle_text(), 612));
    // dictation: the Settings toggle is the truth (off = no mic, the
    // button only says where to turn it on); the engine and its
    // honest states live in dictation.rs
    let (dictation_value, dictation_icon) = crate::dictation::row_value();
    rows.push(Row::new(t!("Диктовка", "Dictation", ja: "音声入力", pt: "Ditado", zh: "听写", cs: "Diktování", es: "Dictado", de: "Diktat", fr: "Dictée", tr: "Dikte", tw: "聽寫", ko: "받아쓰기", id: "Dikte").to_string(),
        dictation_value).icon(dictation_icon).btn_icon(dictation_icon, 613));
    rows.push(Row::new(t!("Таймер сна", "Sleep timer", ja: "スリープタイマー", pt: "Timer de sono", zh: "睡眠定时", cs: "Časovač spánku", es: "Temporizador de sueño", de: "Schlaf-Timer", fr: "Minuterie de sommeil", tr: "Uyku zamanlayıcı", tw: "睡眠定時", ko: "수면 타이머", id: "Timer tidur").to_string(),
        "15/30/60/90".to_string()).btn("+15", 614));
    rows.truncate(TAB_ROWS_MAX + 5);
    rows
}

fn system_rows() -> Vec<Row> {
    let (cpu, disk_rw) = TAB.with_borrow(|s| (s.cpu, s.disk_rw));
    let mut rows = Vec::new();
    let mut cpu_row = Row::new("CPU".to_string(), cpu.map(|c| format!("{c}%")).unwrap_or_else(|| "—".to_string()));
    cpu_row.bar = cpu.map(|c| c as f32 / 100.0);
    rows.push(cpu_row);
    let ram = ram_pct();
    let mut ram_row = Row::new("RAM".to_string(), ram.map(|r| format!("{r}%")).unwrap_or_else(|| "—".to_string()));
    ram_row.bar = ram.map(|r| r as f32 / 100.0);
    rows.push(ram_row);
    let (pct, ac) = BAT.get();
    rows.push(Row::new(
        t!("Батарея", "Battery", ja: "バッテリー", pt: "Bateria", zh: "电池", cs: "Baterie", es: "Batería", de: "Akku", fr: "Batterie", tr: "Pil", tw: "電池", ko: "배터리").to_string(),
        if pct < 0 { t!("нет батареи", "no battery", ja: "バッテリーなし", pt: "sem bateria", zh: "无电池", cs: "bez baterie", es: "sin batería", de: "kein Akku", fr: "pas de batterie", tr: "pil yok", tw: "無電池", ko: "배터리 없음").to_string() } else { format!("{pct}%{}", if ac { " · AC" } else { "" }) },
    ));
    let (free, total) = disk_space_c();
    let mut disk_row = Row::new(t!("Диск C:", "Disk C:", ja: "ディスク C:", pt: "Disco C:", zh: "磁盘 C:", cs: "Disk C:", es: "Disco C:", de: "Datenträger C:", fr: "Disque C :", tr: "Disk C:", tw: "磁碟 C:", ko: "디스크 C:").to_string(), if total == 0 { "—".to_string() } else { format!("{} / {}", fmt_size(free), fmt_size(total)) });
    disk_row.bar = (total > 0).then(|| 1.0 - free as f32 / total as f32);
    rows.push(disk_row);
    rows.push(Row::new(
        t!("Чтение / запись диска", "Disk read / write", ja: "ディスク読み書き", pt: "Leitura/gravação do disco", zh: "磁盘读写", cs: "Čtení/zápis disku", es: "Lectura/escritura del disco", de: "Datenträger lesen/schreiben", fr: "Lecture/écriture du disque", tr: "Disk okuma/yazma", tw: "磁碟讀寫", ko: "디스크 읽기/쓰기").to_string(),
        match disk_rw {
            Some((r, w)) => format!("{}/s · {}/s", fmt_size(r), fmt_size(w)),
            None => t!("счётчик недоступен", "counter unavailable", ja: "カウンター利用不可", pt: "contador indisponível", zh: "计数器不可用", cs: "čítač nedostupný", es: "contador no disponible", de: "Zähler nicht verfügbar", fr: "compteur indisponible", tr: "sayaç kullanılamıyor", tw: "計數器無法使用", ko: "카운터 사용 불가").to_string(),
        },
    ));
    rows.push(Row::new(t!("Время работы", "Uptime", ja: "稼働時間", pt: "Tempo de atividade", zh: "运行时间", cs: "Doba běhu", es: "Tiempo activo", de: "Betriebszeit", fr: "Temps de fonctionnement", tr: "Çalışma süresi", tw: "運行時間", ko: "가동 시간").to_string(), tabs::fmt_hms(now())));
    rows.push(Row::new(String::new(), String::new()).btn(t!("Обновить", "Refresh", ja: "更新", pt: "Atualizar", zh: "刷新", cs: "Obnovit", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", ko: "새로 고침"), 701));
    rows
}

// ---------- tab actions ----------

fn set_status(text: String) {
    TAB.with_borrow_mut(|s| s.status = text);
    ST.with_borrow_mut(|s| s.dirty = true);
}

fn dark_mode() -> bool {
    winrust_common::reg::get_dword(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme") == Some(0)
}

fn set_dark_mode(dark: bool) {
    let v = if dark { 0 } else { 1 };
    let path = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    winrust_common::reg::set_dword(path, "AppsUseLightTheme", v);
    winrust_common::reg::set_dword(path, "SystemUsesLightTheme", v);
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, wide("ImmersiveColorSet").as_ptr() as LPARAM, SMTO_ABORTIFHUNG, 100, null_mut());
    }
}

/// The built-in panel's brightness through the video driver, the same IOCTL
/// the quick-settings slider uses (fly/radio.rs); WMI when the driver is mute.
fn set_brightness_island(v: i32) {
    std::thread::spawn(move || {
        use windows_sys::Win32::{Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING}, System::IO::DeviceIoControl};
        let b = v.clamp(0, 100) as u8;
        let done = unsafe {
            let h = CreateFileW(wide(r"\\.\LCD").as_ptr(), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
            if h == INVALID_HANDLE_VALUE {
                false
            } else {
                let input = [3u8, b, b];
                let mut n = 0u32;
                let ok = DeviceIoControl(h, 0x23_049C, input.as_ptr().cast(), 3, null_mut(), 0, &mut n, null_mut()) != 0;
                CloseHandle(h);
                ok
            }
        };
        if !done {
            crate::wmi::set_brightness(b);
        }
    });
}

fn disk_space_c() -> (u64, u64) {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(wide(r"C:\").as_ptr(), &mut free, &mut total, null_mut());
    }
    (free, total)
}

/// One action button of the frame. Every branch does the real thing through
/// the existing paths (media keys, radios, registry, clipboard) or says
/// plainly in the footer why it cannot.
unsafe fn tab_action(act: u16) {
    let cfg = tab_cfg();
    match act {
        101 => crate::quick::media(0),
        102 => crate::quick::media(1),
        103 => crate::quick::media(2),
        104 | 105 => {
            if let Some(m) = media() {
                if m.len > 0 {
                    let delta = if act == 104 { -10_000 } else { 10_000 };
                    crate::quick::seek(((pos_now(&m) + delta) as f32 / m.len as f32).clamp(0.0, 1.0));
                }
            }
        }
        106 | 107 | 608 | 609 => {
            let (vol, _) = VOL.get();
            if vol >= 0 {
                set_volume((vol + if act == 106 || act == 608 { -5 } else { 5 }).clamp(0, 100));
                ST.with_borrow_mut(|s| s.vol = None); // its own doing: no HUD echo
            }
        }
        201 => {
            if cfg.adzan_path.is_empty() {
                set_personal_key("island-prayer-adzan-on", if cfg.adzan_on { "0" } else { "1" });
                set_status(t!("Задайте файл adzan: island-prayer-adzan=путь в personal.txt", "Set the adzan file: island-prayer-adzan=path in personal.txt", ja: "adzan ファイルを設定：personal.txt に island-prayer-adzan=path", pt: "Defina o arquivo adzan: island-prayer-adzan=caminho em personal.txt", zh: "设置 adzan 文件：在 personal.txt 中填写 island-prayer-adzan=路径", cs: "Nastavte soubor adzan: island-prayer-adzan=cesta v personal.txt", es: "Define el archivo adzan: island-prayer-adzan=ruta en personal.txt", de: "Adzan-Datei festlegen: island-prayer-adzan=Pfad in personal.txt", fr: "Définissez le fichier adzan : island-prayer-adzan=chemin dans personal.txt", tr: "Adzan dosyasını ayarlayın: personal.txt içinde island-prayer-adzan=yol", tw: "設定 adzan 檔案：在 personal.txt 中填寫 island-prayer-adzan=路徑", ko: "adzan 파일을 설정하세요: personal.txt에 island-prayer-adzan=경로").to_string());
            } else {
                play_adzan(&cfg.adzan_path);
            }
        }
        202 => set_personal_key("island-prayer-notify", if cfg.prayer_notify { "0" } else { "1" }),
        301..=303 => {
            let link = TAB.with_borrow(|s| s.agenda.get((act - 301) as usize).and_then(|i| i.join.clone()));
            if let Some(link) = link {
                open(&wide(&link));
            }
        }
        340..=342 => {
            let mut tasks = TAB.with_borrow(|s| s.tasks.clone());
            if let Some(task) = tasks.get_mut((act - 340) as usize) {
                task.done = !task.done;
                let path = tasks_path(&cfg);
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&path, tabs::tasks_to_text(&tasks));
                TAB.with_borrow_mut(|s| {
                    s.tasks = tasks;
                    s.today_at = 0;
                });
            }
        }
        390 => {
            let code = TAB.with_borrow_mut(|s| s.otp.take().map(|(c, _)| c));
            if let Some(code) = code {
                let bar = BAR.load(Relaxed) as HWND;
                if !bar.is_null() && crate::hist::set_text(bar, &code) {
                    set_status(t!("Код скопирован", "Code copied", ja: "コードをコピーしました", pt: "Código copiado", zh: "代码已复制", cs: "Kód zkopírován", es: "Código copiado", de: "Code kopiert", fr: "Code copié", tr: "Kod kopyalandı", tw: "代碼已複製", ko: "코드 복사됨").to_string());
                }
            }
        }
        401..=404 => {
            // a plain countdown replaces the sleep timer, never runs beside it
            let mins = [5u64, 10, 15, 25][(act - 401) as usize];
            ST.with_borrow_mut(|s| {
                s.sleep.cancel();
                s.timer_end = now() + mins * 60_000;
            });
        }
        405 => ST.with_borrow_mut(|s| {
            s.sleep.cancel();
            s.timer_end = 0;
        }),
        410 => {
            TAB.with_borrow_mut(|s| s.pomo = s.pomo.start_pause(now()));
            save_pomo();
        }
        411 => {
            TAB.with_borrow_mut(|s| s.pomo = s.pomo.reset());
            save_pomo();
        }
        420 => TAB.with_borrow_mut(|s| s.sw.start_pause(now())),
        421 => TAB.with_borrow_mut(|s| s.sw.lap(now())),
        422 => TAB.with_borrow_mut(|s| s.sw.reset()),
        501 => add_clipboard_files(),
        502 => {
            TAB.with_borrow_mut(|s| s.shelf.clear());
            save_shelf();
        }
        503 => toggle_send(),
        512 => cancel_receive(),
        513 => open_received(),
        514 => resend_receive(),
        504 => {
            // out of the picture first, like the old screenshot button
            let h = ST.with_borrow(|s| s.hwnd);
            ST.with_borrow_mut(|s| {
                (s.hover, s.pinned, s.block, s.alpha, s.shown) = (false, false, true, 0.0, false);
                s.hud = None;
            });
            ShowWindow(h, SW_HIDE);
            SetTimer(h, SNIP_TIMER, 120, None);
        }
        510 => {
            // start/stop the recorder; the status line says where the file
            // is, or why it could not start — never a silent no-op
            match crate::record::toggle(&record_cfg()) {
                Ok(true) => {
                    let path = crate::record::status().path;
                    set_status(tf!("Запись идёт: {path}", "Recording: {path}", ja: "録画中: {path}", pt: "Gravando: {path}", zh: "录制中：{path}", cs: "Nahrává se: {path}", es: "Grabando: {path}", de: "Aufnahme läuft: {path}", fr: "Enregistrement : {path}", tr: "Kaydediliyor: {path}", tw: "錄製中：{path}", ko: "녹화 중: {path}"));
                }
                Ok(false) => {
                    let path = crate::record::status().path;
                    set_status(tf!("Запись сохранена: {path}", "Recording saved: {path}", ja: "録画を保存しました: {path}", pt: "Gravação salva: {path}", zh: "录制已保存：{path}", cs: "Nahrávka uložena: {path}", es: "Grabación guardada: {path}", de: "Aufnahme gespeichert: {path}", fr: "Enregistrement enregistré : {path}", tr: "Kayıt kaydedildi: {path}", tw: "錄製已儲存：{path}", ko: "녹화 저장됨: {path}"));
                }
                Err(e) => set_status(tf!("Не удалось начать запись: {e}", "Could not start recording: {e}", ja: "録画を開始できませんでした: {e}", pt: "Não foi possível iniciar a gravação: {e}", zh: "无法开始录制：{e}", cs: "Nahrávání se nepodařilo spustit: {e}", es: "No se pudo iniciar la grabación: {e}", de: "Aufnahme konnte nicht starten: {e}", fr: "Impossible de démarrer l'enregistrement : {e}", tr: "Kayıt başlatılamadı: {e}", tw: "無法開始錄製：{e}", ko: "녹화를 시작할 수 없음: {e}")),
            }
        }
        511 => compress_shelf(),
        530 => decide_agent(winrust_common::agent_activity::Decision::AllowOnce),
        531 => decide_agent(winrust_common::agent_activity::Decision::AlwaysAllow),
        532 => decide_agent(winrust_common::agent_activity::Decision::Deny),
        533 => {
            // the full diff in its own window; the decision stays here
            if let Some(req) = read_agent_permission() {
                unsafe { crate::diff_view::open(format!("{} · {}", req.tool, req.summary), req.diff) };
            }
        }
        505 => {
            let bar = BAR.load(Relaxed) as HWND;
            if !bar.is_null() {
                let cx = zone_cx();
                crate::hist::show(bar, cx);
            }
        }
        506 => backup_export(),
        507 => backup_import(),
        508 => update_check(false),
        509 => update_check(true),
        520..=523 => {
            let path = TAB.with_borrow(|s| s.shelf.get((act - 520) as usize).cloned());
            if let Some(path) = path {
                open(&wide(&path));
            }
        }
        560..=563 => {
            TAB.with_borrow_mut(|s| {
                let i = (act - 560) as usize;
                if i < s.shelf.len() {
                    s.shelf.remove(i);
                }
            });
            save_shelf();
        }
        601 => crate::quick::set_wifi(true, || {}),
        602 => crate::quick::set_wifi(false, || {}),
        603 => {
            if let Some(on) = crate::quick::bluetooth() {
                crate::quick::set(false, !on);
            } else {
                crate::quick::refresh();
                set_status(t!("Bluetooth: состояние ещё читается", "Bluetooth: state still being read", ja: "Bluetooth：状態を読み取り中", pt: "Bluetooth: estado ainda sendo lido", zh: "蓝牙：正在读取状态", cs: "Bluetooth: stav se ještě čte", es: "Bluetooth: aún leyendo el estado", de: "Bluetooth: Status wird noch gelesen", fr: "Bluetooth : état en cours de lecture", tr: "Bluetooth: durum hâlâ okunuyor", tw: "藍牙：正在讀取狀態", ko: "Bluetooth: 상태를 읽는 중").to_string());
            }
        }
        604 => set_dark_mode(!dark_mode()),
        605 => {
            toggle_mute();
            ST.with_borrow_mut(|s| s.vol = None);
        }
        606 => {
            if let Some(on) = crate::quick::night_light() {
                crate::quick::set_night_light(!on);
            } else {
                set_status(t!("Ночной свет недоступен", "Night light unavailable", ja: "夜間モード利用不可", pt: "Luz noturna indisponível", zh: "夜间模式不可用", cs: "Noční světlo nedostupné", es: "Luz nocturna no disponible", de: "Nachtlicht nicht verfügbar", fr: "Éclairage nocturne indisponible", tr: "Gece ışığı kullanılamıyor", tw: "夜間模式無法使用", ko: "야간 모드 사용 불가").to_string());
            }
        }
        607 => crate::quick::set_energy_saver(!crate::quick::energy_saver()),
        610 | 611 => {
            if let Some(b) = crate::fly::brightness_fast() {
                set_brightness_island(b + if act == 610 { -10 } else { 10 });
                ST.with_borrow_mut(|s| s.bright = None); // its own doing: no HUD echo
            } else {
                set_status(t!("Яркость: нет встроенной панели", "Brightness: no built-in panel", ja: "明るさ：内蔵パネルなし", pt: "Brilho: sem painel interno", zh: "亮度：无内置面板", cs: "Jas: žádný vestavěný panel", es: "Brillo: sin panel integrado", de: "Helligkeit: kein eingebautes Panel", fr: "Luminosité : aucun panneau intégré", tr: "Parlaklık: yerleşik panel yok", tw: "亮度：無內建面板", ko: "밝기: 내장 패널 없음").to_string());
            }
        }
        612 => set_personal_key("island-meeting", if cfg.meeting_mode { "0" } else { "1" }),
        613 => set_status(crate::dictation::toggle()),
        614 => {
            // sleep timer: starts the model with the Settings action
            // (pause / lock / both); pressing again adds 15 minutes.
            // watch() warns in the last minute and executes at zero.
            use winrust_common::sleep_timer::SleepAction;
            let mins: u64 = personal_value("sleep-timer-min").parse().unwrap_or(15);
            let action = SleepAction::parse(&personal_value("sleep-timer-action")).unwrap_or(SleepAction::PauseMusic);
            let left = ST.with_borrow_mut(|s| {
                if s.sleep.is_active() {
                    s.sleep.extend(now(), 15);
                } else {
                    s.sleep.start(now(), mins.clamp(1, 720) as u32, action);
                }
                s.timer_end = now() + s.sleep.remaining_ms(now());
                s.sleep.remaining_ms(now()) / 60_000
            });
            set_status(format!("{} {left} · {}", t!("Таймер сна (мин):", "Sleep timer (min):", ja: "スリープタイマー（分）:", pt: "Timer de sono (min):", zh: "睡眠定时（分钟）:", cs: "Časovač spánku (min):", es: "Temporizador de sueño (min):", de: "Schlaf-Timer (Min.):", fr: "Minuterie de sommeil (min) :", tr: "Uyku zamanlayıcı (dk):", tw: "睡眠定時（分鐘）:", ko: "수면 타이머(분):", id: "Timer tidur (menit):"), sleep_action_label(action)));
        }
        701 => TAB.with_borrow_mut(|s| s.sys_at = 0),
        _ => {}
    }
    ST.with_borrow_mut(|s| s.dirty = true);
}

fn play_adzan(path: &str) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    if !PathBuf::from(path).is_file() {
        set_status(format!("{}: {path}", t!("Файл adzan не найден", "Adzan file not found", ja: "adzan ファイルが見つかりません", pt: "Arquivo adzan não encontrado", zh: "未找到 adzan 文件", cs: "Soubor adzan nenalezen", es: "Archivo adzan no encontrado", de: "Adzan-Datei nicht gefunden", fr: "Fichier adzan introuvable", tr: "Adzan dosyası bulunamadı", tw: "找不到 adzan 檔案", ko: "adzan 파일을 찾을 수 없음")));
        return;
    }
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(wide(path).as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
    set_status("Adzan".to_string());
}

fn tasks_path(cfg: &tabs::TabConfig) -> PathBuf {
    if cfg.tasks_path.is_empty() {
        appdata_file("island-tasks.txt").unwrap_or_else(|| PathBuf::from("island-tasks.txt"))
    } else {
        PathBuf::from(&cfg.tasks_path)
    }
}

fn ical_path(cfg: &tabs::TabConfig) -> PathBuf {
    if cfg.ical_path.is_empty() {
        appdata_file("agenda.ics").unwrap_or_else(|| PathBuf::from("agenda.ics"))
    } else {
        PathBuf::from(&cfg.ical_path)
    }
}

// ---------- shelf, pomodoro persistence ----------

fn load_shelf() {
    TAB.with_borrow_mut(|s| {
        if s.shelf_loaded {
            return;
        }
        s.shelf_loaded = true;
        if let Some(path) = appdata_file("island-shelf.txt") {
            if let Ok(text) = std::fs::read_to_string(path) {
                s.shelf = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).take(64).collect();
            }
        }
    });
}

fn save_shelf() {
    let shelf = TAB.with_borrow(|s| s.shelf.clone());
    if let Some(path) = appdata_file("island-shelf.txt") {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, shelf.join("\n"));
    }
}

fn shelf_add(paths: Vec<String>) {
    load_shelf();
    TAB.with_borrow_mut(|s| {
        for p in paths {
            if !p.is_empty() && !s.shelf.contains(&p) && s.shelf.len() < 64 {
                s.shelf.push(p);
            }
        }
    });
    save_shelf();
    ST.with_borrow_mut(|s| s.dirty = true);
}

/// Files copied in Explorer (CF_HDROP on the clipboard) onto the shelf. The
/// clipboard history itself (hist.rs) has no public reader yet, so the frame
/// reads the clipboard directly and opens the Win+V panel for the history.
unsafe fn add_clipboard_files() {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    let mut paths = Vec::new();
    if OpenClipboard(null_mut()) != 0 {
        let h = GetClipboardData(15); // CF_HDROP
        if !h.is_null() {
            paths = crate::pins::dropped_files(h as HDROP);
        }
        CloseClipboard();
    }
    if paths.is_empty() {
        set_status(t!("В буфере нет файлов: скопируйте файл в проводнике", "No files on the clipboard: copy a file in Explorer first", ja: "クリップボードにファイルがありません：先にエクスプローラーでコピー", pt: "Sem arquivos na área de transferência: copie um arquivo no Explorer", zh: "剪贴板中没有文件：先在资源管理器中复制", cs: "Ve schránce nejsou soubory: nejdřív zkopírujte soubor v Průzkumníku", es: "Sin archivos en el portapapeles: copia uno en el Explorador", de: "Keine Dateien in der Zwischenablage: erst im Explorer kopieren", fr: "Aucun fichier dans le presse-papiers : copiez-en un dans l'Explorateur", tr: "Panoda dosya yok: önce Explorer'da bir dosya kopyalayın", tw: "剪貼簿中沒有檔案：先在檔案總管中複製", ko: "클립보드에 파일이 없습니다: 먼저 탐색기에서 파일을 복사하세요").to_string());
    } else {
        shelf_add(paths);
        set_status(t!("Добавлено на полку", "Added to the shelf", ja: "棚に追加しました", pt: "Adicionado à prateleira", zh: "已添加到暂存架", cs: "Přidáno na polici", es: "Añadido al estante", de: "Zum Regal hinzugefügt", fr: "Ajouté à l'étagère", tr: "Rafa eklendi", tw: "已加入暫存架", ko: "선반에 추가됨").to_string());
    }
}

fn load_pomo() {
    TAB.with_borrow_mut(|s| {
        if s.pomo_loaded {
            return;
        }
        s.pomo_loaded = true;
        if let Some(path) = appdata_file("island-pomodoro.txt") {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Some(p) = tabs::Pomodoro::from_text(&text) {
                    s.pomo = p.rebase();
                }
            }
        }
    });
}

fn save_pomo() {
    let pomo = TAB.with_borrow(|s| s.pomo);
    if let Some(path) = appdata_file("island-pomodoro.txt") {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, pomo.to_text());
    }
}

// ---------- send to phone: a tiny LAN server, only while switched on ----------

static SEND_STOP: AtomicBool = AtomicBool::new(true);

/// Compress the first shelf photo/PDF to the Settings target on a
/// worker; the footer banner is the honest result (met or not, where
/// the copy landed). The original is never overwritten.
fn compress_shelf() {
    load_shelf();
    let shelf = TAB.with_borrow(|s| s.shelf.clone());
    let Some(path) = shelf.iter().find(|p| {
        let l = p.to_ascii_lowercase();
        [".jpg", ".jpeg", ".png", ".webp", ".bmp", ".pdf"].iter().any(|x| l.ends_with(x))
    }).cloned() else {
        set_status(t!("На полке нет фото или PDF", "No photo or PDF on the shelf", ja: "棚に写真もPDFもありません", pt: "Sem foto ou PDF na prateleira", zh: "暂存架上没有照片或 PDF", cs: "Na polici není foto ani PDF", es: "Sin foto ni PDF en el estante", de: "Kein Foto oder PDF im Regal", fr: "Aucune photo ni PDF sur l'étagère", tr: "Rafta foto veya PDF yok", tw: "暫存架上沒有照片或 PDF", ko: "선반에 사진이나 PDF가 없음", id: "Tidak ada foto atau PDF di rak").to_string());
        return;
    };
    let kb: u64 = personal_value("compress-target-kb").parse().unwrap_or(500);
    let target = winrust_common::compress_target::CompressTarget::Custom(kb.saturating_mul(1000));
    set_status(format!("{} {kb} KB", t!("Сжатие до", "Compressing to", ja: "圧縮中", pt: "Comprimindo para", zh: "正在压缩到", cs: "Komprimuji na", es: "Comprimiendo a", de: "Komprimiere auf", fr: "Compression vers", tr: "Sıkıştırılıyor", tw: "正在壓縮到", ko: "압축 중", id: "Mengompres ke")));
    std::thread::spawn(move || {
        use winrust_common::compress_target as ct;
        let src = PathBuf::from(&path);
        let done = if path.to_ascii_lowercase().ends_with(".pdf") {
            std::fs::read(&src).map_err(|_| ct::CompressError::Io)
                .and_then(|bytes| ct::compress_pdf(&bytes, target))
                .map(|out| (ct::CompressBanner::from_pdf(&out), out.bytes, "pdf"))
        } else {
            ct::compress_photo_file(&src, target)
                .map(|out| (ct::CompressBanner::from_photo(&out), out.bytes, "jpg"))
        };
        let text = match done {
            Ok((banner, bytes, ext)) => {
                let out_path = ct::output_path(&src, target, ext);
                match std::fs::write(&out_path, &bytes) {
                    Ok(()) => format!("{} · {}{}", banner.summary(), out_path.display(),
                        banner.note.map(|n| format!(" · {n}")).unwrap_or_default()),
                    Err(e) => format!("{e}"),
                }
            }
            Err(_) => t!("Не удалось сжать этот файл", "Could not compress this file", ja: "このファイルを圧縮できませんでした", pt: "Não foi possível comprimir este arquivo", zh: "无法压缩此文件", cs: "Tento soubor nelze komprimovat", es: "No se pudo comprimir este archivo", de: "Diese Datei konnte nicht komprimiert werden", fr: "Impossible de compresser ce fichier", tr: "Bu dosya sıkıştırılamadı", tw: "無法壓縮此檔案", ko: "이 파일을 압축할 수 없음", id: "Berkas ini tidak bisa dikompres").to_string(),
        };
        TAB.with_borrow_mut(|s| s.status = text);
        ST.with_borrow_mut(|s| s.dirty = true);
    });
}

fn toggle_send() {
    let on = TAB.with_borrow(|s| !s.send_url.is_empty());
    if on {
        SEND_STOP.store(true, Relaxed);
        receive_end(winrust_common::tepi_glass::ReceiveState::Cancelled);
        TAB.with_borrow_mut(|s| {
            s.send_url.clear();
            s.send_qr = None;
        });
        set_status(t!("Отправка остановлена", "Send stopped", ja: "送信を停止しました", pt: "Envio parado", zh: "发送已停止", cs: "Odesílání zastaveno", es: "Envío detenido", de: "Senden gestoppt", fr: "Envoi arrêté", tr: "Gönderim durduruldu", tw: "傳送已停止", ko: "전송 중지됨").to_string());
        return;
    }
    load_shelf();
    let files = TAB.with_borrow(|s| s.shelf.clone());
    let receive_on = personal_value("qr-receive") == "1";
    if files.is_empty() && !receive_on {
        set_status(t!("Полка пуста: сначала добавьте файл", "Shelf is empty: add a file first", ja: "棚は空です：先にファイルを追加", pt: "Prateleira vazia: adicione um arquivo primeiro", zh: "暂存架为空：先添加文件", cs: "Police je prázdná: nejdřív přidejte soubor", es: "Estante vacío: añade un archivo primero", de: "Regal leer: erst eine Datei hinzufügen", fr: "Étagère vide : ajoutez d'abord un fichier", tr: "Raf boş: önce dosya ekleyin", tw: "暫存架為空：先加入檔案", ko: "선반이 비어 있습니다: 먼저 파일을 추가하세요").to_string());
        return;
    }
    let cfg = tab_cfg();
    // the LAN address of the default route (a UDP connect sends nothing)
    let ip = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| sock.connect("8.8.8.8:80").and_then(|_| sock.local_addr()))
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    if ip.is_empty() || ip.starts_with("127.") {
        set_status(t!("Не найден адрес в локальной сети (Wi-Fi выключен?)", "No LAN address found (Wi-Fi off?)", ja: "LAN アドレスが見つかりません（Wi-Fi オフ？）", pt: "Endereço LAN não encontrado (Wi-Fi desligado?)", zh: "未找到局域网地址（Wi-Fi 已关闭？）", cs: "Adresa LAN nenalezena (Wi-Fi vypnutá?)", es: "Dirección LAN no encontrada (¿Wi-Fi apagado?)", de: "Keine LAN-Adresse gefunden (Wi-Fi aus?)", fr: "Adresse LAN introuvable (Wi-Fi éteint ?)", tr: "LAN adresi bulunamadı (Wi-Fi kapalı mı?)", tw: "找不到區域網路位址（Wi-Fi 已關閉？）", ko: "LAN 주소를 찾을 수 없음(Wi-Fi 꺼짐?)").to_string());
        return;
    }
    // a per-session token: time, pid and a counter through SHA-256, 10 hex chars
    static SEND_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seed = format!("{}-{}-{}", unix_ms(), std::process::id(), SEND_SEQ.fetch_add(1, Relaxed));
    let token = tabs::sha256_hex(seed.as_bytes())[..10].to_string();
    let listener = match std::net::TcpListener::bind(("0.0.0.0", cfg.send_port)) {
        Ok(l) => l,
        Err(e) => {
            set_status(format!("{} {}: {e}", t!("Порт занят", "Port busy", ja: "ポート使用中", pt: "Porta ocupada", zh: "端口被占用", cs: "Port obsazený", es: "Puerto ocupado", de: "Port belegt", fr: "Port occupé", tr: "Bağlantı noktası meşgul", tw: "連接埠被占用", ko: "포트가 사용 중"), cfg.send_port));
            return;
        }
    };
    let _ = listener.set_nonblocking(true);
    SEND_STOP.store(false, Relaxed);
    receive_idle_if_ended();
    let url = format!("http://{ip}:{}/{token}", cfg.send_port);
    TAB.with_borrow_mut(|s| {
        s.send_qr = tabs::qr_encode(&url);
        s.send_url = url.clone();
    });
    set_status(format!("{}: {url}", t!("Откройте на телефоне", "Open on the phone", ja: "スマホで開く", pt: "Abrir no telefone", zh: "在手机上打开", cs: "Otevřít v telefonu", es: "Abrir en el teléfono", de: "Auf dem Handy öffnen", fr: "Ouvrir sur le téléphone", tr: "Telefonda aç", tw: "在手機上開啟", ko: "휴대폰에서 열기")));
    std::thread::spawn(move || send_server(listener, token, files));
}

/// Serves the shelf list and the files themselves until SEND_STOP. One
/// request at a time is plenty for a phone on the same Wi-Fi; a wrong token
/// gets a bare 404 and nothing else. The listener exists only while the
/// session is on: off means no port is open at all.
/// The QR receive card's shared state: written by the LAN server thread,
/// read by the pill, the strip and the Tools tab. One mutex, one state
/// machine (`winrust_common::tepi_glass::ReceiveState`), so no surface
/// can disagree about progress, the thumbnail, or the verb on offer.
#[derive(Clone)]
struct ReceiveInfo {
    state: winrust_common::tepi_glass::ReceiveState,
    name: String,
    path: String,
    at: u64, // tick of the last change (the card's show window runs from it)
    thumb: Option<std::sync::Arc<crate::quick::Cover>>,
}

static RECEIVE: std::sync::Mutex<ReceiveInfo> = std::sync::Mutex::new(ReceiveInfo {
    state: winrust_common::tepi_glass::ReceiveState::Idle,
    name: String::new(),
    path: String::new(),
    at: 0,
    thumb: None,
});

fn receive_snapshot() -> ReceiveInfo {
    RECEIVE.lock().map(|v| v.clone()).unwrap_or(ReceiveInfo {
        state: winrust_common::tepi_glass::ReceiveState::Idle,
        name: String::new(),
        path: String::new(),
        at: 0,
        thumb: None,
    })
}

/// The saved image's thumbnail, only in the Done state: a partial or
/// refused upload never previews bytes that are not on disk.
fn receive_thumb() -> Option<std::sync::Arc<crate::quick::Cover>> {
    let info = receive_snapshot();
    if info.state.has_thumb() { info.thumb } else { None }
}

fn receive_title(state: winrust_common::tepi_glass::ReceiveState) -> String {
    use winrust_common::tepi_glass::ReceiveState;
    match state {
        ReceiveState::Receiving { .. } => t!("Приём с телефона", "Receiving from phone", ja: "スマホから受信中", pt: "Recebendo do telefone", zh: "正在从手机接收", cs: "Příjem z telefonu", es: "Recibiendo del teléfono", de: "Empfang vom Handy", fr: "Réception du téléphone", tr: "Telefondan alınıyor", tw: "正在從手機接收", ko: "휴대폰에서 받는 중", id: "Menerima dari HP").to_string(),
        ReceiveState::Done => t!("Получено с телефона", "Received from phone", ja: "スマホから受信しました", pt: "Recebido do telefone", zh: "已从手机接收", cs: "Přijato z telefonu", es: "Recibido del teléfono", de: "Vom Handy empfangen", fr: "Reçu du téléphone", tr: "Telefondan alındı", tw: "已從手機接收", ko: "휴대폰에서 받음", id: "Diterima dari HP").to_string(),
        ReceiveState::Cancelled => t!("Приём отменён", "Receive cancelled", ja: "受信をキャンセルしました", pt: "Recebimento cancelado", zh: "接收已取消", cs: "Příjem zrušen", es: "Recepción cancelada", de: "Empfang abgebrochen", fr: "Réception annulée", tr: "Alım iptal edildi", tw: "接收已取消", ko: "받기 취소됨", id: "Penerimaan dibatalkan").to_string(),
        ReceiveState::Failed => t!("Не удалось принять файл", "Could not receive the file", ja: "ファイルを受信できませんでした", pt: "Não foi possível receber o arquivo", zh: "无法接收文件", cs: "Soubor se nepodařilo přijmout", es: "No se pudo recibir el archivo", de: "Datei konnte nicht empfangen werden", fr: "Impossible de recevoir le fichier", tr: "Dosya alınamadı", tw: "無法接收檔案", ko: "파일을 받지 못함", id: "Berkas tidak bisa diterima").to_string(),
        ReceiveState::Idle => String::new(),
    }
}

/// Move the state machine; illegal moves (progress running backwards, a
/// cancel after Done) are dropped, never forced.
fn receive_to(to: winrust_common::tepi_glass::ReceiveState) -> bool {
    if let Ok(mut info) = RECEIVE.lock() {
        if let Some(next) = info.state.next(to) {
            info.state = next;
            info.at = now();
            return true;
        }
    }
    false
}

fn receive_progress(pct: u64) {
    receive_to(winrust_common::tepi_glass::ReceiveState::Receiving { pct: pct.min(100) as u8 });
}

fn receive_done(name: &str, path: &PathBuf, bytes: &[u8]) {
    // decode on the server thread, bounded like the media cover: the
    // island paint only ever blits the finished tile
    let lower = name.to_ascii_lowercase();
    let thumb = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|x| lower.ends_with(x))
        .then(|| decode_receive_thumb(bytes))
        .flatten()
        .map(std::sync::Arc::new);
    if let Ok(mut info) = RECEIVE.lock() {
        if info.state.next(winrust_common::tepi_glass::ReceiveState::Done).is_some()
            || matches!(info.state, winrust_common::tepi_glass::ReceiveState::Idle)
        {
            info.state = winrust_common::tepi_glass::ReceiveState::Done;
            info.name = format!("{} ({} KB)", name, bytes.len() / 1024);
            info.path = path.to_string_lossy().into_owned();
            info.thumb = thumb;
            info.at = now();
        }
    }
}

/// Cancelled/Failed only land from Receiving; stopping an idle session
/// leaves a Done card (and its thumbnail) alone.
fn receive_end(state: winrust_common::tepi_glass::ReceiveState) {
    receive_to(state);
}

fn receive_idle_if_ended() {
    receive_to(winrust_common::tepi_glass::ReceiveState::Idle);
}

/// Cancel the running receive: the session stops, the partial upload is
/// refused by the server loop, nothing half-written is saved.
fn cancel_receive() {
    if receive_snapshot().state.verb() != Some("cancel") {
        return;
    }
    SEND_STOP.store(true, Relaxed);
    TAB.with_borrow_mut(|s| {
        s.send_url.clear();
        s.send_qr = None;
    });
    receive_end(winrust_common::tepi_glass::ReceiveState::Cancelled);
    set_status(receive_title(winrust_common::tepi_glass::ReceiveState::Cancelled));
}

/// Resend: with the session still up the phone form is the resend (say
/// so, keep the QR); after a cancel the session itself restarts.
fn resend_receive() {
    if TAB.with_borrow(|s| !s.send_url.is_empty()) {
        receive_idle_if_ended();
        set_status(t!("Откройте форму на телефоне и отправьте ещё раз", "Open the form on the phone and send again", ja: "スマホのフォームを開いて再送してください", pt: "Abra o formulário no telefone e envie de novo", zh: "在手机上打开表单重新发送", cs: "Otevřete formulář v telefonu a pošlete znovu", es: "Abre el formulario en el teléfono y envía de nuevo", de: "Formular am Handy öffnen und erneut senden", fr: "Ouvrez le formulaire sur le téléphone et renvoyez", tr: "Telefonda formu açıp tekrar gönderin", tw: "在手機上開啟表單重新傳送", ko: "휴대폰에서 양식을 열어 다시 보내세요", id: "Buka formulir di HP dan kirim lagi").to_string());
    } else {
        toggle_send();
    }
}

fn open_received() {
    let info = receive_snapshot();
    if !info.path.is_empty() {
        unsafe { open(&wide(&info.path)) };
    }
}

/// Bounded thumbnail decode, the quick cover pattern: WIC reads the
/// bytes, dimensions are checked before any pixel buffer exists, the
/// shared tested downscale makes the tile, alpha is premultiplied for
/// `quick::draw_cover`. Oversized or unreadable images get no thumb,
/// never a fake one.
fn decode_receive_thumb(bytes: &[u8]) -> Option<crate::quick::Cover> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows::core::Interface;
    use winrust_common::media_extras as mx;
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let pixels = (w as usize).checked_mul(h as usize)?;
        if w == 0 || h == 0 || w > 2048 || h > 2048 || pixels > mx::COVER_MAX_PIXELS {
            return None;
        }
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let src: IWICBitmapSource = conv.cast().ok()?;
        let mut bgra = vec![0u8; pixels * 4];
        src.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        let (mut tile, tw, th) = mx::cover_downscale(&bgra, w, h)?;
        for px in tile.chunks_exact_mut(4) {
            let a = u32::from(px[3]);
            if a < 255 {
                for c in &mut px[..3] {
                    *c = (u32::from(*c) * a / 255) as u8;
                }
            }
        }
        Some(crate::quick::Cover { w: tw, h: th, bgra: tile })
    }
}

fn receive_dir() -> PathBuf {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads").join("WinRustReceive"))
        .unwrap_or_else(|| PathBuf::from("WinRustReceive"))
}

/// Per-file send progress, written by the LAN server thread while a
/// phone downloads, read by the Tools tab: name, percent, and whether
/// it is still going. `at` is the last change, so a finished row
/// lingers a few seconds and then goes away by itself.
#[derive(Clone)]
struct SendInfo {
    name: String,
    pct: u8,
    state: u8, // 0 idle, 1 sending, 2 done, 3 failed
    at: u64,
}

static SEND_PROGRESS: std::sync::Mutex<SendInfo> = std::sync::Mutex::new(SendInfo { name: String::new(), pct: 0, state: 0, at: 0 });

fn send_progress(name: &str, pct: u8, state: u8) {
    if let Ok(mut info) = SEND_PROGRESS.lock() {
        info.name = name.to_string();
        info.pct = pct.min(100);
        info.state = state;
        info.at = now();
    }
}

fn send_snapshot() -> SendInfo {
    SEND_PROGRESS.lock().map(|v| v.clone()).unwrap_or(SendInfo { name: String::new(), pct: 0, state: 0, at: 0 })
}

/// Streams one file to the phone in 64 KiB chunks, reporting percent
/// as it goes and stopping mid-file when the session is switched off.
/// The whole file is never read into memory first. Returns whether
/// any response byte went out: only a not-started failure may still
/// be answered with a plain 404.
fn stream_file(stream: &mut std::net::TcpStream, path: &std::path::Path, name: &str, disposition: bool) -> bool {
    use std::io::{Read, Write};
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    let head = if disposition {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {total}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nConnection: close\r\n\r\n",
            tabs::mime_of(name)
        )
    } else {
        format!("HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n", tabs::mime_of(name))
    };
    if stream.write_all(head.as_bytes()).is_err() {
        send_progress(name, 0, 3);
        return true; // a partial head may be out; no 404 after it
    }
    send_progress(name, 0, 1);
    let mut sent: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        if SEND_STOP.load(Relaxed) {
            send_progress(name, (sent * 100 / total.max(1)) as u8, 3);
            return true;
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if stream.write_all(&buf[..n]).is_err() {
                    send_progress(name, (sent * 100 / total.max(1)) as u8, 3);
                    return true;
                }
                sent += n as u64;
                send_progress(name, (sent * 100 / total.max(1)).min(100) as u8, 1);
            }
            Err(_) => {
                send_progress(name, (sent * 100 / total.max(1)) as u8, 3);
                return true;
            }
        }
    }
    send_progress(name, 100, 2);
    true
}

fn send_server(listener: std::net::TcpListener, token: String, files: Vec<String>) {
    use std::io::{Read, Write};
    while !SEND_STOP.load(Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                let mut raw: Vec<u8> = Vec::new();
                let mut buf = [0u8; 16384];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            raw.extend_from_slice(&buf[..n]);
                            let head = String::from_utf8_lossy(&raw).into_owned();
                            if let Some(at) = head.find("\r\n\r\n") {
                                let want: usize = head[..at].lines()
                                    .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
                                    .and_then(|l| l.split(':').nth(1)).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                                // progress state for the card; cancel = stop session
                                if head.lines().next().is_some_and(|l| l.contains("/upload")) {
                                    receive_progress((raw.len().saturating_sub(at + 4) * 100 / want.max(1)).min(100) as u64);
                                }
                                if raw.len() >= at + 4 + want || want > 64 * 1024 * 1024 {
                                    break;
                                }
                            } else if raw.len() > 65536 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                    if SEND_STOP.load(Relaxed) {
                        break; // cancel: session stopped mid-upload, nothing saved
                    }
                }
                let first = String::from_utf8_lossy(&raw).lines().next().unwrap_or("").to_string();
                match tabs::parse_send_request(&first, &token) {
                    tabs::SendRequest::List => {
                        let mut body = String::from("<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><title>Island</title><ul>");
                        for (i, f) in files.iter().enumerate() {
                            let name = f.rsplit(['\\', '/']).next().unwrap_or(f);
                            body.push_str(&format!("<li><a href='/{token}/{i}'>{}</a>", tabs::html_escape(name)));
                        }
                        body.push_str("</ul>");
                        // receive from phone: upload form (resend = pick again)
                        body.push_str(&format!("<form method=post enctype='multipart/form-data' action='/{token}/upload'><input type=file name=f accept='image/*,*/*'><button>Send</button></form>"));
                        if let Ok(rd) = std::fs::read_dir(receive_dir()) {
                            for e in rd.flatten().take(24) {
                                let name = e.file_name().to_string_lossy().into_owned();
                                let lower = name.to_ascii_lowercase();
                                if [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|x| lower.ends_with(x)) {
                                    body.push_str(&format!("<div><img src='/{token}/recv/{}' style='max-width:160px'><br>{}</div>", tabs::html_escape(&name), tabs::html_escape(&name)));
                                }
                            }
                        }
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                    }
                    tabs::SendRequest::File(i) => match files.get(i) {
                        Some(path) => {
                            let name = tabs::safe_filename(path);
                            if !stream_file(&mut stream, std::path::Path::new(path), &name, true) {
                                // missing/unreadable before any byte: the phone gets a plain 404
                                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                            }
                        }
                        None => {
                            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    },
                    tabs::SendRequest::Upload => {
                        let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(raw.len());
                        let headers = String::from_utf8_lossy(&raw[..head_end]).into_owned();
                        let saved = tabs::parse_multipart_file(&headers, &raw[head_end..]).and_then(|(name, bytes)| {
                            if bytes.len() > 64 * 1024 * 1024 || SEND_STOP.load(Relaxed) {
                                return None;
                            }
                            let dir = receive_dir();
                            std::fs::create_dir_all(&dir).ok()?;
                            let path = dir.join(&name);
                            std::fs::write(&path, &bytes).ok()?;
                            receive_done(&name, &path, &bytes);
                            Some(name)
                        });
                        if saved.is_none() {
                            // refused: a cancel the user asked for, or a
                            // real failure (oversized, unwritable) — the
                            // card says which, with resend on offer
                            receive_end(if SEND_STOP.load(Relaxed) {
                                winrust_common::tepi_glass::ReceiveState::Cancelled
                            } else {
                                winrust_common::tepi_glass::ReceiveState::Failed
                            });
                        }
                        let body = match &saved {
                            Some(name) => format!("<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><p>OK: {}</p><a href='/{token}'>Send another</a>", tabs::html_escape(name)),
                            None => "<!doctype html><p>Upload refused or cancelled.</p>".to_string(),
                        };
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body.as_bytes());
                    }
                    tabs::SendRequest::Received(name) => {
                        if !stream_file(&mut stream, &receive_dir().join(&name), &name, false) {
                            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    }
                    tabs::SendRequest::Refuse => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            Err(_) => break,
        }
    }
}

// ---------- settings backup and in-app update ----------

fn backup_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents").join("island-backup.txt"))
}

fn backup_export() {
    load_shelf();
    let cfg = tab_cfg();
    let mut sections: Vec<(String, String)> = Vec::new();
    if let Some(p) = i18n::style::data_file("personal.txt") {
        sections.push(("personal.txt".to_string(), std::fs::read_to_string(p).unwrap_or_default()));
    }
    sections.push(("island-tasks.txt".to_string(), std::fs::read_to_string(tasks_path(&cfg)).unwrap_or_default()));
    sections.push(("island-shelf.txt".to_string(), TAB.with_borrow(|s| s.shelf.join("\n"))));
    sections.push(("island-pomodoro.txt".to_string(), TAB.with_borrow(|s| s.pomo.to_text())));
    match backup_path() {
        Some(path) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match std::fs::write(&path, tabs::backup_build(&sections)) {
                Ok(()) => set_status(format!("{}: {}", t!("Сохранено", "Saved", ja: "保存しました", pt: "Salvo", zh: "已保存", cs: "Uloženo", es: "Guardado", de: "Gespeichert", fr: "Enregistré", tr: "Kaydedildi", tw: "已儲存", ko: "저장됨"), path.display())),
                Err(e) => set_status(format!("{}: {e}", t!("Не удалось сохранить", "Could not save", ja: "保存できませんでした", pt: "Não foi possível salvar", zh: "无法保存", cs: "Nepodařilo se uložit", es: "No se pudo guardar", de: "Speichern fehlgeschlagen", fr: "Impossible d'enregistrer", tr: "Kaydedilemedi", tw: "無法儲存", ko: "저장할 수 없음"))),
            }
        }
        None => set_status(t!("Папка документов не найдена", "Documents folder not found", ja: "ドキュメントフォルダが見つかりません", pt: "Pasta Documentos não encontrada", zh: "未找到文档文件夹", cs: "Složka Dokumenty nenalezena", es: "Carpeta Documentos no encontrada", de: "Dokumente-Ordner nicht gefunden", fr: "Dossier Documents introuvable", tr: "Belgeler klasörü bulunamadı", tw: "找不到文件資料夾", ko: "문서 폴더를 찾을 수 없음").to_string()),
    }
}

fn backup_import() {
    let Some(path) = backup_path() else {
        set_status(t!("Папка документов не найдена", "Documents folder not found", ja: "ドキュメントフォルダが見つかりません", pt: "Pasta Documentos não encontrada", zh: "未找到文档文件夹", cs: "Složka Dokumenty nenalezena", es: "Carpeta Documentos no encontrada", de: "Dokumente-Ordner nicht gefunden", fr: "Dossier Documents introuvable", tr: "Belgeler klasörü bulunamadı", tw: "找不到文件資料夾", ko: "문서 폴더를 찾을 수 없음").to_string());
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => {
            set_status(format!("{}: {}", t!("Файл не найден", "File not found", ja: "ファイルが見つかりません", pt: "Arquivo não encontrado", zh: "文件未找到", cs: "Soubor nenalezen", es: "Archivo no encontrado", de: "Datei nicht gefunden", fr: "Fichier introuvable", tr: "Dosya bulunamadı", tw: "找不到檔案", ko: "파일을 찾을 수 없음"), path.display()));
            return;
        }
    };
    let Some(sections) = tabs::backup_parse(&text) else {
        set_status(t!("Это не резервная копия острова", "Not an island backup file", ja: "島のバックアップファイルではありません", pt: "Não é um backup da ilha", zh: "不是岛屿备份文件", cs: "Není to záloha ostrova", es: "No es una copia de la isla", de: "Keine Insel-Sicherungsdatei", fr: "Ce n'est pas une sauvegarde de l'île", tr: "Ada yedek dosyası değil", tw: "不是島嶼備份檔案", ko: "아일랜드 백업 파일이 아님").to_string());
        return;
    };
    // only the known sections are restored, each to its own place
    let cfg = tab_cfg();
    let mut restored = 0;
    for (name, body) in &sections {
        let target = match name.as_str() {
            "personal.txt" => i18n::style::data_file("personal.txt"),
            "island-tasks.txt" => Some(tasks_path(&cfg)),
            "island-shelf.txt" | "island-pomodoro.txt" => appdata_file(name),
            _ => None,
        };
        if let Some(target) = target {
            if let Some(dir) = target.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(&target, body).is_ok() {
                restored += 1;
            }
        }
    }
    TAB.with_borrow_mut(|s| {
        s.cfg_stamp = (0, 0);
        s.shelf_loaded = false;
        s.pomo_loaded = false;
        s.today_at = 0;
    });
    set_status(format!("{}: {restored}", t!("Восстановлено разделов", "Sections restored", ja: "復元したセクション", pt: "Seções restauradas", zh: "已恢复的分区", cs: "Obnovené sekce", es: "Secciones restauradas", de: "Wiederhergestellte Abschnitte", fr: "Sections restaurées", tr: "Geri yüklenen bölümler", tw: "已還原的區段", ko: "복원된 섹션")));
}

static UPDATE_STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static UPDATE_MANIFEST: std::sync::Mutex<Option<tabs::UpdateManifest>> = std::sync::Mutex::new(None);

/// The one "updates are not set up" line: the Tools row and the check
/// itself say it the same way, from here only.
fn update_not_set_text() -> &'static str {
    t!("обновления ещё не настроены", "updates are not set up yet", ja: "更新はまだ設定されていません", pt: "atualizações ainda não configuradas", zh: "更新尚未设置", cs: "aktualizace zatím nejsou nastaveny", es: "las actualizaciones aún no están configuradas", de: "Updates noch nicht eingerichtet", fr: "les mises à jour ne sont pas encore configurées", tr: "güncellemeler henüz ayarlanmadı", tw: "更新尚未設定", ko: "업데이트가 아직 설정되지 않음")
}

fn update_status() -> String {
    UPDATE_STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_update_status(text: String) {
    if let Ok(mut s) = UPDATE_STATUS.lock() {
        *s = text;
    }
    ST.with_borrow_mut(|s| s.dirty = true);
}

/// Fetches the manifest from the configured endpoint; with `apply`, also
/// downloads the installer to the temp folder, verifies its SHA-256 when
/// the manifest carries one, and hands it to the installer's silent mode.
/// Personalisation and pet data live outside the program folder, so an
/// update in place keeps them; nothing is uninstalled first. No endpoint
/// configured = said plainly, no request is made.
fn update_check(apply: bool) {
    let cfg = tab_cfg();
    if cfg.update_url.is_empty() {
        set_update_status(update_not_set_text().to_string());
        return;
    }
    set_update_status(t!("проверка…", "checking…", ja: "確認中…", pt: "verificando…", zh: "正在检查…", cs: "kontrola…", es: "comprobando…", de: "Prüfung läuft …", fr: "vérification…", tr: "kontrol ediliyor…", tw: "正在檢查…", ko: "확인 중…").to_string());
    std::thread::spawn(move || {
        let Some(manifest_text) = http_get_text(&cfg.update_url, 64 * 1024) else {
            set_update_status(t!("не удалось проверить обновления", "could not check for updates", ja: "更新を確認できませんでした", pt: "não foi possível verificar atualizações", zh: "无法检查更新", cs: "aktualizace se nepodařilo zkontrolovat", es: "no se pudieron comprobar las actualizaciones", de: "Updates konnten nicht geprüft werden", fr: "impossible de vérifier les mises à jour", tr: "güncellemeler denetlenemedi", tw: "無法檢查更新", ko: "업데이트를 확인할 수 없음").to_string());
            return;
        };
        let Some(manifest) = tabs::parse_update_manifest(&manifest_text) else {
            set_update_status(t!("сведения об обновлении не прочитались", "update info could not be read", ja: "更新情報を読めませんでした", pt: "informações de atualização ilegíveis", zh: "无法读取更新信息", cs: "informace o aktualizaci nelze přečíst", es: "no se pudo leer la información de actualización", de: "Update-Info konnte nicht gelesen werden", fr: "informations de mise à jour illisibles", tr: "güncelleme bilgisi okunamadı", tw: "無法讀取更新資訊", ko: "업데이트 정보를 읽을 수 없음").to_string());
            return;
        };
        let current = winrust_common::install::installed_version().unwrap_or_else(|| "0".to_string());
        if !tabs::version_newer(&manifest.version, &current) {
            set_update_status(format!("{} ({current})", t!("уже последняя версия", "already up to date", ja: "すでに最新です", pt: "já está atualizado", zh: "已是最新版本", cs: "již aktuální", es: "ya está actualizado", de: "bereits aktuell", fr: "déjà à jour", tr: "zaten güncel", tw: "已是最新版本", ko: "이미 최신 버전")));
            return;
        }
        if let Ok(mut slot) = UPDATE_MANIFEST.lock() {
            *slot = Some(manifest.clone());
        }
        if !apply {
            set_update_status(format!("{}: {}", t!("доступна версия", "version available", ja: "利用可能なバージョン", pt: "versão disponível", zh: "可用版本", cs: "dostupná verze", es: "versión disponible", de: "verfügbare Version", fr: "version disponible", tr: "kullanılabilir sürüm", tw: "可用版本", ko: "사용 가능한 버전"), manifest.version));
            return;
        }
        set_update_status(format!("{} {}…", t!("скачивание", "downloading", ja: "ダウンロード中", pt: "baixando", zh: "下载中", cs: "stahuje se", es: "descargando", de: "wird heruntergeladen", fr: "téléchargement", tr: "indiriliyor", tw: "下載中", ko: "다운로드 중"), manifest.version));
        let Some(bytes) = http_get_bytes(&manifest.url, 512 * 1024 * 1024) else {
            set_update_status(t!("скачивание не удалось", "download failed", ja: "ダウンロード失敗", pt: "falha no download", zh: "下载失败", cs: "stažení se nezdařilo", es: "descarga fallida", de: "Download fehlgeschlagen", fr: "échec du téléchargement", tr: "indirme başarısız", tw: "下載失敗", ko: "다운로드 실패").to_string());
            return;
        };
        if !manifest.sha256.is_empty() && tabs::sha256_hex(&bytes) != manifest.sha256 {
            set_update_status(t!("загрузка неполная, установка отменена", "download was incomplete, install cancelled", ja: "ダウンロード不完全、インストール中止", pt: "download incompleto, instalação cancelada", zh: "下载不完整，安装已取消", cs: "stažení bylo neúplné, instalace zrušena", es: "descarga incompleta, instalación cancelada", de: "Download unvollständig, Installation abgebrochen", fr: "téléchargement incomplet, installation annulée", tr: "indirme eksik, kurulum iptal edildi", tw: "下載不完整，安裝已取消", ko: "다운로드가 불완전하여 설치가 취소됨").to_string());
            return;
        }
        let verified = if manifest.sha256.is_empty() {
            t!("загрузка не проверена", "download not verified", ja: "ダウンロード未検証", pt: "download não verificado", zh: "下载未验证", cs: "stažení neověřeno", es: "descarga no verificada", de: "Download nicht geprüft", fr: "téléchargement non vérifié", tr: "indirme doğrulanmadı", tw: "下載未驗證", ko: "다운로드가 확인되지 않음")
        } else {
            t!("загрузка проверена", "download verified", ja: "ダウンロード検証済み", pt: "download verificado", zh: "下载已验证", cs: "stažení ověřeno", es: "descarga verificada", de: "Download geprüft", fr: "téléchargement vérifié", tr: "indirme doğrulandı", tw: "下載已驗證", ko: "다운로드 확인됨")
        };
        let exe = std::env::temp_dir().join(format!("island-update-{}.exe", manifest.version));
        if std::fs::write(&exe, &bytes).is_err() {
            set_update_status(t!("не удалось записать установщик", "could not write the installer", ja: "インストーラーを書き込めませんでした", pt: "não foi possível gravar o instalador", zh: "无法写入安装程序", cs: "instalátor se nepodařilo zapsat", es: "no se pudo escribir el instalador", de: "Installer konnte nicht geschrieben werden", fr: "impossible d'écrire l'installateur", tr: "yükleyici yazılamadı", tw: "無法寫入安裝程式", ko: "설치 프로그램을 쓸 수 없음").to_string());
            return;
        }
        let args: Vec<String> = if cfg.update_args.is_empty() {
            vec!["/S".to_string()]
        } else {
            cfg.update_args.split_whitespace().map(|s| s.to_string()).collect()
        };
        match std::process::Command::new(&exe).args(&args).spawn() {
            Ok(_) => set_update_status(format!("{} ({verified})", t!("установщик запущен", "installer started", ja: "インストーラー起動", pt: "instalador iniciado", zh: "安装程序已启动", cs: "instalátor spuštěn", es: "instalador iniciado", de: "Installer gestartet", fr: "installateur démarré", tr: "yükleyici başlatıldı", tw: "安裝程式已啟動", ko: "설치 프로그램 시작됨"))),
            Err(e) => set_update_status(format!("{}: {e}", t!("установщик не запустился", "installer did not start", ja: "インストーラーが起動しませんでした", pt: "instalador não iniciou", zh: "安装程序未启动", cs: "instalátor se nespustil", es: "el instalador no se inició", de: "Installer startete nicht", fr: "l'installateur n'a pas démarré", tr: "yükleyici başlamadı", tw: "安裝程式未啟動", ko: "설치 프로그램이 시작되지 않음"))),
        }
    });
}

/// A plain HTTP(S) GET through WinHTTP, the same stack the weather uses.
/// Bounded: a bigger answer than `cap` is refused, not held in memory.
fn http_get_bytes(url: &str, cap: usize) -> Option<Vec<u8>> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else {
        (false, url.strip_prefix("http://")?)
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (hostport, if secure { INTERNET_DEFAULT_HTTPS_PORT } else { INTERNET_DEFAULT_HTTP_PORT }),
    };
    unsafe {
        let session = WinHttpOpen(wide("WinRust island").as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        if session.is_null() {
            return None;
        }
        WinHttpSetTimeouts(session, 5000, 5000, 10000, 30000);
        let conn = WinHttpConnect(session, wide(host).as_ptr(), port, 0);
        let req = if conn.is_null() {
            null_mut()
        } else {
            WinHttpOpenRequest(conn, wide("GET").as_ptr(), wide(path).as_ptr(), null(), null(), null(), if secure { WINHTTP_FLAG_SECURE } else { 0 })
        };
        let mut body = None;
        if !req.is_null() && WinHttpSendRequest(req, null(), 0, null_mut(), 0, 0, 0) != 0 && WinHttpReceiveResponse(req, null_mut()) != 0 {
            let mut buf: Vec<u8> = Vec::new();
            let mut ok = true;
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail) == 0 {
                    ok = false;
                    break;
                }
                if avail == 0 {
                    break;
                }
                if buf.len() + avail as usize > cap {
                    ok = false;
                    break;
                }
                let start = buf.len();
                buf.resize(start + avail as usize, 0);
                let mut read = 0u32;
                if WinHttpReadData(req, buf[start..].as_mut_ptr() as *mut _, avail, &mut read) == 0 {
                    ok = false;
                    break;
                }
                buf.truncate(start + read as usize);
                if read == 0 {
                    break;
                }
            }
            if ok && !buf.is_empty() {
                body = Some(buf);
            }
        }
        for h in [req, conn, session] {
            if !h.is_null() {
                WinHttpCloseHandle(h);
            }
        }
        body
    }
}

fn http_get_text(url: &str, cap: usize) -> Option<String> {
    String::from_utf8(http_get_bytes(url, cap)?).ok()
}

// ---------- per-tick tab work (only while the frame is on) ----------

/// The microphone is in use: some app's ConsentStore entry has a start time
/// and a stop time of 0. Read at most every two seconds, only while the tab
/// frame is on.
fn mic_in_use() -> bool {
    let base = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let mut keys: Vec<String> = winrust_common::reg::subkeys(base).into_iter().map(|k| format!(r"{base}\{k}")).collect();
    let non_packaged = format!(r"{base}\NonPackaged");
    keys.extend(winrust_common::reg::subkeys(&non_packaged).into_iter().map(|k| format!(r"{non_packaged}\{k}")));
    for key in keys {
        let mut start = 0u64;
        let mut stop = 1u64;
        for (name, ty, bytes) in winrust_common::reg::values(&key) {
            if ty == 11 && bytes.len() >= 8 {
                let v = u64::from_le_bytes(bytes[..8].try_into().unwrap());
                if name == "LastUsedTimeStart" {
                    start = v;
                } else if name == "LastUsedTimeStop" {
                    stop = v;
                }
            }
        }
        if start != 0 && stop == 0 {
            return true;
        }
    }
    false
}

/// The foreground program's exe path (empty when it cannot be read or is ours).
unsafe fn fg_exe() -> String {
    let fg = GetForegroundWindow();
    if fg.is_null() {
        return String::new();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if pid == 0 || pid == std::process::id() {
        return String::new();
    }
    let proc = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if proc.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(proc);
    if ok == 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// Lyrics for the playing track: the user's own `.lrc` found by the
/// session's artist/title in the Music folders (subfolders included,
/// bounded scan, cached index — `winrust_common::media_extras`). The media
/// session does not hand over the file path and nothing is fetched: no
/// local file, no lyrics, and the row says so. The search runs on a worker
/// (a cold scan must not stall the bar); a miss is retried after a minute,
/// so a `.lrc` dropped into Music mid-track still appears.
fn refresh_lyrics(m: Option<&crate::quick::Media>) {
    use std::sync::Mutex;
    static INDEX: Mutex<Option<winrust_common::media_extras::LyricsIndex>> = Mutex::new(None);
    static RESULT: Mutex<Option<(String, Vec<tabs::LyricLine>)>> = Mutex::new(None);
    static ASKED: Mutex<Option<(String, u64)>> = Mutex::new(None);
    let Some(m) = m else { return };
    if m.title.trim().is_empty() {
        return;
    }
    let key = format!("{}|{}", m.artist, m.title);
    if TAB.with_borrow(|s| s.lyrics_for == key && !s.lyrics.is_empty()) {
        return;
    }
    // a finished search for this track lands here, on the bar's thread
    if let Ok(mut slot) = RESULT.lock() {
        if slot.as_ref().is_some_and(|(k, _)| *k == key) {
            let (_, lines) = slot.take().unwrap();
            TAB.with_borrow_mut(|s| {
                s.lyrics_for = key.clone();
                s.lyrics = lines;
            });
            return;
        }
    }
    let now = crate::quick::wall_ms();
    {
        let Ok(mut asked) = ASKED.lock() else { return };
        if asked.as_ref().is_some_and(|(k, at)| *k == key && now.saturating_sub(*at) < 60_000) {
            return; // searching, or a fresh miss: the empty row stands
        }
        *asked = Some((key.clone(), now));
    }
    let (artist, title) = (m.artist.clone(), m.title.clone());
    std::thread::spawn(move || {
        let lines = INDEX
            .lock()
            .ok()
            .and_then(|mut index| {
                let index = index.get_or_insert_with(Default::default);
                winrust_common::media_extras::lyrics_text(index, &artist, &title)
            })
            .map(|(_, text)| tabs::parse_lrc(&text))
            .unwrap_or_default();
        if let Ok(mut slot) = RESULT.lock() {
            *slot = Some((key, lines));
        }
    });
}
fn refresh_today(t: u64) {
    let due = TAB.with_borrow(|s| s.today_at == 0 || t.saturating_sub(s.today_at) >= 2000);
    if !due {
        return;
    }
    let cfg = tab_cfg();
    let (y, mo, d, ..) = local_now();
    let agenda = std::fs::read_to_string(ical_path(&cfg)).map(|text| tabs::agenda_on(&text, y, mo, d, cfg.tz_hours)).unwrap_or_default();
    let tasks = std::fs::read_to_string(tasks_path(&cfg)).map(|text| tabs::parse_tasks(&text)).unwrap_or_default();
    TAB.with_borrow_mut(|s| {
        s.today_at = t;
        s.agenda = agenda;
        s.tasks = tasks;
    });
    // Weather through the existing source, only while the Today tab is
    // open (opening it is the explicit want, widget or not). The place:
    // the bar's typed place / auto consent, else the city picked in
    // Settings (its coordinates when saved, else its name). No place
    // anywhere = nothing is fetched.
    let wcfg = crate::widgets::cfg();
    let loc = wcfg.weather_key().or_else(|| {
        let (lat, lon) = (personal_value("place-lat-e5"), personal_value("place-lon-e5"));
        if let (Ok(lat), Ok(lon)) = (lat.parse::<i64>(), lon.parse::<i64>()) {
            if lat != 0 || lon != 0 {
                return Some(format!("{:.5},{:.5}", lat as f64 / 100_000.0, lon as f64 / 100_000.0));
            }
        }
        let place = crate::personal_ui::cfg().weather_place;
        (!place.trim().is_empty()).then(|| place.trim().to_string())
    });
    if let Some(loc) = loc {
        crate::weather::ensure_fresh(&loc);
    }
}

fn refresh_system(t: u64) {
    let due = TAB.with_borrow(|s| s.sys_at == 0 || t.saturating_sub(s.sys_at) >= 1000);
    if !due {
        return;
    }
    // CPU from GetSystemTimes deltas
    let (idle, total) = unsafe {
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let (mut i, mut k, mut u): (FILETIME, FILETIME, FILETIME) = (zeroed(), zeroed(), zeroed());
        GetSystemTimes(&mut i, &mut k, &mut u);
        let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        (v(i), v(k) + v(u))
    };
    // disk counters from IOCTL_DISK_PERFORMANCE on the first physical drive
    let disk = unsafe {
        use windows_sys::Win32::{Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING}, System::IO::DeviceIoControl};
        let h = CreateFileW(wide(r"\\.\PhysicalDrive0").as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            let mut out = [0u8; 128];
            let mut n = 0u32;
            let ok = DeviceIoControl(h, 0x0007_0020, null(), 0, out.as_mut_ptr().cast(), out.len() as u32, &mut n, null_mut()) != 0;
            CloseHandle(h);
            // DISK_PERFORMANCE begins with BytesRead / BytesWritten (i64 each)
            ok.then(|| {
                let read = i64::from_le_bytes(out[0..8].try_into().unwrap()).max(0) as u64;
                let written = i64::from_le_bytes(out[8..16].try_into().unwrap()).max(0) as u64;
                (read, written)
            })
        }
    };
    TAB.with_borrow_mut(|s| {
        let dt = t.saturating_sub(s.sys_at);
        if s.prev_cpu.1 != 0 && total > s.prev_cpu.1 {
            let busy = (total - s.prev_cpu.1).saturating_sub(idle.saturating_sub(s.prev_cpu.0));
            s.cpu = Some((busy * 100 / (total - s.prev_cpu.1)).min(100) as u32);
        }
        s.prev_cpu = (idle, total);
        if let Some((read, written)) = disk {
            if s.prev_disk.2 != 0 && dt >= 500 {
                s.disk_rw = Some((
                    read.saturating_sub(s.prev_disk.0) * 1000 / dt,
                    written.saturating_sub(s.prev_disk.1) * 1000 / dt,
                ));
            }
            s.prev_disk = (read, written, t);
        } else {
            s.disk_rw = None;
        }
        s.sys_at = t;
    });
}

/// Prayer announcement + adzan, Pomodoro phase ring, meeting/exception
/// caches, and the open frame's caches. Called from watch() at its cadence;
/// with the frame off it returns at once and nothing here polls.
fn tab_tick(t: u64, open: bool) {
    refresh_tab_cfg(t);
    if !tabs_on() {
        return;
    }
    load_pomo();
    // Pomodoro phase change rings once, island open or closed
    let ended = TAB.with_borrow_mut(|s| {
        let (pomo, ended) = s.pomo.tick(t);
        s.pomo = pomo;
        ended
    });
    if let Some(phase) = ended {
        save_pomo();
        let what = match phase {
            tabs::PomoPhase::Focus => t!("Фокус окончен, перерыв", "Focus done, break time", ja: "集中終了、休憩時間", pt: "Foco concluído, hora da pausa", zh: "专注结束，休息时间", cs: "Soustředění hotovo, čas na přestávku", es: "Enfoque terminado, a descansar", de: "Fokus fertig, Pausenzeit", fr: "Concentration terminée, pause", tr: "Odak bitti, mola zamanı", tw: "專注結束，休息時間", ko: "집중 완료, 휴식 시간"),
            _ => t!("Перерыв окончен, фокус", "Break over, focus", ja: "休憩終了、集中", pt: "Pausa encerrada, foco", zh: "休息结束，专注", cs: "Přestávka skončila, soustředění", es: "Descanso terminado, enfoque", de: "Pause vorbei, Fokus", fr: "Pause terminée, concentration", tr: "Mola bitti, odaklan", tw: "休息結束，專注", ko: "휴식 종료, 집중"),
        };
        keep_note(what);
        announce(VecIcon::Timer, what, 6000);
        unsafe { windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0x40) };
    }
    // prayer time: announce once per prayer per day; adzan only when the
    // user switched it on and gave a file
    let cfg = tab_cfg();
    if cfg.prayer_notify || (cfg.adzan_on && !cfg.adzan_path.is_empty()) {
        let (y, mo, d, hh, mm, _) = local_now();
        if let Some(p) = tabs::prayer_day(y, mo, d, cfg.lat, cfg.lon, cfg.tz_hours) {
            let day = tabs::days_from_civil(y, mo, d);
            let now_min = (hh * 60 + mm) as i32;
            for (i, (k, at)) in p.list().into_iter().enumerate() {
                if at == now_min {
                    let fresh = TAB.with_borrow_mut(|s| {
                        if s.prayer_day != day {
                            s.prayer_day = day;
                            s.prayer_mask = 0;
                        }
                        let bit = 1u16 << i;
                        let fresh = s.prayer_mask & bit == 0;
                        s.prayer_mask |= bit;
                        fresh
                    });
                    if fresh {
                        let line = format!("{} {}", prayer_name(k), tabs::hhmm(at));
                        keep_note(&line);
                        if cfg.prayer_notify {
                            announce(VecIcon::Bell, &line, 8000);
                        }
                        if cfg.adzan_on && !cfg.adzan_path.is_empty() && matches!(k, "fajr" | "dhuhr" | "asr" | "maghrib" | "isha") {
                            play_adzan(&cfg.adzan_path);
                        }
                    }
                }
            }
        }
    }
    // meeting mode + retreat list, twice a second at most
    if t.saturating_sub(TAB.with_borrow(|s| s.meeting_at)) >= 2000 {
        let meeting = mic_in_use();
        TAB.with_borrow_mut(|s| {
            s.meeting = meeting;
            s.meeting_at = t;
        });
    }
    if !cfg.exceptions.is_empty() && t.saturating_sub(TAB.with_borrow(|s| s.except_at)) >= 500 {
        let except = tabs::is_exception(&cfg.exceptions, &unsafe { fg_exe() });
        TAB.with_borrow_mut(|s| {
            s.except_fg = except;
            s.except_at = t;
        });
    }
    if open {
        match cur_tab() {
            Tab::Music => refresh_lyrics(media().as_ref()),
            Tab::Today => refresh_today(t),
            Tab::System => refresh_system(t),
            Tab::Tools => load_shelf(),
            _ => {}
        }
    }
}

/// Ctrl+Tab / Ctrl+Shift+Tab and Ctrl+1..7 while the frame is open. The
/// island takes no focus, so the keys are polled and not consumed: the app
/// in front sees them too, which the footer hint does not hide.
fn tab_keys(open: bool) {
    if !open || !tabs_on() {
        TAB.with_borrow_mut(|s| s.keys_prev = 0);
        return;
    }
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    if !down(0x11) {
        // VK_CONTROL
        TAB.with_borrow_mut(|s| s.keys_prev = 0);
        return;
    }
    let mut bits = 0u8;
    if down(0x09) {
        bits |= 1; // VK_TAB
    }
    if down(0x25) {
        bits |= 2; // VK_LEFT
    }
    if down(0x27) {
        bits |= 4; // VK_RIGHT
    }
    let mut digit = 0usize;
    for i in 0..7 {
        if down(0x31 + i) {
            digit = i as usize + 1;
        }
    }
    let prev = TAB.with_borrow_mut(|s| std::mem::replace(&mut s.keys_prev, bits | if digit > 0 { 8 } else { 0 }));
    let order = tab_cfg().order;
    let shift = down(0x10); // VK_SHIFT
    let switch = |tab: Tab| {
        TAB.with_borrow_mut(|s| s.tab = tab);
        ST.with_borrow_mut(|s| s.dirty = true);
    };
    if bits & 1 != 0 && prev & 1 == 0 {
        switch(tabs::step_tab(&order, cur_tab(), shift));
    } else if bits & 2 != 0 && prev & 2 == 0 {
        switch(tabs::step_tab(&order, cur_tab(), true));
    } else if bits & 4 != 0 && prev & 4 == 0 {
        switch(tabs::step_tab(&order, cur_tab(), false));
    } else if digit > 0 && prev & 8 == 0 {
        if let Some(tab) = order.get(digit - 1) {
            switch(*tab);
        }
    }
}

// ---------- painting the frame ----------

/// Header chip rectangles, one per enabled tab, in window px. The last chip takes the
/// rounding remainder, so the row always ends flush instead of drifting left.
fn tab_chip_rects(w: i32, top_pad: i32) -> Vec<RECT> {
    let n = tab_cfg().order.len().max(1) as i32;
    let (x0, x1) = (sc(10), w - sc(10));
    let cw = (x1 - x0) / n;
    (0..n)
        .map(|i| {
            let right = if i == n - 1 { x1 } else { x0 + (i + 1) * cw };
            RECT { left: x0 + i * cw + sc(2), top: top_pad + sc(4), right: right - sc(2), bottom: top_pad + sc(TAB_HEAD) - sc(2) }
        })
        .collect()
}

/// One body row's height in window px: TAB_ROW, squeezed (never below 19 logical) so every
/// row of the tab fits the frame above the footer instead of running under it. The painter
/// and the hit test share this, so they cannot disagree while the spring settles.
fn tab_row_h(h: i32, top_pad: i32, rows: usize) -> i32 {
    if rows == 0 {
        return sc(TAB_ROW);
    }
    let avail = h - top_pad - sc(TAB_HEAD) - sc(24); // header + footer
    (avail / rows as i32).clamp(sc(19), sc(TAB_ROW))
}

/// Body row rectangles and their button rectangles (right-aligned pills).
fn tab_row_rects(w: i32, h: i32, top_pad: i32, rows: usize, narrow: bool) -> Vec<(RECT, RECT)> {
    let right = if narrow { w - sc(148) } else { w - sc(12) };
    let rh = tab_row_h(h, top_pad, rows);
    (0..rows)
        .map(|i| {
            let top = top_pad + sc(TAB_HEAD) + sc(2) + i as i32 * rh;
            let row = RECT { left: sc(12), top, right, bottom: top + rh };
            let btn = RECT { left: right - sc(84), top: top + sc(2), right, bottom: top + rh - sc(2) };
            (row, btn)
        })
        .collect()
}

fn send_qr() -> Option<tabs::Qr> {
    TAB.with_borrow(|s| s.send_qr.clone())
}

/// The tab frame inside the open island: header chips, the current tab's
/// rows, the QR square while a send session runs, and a footer with the last
/// action's result or the switching hint.
#[allow(clippy::too_many_arguments)]
unsafe fn render_tabs(dc: HDC, w: i32, h: i32, top_pad: i32, fonts: &Fonts, bg: u32, white: u32, dim: u32, accent: u32, hot: Option<Btn>, m: Option<&crate::quick::Media>) {
    let wash = |k: f32| mix(bg, white, k);
    let order = tab_cfg().order;
    let cur = cur_tab();
    for (i, (r, tab)) in tab_chip_rects(w, top_pad).into_iter().zip(order.iter()).enumerate() {
        let is_cur = *tab == cur;
        let is_hot = hot == Some(Btn::Tab(i as u8));
        if is_cur || is_hot {
            round_fill(dc, r, if is_cur { mix(bg, accent, 0.45) } else { wash(0.16) }, (r.bottom - r.top) as f32);
        }
        // icon over its short label, both centred: the label gets the chip's whole width
        draw_vec_icon(dc, tab_icon(*tab), (r.left + r.right) / 2, r.top + sc(13), sc(16), if is_cur { white } else { accent });
        SelectObject(dc, fonts.small);
        text(dc, tab_label(*tab), RECT { left: r.left, top: r.bottom - sc(17), right: r.right, bottom: r.bottom }, if is_cur { white } else { dim }, DT_CENTER);
    }
    let rows = tab_rows(m);
    let qr = if cur == Tab::Tools { send_qr() } else { None };
    let rects = tab_row_rects(w, h, top_pad, rows.len(), qr.is_some());
    for (i, (row, (rr, br))) in rows.iter().zip(rects.iter()).enumerate() {
        if row.lit {
            round_fill(dc, *rr, wash(0.10), sc(10) as f32);
        }
        let value_w = if row.btn.is_some() { sc(88) } else { sc(4) }; // the 84 px button + its air
        let label_x = if row.thumb && receive_thumb().is_some_and(|c| {
            let side = (rr.bottom - rr.top - sc(6)).clamp(sc(18), sc(30));
            let thumb = RECT { left: rr.left + sc(6), top: (rr.top + rr.bottom - side) / 2, right: rr.left + sc(6) + side, bottom: (rr.top + rr.bottom + side) / 2 };
            round_fill(dc, thumb, mix(bg, accent, 0.28), sc(6) as f32);
            crate::quick::draw_cover(dc, &c, thumb, sc(6))
        }) {
            rr.left + sc(42)
        } else if row.cover && m.and_then(|m| m.cover.as_ref()).is_some_and(|c| {
            let side = (rr.bottom - rr.top - sc(6)).clamp(sc(18), sc(30));
            let thumb = RECT { left: rr.left + sc(6), top: (rr.top + rr.bottom - side) / 2, right: rr.left + sc(6) + side, bottom: (rr.top + rr.bottom + side) / 2 };
            round_fill(dc, thumb, mix(bg, accent, 0.28), sc(6) as f32);
            crate::quick::draw_cover(dc, c, thumb, sc(6))
        }) {
            rr.left + sc(42)
        } else if let Some(icon) = row.icon {
            draw_vec_icon(dc, icon, rr.left + sc(16), (rr.top + rr.bottom) / 2, sc(15), accent);
            rr.left + sc(28)
        } else {
            rr.left + sc(8)
        };
        SelectObject(dc, fonts.semi);
        text(dc, &row.label, RECT { left: label_x, top: rr.top, right: rr.right - value_w - sc(106), bottom: rr.bottom }, row.tone.unwrap_or(if row.lit { white } else { mix(white, dim, 0.25) }), DT_LEFT);
        if !row.value.is_empty() {
            SelectObject(dc, fonts.small);
            text(dc, &row.value, RECT { left: rr.right - value_w - sc(104), top: rr.top, right: rr.right - value_w, bottom: rr.bottom }, dim, DT_RIGHT);
        }
        if let Some(frac) = row.bar {
            let th = sc(3).max(2);
            let bar = RECT { left: rr.left + sc(8), top: rr.bottom - th, right: rr.right - value_w - sc(8), bottom: rr.bottom };
            round_fill(dc, bar, wash(0.18), th as f32);
            let x = bar.left + ((bar.right - bar.left) as f32 * frac.clamp(0.0, 1.0)) as i32;
            if x > bar.left {
                round_fill(dc, RECT { right: x.max(bar.left + th), ..bar }, accent, th as f32);
            }
        }
        if let Some((label, act)) = &row.btn {
            let is_hot = hot == Some(Btn::Act(*act));
            round_fill(dc, *br, if is_hot { mix(bg, accent, 0.6) } else { wash(0.14) }, (br.bottom - br.top) as f32);
            if let Some(icon) = row.btn_icon {
                draw_vec_icon(dc, icon, (br.left + br.right) / 2, (br.top + br.bottom) / 2, sc(15), white);
            } else {
                SelectObject(dc, fonts.small);
                text(dc, label, *br, white, DT_CENTER);
            }
            let _ = i;
        }
    }
    if let Some(qr) = qr {
        // the QR square with its quiet zone, drawn as plain modules (vector
        // rectangles, no image asset)
        let side = sc(128);
        let x0 = w - sc(10) - side;
        let y0 = top_pad + sc(TAB_HEAD) + sc(4);
        round_fill(dc, RECT { left: x0, top: y0, right: x0 + side, bottom: y0 + side }, rgb(255, 255, 255), sc(10) as f32);
        let quiet = 2usize;
        let cell = side as f32 / (qr.size + quiet * 2) as f32;
        for y in 0..qr.size {
            for x in 0..qr.size {
                if qr.dark(x, y) {
                    let (px, py) = (x0 as f32 + (x + quiet) as f32 * cell, y0 as f32 + (y + quiet) as f32 * cell);
                    let r = RECT { left: px as i32, top: py as i32, right: (px + cell).ceil() as i32, bottom: (py + cell).ceil() as i32 };
                    round_fill(dc, r, rgb(0, 0, 0), 0.5);
                }
            }
        }
    }
    // footer: the last result, or how to switch
    let status = TAB.with_borrow(|s| s.status.clone());
    let hint = t!("Ctrl+Tab — вкладки, колесо на музыке — громкость", "Ctrl+Tab switches tabs, wheel on Music is volume", ja: "Ctrl+Tab でタブ切替、音楽上のホイールは音量", pt: "Ctrl+Tab troca de aba, roda em Música é volume", zh: "Ctrl+Tab 切换标签，音乐上滚轮调音量", cs: "Ctrl+Tab přepíná karty, kolečko na Hudbě je hlasitost", es: "Ctrl+Tab cambia de pestaña, rueda en Música es volumen", de: "Strg+Tab wechselt Tabs, Rad auf Musik ist Lautstärke", fr: "Ctrl+Tab change d'onglet, molette sur Musique = volume", tr: "Ctrl+Tab sekme değiştirir, Müzik'te tekerlek ses", tw: "Ctrl+Tab 切換標籤，音樂上滾輪調音量", ko: "Ctrl+Tab으로 탭 전환, 음악에서 휠은 볼륨");
    SelectObject(dc, fonts.small);
    text(
        dc,
        if status.is_empty() { hint } else { &status },
        RECT { left: sc(16), top: h - sc(24), right: w - sc(16), bottom: h - sc(4) },
        dim,
        DT_LEFT,
    );
}

/// The frame's button at a window point: a header chip or a row action.
unsafe fn tab_button_at(x: i32, y: i32) -> Option<(RECT, Btn)> {
    let (w, hh, lw, lh) = ST.with_borrow(|s| (sc(s.w as i32), sc(s.h as i32), s.w, s.h));
    let (fw, fh) = tab_frame_now();
    if lw < fw * 0.88 || lh < fh * 0.88 {
        return None; // still growing: no half-placed buttons (the painter shows no frame yet either)
    }
    let top_pad = if notch() { sc(NOTCH_EXTRA as i32) } else { 0 };
    for (i, r) in tab_chip_rects(w, top_pad).into_iter().enumerate() {
        if hit(&r, x, y) {
            return Some((r, Btn::Tab(i as u8)));
        }
    }
    let rows = tab_rows(media().as_ref());
    let narrow = cur_tab() == Tab::Tools && send_qr().is_some();
    for (row, (_, br)) in rows.iter().zip(tab_row_rects(w, hh, top_pad, rows.len(), narrow).iter()) {
        if let Some((_, act)) = &row.btn {
            if hit(br, x, y) {
                return Some((*br, Btn::Act(*act)));
            }
        }
    }
    None
}
