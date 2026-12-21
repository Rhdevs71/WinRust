//! rust-settings: clicks, navigation and running commands.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) static MAIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The row under client y (device px), None above the rows or past the last one.
pub(super) fn row_at_scrolled(a: &App, y: i32) -> Option<usize> {
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    if y < p(ROWS_TOP - 8) {
        return None;
    }
    let rows = &a.pages.get(a.page)?.rows;
    row_at(y + p(a.scroll), p(ROWS_TOP), p(ROW_H), rows.len())
}

pub(super) fn click(x: i32, y: i32, cw: i32) -> Option<Act> {
    APP.with_borrow(|a| {
        let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
        if a.home {
            return None; // tiles open on button release, see `release_tile`
        }
        let b = home::back_rect(cw, a.dpi);
        if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
            return Some(Act::Home);
        }
        if a.page == SECURITY_PAGE && security::is_home() {
            return security::card_at(cw, a.dpi, a.scroll, x, y).map(Act::SecCard);
        }
        let rows = &a.pages.get(a.page)?.rows;
        match rows.get(row_at_scrolled(a, y)?)? {
            Row::Cycle(_, _, op) if listed(*op) => Some(Act::Pick(*op, row_at_scrolled(a, y)?)),
            Row::Cycle(_, _, op) => Some(Act::Do(*op)),
            Row::Slider(_, src) => {
                let (l, r) = track(cw, a.dpi);
                (x >= l - p(12) && x <= r + p(12)).then(|| Act::Volume(slider_value(x, l, r), *src))
            }
            Row::Item(_, _, cmd) => Some(Act::Cmd(cmd.clone())),
            Row::Arrange(_) => Some(Act::Arr(x, y)),
            Row::Styles(k) => Some(Act::Gallery(x, *k)),
            Row::Themes(k) => Some(Act::ThemeGallery(x, *k)),
            Row::Swatches(_) => Some(Act::Swatch(x)),
            Row::Preview(_) | Row::ThemePreview(_) => None,
            Row::Toggle { key, name, on_when, on, .. } => Some(Act::Flip(key.clone(), name, if *on { 1 - on_when } else { *on_when })),
            Row::Wifi(n, _) => Some(Act::Wifi(n.clone())),
            Row::Menu(e) => Some(Act::Menu(e.clsid.clone(), !e.on)),
            Row::Startup(e) => Some(Act::Startup(e.clone())),
            Row::Optional(id, ..) => Some(Act::Cmd(Cmd::PickUpdate(id.clone()))),
            Row::Adapter(ad, _) => Some(Act::Adapter(ad.name.clone())),
            Row::Switch(_, _, op) => Some(Act::Do(*op)),
            Row::Info(..) | Row::Header(_) => None,
        }
    })
}

