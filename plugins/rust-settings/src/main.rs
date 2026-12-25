#![windows_subsystem = "windows"]
// rust-settings [page]   A small Settings window that does not need Explorer or the Store Settings app.
// Pages: Display (resolution, refresh rate, scale, orientation, HDR, night light, arrangement of several displays by dragging), Sound (output/input
// device, volume, mute, volume per app), Power & storage (battery, power plan, drives, disk cleanup), Network (adapters, Wi-Fi on every adapter:
// radio, connect with a password or 802.1X user name/password, hidden networks, disconnect/forget on right click; mobile hotspot; VPN; proxy), Bluetooth (radio,
// airplane mode, paired and nearby devices), Apps (installed programs, uninstall), Windows Update (check, install), Taskbar & dock, Theme, Wallpaper, Widgets, Right-click menu, About,
// Startup apps (Run keys and Startup folders with their StartupApproved switch), Notifications (master, sound and per-sender switches),
// Accounts, Time & language, Accessibility, Gaming, Clipboard. What only Windows' own Settings can do (Do not disturb, PIN/Hello,
// contrast themes, clipboard sync) is a row that opens that page and says so; every HKCU value written here first records its old
// value in %APPDATA%\WinRust\settings-backup.txt (backup.rs) so the uninstaller can put it back.
// Every page sits at the same level in a flat sidebar (the explorer pane's language), grouped by a small label only:
// no category tiles, no dashboard cards, no menu inside a menu. A search at the top of the sidebar finds any page.
// `page` is a name or an ms-settings: address; without one (or a bare ms-settings:, Win+I) the first page opens.
// Esc clears the search, then closes; Up/Down change the page, or walk the search results while searching.
// A new resolution or refresh rate is temporary until confirmed: Enter keeps it, Esc or 15 s without a key goes back.
// Safety: only documented Win32/WinRT calls (the one undocumented piece is the default-device switch of the sound panel, see audio.rs);
// written are the HKCU values in `pages()`, the StartupApproved words of the Startup page, the proxy values, the display mode and layout, the audio volume/mute/default device,
// Wi-Fi profiles through the WLAN API (a password typed here goes only into the profile Windows stores), the night-light setting;
// started: a program's own uninstaller after a second click, this exe again for the night-light filter and as the picture helper (--thumb), and on the Security page
// Defender's MpCmdRun.exe and wevtutil.exe with fixed arguments (plus the folder picked for a scan). No shell, no strings run as commands.
// Display: resolution, refresh rate, scale (undocumented DisplayConfig type -4, the one Windows' Settings uses), orientation, HDR.
// Several displays: pick the display the rows act on, extend/duplicate/one screen only (confirmed like a resolution), make main.
// shortcut: night light is a colour filter of our own (a gamma ramp kept by a helper process), not Windows' schedule-driven one (an undocumented per-build blob).
#[macro_use]
extern crate winrust_common;
mod glyphs;
mod handlers;
mod nav;
mod home;
use handlers::*;
mod audio;
mod crashnote;
mod backup;
mod extra;
mod bt;
mod display;
mod ext;
mod hotspot;
mod menu;
mod net;
mod power;
mod sys;
mod wifi;
mod wu;
mod labels;
mod live;
mod thumbs;
mod look;
mod personal;
mod gallery; // the real-photo wallpaper gallery (24 Commons photos, optional package)
mod guide_ui; // the guided demo: highlight ring over the real UI + explanation card
mod rows;
mod security;
mod startup;
mod draw;
mod input;
mod prompts;
use labels::*;
use rows::*;
use draw::*;
use input::*;
use prompts::*;
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use sys::wide;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    NetworkManagement::WiFi::wlan_notification_acm_connection_complete,
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        SystemInformation::*,
    },
    UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const STORAGE_SENSE: &str = r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy";
const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

