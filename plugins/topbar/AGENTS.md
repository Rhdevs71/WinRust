# topbar

The taskbar replacement. `main.rs` holds types, shared state, the window procedure and `main`; `fly.rs` is the flyouts (Start, Wi-Fi, volume, calendar). Do not start the bar to try a change unless asked: it hides the Windows taskbar. Test with `scripts\check.ps1 -p topbar`. The bar runs elevated and Settings does not, so `main` lets the style broadcast through UIPI (`style::allow_broadcast`, like the shortcuts one) and the 1 s timer also polls `personal_ui::look_changed()` as a fallback; `shared.rs` pre-creates every shared look file with its no-file meaning and grants Users write, so an unelevated Settings can always write a preset's style/side instead of half-applying it.

| File under `src/` | What |
|---|---|
| `activate.rs` | bringing a window to the front, opening and closing apps. |
| `alt_order.rs` | Alt+Tab order for the switcher |
| `anim.rs` | easing, hover and press animation, the bar sliding in and out. |
| `app_icon.rs` | The app-icon size rule, kept free of Windows calls so it can be tested on any host. |
| `appmenu.rs` | the right click menu of a button and moving the bar between monitors. |
| `apps.rs` | programs, shortcuts, package ids and their icons. |
| `buttons.rs` | the window list, the buttons, their order, layout and hit testing. |
| `clip.rs` | Win+Shift+S: interactive snip overlay (Region/Window/Full), inline annotations (Pen/Box/Arrow/Blur), Pin, Edit, Save, Copy. |
| `clip/ui.rs` | Pure layout, hit-testing, and geometry for the snip overlay (host-tested). |
| `clock.rs` | clock texts, their settings, and the Discord badge. |
| `discord.rs` | Discord's unread count, read from its window title ("(3) Discord \| Friends"). Under Explorer the app's own ove |
| `emoji.rs` | Win+. / Win+; without Explorer (#581): borderless Windows 11 Fluent emoji & symbol picker. Captures the foregr |
| `emoji_data.rs` | Generated from Unicode emoji-test.txt (fully-qualified, base emojis). |
| `events.rs` | window events and the keyboard hook helpers. |
| `file_manager.rs` | The old File Explorer shortcut and the default Rust shortcut are aliases only while Rust Explorer handles fold |
| `fit.rs` | how long the bar must be to fit its buttons (pure, tested) |
| `fly.rs` | Own flyouts instead of the stock Windows ones: Start (search + all apps + power), Wi-Fi, volume, battery (+ br |
| `fly/appicons.rs` | loading icons of the Start list in the background. |
| `fly/calendar.rs` | the month grid and reminders. |
| `fly/draw.rs` | drawing the flyouts. |
| `fly/menus.rs` | context menus and the output device list. |
| `fly/mixer.rs` | the volume mixer flyout (right click on the speaker): outputs + one slider/mute/meter per app, read in the background. |
| `fly/radio.rs` | Wi-Fi networks, the radio and brightness. |
| `fly/start.rs` | Start: the app list, groups, search scoring and pins. |
| `fly/start_pins_ui.rs` | Start pinned-page layout, drag-and-drop, open group overlay, and inline group rename. |
| `fly/tiles.rs` | the quick settings tiles, sliders and the media card. |
| `fullscreen.rs` | getting out of the way of full screen windows. |
| `gesture.rs` | three-finger touchpad swipes: which gesture a stream of contacts is, and whether Windows' setting leaves it to the bar (pure, tested). |
| `geometry.rs` | where the bar and its parts go: sides, floating mode, DPI scaling and widths. Taskbar type (Fokus 1C, `taskbar-type` in personal.txt): `mac_dock()` is Style::Mac + bottom + type A alone (the icon shelf); type B is the wide floating pill and type C the full strip, both on the normal layout with the complete right group (Search/tray/language/wifi/volume/battery/bell/clock); Glass is Style::Normal strip. `menu_bar_shown()` (its own switch, no top/side bar) drives the reserved top strip, the tray host rect and tray popup direction — never the style. |
| `grouping.rs` | Which taskbar buttons windows share. One button per app, but a generic host process (Store apps in Application |
| `hist.rs` | Win+V without Explorer (#171): the bar listens to the clipboard and keeps the last texts copied; Win+V lists t |
| `icon_contrast.rs` | readable variants of tray and app icons |
| `island.rs` | the Dynamic Island, a pill (or a notch hanging from the top edge) in the middle of the top of the primary screen: HUD flashes, expanded music/clock + buttons, and live activities by priority (work in progress — explorer file job from `%APPDATA%\WinRust\island-filejob.txt`, TeleDrive transfer from `island-activity.txt` beside it, growing Downloads partial — > timer > auto backup > music > last notification > Windows update waiting for a restart > system warning) in the compact pill (percent, or a moving loading segment while unknown) and as a clickable strip (max 7 rows, each opening its source) under the expanded island; file jobs/backup follow the transfer show switch, the update the system one, and a hidden source is not even read; island options reload live via `options::reload_island_opts` on the style broadcast (`personal_ui::tick`); the `island_*` personalisation fields are snapshotted via `personal_ui::cfg()` into `Prefs` (position/size/material/colour/animation/expression face/show switches/priority preset/fullscreen/maximized/strip click, all defaulting to the old behaviour; size scales through this module's own `sc()`) |
| `lang.rs` | the keyboard layout button |
| `launch.rs` | starting our other programs and media keys. |
| `link.rs` | Which network icon the bar shows: the connection in use, not just any adapter that happens to be connected. Pu |
| `notif.rs` | The notifications under the calendar (#126): Windows keeps them, UserNotificationListener reads and dismisses |
| `options.rs` | the settings files and use counters. |
| `paint.rs` | drawing the bar. |
| `vecicon.rs` | the bar's own vector icons (HUD flashes, live activities, battery, volume OSD/bar speaker, bell, cable, record): drawn shapes at one stroke weight, never the icon font or emoji. |
| `retro.rs` | the retro templates' bar painter (Meadow/Teal/Sunset from `retro-*` personal.txt keys): bar gradient + bevel, Start plate with its word (layout widens Start, hit-testing follows), sunken clock plate; off by absence, cached 1 s. |
| `personal_ui.rs` | personalisation wiring (scheduled theme, mood profile, wallpaper accent, configurable hot corners, panic, macOS/widget switches, taskbar material per shell state): opt-in via `%ProgramData%\WinRust\personal.txt`, reloaded on the style broadcast and by mtime every 5 s. |
| `mac.rs` | the type-A macOS dock paint/layout: icons only (Start, apps, stacks, opt-in extras), centred as one shelf — no Search/Task View/tray/status/clock cells (the menu bar owns them); stacks exist only in type A (`stack_folders` is empty in B/C, the switch is honestly inert there); `bell_tick()` counts notifications wherever the bell is painted (menu bar, pill, strip, Glass); magnification is one time-damped state (pointer + strength + window height) in `spread()`/`dock_cells()`, never per-frame fractions — cells, icons and shelf settle as one motion; `inplace_tick()` feeds the same state for enlarge-in-place on a plain Windows bar (labelled cells pass their icon slot as pitch, label slides by the growth). |
| `macui.rs` | macOS surfaces (menu bar, Mission Control, Launchpad, Spotlight, Stage Manager strip, dock stacks, genie): every surface follows its own personal.txt switch alone in every style/type (cfg 0 = no menu, no Mission/Launchpad/Spotlight — the Glass leak); the menu bar's right end carries tray/bell/language/wifi/volume/battery (drawn vector icons + percent)/clock, language click switches layout, status opens Quick dropping from under the menu bar; menu paint and click share one fresh `menu_layout()` (never cached paint rects) and clicks trace via `liquid::note`; windows hide over fullscreen. |
| `pinmatch.rs` | Which pin a window belongs to: the rule that puts a window on a pinned button, kept apart from the Win32 code |
| `pins.rs` | pinned apps: load, pin, unpin, drop a file on the bar. |
| `placement.rs` | the work area and how windows fit around the bar. |
| `popups.rs` | the small flyout popup and the hover tooltips. |
| `power.rs` | the power button, its menus and the keys in front of the pins. |
| `preview_material.rs` | Per-pixel background for the two window preview popups. A normal DWM window, rather than a layered window, kee |
| `quick.rs` | the quick settings states and switches |
| `rem.rs` | Reminders of the calendar flyout: added for a day with "HH:MM text", kept in `%APPDATA%\topbar-reminders.txt` |
| `run.rs` | the keyboard hook and the Win-key shortcuts |
| `second.rs` | a bar on every other monitor (#124), like Windows 11's: Start, the same pins and windows, the clock, and the t |
| `settings.rs` | the bar's settings window (the gear, "Bar settings" in the bar's right-click menu): sections on the left, the |
| `shot.rs` | PrtSc screenshots without Explorer |
| `record.rs` | built-in screen recorder (island Tools Start/Stop, REC pill activity, strip row stops it): GDI capture of the primary screen + cursor, GDI+ JPEG frames into an MJPEG AVI (`winrust_common::record`), no audio, `island-record-fps/-width/-quality/-dir` in personal.txt (default 15 fps, ≤1280 px, Videos\WinRust), 2 h / ~1.9 GB self-stop with the file finalised. The island volume/brightness HUD defers to the Windows flyout when Explorer is up (`island-hud=auto|island|system`, rule + research in `winrust_common::hud`): no supported API/policy suppresses the shell HUD, so ours stays quiet instead; no Explorer = island flashes as before. |
| `slider.rs` | The quick-panel sliders' arithmetic, on its own so the rules can be tested without Windows. / The brightness a |
| `snap.rs` | snapping, sticking and tiling windows. |
| `snip.rs` | which capture hotkey the bar takes for itself |
| `start_pins.rs` | Start menu Pinned Start Apps and Pinned Groups: pure data model, persistence, and drop-zone math (tested on the host). |
| `status.rs` | volume, battery, network and other status readings |
| `switcher.rs` | the Alt+Tab grid. |
| `taskbar.rs` | hiding the stock Windows taskbar and bringing it back. |
| `thumbs.rs` | window cards with live DWM previews: the Alt+Tab grid and the previews above an app button (#92). |
| `touchpad.rs` | the precision touchpad's contacts through Raw Input, put together into frames for `gesture.rs`; acts on a recognized swipe. |
| `tray.rs` | the tray host and its icons |
| `tray_icon.rs` | The rule for a tray icon update (NIF_ICON), kept free of Windows types so it can be tested on any host. |
| `dock_widgets.rs` | countdown + habit pills and the wallpaper glow beside the dock icons (mac dock, floating pill, normal bar, second bars and stacked on vertical left/right bars above the tray (hidden when the free length is too short, popup opens inward) per `dock-display` all/primary/others; pill size S/M/L `dock-pill-size`; click opens a glass detail popup — all countdowns, habit week/streak/30-day history, habit rows toggle today, the pill ring still checks in at once — right-click opens Settings Widgets page; brain in `winrust_common::dock_widgets`, `dock-*` personal.txt keys, all default off, glow sampling only while on and cached by wallpaper stamp) |
| `morphbar.rs` | the morphing widget bar (`dock-morph=1`, off = no window/timer): corner frosted pill morphs damped into a full-width tile bar with profile tabs (Default/Work/+ custom, per-profile tiles + countdown/habit selection in `dock-profiles`), music/drink-water ring/day ring/weather/dot-matrix clock/volume (click opens the mixer flyout)/counter/countdown/habit/wallpapers tiles reusing island/widget data, habit calendar popover (month grid, x/days, today-only toggle), wallpapers popover (local folder categories, thumbnail grid decoded in a `topbar --thumb` helper process with 8 s timeout and the shared disk cache — paint never decodes, click applies, no fetching); brain in `winrust_common::dock_widgets`. |
| `dictation.rs` | live dictation from the island Control tab: Windows.Media.SpeechRecognition continuous session on its own thread, hypotheses paint the row, finals are typed (SendInput unicode, clipboard paste past 400 chars with restore) into the focused app; Settings `dictation` toggle off = no mic/recogniser and stops a live session, honest consent/language/mic/network reasons, Win+H hand-over only with consent already given |
| `desk.rs` | desktop widget cards behind the icons when locked: the twelve classic cards (analog/digital clock, calendar, weather, system, disk, network, music, agenda, photo, countdown, note) plus eight drawn scene cards (sun/moon by the hour, vinyl that spins with the music, CPU/RAM orbit, polaroid on the photo folder, a plant that grows by the day, aquarium, countdown rocket, living weather); all twenty follow personal.txt switches and per-card scale (70–150%), shape (rounded/pill/square/round) and accent (theme/blue/pink/green/amber/violet/mono) from the choices file. |
| `weather.rs` | Open-Meteo over WinHTTP, half-hour cache, stale marking; automatic location opt-in (`weather-auto=1`, Windows Geolocator permission, typed place wins). |
| `decl.rs` | third-party declarative widgets (`.wrwidget` text only, no command/network), master + per-widget allowance, off by default. |
| `widgetcfg.rs` | widget choices/order/placement text file: pure, tested. |
| `widgets.rs` | widgets: the built-in processor and memory ones (#205) and the mods'. The `widget` blocks of the mods run in r |
| `wmi.rs` | WMI over COM: what used to be a PowerShell `Get-CimInstance` (~0.5 s and a new process per call). / Connects t |
| `perf.rs` | measurement logging hooks: bar/island/dock frame spans + process CPU, recorded only while `perf-log=1` (Settings), flushed to the capped `%LOCALAPPDATA%\WinRust\perf.log` + summary Settings reads; off is one atomic load, no clock/file |
| `diff_view.rs` | the agent permission diff whole (all lines, coloured, scrollable) in its own window from the island Tools Diff button; Allow/Always/Deny stay on the island |
| `workarea.rs` | The strip the bar reserves on a monitor: pure geometry, kept apart from the Win32 code so it also compiles and |
