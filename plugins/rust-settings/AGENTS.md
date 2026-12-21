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
| `display.rs` | resolution, refresh rate, orientation, scale, HDR, night light |
| `audio.rs` | volume, mute, device lists, the custom volume mixer (per-app slider/mute/meter on every output device, per-app output choice via the GUID-validated undocumented AudioPolicyConfig factory; unknown GUID = routing unavailable, never called) |
| `net.rs`, `wifi.rs`, `hotspot.rs`, `bt.rs` | adapters, WLAN API, mobile hotspot, Bluetooth and airplane mode |
| `power.rs` | battery, power plan, drive space |
| `security.rs`, `wu.rs` | Security Center and Defender; Windows Update Agent |
| `live.rs` | video wallpapers from the Wallpaper Engine Workshop (played by `plugins/rs-wallpaper`) |
| `thumbs.rs` | the Personalization pictures (wallpaper preview, live-wallpaper frames): disk cache plus a helper copy of this exe (`--thumb`) that runs the shell thumbnail handler and GDI+ away from the window |
| `ext.rs`, `menu.rs` | proxy, VPN, disk cleanup; the right-click menu extensions |
| `startup.rs` | startup apps: Run keys and Startup folders, the StartupApproved on/off word |
| `extra.rs` | Notifications (real QUNS state), Accounts (local users), Time & language (NTP/auto-zone read), Accessibility (high-contrast switch), Gaming, Clipboard (cloud-sync switches), privacy ConsentStore switches, mouse/printer rows |
| `backup.rs` | old HKCU values before a change (`%APPDATA%\WinRust\settings-backup.txt`), restored by the uninstaller |

Row values are read when a page is built (`dynamic()`), never in paint: a hover/scroll animation
repaints at the display's rate, and the old paint-time reads (QueryDisplayConfig, COM endpoint
activation, registry, the live-wallpaper file) were the lag. `pages()` is titles only; the 4 s
timer re-reads only the pages that change by themselves. The Apps list and its icons are
read/extracted on a background thread (`load_apps_async`, result as `WM_APPS`, loading row
meanwhile); paint never extracts an icon, and an uninstall click starts its uninstaller in
the background, waits for it there, polls the entry for a grace period, then re-reads the
list by itself (`note_reload_apps`) — no full page re-read for the click itself. Menu and
startup switches flip their row in place instead of re-enumerating the registry. Personalization
is read in the background in stages (`load_pers_async`, `WM_PERS` with a generation: skeleton,
then everything but the live wallpapers, then the whole page; the rows on screen stay until a
stage lands). Its pictures are never decoded in paint either: paint looks in the memory cache
and draws a placeholder on a miss, `thumbs.rs` answers from the disk cache or the `--thumb`
helper (one file at a time, 8 s timeout, a hang or crash marks the file failed for a week and
the next file gets a fresh helper).

A page that has no own implementation opens Windows' Settings page (`common::settings`), which works only while Explorer is the shell.