/// Ends the confirmation of a display change: `keep` saves the mode, otherwise the saved one comes back.
pub(super) unsafe fn finish_confirm(hwnd: HWND, keep: bool) {
    unsafe {
        KillTimer(hwnd, 1);
        APP.with_borrow_mut(|a| a.pending = 0);
        if keep {
            display::keep_scale();
        }
        match (keep, display::current()) {
            (true, Some(m)) => {
                display::apply(m, true);
            }
            _ => display::revert(),
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The rows that act on a click (the others open a list, see `choose`).
pub(super) unsafe fn display_or_mute(_hwnd: HWND, op: Op) {
    match op {
        Op::Mute => audio::set_mute(false, !audio::muted(false).unwrap_or(false)),
        Op::MicMute => audio::set_mute(true, !audio::muted(true).unwrap_or(false)),
        Op::AppMute(pid, dev) => audio::set_app_mute(pid, dev, !audio::app_muted(pid, dev).unwrap_or(false)),
        Op::Primary => drop(display::make_primary()),
        Op::BarHere => {
            // the topbar reads the list once a second
            if let (Some(key), Some(on)) = (display::selected_key(), bar_here_on()) {
                let _ = winrust_common::bar_displays::set_hidden(&key, on);
            }
            bar_here_changed();
        }
        Op::Hdr => {
            if let Some(on) = display::hdr() {
                display::set_hdr(!on);
            }
        }
        Op::Bt => {
            if let Some(on) = bt::state().bt {
                bt::set_bluetooth(!on, ping);
            }
        }
        Op::Air => {
            if let Some(on) = bt::state().air {
                bt::set_airplane(!on, ping);
            }
        }
        Op::Hot => {
            if let Some(on) = hotspot::state().on {
                hotspot::set(!on, ping);
            }
        }
        Op::LiveScreen | Op::LiveVolume | Op::LiveSpeed | Op::LiveFit | Op::LivePause | Op::LivePlaylist | Op::LiveInterval | Op::LiveShuffle | Op::LiveFavOnly | Op::LiveParticles | Op::LiveParallax | Op::LiveClock | Op::LiveAudio => live::change(op),
        Op::GameMode | Op::GameOverlay | Op::GameCapture | Op::ClipHistory | Op::AnimFx | Op::StickyKeys | Op::FilterKeys | Op::Contrast | Op::GameBgRecord | Op::ClipCloud | Op::ClipCloudAuto | Op::Privacy(_) | Op::MouseSwap => extra::toggle(op),
        Op::FwDomain | Op::FwPrivate | Op::FwPublic | Op::SmartScreen | Op::Pua | Op::EdgeSmartScreen | Op::EdgePua | Op::Cfa | Op::MemoryIntegrity => security::toggle(op),
        Op::HotName => unsafe { open_prompt(_hwnd, Prompt::HotName) },
        Op::HotPass => unsafe { open_prompt(_hwnd, Prompt::HotPass) },
        Op::Proxy => unsafe { open_prompt(_hwnd, Prompt::Proxy(false)) },
        Op::Pac => unsafe { open_prompt(_hwnd, Prompt::Proxy(true)) },
        Op::WinRustAutoUpdate => {
            if let Some(on) = winrust_autoupdate_on() {
                set_winrust_autoupdate(!on);
            }
        }
        _ => {}
    }
}

/// Asks the window (from any thread) to read the page again.
pub(super) fn ping() {
    unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_REFRESH, 0, 0) };
}

/// Shows `s` in the bottom bar and reads the page again (from any thread).
pub(super) fn note(s: String) {
    let b = Box::into_raw(Box::new(s));
    if unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_NOTE, 0, b as isize) } == 0 {
        drop(unsafe { Box::from_raw(b) });
    }
}

/// Reads the installed programs (three registry hives, an icon file check per program) and
/// extracts their icons on a background thread: doing either on the UI thread froze the
/// window when the Apps page opened and again while its first rows painted. The page shows
/// a loading row meanwhile; the result arrives as WM_APPS.
pub(super) fn load_apps_async() {
    let job = APP.with_borrow_mut(|a| {
        if a.apps_loading {
            return None;
        }
        a.apps_loading = true;
        a.apps_gen += 1;
        Some((a.apps_gen, 24 * a.dpi.max(96) / 96))
    });
    let Some((generation, px)) = job else { return };
    std::thread::spawn(move || {
        let list = ext::programs();
        draw::preload_program_icons(&list, px);
        let b = Box::into_raw(Box::new((generation, list)));
        if unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_APPS, 0, b as isize) } == 0 {
            drop(unsafe { Box::from_raw(b) });
        }
    });
}

