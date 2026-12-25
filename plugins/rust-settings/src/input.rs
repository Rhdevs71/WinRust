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
        if !a.nav_query.trim().is_empty() || x < nav::side_width(cw, a.dpi) {
            return None; // search results and the sidebar have their own clicks
        }
        let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
        if a.page == SECURITY_PAGE && !security::is_home() {
            let b = home::back_rect(cw, a.dpi);
            if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
                return Some(Act::Home);
            }
        }
        if a.page == SECURITY_PAGE && security::is_home() {
            return security::card_at(cw, a.dpi, a.scroll, x, y).map(Act::SecCard);
        }
        let row = row_at_scrolled(a, y)?;
        match a.pages.get(a.page)?.rows.get(row)? {
            Row::Cycle(_, _, op) if listed(*op) => Some(Act::Pick(*op, row)),
            Row::Cycle(_, _, op) => Some(Act::Do(*op)),
            Row::Mixer { src, on, mute, out, .. } => {
                let (cl, cr) = col(cw, a.dpi);
                let inner = RECT { left: cl + p(16), top: 0, right: cr - p(16), bottom: p(ROW_H) };
                let g = mixer_geom(inner, a.dpi, out.is_some());
                if on.is_some() && x >= g.switch.left - p(6) && x < g.switch.right + p(6) {
                    Some(Act::Do(*mute))
                } else if let (Some((_, op)), Some(btn)) = (out, g.out) {
                    // a picker that opens no list (routing unavailable, app
                    // not running) acts on the click instead: it re-probes
                    (x >= btn.left && x < btn.right).then_some(if listed(*op) { Act::Pick(*op, row) } else { Act::Do(*op) })
                } else if x >= g.slider.0 - p(12) && x <= g.slider.1 + p(12) {
                    Some(Act::Volume(slider_value(x, g.slider.0, g.slider.1), *src))
                } else {
                    None
                }
            }
            Row::Item(_, _, cmd) => Some(Act::Cmd(cmd.clone())),
            Row::Arrange(_) => Some(Act::Arr(x, y)),
            Row::Styles(k) => Some(Act::Gallery(x, *k)),
            Row::Themes(k) => Some(Act::ThemeGallery(x, *k)),
            Row::Templates(k) => Some(Act::TemplateGallery(x, *k)),
            Row::Photos(k) => Some(Act::PhotoGallery(x, *k)),
            Row::Swatches(_) => Some(Act::Swatch(x)),
            Row::Preview(_) | Row::ThemePreview(_) | Row::DockPreview(_) | Row::Note(_) => None,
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
        display::refresh_async(true); // the kept/reverted mode, read back by the helper
        InvalidateRect(hwnd, null(), 0);
    }
}

