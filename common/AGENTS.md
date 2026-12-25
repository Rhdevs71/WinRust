# common (`winrust-common`)

Code shared by every program and by the installer. Look here before writing a helper: process, registry, service, window, search and
MFT code usually exists. Test with `scripts\check.ps1 -p winrust-common`.

Use it with `#[macro_use] extern crate winrust_common;` at the crate root.

## Texts

- `t!(ru, en, ja: .., pt: .., zh: .., ..)` is a text in the current language; `tf!` is `format!` with the same arms (checked at compile time).
  A language without its arm shows English.
- Languages: en, ru, ja, pt, zh, cs, es, de, fr, tr, zh-TW (`tw:`), ko, id (Indonesian; texts without `id:` show English, the word clock and free-widget rows speak it in full). The list is `Lang` in `src/lib.rs`; the choice is in `%ProgramData%\WinRust\lang.txt`.
- `lang!()` and `en!()` return Russian under `cfg!(test)`, so unit tests keep Russian expectations. Use them, not `lang()`, in code that has tests.
- Static tables of texts go through `tables.rs` (keyed by the English text).

## Modules

| File under `src/` | What |
|---|---|
| `lib.rs` | language switch, macros, `utf8_console`, shared small helpers |
| `style.rs`, `style/` | the UI style all programs share (`style.txt`), the "style changed" message, Windows-looks colours |
| `personal.rs` | personalisation model (`personal.txt`): widgets, macOS surfaces, hot corners, taskbar material per shell state, taskbar structure apart from material (`TaskbarType` / `taskbar-type`: a dock+menu, b wide floating dock, c full strip; no key reads as a, the legacy Mac shape), one-click macOS/Windows shell presets (`macos_preset_pairs` = type a / `windows_preset_pairs` = type c / `classify_preset`, Mixed when half-applied); tolerant key=value, unknown keys ignored, defaults off |
| `theme_file.rs` | one-file `.wrtheme` themes (tolerant parser, built-ins as data, user themes in `themes/`, active theme in `theme.txt`); `style::pal()` lays it over the style |
| `icons.rs` | window icons by variant (flat/glass/bevel resources) and the user's own PNGs in `icons/` (cached, non-blocking) |
| `shortcuts.rs` | centralized keyboard shortcut registry (`%APPDATA%\WinRust\shortcuts.txt`), `get`/`cached`/`reload`, conflict checks; doc comment lists intentionally excluded actions and tools. Guide: `docs/agents/shortcuts.md` |
| `reg.rs`, `svc.rs`, `proc.rs` | registry, services, processes without starting `reg.exe` / `sc.exe` / PowerShell |
| `journal.rs` | format of the installer's change journal (old value first); pure, with tests |
| `mft.rs`, `mft_runs.rs` | NTFS MFT reader and data-run decoding (rust-search, wiztree, rs-du) |
| `search.rs`, `content.rs`, `extract.rs` | client of the rust-search pipe, search inside files, text extraction |
| `launch.rs`, `settings.rs`, `power.rs`, `desktop.rs`, `fg.rs`, `place.rs` | shell-less versions of what Explorer normally does |
| `window_list.rs`, `bar_displays.rs` | which windows and displays the bar and Alt+Tab use (pure rules) |
| `files.rs`, `wallpaper.rs` | file-manager commands subset, the desktop wallpaper bitmap |
| `wallpaper_gallery.rs` | the 24 real-photo wallpapers (Wikimedia Commons CC0/CC BY/CC BY-SA, credit+licence+source per photo in the manifest): bundled 480 px thumbnails (`data/wallpaper-thumbs/`), the optional 1920 px package downloaded per photo or whole into `%APPDATA%\WinRust\wallpapers\photos\` with size+SHA-256 verification before apply, offline once verified, `manifest.txt` credits beside them; theme on a card is a recommendation only, the caller pins a pick user-owned |
| `mods.rs` | `.txt` mods (see `mods/README.md`) |
| `mem.rs`, `eco.rs`, `audio.rs`, `utf16.rs` | memory lists, efficiency mode, Core Audio (feature `audio`), UTF-16 rules |
| `dwrite.rs` | shared DirectWrite + Direct2D text rendering and measurement onto GDI DCs (feature `dwrite`), with GDI fallback |
| `dictation.rs` | pure live-dictation model: `dictation`/`dictation-lang` personal.txt keys (off by default), the 13 UI languages to BCP-47, session state machine, honest fallback reasons (consent/language/mic/network), transcript insert plan (unicode keys vs clipboard paste); the recogniser wiring is topbar `dictation.rs` |
| `record.rs`, `hud.rs` | pure rules for the island recorder (personal.txt keys, size cap, MJPEG AVI writer — no encoder crate in the workspace, GDI+ JPEG is the frame codec; limits stated in the UI) and for who shows the volume/brightness HUD (Windows flyout cannot be suppressed by any supported API/policy; `island-hud` defers ours instead) |

## Rules

- Keep modules free of window and program state: they are used by several exes.
- Logic with no Windows call stays pure and gets a test in the same file.
- A new public module is added to `src/lib.rs`; a Cargo feature is used only when a dependency is heavy (`audio`).