/// Reads the rows of the page on screen again (not while a list is open or something is being dragged). The rows are read
/// outside the borrow of the state: the Win32/COM calls that read them can run the window procedure (STA message pumping).
pub(super) unsafe fn refresh_page(hwnd: HWND) {
    unsafe {
        let (page, busy, mut apps) = APP.with_borrow_mut(|a| (a.page, a.pick.is_some() || a.drag.is_some() || a.arr.is_some(), a.apps.take()));
        if page == APPS_PAGE && apps.is_none() {
            load_apps_async(); // the rows below are the loading row until WM_APPS lands
        }
        let (rows, layout) = if busy { (None, None) } else { (dynamic(page, &mut apps), (page == 0).then(display::layout)) };
        APP.with_borrow_mut(|a| {
            a.apps = apps;
            if let Some(l) = layout {
                a.layout = l;
            }
            if let Some(rows) = rows {
                if let Some(p) = a.pages.get_mut(page) {
                    if page == SECURITY_PAGE {
                        p.title = security::page_title();
                    }
                    p.rows = rows;
                }
                a.hover = a.hover.filter(|&i| a.pages.get(a.page).is_some_and(|p| i < p.rows.len()));
            }
        });
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Opens page `i` (the pages that change by themselves are read fresh).
pub(super) unsafe fn goto(hwnd: HWND, i: usize) {
    unsafe {
        close_prompt(hwnd);
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() {
            SetFocus(hwnd);
            DestroyWindow(search);
        }
        APP.with_borrow_mut(|a| {
            (a.pick, a.armed, a.focus) = (None, None, None);
            (a.page, a.scroll, a.hover, a.home) = (i, 0, None, false);
            a.app_query.clear();
            a.nav_query.clear();
            if let Some(id) = winrust_common::settings_nav::legacy_page(i) {
                a.cat = Some(id.category()); // Back from the page lands on its category
                a.history.record_open(id);
                nav::save_history(&a.history);
            }
            if i == APPS_PAGE {
                a.apps = None; // read the programs again (in the background, see load_apps_async)
                rows::forget_default_apps();
            }
            if i == SECURITY_PAGE {
                security::close_view();
                security::forget();
            }
        });
        match i {
            APPS_PAGE => open_app_search(hwnd),
            NET_PAGE => {
                wifi::scan();
                hotspot::refresh(ping);
            }
            BT_PAGE => bt::refresh(ping),
            1 => { SetTimer(hwnd, 5, 150, None); } // volume-mixer meters (stops itself off the page)
            2 => {
                if ext::TEMP_BYTES.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX {
                    ext::measure_temp(ping);
                }
                ext::measure_bin(ping);
            }
            _ => {}
        }
        home::FX.with_borrow_mut(|f| f.enter(None));
        refresh_page(hwnd);
    }
}

/// Grows the page into view from the tile that was clicked (its centre).
pub(super) unsafe fn open_tile_at(hwnd: HWND, i: usize, at: Option<(i32, i32)>) {
    unsafe {
        goto(hwnd, i);
        home::FX.with_borrow_mut(|f| f.enter(Some((i, true, at))));
    }
}

/// A tile of the home / category / search view was chosen.
pub(super) unsafe fn activate_tile(hwnd: HWND, idx: usize) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let chosen = APP.with_borrow(|a| {
            let tile = a.nav_tiles.get(idx)?;
            let rect = nav::layout(&a.nav_tiles, rc.right, a.dpi).0.get(idx).copied()?;
            let p = |v: i32| v * a.dpi / 96;
            let cy = match tile.kind {
                nav::TileKind::Page | nav::TileKind::Category => rect.top + p(48),
                _ => (rect.top + rect.bottom) / 2,
            };
            Some((tile.kind, tile.category, tile.legacy, ((rect.left + rect.right) / 2, cy - a.scroll * a.dpi / 96)))
        });
        match chosen {
            Some((nav::TileKind::Category, Some(cat), _, _)) => enter_category(hwnd, cat),
            Some((_, _, Some(page), at)) => open_tile_at(hwnd, page, Some(at)),
            _ => {}
        }
    }
}