/// The rows that act on a click (the others open a list, see `choose`).
pub(super) unsafe fn display_or_mute(_hwnd: HWND, op: Op) {
    match op {
        Op::Mute => audio::set_mute(false, !audio::muted(false).unwrap_or(false)),
        Op::MicMute => audio::set_mute(true, !audio::muted(true).unwrap_or(false)),
        Op::AppMute(pid, dev) => audio::set_app_mute(pid, dev, !audio::app_muted(pid, dev).unwrap_or(false)),
        Op::SoundRetry => audio::refresh_async(true), // forced: routing is probed again, cache or not
        Op::Primary => {
            let _ = display::make_primary();
            display::refresh_async(true);
        }
        Op::BarHere => {
            // the topbar reads the list once a second
            if let (Some(key), Some(on)) = (display::snapshot().and_then(|s| s.selected_key), bar_here_on()) {
                let _ = winrust_common::bar_displays::set_hidden(&key, on);
            }
            bar_here_changed();
        }
        Op::Hdr => {
            if let Some(on) = display::snapshot().and_then(|s| s.hdr) {
                display::set_hdr(!on);
                display::refresh_async(true);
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
        Op::GameMode | Op::GameOverlay | Op::GameCapture | Op::ClipHistory | Op::AnimFx | Op::StickyKeys | Op::FilterKeys | Op::Contrast | Op::GameBgRecord | Op::ClipCloud | Op::ClipCloudAuto | Op::Privacy(_) | Op::MouseSwap | Op::ColorFilter | Op::MonoAudio | Op::Touchpad(_) => extra::toggle(op),
        Op::FastStartup => {
            if let Some(on) = power::fast_startup() {
                power::set_fast_startup_async(!on);
            }
        }
        Op::FwDomain | Op::FwPrivate | Op::FwPublic | Op::SmartScreen | Op::Pua | Op::EdgeSmartScreen | Op::EdgePua | Op::Cfa | Op::MemoryIntegrity => security::toggle(op),
        Op::Personal(id) => personal::toggle(id),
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
    note_flag(s, 0);
}

/// Like `note`, and the installed programs are read again in the background:
/// an uninstaller has finished, so the Apps list on screen is out of date.
pub(super) fn note_reload_apps(s: String) {
    note_flag(s, 1);
}

fn note_flag(s: String, reload_apps: usize) {
    let b = Box::into_raw(Box::new(s));
    if unsafe { PostMessageW(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, WM_NOTE, reload_apps, b as isize) } == 0 {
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
            // a read already running may predate the change that asked for this
            // one (an uninstall finishing): remember it and read once more after
            a.apps_pending = true;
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

/// The generation of the Personalization read running in the background, so a
/// read a newer click has already replaced stops before its slow stage.
static PERS_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Reads the Personalization page in the background, in stages (rows.rs): the
/// page above the live wallpapers first, then the whole page. Enumerating the
/// wallpaper folders on the window thread froze it on open and on every click.
/// The rows already on screen stay until a stage lands (WM_PERS); a refresh
/// asked for while a read runs is remembered and run once after it, not queued
/// once per click.
pub(super) fn load_pers_async() {
    let job = APP.with_borrow_mut(|a| {
        if a.pers_loading {
            a.pers_pending = true;
            return None;
        }
        a.pers_loading = true;
        a.pers_gen += 1;
        a.pers_stage = 0;
        Some(a.pers_gen)
    });
    thumbs::warm();
    let Some(generation) = job else { return };
    crashnote::note("personalization", "reading");
    PERS_GEN.store(generation, std::sync::atomic::Ordering::Relaxed);
    // the choices the rows are built for, made on this thread
    let (screen, wp_screen) = (live::screen_index(), look::wp_screen_index());
    let theme_advanced = APP.with_borrow(|a| a.theme_advanced);
    // Builder, not spawn: a refused thread must not abort the process
    // (release panics do) or leave the page marked loading for good
    let spawned = std::thread::Builder::new().name("personalization".into()).spawn(move || {
        live::set_screen_index(screen);
        look::set_wp_screen_index(wp_screen);
        look::set_theme_advanced(theme_advanced);
        look::forget_caches();
        let post = |stage: rows::PersStage| {
            let hwnd = MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
            if hwnd.is_null() {
                return false; // PostMessageW(NULL) would post to this thread
            }
            let b = Box::into_raw(Box::new(stage));
            if unsafe { PostMessageW(hwnd, WM_PERS, 0, b as isize) } == 0 {
                drop(unsafe { Box::from_raw(b) });
                false
            } else {
                true
            }
        };
        // a read that fails must not leave the page loading for good: the
        // skeleton lands as the final stage and the next refresh tries again
        let stage = |build: fn(u32) -> rows::PersStage| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build(generation))).unwrap_or_else(|_| rows::PersStage {
                generation,
                stage: 2,
                base: 0,
                taskbar: rows::personalization_skeleton(PERS_PAGE),
                theme: rows::personalization_skeleton(THEME_PAGE),
                wallpaper: rows::personalization_skeleton(WALLPAPER_PAGE),
                widgets: rows::personalization_skeleton(WIDGETS_PAGE),
                shown: (None, None),
                chosen: Some(std::collections::HashSet::new()),
                look: None,
            })
        };
        let first = stage(rows::personalization_stage1);
        let done = first.stage == 2;
        if !post(first) || done {
            return;
        }
        if PERS_GEN.load(std::sync::atomic::Ordering::Relaxed) != generation {
            return; // a newer read owns the page; its stages will land instead
        }
        post(stage(rows::personalization_stage2));
    });
    if spawned.is_err() {
        APP.with_borrow_mut(|a| {
            a.pers_loading = false;
            a.pers_pending = false;
        });
    }
}

/// Reads the rows of the page on screen again (not while a list is open or something is being dragged). The rows are read
/// outside the borrow of the state: the Win32/COM calls that read them can run the window procedure (STA message pumping).
pub(super) unsafe fn refresh_page(hwnd: HWND) {
    unsafe {
        let (page, busy, mut apps) = APP.with_borrow_mut(|a| (a.page, a.pick.is_some() || a.drag.is_some() || a.arr.is_some(), a.apps.take()));
        if page == APPS_PAGE && apps.is_none() {
            load_apps_async(); // the rows below are the loading row until WM_APPS lands
        }
        if PERS_PAGES.contains(&page) && !busy {
            // the look pages are read in the background in stages; until the
            // first one lands the skeleton (first open) or the rows already
            // shown stay
            APP.with_borrow_mut(|a| {
                if a.pages.get(page).is_some_and(|p| p.rows.is_empty()) {
                    a.pers_base = 0;
                    if let Some(p) = a.pages.get_mut(page) {
                        p.rows = rows::personalization_skeleton(page);
                    }
                }
            });
            load_pers_async();
        }
        let (rows, layout) = if busy { (None, None) } else { (dynamic(page, &mut apps), (page == 0).then(|| display::snapshot().map(|s| s.layout)).flatten()) };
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

/// Opens page `i` from the sidebar, search, or Up/Down. The sidebar search
/// field itself stays; opening a page clears its text and results.
pub(super) unsafe fn goto(hwnd: HWND, i: usize) {
    unsafe {
        crashnote::note(PAGE_KEYS.get(i).and_then(|k| k.first()).copied().unwrap_or("page"), "open");
        close_prompt(hwnd);
        let filter = GetDlgItem(hwnd, APPS_FILTER);
        if !filter.is_null() {
            DestroyWindow(filter);
        }
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() && GetWindowTextLengthW(search) > 0 {
            SetWindowTextW(search, wide("").as_ptr()); // EN_CHANGE clears the results
        }
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        APP.with_borrow_mut(|a| {
            (a.pick, a.armed, a.focus) = (None, None, None);
            (a.page, a.scroll, a.hover, a.search_hover) = (i, 0, None, None);
            a.app_query.clear();
            a.nav_query.clear();
            a.search_hits.clear();
            if let Some(id) = winrust_common::settings_nav::legacy_page(i) {
                a.history.record_open(id);
                nav::save_history(&a.history);
            }
            nav::rebuild_side(a);
            a.side_scroll = nav::side_scroll_for(&a.side_items, rc.right, rc.bottom, a.dpi.max(1), a.side_scroll, i);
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
            0 => display::refresh_async(true), // the helper reads the displays; rows land as WM_DISPLAY
            APPS_PAGE => open_apps_filter(hwnd, false),
            NET_PAGE => {
                wifi::scan();
                hotspot::refresh(ping);
            }
            BT_PAGE => bt::refresh(ping),
            1 => {
                audio::refresh_async(true); // the worker reads; rows land as WM_SOUND
                SetTimer(hwnd, METER_TIMER, 150, None); // volume-mixer meters (stops itself off the page)
            }
            2 => {
                if ext::TEMP_BYTES.load(std::sync::atomic::Ordering::Relaxed) == u64::MAX {
                    ext::measure_temp(ping);
                }
                ext::measure_bin(ping);
            }
            _ => {}
        }
        home::FX.with_borrow_mut(|f| f.enter());
        refresh_page(hwnd);
    }
}

/// Clears the sidebar search and shows the open page again.
pub(super) unsafe fn clear_search(hwnd: HWND) {
    unsafe {
        let search = GetDlgItem(hwnd, APP_SEARCH);
        if !search.is_null() && GetWindowTextLengthW(search) > 0 {
            SetWindowTextW(search, wide("").as_ptr()); // EN_CHANGE clears state and restores the Apps filter
        } else {
            APP.with_borrow_mut(|a| {
                a.nav_query.clear();
                a.search_hits.clear();
                (a.scroll, a.focus, a.search_hover) = (0, None, None);
            });
            let filter = GetDlgItem(hwnd, APPS_FILTER);
            if !filter.is_null() {
                ShowWindow(filter, SW_SHOW);
            }
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

/// Opens the page behind search result `idx`.
pub(super) unsafe fn activate_search(hwnd: HWND, idx: usize) {
    unsafe {
        if let Some(page) = APP.with_borrow(|a| a.search_hits.get(idx).map(|hit| hit.page)) {
            SetFocus(hwnd);
            goto(hwnd, page);
        }
    }
}

/// Favorites or unfavorites one page, from its sidebar/search star or a
/// right click on its sidebar line. The page stays in its own group too.
pub(super) unsafe fn toggle_favorite_page(hwnd: HWND, page: usize) {
    unsafe {
        APP.with_borrow_mut(|a| {
            if let Some(id) = winrust_common::settings_nav::legacy_page(page) {
                a.history.toggle_favorite(id);
                nav::save_history(&a.history);
                nav::rebuild_side(a);
                nav::rebuild_search(a);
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
        let page = APP.with_borrow(|a| {
            nav::side_at(a, rc.right, x, y).and_then(|i| match a.side_items.get(i) {
                Some(nav::SideItem::Page { page, .. }) => Some(*page),
                _ => None,
            })
        });
        if let Some(page) = page {
            toggle_favorite_page(hwnd, page);
        }
    }
}

/// Back from a Security sub-page to its cards. Every other page is reached
/// from the sidebar, so there is no other level to go back to.
pub(super) unsafe fn go_back(hwnd: HWND) {
    unsafe {
        if APP.with_borrow(|a| a.page == SECURITY_PAGE && a.nav_query.trim().is_empty()) && !security::is_home() {
            security::close_view();
            APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
            refresh_page(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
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
                        let Some(process) = ext::start_uninstall(&c) else {
                            note(tf!("Не удалось запустить удаление «{}»", "Could not start uninstalling \"{}\"", ja: "「{}」のアンインストールを開始できませんでした", pt: "Não foi possível iniciar a desinstalação de \"{}\"", zh: "无法开始卸载“{}”", es: "No se pudo iniciar la desinstalación de «{}»", de: "Deinstallation von „{}“ konnte nicht gestartet werden", fr: "Impossible de démarrer la désinstallation de « {} »", tr: "\"{}\" kaldırma işlemi başlatılamadı", tw: "無法開始解除安裝「{}」", label));
                            return;
                        };
                        note(tf!("Запущено удаление «{}»", "Uninstalling \"{}\"", ja: "「{}」をアンインストールしています", pt: "Desinstalando \"{}\"", zh: "正在卸载“{}”", es: "Desinstalando «{}»", de: "„{}“ wird deinstalliert", fr: "Désinstallation de « {} »", tr: "\"{}\" kaldırılıyor", tw: "正在解除安裝「{}」", label));
                        // Wait here, not on the window thread: when the uninstaller is
                        // done the list refreshes by itself. Some uninstallers only
                        // start the real work, so the entry gets a grace period to
                        // disappear before the program is called removed; a wizard
                        // the person cancelled leaves it listed, and that is said.
                        ext::wait_uninstall(process);
                        let mut gone = !ext::still_listed(&label, &c);
                        for _ in 0..30 {
                            if gone {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            gone = !ext::still_listed(&label, &c);
                        }
                        note_reload_apps(if gone {
                            tf!("Удаление «{}» завершено", "Finished uninstalling \"{}\"", ja: "「{}」のアンインストールが完了しました", pt: "Desinstalação de \"{}\" concluída", zh: "“{}”已卸载完成", es: "Desinstalación de «{}» completada", de: "Deinstallation von „{}“ abgeschlossen", fr: "Désinstallation de « {} » terminée", tr: "\"{}\" kaldırma işlemi tamamlandı", tw: "「{}」解除安裝完成", label)
                        } else {
                            tf!("«{}» всё ещё в списке", "\"{}\" is still in the list", ja: "「{}」はまだ一覧にあります", pt: "\"{}\" ainda está na lista", zh: "“{}”仍在列表中", es: "«{}» sigue en la lista", de: "„{}“ steht noch in der Liste", fr: "« {} » est toujours dans la liste", tr: "\"{}\" hâlâ listede", tw: "「{}」仍在清單中", label)
                        });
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
            Cmd::AdvancedStartup => {
                // a restart: only the second click on the same row does it
                if once_more(label) && !extra::advanced_startup() {
                    say(t!("Windows не приняла перезагрузку в параметры восстановления", "Windows did not accept the restart into the recovery options", ja: "Windows が回復オプションへの再起動を受け付けませんでした", pt: "O Windows não aceitou reiniciar nas opções de recuperação", zh: "Windows 未接受重启到恢复选项", es: "Windows no aceptó el reinicio en las opciones de recuperación", de: "Windows hat den Neustart in die Wiederherstellungsoptionen nicht angenommen", fr: "Windows n’a pas accepté le redémarrage dans les options de récupération", tr: "Windows kurtarma seçeneklerine yeniden başlatmayı kabul etmedi", tw: "Windows 未接受重新啟動至復原選項", cs: "Windows nepřijal restart do možností obnovení", ko: "Windows가 복구 옵션으로의 다시 시작을 수락하지 않았습니다").into());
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
                    Cmd::ToggleThemeAdvanced => {
                        APP.with_borrow_mut(|a| a.theme_advanced = !a.theme_advanced);
                        refresh_page(hwnd);
                    }
                    Cmd::SaveTheme => open_prompt(hwnd, Prompt::ThemeName),
                    Cmd::SaveTemplate => open_prompt(hwnd, Prompt::TemplateName),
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
                    Cmd::WeatherPlace => open_prompt(hwnd, Prompt::WeatherPlace),
                    Cmd::CountdownDate => open_prompt(hwnd, Prompt::CountdownDate),
                    Cmd::CountdownLabel => open_prompt(hwnd, Prompt::CountdownLabel),
                    Cmd::PhotoFolder => {
                        if let Some(folder) = sys::pick_folder(hwnd) {
                            personal::set_photo_folder(&folder);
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
                            personal::note_manual_wallpaper();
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
                            // copying the video can be gigabytes: it happens
                            // off the window thread, and the result is said
                            // in the bottom bar when it lands
                            say(t!("Добавляем видео…", "Adding the video…", ja: "動画を追加しています…", pt: "Adicionando o vídeo…", zh: "正在添加视频…", cs: "Přidáváme video…", es: "Añadiendo el vídeo…", de: "Video wird hinzugefügt …", fr: "Ajout de la vidéo…", tr: "Video ekleniyor…", tw: "正在新增影片…", ko: "동영상을 추가하는 중…").into());
                            let screen = live::screen_index();
                            let spawned = std::thread::Builder::new().name("add-video".into()).spawn(move || {
                                live::set_screen_index(screen);
                                match live::add(std::path::Path::new(&file)) {
                                    Ok(()) => note(t!("Видео добавлено", "Video added", ja: "動画を追加しました", pt: "Vídeo adicionado", zh: "视频已添加", cs: "Video přidáno", es: "Vídeo añadido", de: "Video hinzugefügt", fr: "Vidéo ajoutée", tr: "Video eklendi", tw: "影片已新增", ko: "동영상이 추가되었습니다").into()),
                                    Err(e) => note(e),
                                }
                                ping(); // the page reads again and shows the new row
                            });
                            if spawned.is_err() {
                                say(t!("Не удалось добавить видео", "Could not add the video", ja: "動画を追加できませんでした", pt: "Não foi possível adicionar o vídeo", zh: "无法添加视频", cs: "Video se nepodařilo přidat", es: "No se pudo añadir el vídeo", de: "Video konnte nicht hinzugefügt werden", fr: "Impossible d’ajouter la vidéo", tr: "Video eklenemedi", tw: "無法新增影片", ko: "동영상을 추가하지 못했습니다").into());
                            }
                        }
                    }
                    Cmd::PhotoPack => gallery::download_pack(),
                    Cmd::PhotoCredits => gallery::open_credits(),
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
                    Cmd::PauseUpdates(days) => {
                        wu::set_pause(days, ping);
                        ping();
                    }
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
                    Cmd::Uninstall(..) | Cmd::BtDevice(_) | Cmd::Restore(_) | Cmd::RemoveExclusion(_) | Cmd::AdvancedStartup => {}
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
            let dpi = a.dpi.max(1);
            let max = if !a.nav_query.trim().is_empty() {
                nav::search_max_scroll(a.search_hits.len(), rc.bottom, dpi)
            } else if a.page == SECURITY_PAGE && security::is_home() {
                security::home_max_scroll(rc.right, rc.bottom, dpi)
            } else {
                max_scroll(a.pages.get(a.page).map_or(0, |p| p.rows.len()), rc.bottom * 96 / dpi)
            };
            a.scroll = (a.scroll + by).clamp(0, max);
            let side_max = nav::side_max_scroll(&a.side_items, rc.right, rc.bottom, dpi);
            a.side_scroll = a.side_scroll.clamp(0, side_max);
        });
    }
}
