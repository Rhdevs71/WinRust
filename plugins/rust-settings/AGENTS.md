# rust-settings

Settings app: Win+I and the bar menus open it instead of Windows Settings (so it works without Explorer). Test with
`scripts\check.ps1 -p rust-settings`; look at it with `scripts\shot-window.ps1 rust-settings out.png`.
It changes real system state (display mode, volume, Wi-Fi, services): run it only for a safe look, not to try risky pages.

The window is `main.rs` (types, state, entry) plus feature modules that use documented Win32 or WinRT calls only: no `reg.exe`, no
shell, no strings run as commands.

| File under `src/` | What |
|---|---|
| `rows.rs` | the rows of every page |
| `nav.rs` | the flat explorer-style sidebar (every page at one level under a small group label, favorites first), global search result rows over `common::settings_nav`, favorites/recents (`settings-nav.txt`) |
| `draw.rs` | drawing the window: sidebar, search results, flat rows, the volume-mixer rows |
| `handlers.rs`, `input.rs` | window-procedure arms; sidebar/search/content clicks, keyboard navigation, running commands |
| `home.rs`, `glyphs.rs` | the pages' own flat vector icons and small marks (no emoji, no icon font), hover/scroll animation |
| `labels.rs`, `prompts.rs` | current values as text; text prompt and Wi-Fi dialogs |
| `sys.rs` | registry reads and writes |
| `display.rs` | resolution, refresh rate, orientation, scale, HDR, night light. Page-open/refresh/paint reads come from a `--display-probe` helper snapshot (3 s timeout, coalesced, `WM_DISPLAY`); only user-clicked changes call Windows directly. Paint never enumerates displays |
| `audio.rs` | volume, mute, device lists, the custom volume mixer (per-app slider/mute/meter on every output device, mix format, per-app output choice via the GUID-validated undocumented AudioPolicyConfig factory, called only in a `--audio-route` helper copy killed on a 3 s timeout. Activation asks AudioSes.dll `DllGetActivationFactory` first on every build (build 19041 refuses the WinRT activation lookup), then each known factory IID directly, then IInspectable + GetIids; a known GUID whose QueryInterface is refused falls back to calling slots 25/26 directly in the helper, every refusal HRESULT is shown in the probe row, the helper runs MTA, and duplicate app rows group by exe+device with all pids merged for volume/mute/routing; device ids are wrapped to the persisted SWD/MMDEVAPI form and read back. Unknown GUID, missing factory or a dead helper = routing unavailable row with that reason; `RoGetActivationFactory` is loaded from combase.dll at run time, never a `#[link(name = "combase")]` import — combase.lib is not on the CI linker's search path, LNK1181). All reading runs on one background worker with a generation (`refresh_async`, result as `WM_SOUND`: meters repaint, changed rows rebuild from state); the window never enumerates sessions. Apps that ever had a session are remembered by exe name in `%APPDATA%\WinRust\settings-sound.txt` (capped line file, atomic write) and keep a silent row: output/microphone preset works while the app runs (lowest running pid of that exe; a closed app's row says to open it first), the volume slider/mute stay disabled without a session, and a live session is marked playing now. Routing sets console+multimedia+communications roles and reads every role back; the microphone preset is the same factory on the capture flow (`set-mic`, capture interface-class wrap), so a build that does not persist it reports failure instead of a fake switch. A failed probe keeps every app row and its picker (Unavailable, click = probe again) plus the reason and a Try again row; opening the Sound page or pressing retry forces a fresh probe past the 60 s cache |
| `net.rs`, `wifi.rs`, `hotspot.rs`, `bt.rs` | adapters (per-adapter DNS change: automatic/preset/manual via SetInterfaceDnsSettings, UAC helper `--dns`, old NameServer backed up), WLAN API, mobile hotspot, Bluetooth and airplane mode |
| `power.rs` | battery, power plan, drive space, battery-saver/hibernate state, fast-startup switch (UAC helper `--power`) |
| `security.rs`, `wu.rs` | Security Center and Defender; Windows Update Agent and the pause-updates switch (UAC helper `--wu-pause`) |
| `personal.rs` | `pages()` splits its rows by page: Taskbar & dock gets the dock surface (live vector preview from the look snapshot, ready-made Classic/macOS/Minimal/Floating docks ids 124-127 (aligned with the taskbar type: macOS=a, Floating=b, Classic/Minimal=c), the taskbar-type cycle id 129 (A dock+menu / B wide floating dock / C full strip; writes only `taskbar-type` + `macos-menu-bar`, never theme/pins/style), every dock setting with a short note: position/size/magnification 120-121/stacks/running mark 122 in `%APPDATA%\topbar-indicator-style.txt` kept in step with the macOS dock's `glass.txt` dots/auto-hide/floating 128/buttons/icons) and macOS surfaces, Theme gets the Template Style gallery (eight built-in whole looks plus the user's own saved in `%APPDATA%\WinRust\templates\*.txt`; one click applies colour theme + style + dock + island + widgets + material through the existing files, shared look files first, every step read back, any refusal rolls the whole desktop back; a template is marked active only when every field it controls matches exactly, else the honest Mixed state; the old theme/style galleries live folded under Advanced as fine tuning), Widgets gets every desktop widget in one list incl. the eight creative ones (80-87), per-widget customise for the picked card only (88-95: `widget-customize-target` picks one of the 20 cards, then its accent/shape/scale/opacity/position/lock/click-through, plus its weather-city/photo-folder/countdown rows while it is picked), the free-widget rows (210-216: add by kind, list/pick, show, remove, clock face, snap, photo auto-change minutes — `free=` lines in topbar-widgets.txt), the all-widgets rows (45/46/60/61) and Dynamic Island as one group (72-75 on/quiet/shape/rest in `%APPDATA%\topbar-island*.txt`, 0 deletes the file; 100-114 position/size/material/colour/animation/expression/activity switches/priority/fullscreen/maximised/click as `island-*` keys in personal.txt; island colour 0 follows the theme; 250-253 the volume/brightness HUD owner (`island-hud` auto/island/system) and the island recorder's fps/max width/quality (`island-record-*`, defaults auto/15/1280/80, all four template-controlled via `tpl_pairs`/`pair_value`); under the gallery the four mood profiles Kerja/Game/Santai/Malam ids 230-233 apply template+widgets+island+pet+focus+wallpaper-playlist keys in one click through the template apply/rollback path, exact-or-Mixed like templates, and the morph tile picker ids 240-249 toggles tiles of the picked morph profile into `dock-profiles`, last tile stays), Theme gets the taskbar material per shell state: line-edits `%ProgramData%\WinRust\personal.txt` (preserving unknown keys) and `%APPDATA%\topbar-widgets.txt` (`desk.<name>` = on,locked,click,monitor,rx,ry,opacity,scale,shape,accent; old seven-field lines parse with defaults), writes verified by read-back, style broadcast so the topbar applies without restart |
| `gallery.rs` | the real-photo gallery on the Wallpaper page (`Row::Photos` cards like Templates, category cycle `Op::PhotoCat` incl. Koleksiku = downloaded): paint reads the background-built snapshot only (thumb paths, verified set, current picture); a click downloads that photo hash-verified off-thread, paints it, pins `@wallpaper` manual via `personal::note_manual_wallpaper`, changes no theme; `Cmd::PhotoPack` downloads all 24, `Cmd::PhotoCredits` opens the credit manifest |
| `live.rs` | video wallpapers from the Wallpaper Engine Workshop (played by `plugins/rs-wallpaper`) |
| `thumbs.rs` | the Personalization pictures (wallpaper preview, live-wallpaper frames): disk cache plus a helper copy of this exe (`--thumb`) that runs the shell thumbnail handler and GDI+ away from the window |
| `ext.rs`, `menu.rs` | proxy, VPN, disk cleanup; the right-click menu extensions |
| `startup.rs` | startup apps: Run keys and Startup folders, the StartupApproved on/off word |
| `extra.rs` | Notifications (real QUNS state), Accounts (token session detail: type/groups/admin state, local users with groups and last sign-in), Time & language (NTP/auto-zone read), Accessibility (high contrast, colour filters, mono audio, live captions), Gaming, Clipboard (cloud-sync switches), privacy ConsentStore switches (master + per-app camera/microphone/location for apps with a recorded choice), mouse/touchpad/printer rows, multitasking rows (snap/Alt+Tab/desktops), activation state (WMI, background) and Recovery (advanced startup via InitiateShutdownW boot-options after a second click; reset stays in Windows' page) |
| `guide_ui.rs` | the guided demo (`help-guide` switch gates it): a click-through highlight ring springs over the real Settings row/island/bar a step names, explanation card beside it, Try now opens the page or asks the island for its tab, honest note when there is no surface to open |
| `backup.rs` | old values before a change (`%APPDATA%\WinRust\settings-backup.txt`), restored by the uninstaller (allowlist in `common::journal::settings_restorable`, incl. the DNS/fast-startup/pause HKLM values) |

Row values are read when a page is built (`dynamic()`), never in paint: a hover/scroll animation
repaints at the display's rate, and the old paint-time reads (QueryDisplayConfig, COM endpoint
activation, registry, the live-wallpaper file) were the lag. `pages()` is titles only; the 4 s
timer re-reads only the pages that change by themselves. The Apps list and its icons are
read/extracted on a background thread (`load_apps_async`, result as `WM_APPS`, loading row
meanwhile); paint never extracts an icon, and an uninstall click starts its uninstaller in
the background, waits for it there, polls the entry for a grace period, then re-reads the
list by itself (`note_reload_apps`) — no full page re-read for the click itself. Menu and
startup switches flip their row in place instead of re-enumerating the registry. The four look pages (Theme, Wallpaper, Widgets, Taskbar & dock — the old Personalization page,
slug kept) are read in the background in stages (`load_pers_async`, `WM_PERS` with a generation:
skeleton, then everything but the live wallpapers, then the whole set; the rows on screen stay
until a stage lands). Theme is the one theme place (gallery incl. the no-theme/style-only card,
style, your colours, appearance, taskbar material, bar opacity once; save/export/import/reset
folded under Advanced); the interface language is on Time & language only. Its pictures are never decoded in paint either: paint looks in the memory cache
and draws a placeholder on a miss, `thumbs.rs` answers from the disk cache or the `--thumb`
helper (one file at a time, 8 s timeout, a hang or crash marks the file failed for a week and
the next file gets a fresh helper). Paint's other look data (theme gallery, colour circles,
editor preview, current style) is a snapshot the background stage builds and posts with
its rows (`look::build_snapshot`/`install_snapshot`; `refresh_snapshot` only after this
window itself changes the look); paint only looks it up, with a plain placeholder card
before the first stage. IDesktopWallpaper is never touched in this process either:
monitor ids, picture mode and per-display pictures go through a `--wallpaper` helper
copy (3 s timeout, cached ids, a changed answer re-reads the page), because the shell
object faulting in-process killed the window on every Personalization open (run107). Workshop `project.json` files are read by a
small bounded scanner in `live.rs`, never WinRT/COM in-process, and folder enumeration is
bounded with a shortened-list row when it cuts. Release builds abort on panic, so the
background reads are kept panic-free rather than relying on `catch_unwind`.