/// The button came up: the tile it went down on opens, unless the pointer left it.
pub(super) unsafe fn release_tile(hwnd: HWND, lp: LPARAM) {
    unsafe {
        let Some(i) = home::FX.with_borrow_mut(|f| {
            let i = f.pressed;
            f.release();
            i
        }) else { return };
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        if tile_under(rc.right, (lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32) == Some(i) {
            activate_tile(hwnd, i);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) fn tile_under(cw: i32, x: i32, y: i32) -> Option<usize> {
    APP.with_borrow(|a| if a.home { nav::tile_at(a, cw, x, y) } else { None })
}

/// The search edit of the home views, created when it is not there yet.
unsafe fn ensure_nav_search(hwnd: HWND) {
    unsafe {
        if GetDlgItem(hwnd, APP_SEARCH).is_null() {
            open_app_search(hwnd);
        }
    }
}

unsafe fn clear_nav_search(hwnd: HWND) {
    unsafe {
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() && GetWindowTextLengthW(search) > 0 {
            SetWindowTextW(search, wide("").as_ptr()); // EN_CHANGE rebuilds the view
        }
    }
}

/// One category's page tiles, from the home tiles or a search.
pub(super) unsafe fn enter_category(hwnd: HWND, cat: nav::Category) {
    unsafe {
        APP.with_borrow_mut(|a| {
            (a.home, a.cat, a.scroll, a.hover, a.focus) = (true, Some(cat), 0, None, None);
            a.nav_query.clear();
            nav::rebuild(a);
        });
        clear_nav_search(hwnd);
        ensure_nav_search(hwnd);
        home::FX.with_borrow_mut(|f| f.enter(None));
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The dashboard home: fresh readings, favorites/recents, the categories.
pub(super) unsafe fn enter_home(hwnd: HWND) {
    unsafe {
        APP.with_borrow_mut(|a| {
            (a.home, a.cat, a.scroll, a.hover, a.focus) = (true, None, 0, None, None);
            a.nav_query.clear();
            nav::rebuild(a);
        });
        clear_nav_search(hwnd);
        ensure_nav_search(hwnd);
        refresh_dashboard(hwnd);
        home::FX.with_borrow_mut(|f| f.enter(None));
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Reads the dashboard values again (outside paint) and rebuilds the home
/// tiles when they are what is on screen.
pub(super) unsafe fn refresh_dashboard(hwnd: HWND) {
    unsafe {
        let dash = nav::read_dashboard(); // WLAN / registry / cache reads: not under the borrow
        APP.with_borrow_mut(|a| {
            a.dash = Some(dash);
            if a.home && a.cat.is_none() && a.nav_query.trim().is_empty() {
                nav::rebuild(a);
            }
        });
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The star of a page tile, or a right click on a page / chip tile.
pub(super) unsafe fn toggle_favorite(hwnd: HWND, idx: usize) {
    unsafe {
        APP.with_borrow_mut(|a| {
            if let Some(id) = a.nav_tiles.get(idx).and_then(|t| t.page) {
                a.history.toggle_favorite(id);
                nav::save_history(&a.history);
                nav::rebuild(a);
            }
        });
        clamp_scroll(hwnd, 0);
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) unsafe fn nav_right_click(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        if let Some(idx) = tile_under(rc.right, x, y) {
            let page_tile = APP.with_borrow(|a| a.nav_tiles.get(idx).is_some_and(|t| matches!(t.kind, nav::TileKind::Page | nav::TileKind::Chip)));
            if page_tile {
                toggle_favorite(hwnd, idx);
            }
        }
    }
}

/// Back one level: a Security sub-page to its cards, a page to its category
/// (the cube glues back into its tile there), a category to the home.
pub(super) unsafe fn go_back(hwnd: HWND) {
    unsafe {
        if APP.with_borrow(|a| !a.home && a.page == SECURITY_PAGE) && !security::is_home() {
            security::close_view();
            APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
            refresh_page(hwnd);
            InvalidateRect(hwnd, null(), 0);
            return;
        }
        if APP.with_borrow(|a| a.home) {
            if APP.with_borrow(|a| a.cat.is_some()) {
                enter_home(hwnd);
            }
            return;
        }
        close_prompt(hwnd);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (from, at) = APP.with_borrow_mut(|a| {
            (a.pick, a.armed) = (None, None);
            (a.scroll, a.hover, a.home) = (0, None, true);
            a.app_query.clear();
            a.nav_query.clear();
            if let Some(id) = winrust_common::settings_nav::legacy_page(a.page) {
                a.cat = Some(id.category());
            }
            nav::rebuild(a);
            let at = nav::layout(&a.nav_tiles, rc.right, a.dpi).0.iter().zip(&a.nav_tiles)
                .find(|(_, t)| t.kind == nav::TileKind::Page && t.legacy == Some(a.page))
                .map(|(r, _)| ((r.left + r.right) / 2, r.top + 48 * a.dpi / 96));
            (a.page, at)
        });
        ensure_nav_search(hwnd);
        home::FX.with_borrow_mut(|f| f.enter(at.map(|at| (from, false, Some(at)))));
        InvalidateRect(hwnd, null(), 0);
    }
}

pub(super) fn once_more(label: &str) -> bool {
    APP.with_borrow_mut(|a| {
        let again = a.armed.as_deref() == Some(label);
        a.armed = if again { None } else { Some(label.to_string()) };
        again
    })
}

/// What a click on an `Item` row does.
pub(super) unsafe fn run_cmd(hwnd: HWND, label: &str, cmd: Cmd) {
    unsafe {
        let say = |m: String| {
            APP.with_borrow_mut(|a| a.msg = Some(m));
            SetTimer(hwnd, MSG_TIMER, MSG_MS, None);
        };
        let mut refresh = true;
        match cmd {
            // destructive ones need a second click on the same row
            Cmd::Uninstall(c, _) => {
                refresh = false; // the list is unchanged until the uninstaller runs; no full re-read for the click
                if once_more(label) {
                    // CreateProcess on the UI thread can stall on the antivirus scan of the
                    // uninstaller; start it in the background and report the real result.
                    say(tf!("Запуск удаления «{}»…", "Starting uninstall of \"{}\"…", ja: "「{}」のアンインストールを開始しています…", pt: "Iniciando a desinstalação de \"{}\"…", zh: "正在启动“{}”的卸载…", es: "Iniciando la desinstalación de «{}»…", de: "Deinstallation von „{}“ wird gestartet …", fr: "Démarrage de la désinstallation de « {} »…", tr: "\"{}\" kaldırma işlemi başlatılıyor…", tw: "正在啟動「{}」的解除安裝…", label));
                    let label = label.to_string();
                    std::thread::spawn(move || {
                    note(if ext::uninstall(&c) { tf!("Запущено удаление «{}»", "Uninstalling \"{}\"", ja: "「{}」をアンインストールしています", pt: "Desinstalando \"{}\"", zh: "正在卸载“{}”", es: "Desinstalando «{}»", de: "„{}“ wird deinstalliert", fr: "Désinstallation de « {} »", tr: "\"{}\" kaldırılıyor", tw: "正在解除安裝「{}」", label) } else { tf!("Не удалось запустить удаление «{}»", "Could not start uninstalling \"{}\"", ja: "「{}」のアンインストールを開始できませんでした", pt: "Não foi possível iniciar a desinstalação de \"{}\"", zh: "无法开始卸载“{}”", es: "No se pudo iniciar la desinstalación de «{}»", de: "Deinstallation von „{}“ konnte nicht gestartet werden", fr: "Impossible de démarrer la désinstallation de « {} »", tr: "\"{}\" kaldırma işlemi başlatılamadı", tw: "無法開始解除安裝「{}」", label) });
                    });
                }
            }
            Cmd::Restore(path) => {
                if once_more(label) {
                    security::restore(path);
                }
            }
            Cmd::RemoveExclusion(path) => {
                if once_more(label) {
                    security::remove_exclusion(path);
                }
            }
            // never removes: a second click used to unpair the headset someone was trying to connect (#768)
            Cmd::BtDevice(id) => {
                if bt::state().paired.iter().any(|d| d.id == id && d.connected) {
                    bt::disconnect(id, label.to_string(), ping);
                } else {
                    bt::connect(id, label.to_string(), ping);
                }
            }
            c => {
                APP.with_borrow_mut(|a| a.armed = None);
                match c {
                    Cmd::Vpn(v) => {
                        let name = v.name.clone();
                        if v.on {
                            std::thread::spawn(move || {
                                ext::hang_up(&name);
                                note(tf!("VPN «{}» отключён", "VPN \"{}\" disconnected", ja: "VPN「{}」を切断しました", pt: "VPN \"{}\" desconectada", zh: "VPN“{}”已断开", es: "VPN «{}» desconectada", de: "VPN „{}“ getrennt", fr: "VPN « {} » déconnecté", tr: "VPN \"{}\" bağlantısı kesildi", tw: "VPN「{}」已中斷連線", name));
                            });
                        } else {
                            say(tf!("Подключение к «{}»…", "Connecting to \"{}\"…", ja: "「{}」に接続中…", pt: "Conectando a \"{}\"…", zh: "正在连接“{}”…", es: "Conectando a «{}»…", de: "Verbindung mit „{}“ wird hergestellt …", fr: "Connexion à « {} »…", tr: "\"{}\" ağına bağlanılıyor…", tw: "正在連線至「{}”…", name));
                            std::thread::spawn(move || note(ext::dial(&name, v.pbk.as_deref()).map_or_else(|e| e, |_| tf!("VPN «{}» подключён", "VPN \"{}\" connected", ja: "VPN「{}」に接続しました", pt: "VPN \"{}\" conectada", zh: "VPN“{}”已连接", es: "VPN «{}» conectada", de: "VPN „{}“ verbunden", fr: "VPN « {} » connecté", tr: "VPN \"{}\" bağlandı", tw: "VPN「{}」已連線", name))));
                        }
                    }
                    Cmd::CleanTemp => {
                        say(t!("Очистка…", "Cleaning…", ja: "クリーンアップ中…", pt: "Limpando…", zh: "正在清理…", es: "Limpiando…", de: "Bereinigung läuft …", fr: "Nettoyage…", tr: "Temizleniyor…", tw: "正在清理…").into());
                        ext::clean_temp(note);
                    }
                    Cmd::ResetColors => {
            look::reset_colors();
            InvalidateRect(hwnd, null(), 0);
        }
                    Cmd::SaveTheme => open_prompt(hwnd, Prompt::ThemeName),
                    Cmd::ExportTheme => look::export_theme(hwnd),
                    Cmd::ExportThemeDownloads => look::export_theme_downloads(),
                    Cmd::LockNow => {
                        windows_sys::Win32::System::Shutdown::LockWorkStation();
                    }
                    Cmd::CapturesFolder => {
                        let dir = std::env::var_os("USERPROFILE").map(|p| std::path::PathBuf::from(p).join(r"Videos\Captures"));
                        if let Some(dir) = dir {
                            let _ = std::fs::create_dir_all(&dir);
                            winrust_common::launch::executable_args(&std::path::PathBuf::from("explorer.exe"), &[&dir.to_string_lossy()]);
                        }
                    }
                    Cmd::ImportTheme => {
                        if look::import_theme(hwnd) {
                            APP.with_borrow_mut(|a| a.pages = pages());
                            refresh_page(hwnd);
                        }
                    }
                    Cmd::ResetTheme => {
                        look::reset_theme();
                        InvalidateRect(hwnd, null(), 0);
                    }
                    Cmd::SlideshowFolder => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            look::set_slideshow_folder(&folder);
                            say(t!("Слайд-шоу включено", "Slideshow on", ja: "スライドショーを開始しました", pt: "Apresentação ativada", zh: "幻灯片已开启", tw: "投影片放映已開啟", ko: "슬라이드 쇼가 켜졌습니다").into());
                        }
                    }
                    Cmd::SlideshowOff => {
                        look::slideshow_off();
                        say(t!("Слайд-шоу выключено", "Slideshow off", ja: "スライドショーを停止しました", pt: "Apresentação desativada", zh: "幻灯片已关闭", tw: "投影片放映已關閉", ko: "슬라이드 쇼가 꺼졌습니다").into());
                    }
        Cmd::Wallpaper => {
                        if sys::pick_wallpaper(hwnd, look::wallpaper_monitor().as_deref()).is_ok() {
                            let mut sh = winrust_common::live_wallpaper::Slideshow::load();
                            if sh.active() { sh.folder.clear(); let _ = sh.save(); }
                            winrust_common::live_wallpaper::off();
                            say(t!("Обои изменены", "Wallpaper changed", ja: "壁紙を変更しました", pt: "Plano de fundo alterado", es: "Fondo de pantalla cambiado", de: "Hintergrundbild geändert", fr: "Fond d’écran modifié", tr: "Duvar kâğıdı değiştirildi", tw: "桌布已變更").into());
                        }
                    }
                    Cmd::Video(v) => {
                        if let Err(e) = live::play(Some(&v.path)) {
                            say(e);
                        }
                    }
                    Cmd::AddVideo => {
                        if let Some(file) = sys::pick_file(hwnd, live::FILTER) {
                            match live::add(std::path::Path::new(&file)) {
                                Ok(()) => {
                                    APP.with_borrow_mut(|a| a.pages = pages()); // the list has a new row
                                    refresh_page(hwnd);
                                }
                                Err(e) => say(e),
                            }
                        }
                    }
                    Cmd::LiveFavCurrent => live::fav_current(),
                    Cmd::LiveRemoveCurrent => { live::remove_current(); APP.with_borrow_mut(|a| a.pages = pages()); refresh_page(hwnd); }
                    Cmd::LiveQueueCurrent => live::queue_current(),
                    Cmd::LiveOff => {
                        if let Err(e) = live::play(None) {
                            say(e);
                        }
                    }
                    Cmd::Defender(args) => security::defender(args.iter().map(|a| a.to_string()).collect()),
                    Cmd::ScanFolder => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            security::defender(["-Scan", "-ScanType", "3", "-File"].iter().map(|a| a.to_string()).chain([folder]).collect());
                        }
                    }
                    Cmd::DefenderUri(uri) => security::open_uri(hwnd, uri),
                    Cmd::SecToggle(kind) => security::toggle_defender(hwnd, kind),
                    Cmd::AddExclusion => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            security::add_exclusion(folder);
                        }
                    }
                    Cmd::DefaultApps => {
                        use windows_sys::Win32::UI::Shell::ShellExecuteW;
                        let (op, page) = (wide("open"), wide("ms-settings:defaultapps"));
                        ShellExecuteW(null_mut(), op.as_ptr(), page.as_ptr(), null(), null(), SW_SHOWNORMAL);
                    }
                    Cmd::OpenShortcuts(tool) => {
                        if !winrust_common::shortcuts::open_tool(tool) {
                            if winrust_common::shortcuts::open_file_in_notepad() {
                                say(t!("rust-shortcuts не установлен — файл shortcuts.txt открыт в Блокноте.", "rust-shortcuts is not installed — opened shortcuts.txt in Notepad.", ja: "rust-shortcuts が未導入のため、shortcuts.txt をメモ帳で開きました。", pt: "rust-shortcuts não está instalado — shortcuts.txt aberto no Bloco de Notas.", zh: "未安装 rust-shortcuts，已用记事本打开 shortcuts.txt。").into());
                            } else {
                                say(t!("Установите rust-shortcuts через установщик WinRust.", "Install rust-shortcuts from the WinRust setup.", ja: "WinRust セットアップから rust-shortcuts をインストールしてください。", pt: "Instale o rust-shortcuts pelo instalador da WinRust.", zh: "请先通过 WinRust 安装程序安装 rust-shortcuts。").into());
                            }
                        }
                    }
                    Cmd::EmptyBin => {
                        if ext::empty_bin(hwnd) {
                            say(t!("Корзина очищена", "Recycle Bin emptied", ja: "ごみ箱を空にしました", pt: "Lixeira esvaziada", zh: "回收站已清空", es: "Papelera de reciclaje vaciada", de: "Papierkorb geleert", fr: "Corbeille vidée", tr: "Geri Dönüşüm Kutusu boşaltıldı", tw: "資源回收筒已清空").into());
                        }
                    }
                    Cmd::BtPair(id) => {
                        say(t!("Сопряжение…", "Pairing…", ja: "ペアリング中…", pt: "Pareando…", zh: "正在配对…", es: "Emparejando…", de: "Koppeln …", fr: "Association…", tr: "Eşleştiriliyor…", tw: "正在配對…").into());
                        bt::pair(id, ping);
                    }
                    Cmd::BtScan => {
                        bt::scan(ping);
                        ping();
                    }
                    Cmd::BtFiles(arg) => {
                        if std::process::Command::new("fsquirt.exe").arg(arg).spawn().is_err() {
                            say(t!("Мастер передачи файлов Bluetooth (fsquirt.exe) не найден", "The Bluetooth file transfer wizard (fsquirt.exe) was not found", ja: "Bluetooth ファイル転送ウィザード (fsquirt.exe) が見つかりません", pt: "O assistente de transferência de arquivos Bluetooth (fsquirt.exe) não foi encontrado", zh: "找不到蓝牙文件传输向导（fsquirt.exe）", es: "No se encontró el asistente de transferencia de archivos Bluetooth (fsquirt.exe)", de: "Der Bluetooth-Dateiübertragungs-Assistent (fsquirt.exe) wurde nicht gefunden", fr: "L’assistant de transfert de fichiers Bluetooth (fsquirt.exe) est introuvable", tr: "Bluetooth dosya aktarım sihirbazı (fsquirt.exe) bulunamadı", tw: "找不到藍牙檔案傳輸精靈（fsquirt.exe）").into());
                        }
                    }
                    Cmd::WinRustUpdate => run_winrust("autoupdate now"),
                    Cmd::Check => {
                        wu::check(ping);
                        ping();
                    }
                    Cmd::AppsSort => {
                        BY_DATE.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
                        ping();
                    }
                    Cmd::Install | Cmd::InstallPicked => {
                        wu::install(matches!(c, Cmd::InstallPicked), ping);
                        ping();
                    }
                    Cmd::PickUpdate(id) => wu::pick(&id),
                    Cmd::OpenSettings(uri) => winrust_common::settings::open_windows(uri),
                    Cmd::ClearClip => {
                        winrust_common::clipboard::request_clear();
                        say(t!("Журнал буфера обмена очищен", "Clipboard history cleared", ja: "クリップボード履歴をクリアしました", pt: "Histórico da área de transferência limpo", zh: "剪贴板历史记录已清除", cs: "Historie schránky vymazána", es: "Historial del portapapeles borrado", de: "Zwischenablageverlauf gelöscht", fr: "Historique du presse-papiers effacé", tr: "Pano geçmişi temizlendi", tw: "剪貼簿歷程記錄已清除", ko: "클립보드 기록을 지웠습니다").into());
                    }
                    Cmd::Launch(exe) => {
                        if std::process::Command::new(exe).spawn().is_err() {
                            say(tf!("Не удалось запустить {}", "Could not start {}", ja: "{} を起動できませんでした", pt: "Não foi possível iniciar {}", zh: "无法启动 {}", cs: "{} se nepodařilo spustit", es: "No se pudo iniciar {}", de: "{} konnte nicht gestartet werden", fr: "Impossible de démarrer {}", tr: "{} başlatılamadı", tw: "無法啟動 {}", ko: "{}을(를) 시작할 수 없습니다", exe));
                        }
                    }
                    Cmd::Uninstall(..) | Cmd::BtDevice(_) | Cmd::Restore(_) | Cmd::RemoveExclusion(_) => {}
                }
            }
        }
        if refresh {
            refresh_page(hwnd);
        } else {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

/// Scrolls the rows by `by` logical px, keeping them inside their range (also after a resize).
pub(super) unsafe fn clamp_scroll(hwnd: HWND, by: i32) {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        APP.with_borrow_mut(|a| {
            let max = if a.home {
                nav::max_scroll(&a.nav_tiles, rc.right, rc.bottom, a.dpi.max(1))
            } else if a.page == SECURITY_PAGE && security::is_home() {
                security::home_max_scroll(rc.right, rc.bottom, a.dpi.max(1))
            } else {
                max_scroll(a.pages.get(a.page).map_or(0, |p| p.rows.len()), rc.bottom * 96 / a.dpi.max(1))
            };
            a.scroll = (a.scroll + by).clamp(0, max);
        });
    }
}