enum Row {
    /// On when the DWORD equals `on_when`; a missing value counts as `default`. `on` is read when the row is built:
    /// paint never touches the registry (a hover animation repaints at the display's rate).
    Toggle { label: String, key: String, name: &'static str, on_when: u32, on: bool },
    Info(String, String),
    /// A click does `Op`; the value shown was read when the row was built (refresh_page re-reads it).
    Cycle(String, String, Op),
    /// A row that does `Cmd` on a click; the value is shown dim on the right.
    Item(String, String, Cmd),
    /// One of the four slots of the display-arrangement picture; every slot draws its own quarter of it.
    Arrange(u8),
    /// A network adapter; a click shows or hides its details (the Info rows after it) when `bool` is set.
    Adapter(net::Adapter, bool),
    /// A section title above a group of rows (not clickable).
    Header(String),
    /// A switch whose state was read when the row was built (None: no such device, drawn disabled); a click does `Op`.
    Switch(String, Option<bool>, Op),
    /// A visible Wi-Fi network and its status text: a click connects (asking for a password when it has no profile),
    /// a right click disconnects or forgets a saved one.
    Wifi(wifi::Net, String),
    /// A right-click menu extension: its switch blocks or unblocks the CLSID.
    Menu(menu::Entry),
    /// An optional Windows update (id, title, picked): its switch picks it for "Install selected".
    Optional(String, String, bool),
    /// One row of the style gallery; like `Arrange`, every row draws its part of a two-row line of cards.
    Styles(u8),
    /// The colour circles, over two rows.
    Swatches(u8),
    /// One of the four slots of the wallpaper's picture, drawn like `Arrange`.
    Preview(u8),
    /// The theme editor's mini preview (bar + Start), over two rows like `Swatches`.
    ThemePreview(u8),
    /// One row of the theme gallery (cards like `Styles`); a click applies that theme at once.
    Themes(u16),
    /// One row of the Template Style gallery (cards like `Styles`); a click applies the whole template.
    Templates(u8),
    /// One row of the real-photo gallery (cards like `Templates`); a click downloads (verified) and sets that photo.
    Photos(u8),
    /// The live dock preview picture, over two rows like `Swatches`.
    DockPreview(u8),
    /// A short explanation under a setting, in small dim text; not clickable.
    Note(String),
    /// A startup app: its switch writes the StartupApproved word.
    Startup(startup::Entry),
    /// One line of the volume mixer: name and where it plays on the left, then
    /// its output choice (when there is one), its slider with a level meter,
    /// and a switch that is on while the sound is on.
    Mixer { label: String, sub: String, src: audio::Src, on: Option<bool>, mute: Op, out: Option<(String, Op)> },
}

#[derive(Clone, Copy)]
enum Op {
    Res,
    Hz,
    Mute,
    MicMute,
    AppMute(u32, u64), // one app's mute in the volume mixer (pid, output-device hash)
    AppOut(u32), // one app's output device in the volume mixer (pid), picked from a list
    AppMic(u32), // one app's microphone in the volume mixer (pid), picked from a list
    SoundRetry, // per-app routing was unavailable: probe it again now
    Orient,
    Scale,
    Hdr,
    Monitor,  // which display the rows below act on
    Topology, // extend / duplicate / one screen only
    Primary,  // make the selected display the main one
    BarHere,  // the topbar's taskbar on the selected display (not the main one)
    Screen,
    Sleep,
    Plan,
    Radio,  // Wi-Fi on/off
    Hidden, // asks for the name of a hidden network
    Nop, // a live value that does nothing when clicked
    OutDev, // playback device
    InDev,  // recording device
    Night,  // night-light strength
    Proxy,  // asks for the proxy address
    Pac,    // asks for the proxy script address
    Bt,     // Bluetooth radio
    Air,    // airplane mode
    Hot,    // mobile hotspot on/off
    HotName, // asks for the hotspot's network name
    HotPass, // asks for the hotspot's password
    UiLang, // the language of every WinRust program
    Look(u8), // a setting of the WinRust bar, see look.rs
    Personal(u8), // widgets / taskbar material / macOS surfaces, see personal.rs
    WinRustAutoUpdate, // turns WinRust's scheduled auto-update on/off
    LiveScreen, // which display the video rows below act on
    LiveVolume,
    LiveSpeed,
    LiveFit,
    LivePause,
    LivePlaylist,
    LiveInterval,
    LiveShuffle,
    LiveFavOnly,
    LiveParticles,
    LiveParallax,
    LiveClock,
    LiveAudio,
    FwDomain,
    FwPrivate,
    FwPublic,
    SmartScreen,
    Pua,
    EdgeSmartScreen,
    EdgePua,
    Cfa,
    MemoryIntegrity,
    // extra.rs: the Notifications/Accounts/Time/Accessibility/Gaming/Clipboard pages
    GameMode,
    GameOverlay,
    GameCapture,
    ClipHistory,
    AnimFx,
    StickyKeys,
    FilterKeys,
    DelayLock,
    TextScale,
    DateFmt,
    TimeFmt,
    Contrast,      // high contrast on/off (SPI_GETHIGHCONTRAST)
    GameBgRecord,  // record in the background (HistoricalCaptureEnabled)
    ClipCloud,     // clipboard sync across devices (EnableCloudClipboard)
    ClipCloudAuto, // upload automatically (CloudClipboardAutomaticUpload)
    Privacy(u8),   // a capability consent switch, see extra::CAPS
    PrivacyApp(u16), // one app's consent switch, see extra::privacy_rows
    MouseSpeed,    // pointer speed list (SPI_GETMOUSESPEED)
    MouseSwap,     // swap the primary mouse button
    WheelLines,    // lines per wheel notch list
    Dns(u64),      // one adapter's DNS servers, picked from a list (net::guid_key of the adapter)
    AltTabTabs,    // browser tabs in Alt+Tab (MultiTaskingAltTabFilter)
    DesktopTaskbar, // windows on the taskbar: this desktop or all (VirtualDesktopTaskbarFilter)
    DesktopAltTab, // windows in Alt+Tab: this desktop or all (VirtualDesktopAltTabFilter)
    ColorFilter,   // colour filters on/off (ColorFiltering\Active)
    ColorFilterType, // which colour filter (ColorFiltering\FilterType)
    MonoAudio,     // mono sound (AccessibilityMonoMixState)
    Touchpad(u8),  // one precision-touchpad switch, see extra::TOUCHPAD_SWITCHES
    TouchpadSpeed, // touchpad cursor speed list (PrecisionTouchPad\CursorSpeed)
    FastStartup,   // fast startup on/off (HiberbootEnabled, administrator)
    PhotoCat,      // the photo gallery filter chip, see gallery.rs
}

/// The languages the drop-down offers, in the order it shows them.
const LANGS: [winrust_common::Lang; 13] = [winrust_common::Lang::En, winrust_common::Lang::Ru, winrust_common::Lang::Ja, winrust_common::Lang::Pt, winrust_common::Lang::Zh, winrust_common::Lang::Cs, winrust_common::Lang::Es, winrust_common::Lang::De, winrust_common::Lang::Fr, winrust_common::Lang::Tr, winrust_common::Lang::ZhTw, winrust_common::Lang::Ko, winrust_common::Lang::Id];

#[derive(Clone)]
enum Cmd {
    Vpn(ext::Vpn),
    CleanTemp,
    EmptyBin,
    /// Check for a newer WinRust and install it now.
    WinRustUpdate,
    /// The uninstall command and the program's icon (file, index).
    Uninstall(String, Option<(String, i32)>),
    BtPair(String),
    BtDevice(String), // a paired device: click connects, right click offers to remove it
    BtScan,
    AppsSort,
    BtFiles(&'static str), // fsquirt.exe -send / -receive
    Check,
    Install,
    InstallPicked,
    PickUpdate(String),
    Wallpaper,
    OpenShortcuts(Option<&'static str>),
    /// A video from the Workshop: a click plays it.
    Video(live::Video),
    LiveOff,
    LiveFavCurrent,
    LiveRemoveCurrent,
    LiveQueueCurrent,
    /// Asks for a video of the user's own and plays it.
    AddVideo,
    ResetColors,
    /// Save what is on screen as the user's own .wrtheme (asks for its name).
    SaveTheme,
    ExportTheme,
    /// One click: the theme into Downloads as a .wrtheme file, no dialog.
    ExportThemeDownloads,
    ImportTheme,
    ResetTheme,
    /// Folds or unfolds the Theme page's rare rows (save/export/import/reset).
    ToggleThemeAdvanced,
    /// Save the whole current look as the user's own template (asks for its name).
    SaveTemplate,
    SlideshowFolder,
    SlideshowOff,
    /// Download the whole optional 24-photo package (verified per photo).
    PhotoPack,
    /// Open the photo credits/licences manifest.
    PhotoCredits,
    WeatherPlace,
    PhotoFolder,
    CountdownDate,
    CountdownLabel,
    DefaultApps,
    /// Defender's command line tool with these arguments.
    Defender(&'static [&'static str]),
    /// Opens a Windows Security (`windowsdefender://`) page directly.
    DefenderUri(&'static str),
    /// Asks for a folder and scans it.
    ScanFolder,
    /// Takes this file out of quarantine.
    Restore(String),
    /// Toggles a Defender setting (or opens Windows Security when Tamper Protection locks it).
    SecToggle(&'static str),
    /// Asks for a folder and adds it as a Defender exclusion.
    AddExclusion,
    /// Removes a Defender path exclusion after a second click.
    RemoveExclusion(String),
    /// Opens this page of Windows' own Settings (never routed back here).
    OpenSettings(&'static str),
    /// Clears the Win+V history (pinned items stay).
    ClearClip,
    /// Starts a Windows tool by name (osk.exe, narrator.exe, magnify.exe).
    Launch(&'static str),
    /// Locks the workstation now (LockWorkStation).
    LockNow,
    /// Opens the game captures folder (Videos\\Captures).
    CapturesFolder,
    /// Pauses Windows Update for this many days (0 = resume now); administrator rights.
    PauseUpdates(u32),
    /// Restarts into the Windows recovery options (advanced startup), after a second click.
    AdvancedStartup,
}

const CONFIRM_SECS: u32 = 15;
const WM_MOUSELEAVE: u32 = 0x02A3; // not in windows-sys' enabled modules

struct Page {
    title: String,
    rows: Vec<Row>,
}

#[derive(Default)]
struct App {
    pages: Vec<Page>,
    page: usize,
    focus: Option<usize>, // the search result picked with the arrow keys
    dpi: i32,
    fonts: [isize; 6], // see refresh_fonts
    mono: bool,        // the fonts are the monospace ones of the terminal/tiling styles
    face: String,      // the UI face the fonts were made with (a theme may name its own)
    pending: u32,      // seconds left to confirm a display change; 0 = nothing to confirm
    drag: Option<audio::Src>, // a volume slider is being dragged
    scroll: i32,       // how far the rows are scrolled up, logical px
    hover: Option<usize>, // the clickable row under the pointer
    prompt: Option<Prompt>, // the bottom bar asks for a Wi-Fi password or a hidden network's name
    edit: isize,            // its text field (HWND), 0 when no prompt
    app_query: String,      // lowercase search text on the Apps page
    msg: Option<String>,    // a Wi-Fi status shown in the bottom bar
    connecting: Option<(String, String, bool)>, // (SSID, profile, profile made just now): waiting for the result
    ticks: u32,             // network refreshes since start: every 8th also scans
    pick: Option<Pick>,     // an open drop-down list of values
    arr: Option<ArrDrag>,   // a display of the arrangement picture is being dragged
    layout: Vec<display::Mon>, // the displays as the picture shows them
    armed: Option<String>,  // the row (by label) whose destructive action waits for a second click
    apps: Option<Vec<ext::App>>, // the installed programs, read in the background when the page opens
    apps_loading: bool,          // a background read of `apps` is running (the page shows a loading row)
    apps_pending: bool,          // a re-read was asked for while it ran: read once more after it
    apps_gen: u32,               // generation of that read: a stale result never replaces a newer one
    pers_gen: u32,               // generation of the Personalization read in the background
    pers_stage: u8,              // the stage of it already on screen (1: above the live wallpapers, 2: whole page)
    pers_base: usize,            // where the live section starts in the rows on screen; 0 = skeleton, nothing read yet
    pers_loading: bool,          // that read is running
    theme_advanced: bool,        // the Theme page's folded rare rows are shown
    pers_pending: bool,          // a refresh was asked for while it ran: read once more after it
    side_items: Vec<nav::SideItem>, // the sidebar lines, rebuilt when titles or favorites change
    side_scroll: i32,               // how far the sidebar is scrolled up, logical px
    side_hover: Option<usize>,      // the sidebar line under the pointer
    nav_query: String,              // the global settings search text, in the sidebar
    search_hits: Vec<nav::SearchHit>, // its results, rebuilt when it changes (paint only draws them)
    search_hover: Option<usize>,    // the search result under the pointer
    history: nav::PageHistory,      // favorites and recents, in %APPDATA%\WinRust\settings-nav.txt
}

/// A display being dragged in the arrangement picture (desktop pixels).
struct ArrDrag {
    idx: usize,
    grab: (i32, i32), // pointer minus the display's corner
    cur: (i32, i32),  // where the corner is now
    moved: bool,
}

/// A drop-down list under a row: the values to choose from, the current one, and its animation.
struct Pick {
    op: Op,
    row: usize,
    items: Vec<String>,
    cur: Option<usize>,
    hover: Option<usize>,
    top: usize, // first visible item when the list is longer than PICK_MAX
    t0: std::time::Instant,
}

const PICK_ROW: i32 = 36;
const PICK_MAX: usize = 8;

enum Prompt {
    Ssid,
    /// The proxy address (false) or the proxy script address (true).
    Proxy(bool),
    /// An 802.1X network: first the user name, then the password.
    EapUser(wifi::Net),
    EapPass(wifi::Net, String),
    /// The network and whether it is a hidden one (then an empty password means an open network).
    Key(wifi::Net, bool),
    /// The mobile hotspot's network name / password.
    HotName,
    HotPass,
    /// The name of the theme being saved.
    ThemeName,
    TemplateName,
    WeatherPlace,
    CountdownDate,
    CountdownLabel,
    /// Hand-typed DNS servers for one adapter (its GUID and name).
    Dns(String, String),
}
thread_local! { static APP: RefCell<App> = RefCell::new(App::default()) }

/// Words that select each page, in the order of `pages()`.
const PAGE_KEYS: [&[&str]; 22] = [&["display"], &["sound"], &["power", "battery", "storage"], &["network", "wifi", "ethernet"], &["bluetooth", "airplane"], &["apps"], &["update"], &["taskbar", "dock"], &["contextmenu", "rightclick"], &["security", "defender"], &["shortcut", "hotkey", "keyboard"], &["about"], &["startupapps", "autostart"], &["notifications", "notification"], &["accounts", "signinoptions", "yourinfo", "account"], &["timelanguage", "dateandtime", "regionlanguage", "language"], &["accessibility", "easeofaccess"], &["gaming", "gamemode", "gamebar", "gamedvr"], &["clipboard"], &["theme", "color", "personal"], &["wallpaper", "background"], &["widget", "island"]];

const NET_PAGE: usize = 3;
const BT_PAGE: usize = 4;
const APPS_PAGE: usize = 5;
const WU_PAGE: usize = 6;
const PERS_PAGE: usize = 7; // Taskbar & dock (the old Personalization page)
const THEME_PAGE: usize = 19;
const WALLPAPER_PAGE: usize = 20;
const WIDGETS_PAGE: usize = 21;
/// The pages read in the background in stages (input::load_pers_async).
const PERS_PAGES: [usize; 4] = [PERS_PAGE, THEME_PAGE, WALLPAPER_PAGE, WIDGETS_PAGE];
const MENU_PAGE: usize = 8;
const SECURITY_PAGE: usize = 9;
const SHORTCUTS_PAGE: usize = 10;
const STARTUP_PAGE: usize = 12;
const NOTIF_PAGE: usize = 13;
const ACCOUNTS_PAGE: usize = 14;
const TIME_PAGE: usize = 15;
const ACCESS_PAGE: usize = 16;
const GAMING_PAGE: usize = 17;
const CLIP_PAGE: usize = 18;

thread_local! { static EXPANDED: RefCell<Option<String>> = const { RefCell::new(None) } } // the adapter whose details show
thread_local! { static RADIO: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) } }

static BY_DATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The colours of the shared WinRust style (the topbar settings window picks it), derived once per paint: quiet surfaces a few
/// percent lighter than the background, hairline separators, one accent.
#[derive(Clone, Copy)]
struct Theme {
    bg: u32,
    side: u32,
    card: u32,
    sep: u32,
    hover: u32,
    accent: u32,
    fg: u32,
    dim: u32,
    off: u32,
    square: bool,
    light: bool, // a light style: paint asks the snapshot, not the style files
    plain: bool, // no backdrop pattern to smear while scrolling
}

use winrust_common::style::rgb;

/// The colour behind each page's vector mark, in the order of `pages()`.
const ICONS: [u32; 22] = [
    rgb(10, 132, 255), rgb(255, 55, 95), rgb(48, 209, 88), rgb(50, 173, 230), rgb(0, 122, 255),
    rgb(255, 159, 10), rgb(52, 199, 89), rgb(191, 90, 242), rgb(255, 159, 10), rgb(48, 176, 199),
    rgb(50, 173, 230), rgb(142, 142, 147), rgb(255, 159, 10), rgb(255, 69, 58), rgb(100, 210, 255),
    rgb(255, 214, 10), rgb(48, 209, 88), rgb(94, 92, 230), rgb(255, 159, 10),
    rgb(191, 90, 242), rgb(48, 176, 199), rgb(255, 159, 10),
];

const ROW_H: i32 = 52;
const ROWS_TOP: i32 = 84;
const COL_MAX: i32 = 760;

/// Desktop pixels <-> device pixels of the arrangement picture.
struct Map {
    s: f32,
    cx: f32,
    cy: f32,
    ox: f32,
    oy: f32,
}

impl Map {
    fn dev(&self, x: i32, y: i32) -> (i32, i32) {
        ((self.ox + (x as f32 - self.cx) * self.s) as i32, (self.oy + (y as f32 - self.cy) * self.s) as i32)
    }
    fn desk(&self, x: i32, y: i32) -> (i32, i32) {
        (((x as f32 - self.ox) / self.s + self.cx) as i32, ((y as f32 - self.oy) / self.s + self.cy) as i32)
    }
}

enum Act {
    Menu(String, bool),
    Startup(startup::Entry),
    Home,
    Flip(String, &'static str, u32),
    Do(Op),
    Pick(Op, usize), // open the list of values of the row at this index
    Volume(f32, audio::Src),
    Cmd(Cmd),
    Arr(i32, i32),
    Gallery(i32, u8), // x and the gallery row
    ThemeGallery(i32, u16), // x and the theme gallery row
    TemplateGallery(i32, u8), // x and the template gallery row
    PhotoGallery(i32, u8), // x and the photo gallery row
    Swatch(i32),
    Wifi(wifi::Net),
    Adapter(String),
    SecCard(usize),
}

const MSG_TIMER: usize = 5;
const METER_TIMER: usize = 6; // the Sound page meters; was 5, colliding with MSG_TIMER, so the meter arm never ran
const FRAME_TIMER: usize = 7; // animation frames, capped instead of blocking paint on DwmFlush
const MSG_MS: u32 = 2500;

const WM_NOTE: u32 = 0x8000 + 3; // WM_APP + 3: lParam is a Box<String> for the bottom bar
const WM_REFRESH: u32 = 0x8000 + 4; // WM_APP + 4: a thread finished, read the page again
const WM_APPS: u32 = 0x8000 + 5; // WM_APP + 5: lParam is a Box<(generation, Vec<ext::App>)> from the background read
const WM_THUMB: u32 = 0x8000 + 6; // WM_APP + 6: lParam is a Box<thumbs::Done>, a picture made in the background
const WM_PERS: u32 = 0x8000 + 7; // WM_APP + 7: lParam is a Box<rows::PersStage>, one stage of the Personalization page
const WM_SOUND: u32 = 0x8000 + 8; // WM_APP + 8: the sound worker read again; wParam 1 = the rows changed, 0 = meters only
const WM_DISPLAY: u32 = 0x8000 + 9; // WM_APP + 9: the display helper left a fresh snapshot (display.rs)

const WM_EDIT_KEY: u32 = 0x8000 + 2; // WM_APP + 2: Enter or Esc in the prompt's field (wParam = the key)
const APP_SEARCH: i32 = 101; // the global search in the sidebar
const APPS_FILTER: i32 = 102; // the Apps page's own filter, in its title area
const EM_LIMITTEXT: u32 = 0xC5;
const EM_SETSEL: u32 = 0xB1;
const EM_SETMARGINS: u32 = 0xD3;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // A message pumped from inside paint would borrow APP/THUMBS against
        // paint's own borrows and abort the process. Drop nested
        // input/paint/timers; Windows keeps the invalid region, so the frame
        // is repainted right after.
        if draw::painting() && msg != WM_DESTROY && msg != WM_ERASEBKGND {
            // a message that owns a Box (a finished picture, a Personalization
            // stage, a note) is re-posted, not dropped: dropping WM_PERS
            // would leave the page loading for good, and the Box would leak
            if matches!(msg, WM_THUMB | WM_PERS | WM_NOTE | WM_APPS | WM_DISPLAY) || msg == wifi::WM_WIFI || msg == winrust_common::style::msg() || msg == winrust_common::shortcuts::msg() {
                PostMessageW(hwnd, msg, wp, lp);
            }
            return 0;
        }
        if msg == winrust_common::style::msg() {
            winrust_common::style::reload(); // the style changed in the topbar menu: repaint in it
            draw::forget_paint_caches();
            frame(hwnd);
            winrust_common::icons::apply(hwnd, 1);
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        if msg == winrust_common::shortcuts::msg() {
            winrust_common::shortcuts::reload();
            if APP.with_borrow(|a| a.page == SHORTCUTS_PAGE) {
                refresh_page(hwnd);
            } else {
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        match msg {
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_SIZE | WM_SETTINGCHANGE => {
                if msg == WM_SETTINGCHANGE {
                    display::refresh_async(false); // a display may have come or gone; the helper re-reads it
                }
                clamp_scroll(hwnd, 0);
                let (ed, dpi) = APP.with_borrow(|a| (a.edit, a.dpi));
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                // every text field follows its painted box: the sidebar search,
                // the Apps filter and a prompt at the bottom
                for (field, e) in [
                    (GetDlgItem(hwnd, APP_SEARCH), nav::search_rect(rc.right, dpi).1),
                    (GetDlgItem(hwnd, APPS_FILTER), search_rect(rc.right, dpi).1),
                    (ed as HWND, bar(rc.right, rc.bottom, dpi).1),
                ] {
                    if !field.is_null() {
                        MoveWindow(field, e.left, e.top, e.right - e.left, e.bottom - e.top, 1);
                    }
                }
                InvalidateRect(hwnd, null(), 0); // a changed theme repaints in it
                0
            }
            WM_COMMAND if wp >> 16 == EN_CHANGE as usize && lp != 0 && (GetDlgItem(hwnd, APP_SEARCH) == lp as HWND || GetDlgItem(hwnd, APPS_FILTER) == lp as HWND) => {
                let text = edit_text(lp);
                if GetDlgItem(hwnd, APP_SEARCH) == lp as HWND {
                    // the sidebar search: results take the content area while it has text
                    let searching = !text.trim().is_empty();
                    APP.with_borrow_mut(|a| {
                        a.nav_query = text;
                        (a.scroll, a.hover, a.focus, a.search_hover) = (0, None, None, None);
                        nav::rebuild_search(a);
                    });
                    let filter = GetDlgItem(hwnd, APPS_FILTER);
                    if !filter.is_null() {
                        ShowWindow(filter, if searching { SW_HIDE } else { SW_SHOW });
                    }
                    home::FX.with_borrow_mut(|f| f.enter());
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    APP.with_borrow_mut(|a| filter_apps(a, &text));
                    refresh_page(hwnd);
                }
                0
            }
            WM_CTLCOLOREDIT => {
                let t = theme();
                SetTextColor(wp as HDC, t.fg);
                let bg = if matches!(GetDlgCtrlID(lp as HWND), APP_SEARCH | APPS_FILTER) { t.card } else { t.bg };
                SetBkColor(wp as HDC, bg);
                SetDCBrushColor(wp as HDC, bg);
                GetStockObject(DC_BRUSH) as LRESULT
            }
            WM_EDIT_KEY => {
                if wp == VK_RETURN as usize {
                    submit_prompt(hwnd);
                } else {
                    close_prompt(hwnd);
                    APP.with_borrow_mut(|a| a.msg = None);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            wifi::WM_WIFI => {
                if wp as i32 == wlan_notification_acm_connection_complete && lp != 0 {
                    let (reason, profile) = *Box::from_raw(lp as *mut (u32, String));
                    // only the connection this window started: Windows also reports its own automatic ones
                    if let Some((ssid, prof, new)) = APP.with_borrow_mut(|a| a.connecting.take_if(|c| c.1 == profile)) {
                        KillTimer(hwnd, 3);
                        let m = (reason != 0).then(|| {
                            if new {
                                wifi::forget(&prof); // a wrong password is not kept: the next click asks again
                            }
                            tf!("Не удалось подключиться к «{}»: {}", "Could not connect to \"{}\": {}", ja: "「{}」に接続できませんでした: {}", pt: "Não foi possível conectar a \"{}\": {}", zh: "无法连接到“{}”：{}", es: "No se pudo conectar a «{}»: {}", de: "Verbindung mit „{}“ nicht möglich: {}", fr: "Impossible de se connecter à « {} » : {}", tr: "\"{}\" ağına bağlanılamadı: {}", tw: "無法連線至「{}」：{}", ssid, wifi::reason_text(reason))
                        });
                        APP.with_borrow_mut(|a| a.msg = m);
                    }
                }
                if APP.with_borrow(|a| a.page == NET_PAGE) {
                    refresh_page(hwnd);
                }
                0
            }
            WM_NOTE => {
                let m = *Box::from_raw(lp as *mut String);
                APP.with_borrow_mut(|a| a.msg = Some(m));
                SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
                if wp == 1 {
                    // an uninstaller finished: read the programs again in the
                    // background; the list on screen stays until the result lands
                    load_apps_async();
                }
                refresh_page(hwnd);
                0
            }
            WM_APPS => {
                let (generation, list) = *Box::from_raw(lp as *mut (u32, Vec<ext::App>));
                let (current, again) = APP.with_borrow_mut(|a| {
                    let current = generation == a.apps_gen;
                    let mut again = false;
                    if current {
                        a.apps = Some(list);
                        a.apps_loading = false;
                        again = a.apps_pending;
                        a.apps_pending = false;
                    }
                    (current, again)
                });
                if again {
                    load_apps_async();
                }
                if current && APP.with_borrow(|a| a.page == APPS_PAGE) {
                    refresh_page(hwnd);
                }
                0
            }
            WM_THUMB => {
                // a picture made in the background: keep it and show it
                apply_thumb(*Box::from_raw(lp as *mut thumbs::Done));
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_PERS => {
                // one stage of the Personalization page, read in the background;
                // a stale generation or an older stage never replaces a newer one
                let rows::PersStage { generation, stage, base, taskbar, theme, wallpaper, widgets, shown, chosen, look } = *Box::from_raw(lp as *mut rows::PersStage);
                let mut again = false;
                let landed = APP.with_borrow_mut(|a| {
                    if generation != a.pers_gen {
                        return false;
                    }
                    if stage <= a.pers_stage {
                        if stage == 2 {
                            a.pers_loading = false;
                            again = a.pers_pending;
                            a.pers_pending = false;
                        }
                        return false;
                    }
                    a.pers_stage = stage;
                    for (page, rows) in [(PERS_PAGE, taskbar), (THEME_PAGE, theme), (WIDGETS_PAGE, widgets)] {
                        if let Some(p) = a.pages.get_mut(page) {
                            p.rows = rows;
                        }
                    }
                    if let Some(p) = a.pages.get_mut(WALLPAPER_PAGE) {
                        if stage == 1 && a.pers_base > 0 && p.rows.len() > a.pers_base {
                            // keep the live rows already on screen under the fresh
                            // rows above them: no jump while the folders are read
                            let tail: Vec<Row> = p.rows.drain(a.pers_base..).collect();
                            p.rows = wallpaper.into_iter().take(base).collect();
                            p.rows.extend(tail);
                        } else {
                            p.rows = wallpaper;
                        }
                    }
                    a.pers_base = base;
                    a.hover = a.hover.filter(|&i| a.pages.get(a.page).is_some_and(|p| i < p.rows.len()));
                    if stage == 2 {
                        a.pers_loading = false;
                        again = a.pers_pending;
                        a.pers_pending = false;
                    }
                    true
                });
                if landed {
                    if let Some(snap) = look {
                        look::install_snapshot(snap);
                    }
                    crashnote::note("personalization", if stage == 2 { "ready" } else { "stage-1" });
                    set_personalization(shown, chosen);
                    clamp_scroll(hwnd, 0);
                    InvalidateRect(hwnd, null(), 0);
                }
                if again {
                    load_pers_async();
                }
                0
            }
            WM_SOUND => {
                // the sound worker's answer: meters repaint the content only;
                // changed rows (an app came or went) rebuild the page from
                // the worker's state, still without enumerating here
                if APP.with_borrow(|a| a.page == 1 && a.nav_query.trim().is_empty()) && IsIconic(hwnd) == 0 {
                    if wp == 1 {
                        refresh_page(hwnd);
                    } else {
                        let mut rc: RECT = std::mem::zeroed();
                        GetClientRect(hwnd, &mut rc);
                        let side = nav::side_width(rc.right, APP.with_borrow(|a| a.dpi));
                        InvalidateRect(hwnd, &RECT { left: side, top: 0, right: rc.right, bottom: rc.bottom }, 0);
                    }
                }
                0
            }
            WM_DISPLAY => {
                // the display helper's snapshot landed: rebuild the page
                // from it (rows and layout), never from native reads here
                if APP.with_borrow(|a| a.page == 0 && a.nav_query.trim().is_empty()) {
                    refresh_page(hwnd);
                }
                0
            }
            WM_REFRESH => {
                if let Some(m) = bt::take_note() {
                    APP.with_borrow_mut(|a| a.msg = Some(m));
                    SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
                }
                refresh_page(hwnd);
                0
            }
            WM_TIMER if wp == MSG_TIMER => {
                KillTimer(hwnd, MSG_TIMER);
                let cleared = APP.with_borrow_mut(|a| a.prompt.is_none() && a.connecting.is_none() && a.msg.take().is_some());
                if cleared {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_TIMER if wp == 3 => {
                KillTimer(hwnd, 3);
                if let Some((ssid, ..)) = APP.with_borrow_mut(|a| a.connecting.take()) {
                    APP.with_borrow_mut(|a| a.msg = Some(tf!("«{}» не ответила за 30 с", "\"{}\" did not answer in 30 s", ja: "「{}」が 30 秒以内に応答しませんでした", pt: "\"{}\" não respondeu em 30 s", zh: "“{}”在 30 s 内未响应", es: "«{}» no respondió en 30 s", de: "„{}“ hat nicht innerhalb von 30 s geantwortet", fr: "« {} » n’a pas répondu en 30 s", tr: "\"{}\" 30 saniyede yanıt vermedi", tw: "「{}」在 30 秒內未回應", ssid)));
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_TIMER if wp == METER_TIMER => {
                // the volume-mixer meters, while the Sound page is open
                if APP.with_borrow(|a| a.page == 1 && a.nav_query.trim().is_empty()) && IsIconic(hwnd) == 0 {
                    // enumeration and meters run on the sound worker; its
                    // answer arrives as WM_SOUND and repaints there
                    audio::refresh_async(false);
                    SetTimer(hwnd, METER_TIMER, 150, None);
                } else {
                    KillTimer(hwnd, METER_TIMER);
                }
                0
            }
            WM_TIMER if wp == FRAME_TIMER => {
                // the next animation frame, over the same region the last
                // paint was asked for (a row, a pane, or the whole window)
                KillTimer(hwnd, FRAME_TIMER);
                if let Some(r) = draw::frame_rect() {
                    InvalidateRect(hwnd, &r, 0);
                }
                0
            }
            WM_TIMER if wp == 4 => {
                if APP.with_borrow(|a| a.pick.as_ref().is_none_or(|pk| pk.t0.elapsed().as_millis() > 220)) {
                    KillTimer(hwnd, 4);
                }
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let side = nav::side_width(rc.right, APP.with_borrow(|a| a.dpi));
                InvalidateRect(hwnd, &RECT { left: side, top: 0, right: rc.right, bottom: rc.bottom }, 0);
                0
            }
            WM_MOUSEWHEEL if APP.with_borrow(|a| a.pick.is_some()) => {
                // the wheel scrolls an open list instead of the page
                let up = (wp >> 16) as i16 > 0;
                APP.with_borrow_mut(|a| {
                    if let Some(pk) = a.pick.as_mut() {
                        let max = pk.items.len().saturating_sub(PICK_MAX);
                        pk.top = if up { pk.top.saturating_sub(1) } else { (pk.top + 1).min(max) };
                    }
                });
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let side = nav::side_width(rc.right, APP.with_borrow(|a| a.dpi));
                InvalidateRect(hwnd, &RECT { left: side, top: 0, right: rc.right, bottom: rc.bottom }, 0);
                0
            }
            WM_MOUSEWHEEL => {
                home::FX.with_borrow_mut(|f| f.note_wheel());
                let by = home::FX.with_borrow_mut(|f| f.wheel((wp >> 16) as i16));
                // the wheel scrolls the pane under the pointer: sidebar or content
                let mut pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: (lp >> 16) as i16 as i32 };
                ScreenToClient(hwnd, &mut pt);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                // only the pane under the pointer repaints: the other pane's
                // icons and rows are not redrawn per wheel step
                let side = nav::side_width(rc.right, APP.with_borrow(|a| a.dpi));
                if pt.x < side {
                    APP.with_borrow_mut(|a| {
                        let max = nav::side_max_scroll(&a.side_items, rc.right, rc.bottom, a.dpi.max(1));
                        a.side_scroll = (a.side_scroll + by).clamp(0, max);
                        a.side_hover = None;
                    });
                    InvalidateRect(hwnd, &RECT { left: 0, top: 0, right: side, bottom: rc.bottom }, 0);
                } else {
                    APP.with_borrow_mut(|a| (a.hover, a.search_hover) = (None, None));
                    clamp_scroll(hwnd, by);
                    InvalidateRect(hwnd, &RECT { left: side, top: 0, right: rc.right, bottom: rc.bottom }, 0);
                }
                0
            }
            WM_TIMER if wp == 2 => {
                let (page, n) = APP.with_borrow_mut(|a| {
                    a.ticks += 1;
                    (a.page, a.ticks)
                });
                if page == NET_PAGE && n % 8 == 0 {
                    wifi::scan(); // about every 30 s; the result arrives as an event
                }
                if page == BT_PAGE && bt::periodic_worthwhile() {
                    // no adapter or radio off: nothing to re-read every 4 s;
                    // the page re-checks when it is opened or refreshed by hand
                    bt::refresh(ping);
                }
                if n % 8 == 0 {
                    draw::write_paint_stats(); // the measured frame numbers, for the owner
                }
                // Only the pages whose values change by themselves are re-read (Personalization would
                // re-scan the live videos, About/Accounts/Gaming/Clipboard have nothing to re-read),
                // not in the middle of a scroll (or just after one) and not while minimized.
                let live = matches!(page, 0..=3 | WU_PAGE | MENU_PAGE | SECURITY_PAGE | SHORTCUTS_PAGE | STARTUP_PAGE | NOTIF_PAGE | TIME_PAGE);
                if live && IsIconic(hwnd) == 0 && APP.with_borrow(|a| a.nav_query.trim().is_empty()) && !home::FX.with_borrow(|f| f.moving() || f.wheel_recent()) {
                    refresh_page(hwnd);
                }
                SetTimer(hwnd, 2, 4000, None);
                0
            }
            WM_TIMER => {
                // the countdown of an unconfirmed display change: at 0 it goes back by itself
                if APP.with_borrow_mut(|a| (a.pending > 0).then(|| a.pending -= 1).is_some_and(|_| a.pending == 0)) {
                    finish_confirm(hwnd, false);
                } else {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_MOUSEMOVE => on_mousemove(hwnd, lp),
            WM_MOUSELEAVE => {
                let back = home::FX.with_borrow_mut(|f| std::mem::take(&mut f.back_hover));
                if APP.with_borrow_mut(|a| a.hover.take().is_some() || a.side_hover.take().is_some() || a.search_hover.take().is_some()) || back {
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                let dropped = APP.with_borrow_mut(|a| {
                    a.drag = None;
                    a.arr.take().map(|d| (d, a.layout.clone()))
                });
                if let Some((d, mons)) = dropped {
                    // the layout can have changed under the drag (a display
                    // unplugged): a stale index must not abort the window
                    let Some(m) = mons.get(d.idx).copied() else { return 0 };
                    if d.moved {
                        // flush against the nearest edge of another display; Windows refuses gaps and overlaps
                        let others: Vec<_> = mons.iter().enumerate().filter(|(j, _)| *j != d.idx).map(|(_, m)| *m).collect();
                        let (x, y) = display::snap(d.cur.0, d.cur.1, m.w, m.h, &others);
                        if (x, y) != (m.x, m.y) && !display::move_monitor(d.idx, x, y) {
                            APP.with_borrow_mut(|a| a.msg = Some(t!("Windows не приняла такое расположение", "Windows did not accept that arrangement", ja: "Windows がその配置を受け付けませんでした", pt: "O Windows não aceitou essa disposição", zh: "Windows 未接受该排列", es: "Windows no aceptó esa disposición", de: "Windows hat diese Anordnung nicht akzeptiert", fr: "Windows n’a pas accepté cette disposition", tr: "Windows bu ekran düzenini kabul etmedi", tw: "Windows 未接受該排列方式").into()));
                        }
                    } else {
                        display::select_monitor(d.idx); // a click picks the display the rows below act on
                        display::refresh_async(true);
                    }
                    refresh_page(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => on_lbuttondown(hwnd, lp),
            WM_RBUTTONUP => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                if x < nav::side_width(rc.right, APP.with_borrow(|a| a.dpi)) {
                    nav_right_click(hwnd, x, y); // a right click in the sidebar favorites the page
                } else if APP.with_borrow(|a| a.nav_query.trim().is_empty()) {
                    wifi_menu(hwnd, x, y);
                }
                0
            }
            WM_KEYDOWN => on_keydown(hwnd, wp),
            WM_DESTROY => {
                draw::write_paint_stats();
                // background threads post to MAIN: clear it so a late result
                // fails cleanly instead of landing on a recycled HWND
                MAIN.store(0, std::sync::atomic::Ordering::Relaxed);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// The page index a CLI argument selects, or None for the first page (no arg, blank, or bare `ms-settings:` in any case).
fn start_page(arg: Option<&str>) -> Option<usize> {
    let a = arg?.trim();
    (!a.is_empty() && !a.eq_ignore_ascii_case("ms-settings:")).then(|| page_for(a))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--startup") {
        std::process::exit(startup::run_cli(&args[2..])); // elevated helper for one all-users startup verdict
    }
    if args.get(1).map(String::as_str) == Some("--sec") {
        std::process::exit(security::run_cli(&args[2..])); // elevated helper for system security writes
    }
    if args.get(1).map(String::as_str) == Some("--dns") {
        std::process::exit(net::run_cli(&args[2..])); // elevated helper for one adapter's DNS servers
    }
    if args.get(1).map(String::as_str) == Some("--wu-pause") {
        std::process::exit(wu::run_cli(&args[2..])); // elevated helper for pausing Windows Update
    }
    if args.get(1).map(String::as_str) == Some("--power") {
        std::process::exit(power::run_cli(&args[2..])); // elevated helper for fast startup
    }
    if args.get(1).map(String::as_str) == Some("--display-probe") {
        std::process::exit(display::run_probe(args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0))); // the Display page's native reads, away from the window
    }
    if args.get(1).map(String::as_str) == Some("--audio-route") {
        std::process::exit(audio::run_route_helper(&args[2..])); // the per-app routing helper, away from the window
    }
    if args.get(1).map(String::as_str) == Some("--wallpaper") {
        std::process::exit(look::run_wallpaper_helper(&args[2..])); // IDesktopWallpaper, away from the window
    }
    if args.get(1).map(String::as_str) == Some("--thumb") {
        return thumbs::run_helper(); // the picture helper: shell frames and decoding, away from the window
    }
    if args.get(1).map(String::as_str) == Some("--nightlight") {
        return ext::night_helper(); // the colour filter's background process, see ext.rs
    }
    // the bar's quick settings tile switches the same filter as the Display page
    if let [_, cmd, k] = &args[..] && cmd == "--nightset" {
        return ext::set_night(k.parse().unwrap_or(0));
    }
    audio::init();
    unsafe {
        let (mut token, mut input): (usize, windows_sys::Win32::Graphics::GdiPlus::GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        // for the smooth rounded shapes; paint falls back to plain GDI
        // when this fails, because no GDI+ call is allowed before it succeeds
        draw::set_gdiplus_ok(windows_sys::Win32::Graphics::GdiPlus::GdiplusStartup(&mut token, &input, null_mut()) == 0);
        SetProcessDPIAware();
        let dpi = GetDpiForSystem() as i32;
        let start = start_page(std::env::args().nth(1).as_deref());
        let (pg, lay) = (pages(), Vec::new()); // the displays are read by the helper (display.rs), never here
        APP.with_borrow_mut(|a| (a.pages, a.page, a.dpi, a.layout, a.history) = (pg, start.unwrap_or(0), dpi, lay, nav::load_history()));
        refresh_fonts();
        let (inst, class) = (GetModuleHandleW(null()), wide("WinRustSettings"));
        let wc = WNDCLASSW { style: 0, lpfnWndProc: Some(proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: inst, hIcon: LoadIconW(inst, 1 as _), hCursor: LoadCursorW(null_mut(), IDC_ARROW), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr() };
        RegisterClassW(&wc);
        let p = winrust_common::place::centered(1060 * dpi / 96, 660 * dpi / 96); // the sidebar plus a working content column
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(t!("Параметры", "Settings", ja: "設定", pt: "Configurações", zh: "设置", cs: "Nastavení", es: "Configuración", de: "Einstellungen", fr: "Paramètres", tr: "Ayarlar", tw: "設定", ko: "설정")).as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, p.x, p.y, p.w, p.h, null_mut(), null_mut(), inst, null());
        frame(hwnd);
        winrust_common::icons::apply(hwnd, 1);
        MAIN.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        wifi::watch(hwnd);
        APP.with_borrow_mut(nav::rebuild_side);
        open_search(hwnd, start.is_none()); // Win+I lands ready to type; a named page keeps the keys
        goto(hwnd, start.unwrap_or(0)); // reads the page fresh and starts what it needs (a Wi-Fi scan, the Bluetooth lists)
        SetTimer(hwnd, 2, 4000, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, date: &str) -> ext::App {
        ext::App {
            name: name.into(), search_name: name.to_lowercase(), date: date.into(),
            uninstall: format!("remove {name}"), version: String::new(), kb: 0, icon: None,
        }
    }

    #[test]
    fn app_search_keeps_actions_with_their_names_and_resets_confirmation() {
        let apps = [program("Alpha Éditeur", "20240101"), program("Beta", ""), program("Éditeur Pro", "20250101")];
        let mut a = App { scroll: 120, armed: Some("Beta".into()), hover: Some(2), ..App::default() };
        filter_apps(&mut a, "  ÉDIT  ");
        assert_eq!((a.scroll, a.armed, a.hover), (0, None, None));
        for (by_date, first) in [(false, "Alpha Éditeur"), (true, "Éditeur Pro")] {
            let rows = apps_rows(&apps, &a.app_query, by_date);
            assert_eq!(rows.len(), 11); // header + default apps + 6 current defaults + sort + 2 matches
            assert!(matches!(&rows[0], Row::Header(s) if s.contains("2 / 3")));
            assert!(matches!(&rows[9], Row::Item(name, _, Cmd::Uninstall(cmd, _)) if name == first && cmd == &format!("remove {first}")));
        }
    }

    #[test]
    fn search_includes_late_entries_and_no_match_is_inert() {
        let apps: Vec<_> = (0..501).map(|i| program(&format!("Tool {i:03}"), "")).collect();
        assert_eq!(apps_rows(&apps, "", false).len(), 510); // 501 apps + 9 prefix rows
        assert!(matches!(&apps_rows(&apps, "500", false)[9], Row::Item(name, _, _) if name == "Tool 500"));
        assert!(matches!(&apps_rows(&apps, "missing", false)[..], [Row::Header(_), Row::Item(_, _, Cmd::DefaultApps), Row::Info(_, _), Row::Info(_, _), Row::Info(_, _), Row::Info(_, _), Row::Info(_, _), Row::Info(_, _), Row::Item(_, _, Cmd::AppsSort), Row::Info(_, _)]));
    }

    #[test]
    fn search_stays_in_the_title_area_at_different_scales() {
        for dpi in [96, 120, 144, 192] {
            for width in [560, 720, 940, 1600] {
                let cw = width * dpi / 96;
                let (r, e) = search_rect(cw, dpi);
                assert!(r.left > col(cw, dpi).0 && r.right <= cw && r.bottom < (ROWS_TOP - 8) * dpi / 96);
                assert!(r.left < e.left && e.left < e.right && e.right < r.right && r.top < e.top && e.bottom < r.bottom);
            }
        }
    }

    #[test]
    fn toggle_state_follows_value_and_default() {
        assert!(is_on(Some(0), 0, 1)); // dark theme: value 0 is "on"
        assert!(!is_on(Some(1), 0, 1));
        assert!(!is_on(None, 0, 1)); // no value: light theme
        assert!(!is_on(None, 1, 0)); // accent on title bars is off by default
    }

    #[test]
    fn rows_are_hit_by_position() {
        assert_eq!(row_at(10, 76, 52, 3), None); // above the first row
        assert_eq!(row_at(76, 76, 52, 3), Some(0));
        assert_eq!(row_at(76 + 52 * 2 + 51, 76, 52, 3), Some(2));
        assert_eq!(row_at(76 + 52 * 3, 76, 52, 3), None); // below the last row
    }

    #[test]
    fn short_pages_do_not_scroll_and_long_ones_stop_at_the_end() {
        assert_eq!(max_scroll(3, 620), 0);
        assert_eq!(max_scroll(20, 620), ROWS_TOP + ROW_H * 20 + 24 - 620);
    }

    #[test]
    fn every_page_has_its_keys() {
        assert_eq!(pages().len(), PAGE_KEYS.len());
        assert_eq!(page_for("ms-settings:network-status"), 3);
    }

    #[test]
    fn the_arrangement_picture_maps_both_ways_and_keeps_displays_inside() {
        let mons = [display::Mon { x: 0, y: 0, w: 1920, h: 1080, primary: true }, display::Mon { x: 1920, y: 0, w: 1280, h: 1024, primary: false }];
        let bx = RECT { left: 100, top: 20, right: 500, bottom: 180 };
        let m = arr_map(&mons, bx);
        let (x0, y0) = m.dev(0, 0);
        let (x1, y1) = m.dev(3200, 1080);
        assert!(x0 >= bx.left && y0 >= bx.top && x1 <= bx.right && y1 <= bx.bottom);
        let (bx2, by2) = m.dev(1920, 500);
        assert!((m.desk(bx2, by2).0 - 1920).abs() <= 8 && (m.desk(bx2, by2).1 - 500).abs() <= 8); // round trip within a few pixels
    }

    #[test]
    fn slider_maps_position_to_whole_percent() {
        assert_eq!(slider_value(100, 100, 300), 0.0);
        assert_eq!(slider_value(200, 100, 300), 0.5);
        assert_eq!(slider_value(900, 100, 300), 1.0); // dragged past the end
        assert_eq!(slider_value(-5, 100, 300), 0.0);
    }

    #[test]
    fn names_and_pages() {
        assert_eq!(os_name("Windows 10 Pro", 26100), "Windows 11 Pro");
        assert_eq!(os_name("Windows 10 Pro", 19045), "Windows 10 Pro");
        assert_eq!(gb(16 << 30), "16.0 GB");
        assert_eq!((page_for("ms-settings:about"), page_for("more"), page_for("ms-settings:display"), page_for("")), (11, 0, 0, 0));
        assert_eq!(page_for("ms-settings:windowsdefender"), SECURITY_PAGE);
        assert_eq!((page_for("ms-settings:startupapps"), page_for("startupapps"), page_for("ms-settings:appsfeatures")), (STARTUP_PAGE, STARTUP_PAGE, APPS_PAGE));
        assert_eq!(page_for("ms-settings:shortcuts"), SHORTCUTS_PAGE);
        assert_eq!((page_for("ms-settings:sound"), page_for("ms-settings:personalization-colors")), (1, THEME_PAGE));
        assert_eq!((page_for("ms-settings:personalization-background"), page_for("widget"), page_for("taskbar")), (WALLPAPER_PAGE, WIDGETS_PAGE, PERS_PAGE));
        assert_eq!((page_for("bluetooth"), page_for("apps"), page_for("update"), page_for("network")), (BT_PAGE, APPS_PAGE, WU_PAGE, NET_PAGE));
        assert_eq!((page_for("ms-settings:powersleep"), page_for("ms-settings:storagesense")), (2, 2));
        assert_eq!((page_for("ms-settings:notifications"), page_for("ms-settings:signinoptions"), page_for("ms-settings:yourinfo")), (NOTIF_PAGE, ACCOUNTS_PAGE, ACCOUNTS_PAGE));
        assert_eq!((page_for("ms-settings:dateandtime"), page_for("ms-settings:regionlanguage"), page_for("timelanguage")), (TIME_PAGE, TIME_PAGE, TIME_PAGE));
        assert_eq!((page_for("ms-settings:easeofaccess"), page_for("ms-settings:easeofaccess-keyboard")), (ACCESS_PAGE, ACCESS_PAGE));
        assert_eq!((page_for("ms-settings:gaming-gamemode"), page_for("ms-settings:gaming-gamebar"), page_for("ms-settings:clipboard")), (GAMING_PAGE, GAMING_PAGE, CLIP_PAGE));
        assert_eq!((start_page(None), start_page(Some("")), start_page(Some("  ")), start_page(Some("ms-settings:")), start_page(Some(" MS-Settings: "))), (None, None, None, None, None));
        assert_eq!((start_page(Some("ms-settings:display")), start_page(Some("sound"))), (Some(0), Some(1)));
    }
}