Paint shares one GDI+ graphics per frame (keyed by DC + clip, dropped before the DC), a 500 ms theme snapshot and cached text widths/animation state: no file, COM or display enumeration in paint. Sound paint and row building read only the worker's last state/snapshot; the meter timer
asks the worker (150 ms, coalesced, forced reads replace an older generation) and never
enumerates on the window thread. The routing factory is asked for by its known IIDs inside the `--audio-route` helper only
(IInspectable activation is refused on build 19041; GetIids is only ever called through an
IInspectable pointer, never an IUnknown one), and a fault there costs the helper. Bluetooth reads
are staged in the background (radio state first, no device enumeration without an adapter
or with Bluetooth off, then classic + LE paired devices merged with kind/battery when the
device reports them, connection states in parallel), cached a few seconds, with a
generation so a hung read is taken over instead of wedging the page; the 4 s timer does not
re-read Bluetooth at all without an adapter or with the radio off. The printer list on
that page is likewise background + cached (EnumPrinters can stall on an offline print
server). Scroll and hover repaint only the pane/region asked for (`rcPaint`); the scroll
fast path (band blit) is not cancelled by sidebar hover, and content hover is suppressed
while the wheel is fresh so it cannot cancel it either; the periodic refresh waits out a
recent wheel. Paint frames are measured (avg/worst/fast-scroll) into
`%APPDATA%\WinRust\settings-paint.txt`, and `crashnote.rs` keeps the last page/stage in
`settings-last.txt` beside it. Paint never blocks on DwmFlush.

A page that has no own implementation opens Windows' Settings page (`common::settings`), which works only while Explorer is the shell.
