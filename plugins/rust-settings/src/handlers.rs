//! rust-settings: the window's message handlers
//! (one function per arm of `proc`; shares the parent's items through `super::*`).
#![allow(unsafe_op_in_unsafe_fn)] // the arms sat inside an unsafe block

use super::*;

/// Repaints one pane only: the sidebar (true) or the content (false).
/// A hover or a drag in one pane must not redraw the other's icons and rows.
unsafe fn invalidate_pane(hwnd: HWND, rc: RECT, sidebar: bool) {
    unsafe {
        let side = nav::side_width(rc.right, APP.with_borrow(|a| a.dpi));
        let r = if sidebar { RECT { left: 0, top: 0, right: side, bottom: rc.bottom } } else { RECT { left: side, top: 0, right: rc.right, bottom: rc.bottom } };
        InvalidateRect(hwnd, &r, 0);
    }
}

pub(super) unsafe fn on_mousemove(hwnd: HWND, lp: LPARAM) -> LRESULT {
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        if let Some(src) = APP.with_borrow(|a| a.drag) {
            // a mixer row's slider is narrower than a plain slider row's;
            // find the row that owns this source so the drag follows it
            let (l, r) = APP.with_borrow(|a| {
                let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
                let rows = a.pages.get(a.page).map(|pg| &pg.rows[..]).unwrap_or(&[]);
                for row in rows {
                    match row {
                        Row::Mixer { src: s, out, .. } if *s == src => {
                            let (cl, cr) = col(rc.right, a.dpi);
                            let inner = RECT { left: cl + p(16), top: 0, right: cr - p(16), bottom: p(ROW_H) };
                            return mixer_geom(inner, a.dpi, out.is_some()).slider;
                        }
                        _ => {}
                    }
                }
                track(rc.right, a.dpi)
            });
            audio::set_volume(src, slider_value(x, l, r));
            invalidate_pane(hwnd, rc, false);
        }
        if APP.with_borrow(|a| a.arr.is_some()) {
            APP.with_borrow_mut(|a| {
                let Some(bx) = arr_box(a, rc.right) else { return };
                let (px, py) = arr_map(&a.layout, bx).desk(x, y);
                let m = a.arr.as_ref().and_then(|d| a.layout.get(d.idx).copied());
                if let (Some(d), Some(m)) = (a.arr.as_mut(), m) {
                    d.cur = (px - d.grab.0, py - d.grab.1);
                    d.moved |= (d.cur.0 - m.x).abs() + (d.cur.1 - m.y).abs() > 60;
                }
            });
            invalidate_pane(hwnd, rc, false);
        }
        let mut te = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
        TrackMouseEvent(&mut te);
        let over = APP.with_borrow_mut(|a| {
            let it = pick_item(a, rc.right, rc.bottom, x, y);
            let pk = a.pick.as_mut()?;
            let old = pk.hover;
            pk.hover = it.or(old);
            Some(old != pk.hover)
        });
        if over.is_some() {
            if over == Some(true) {
                invalidate_pane(hwnd, rc, false);
            }
            return 0; // rows under an open list do not light up
        }
        let (changed, on_back) = APP.with_borrow_mut(|a| {
            let searching = !a.nav_query.trim().is_empty();
            let side = nav::side_at(a, rc.right, x, y);
            let found = if searching { nav::search_at(a, rc.right, x, y) } else { None };
            let now = if searching || x < nav::side_width(rc.right, a.dpi) {
                None
            } else if a.page == SECURITY_PAGE && security::is_home() {
                security::card_at(rc.right, a.dpi, a.scroll, x, y)
            } else {
                a.pages.get(a.page).and_then(|pg| row_at_scrolled(a, y).filter(|&i| !matches!(pg.rows.get(i), Some( Row::Info(..) | Row::Header(_) | Row::Arrange(_) | Row::Styles(_) | Row::Themes(_) | Row::Templates(_) | Row::Photos(_) | Row::Swatches(_) | Row::ThemePreview(_) | Row::DockPreview(_) | Row::Note(_) | Row::Preview(_)))))
            };
            if found.is_some() {
                a.focus = None; // the pointer takes over from the arrow keys
            }
            let b = home::back_rect(rc.right, a.dpi);
            let back = !searching && a.page == SECURITY_PAGE && !security::is_home() && PtInRect(&b, POINT { x, y }) != 0;
            let content = std::mem::replace(&mut a.hover, now) != now || std::mem::replace(&mut a.search_hover, found) != found;
            let sidebar = std::mem::replace(&mut a.side_hover, side) != side;
            ((content, sidebar), back)
        });
        let back = home::FX.with_borrow_mut(|f| std::mem::replace(&mut f.back_hover, on_back) != on_back);
        if changed.0 || back {
            invalidate_pane(hwnd, rc, false);
        }
        if changed.1 {
            invalidate_pane(hwnd, rc, true);
        }
        0
}

pub(super) unsafe fn on_lbuttondown(hwnd: HWND, lp: LPARAM) -> LRESULT {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
        // an open list takes the click first: an item is chosen, anywhere
        // else only closes it
        if let Some(picked) = APP.with_borrow_mut(|a| {
            let it = pick_item(a, rc.right, rc.bottom, x, y);
            a.pick.take().map(|pk| it.map(|i| (pk.op, i)))
        }) {
            if let Some((op, i)) = picked {
                choose(hwnd, op, i);
            }
            InvalidateRect(hwnd, null(), 0);
            return 0;
        }
        // the two search fields keep their own clicks
        let dpi = APP.with_borrow(|a| a.dpi);
        for (id, r) in [(APP_SEARCH, nav::search_rect(rc.right, dpi).0), (APPS_FILTER, search_rect(rc.right, dpi).0)] {
            let field = GetDlgItem(hwnd, id);
            if !field.is_null() && PtInRect(&r, POINT { x, y }) != 0 {
                SetFocus(field);
                return 0;
            }
        }
        // the sidebar: a star favorites, the rest of the line opens the page
        if x < nav::side_width(rc.right, dpi) {
            let hit = APP.with_borrow(|a| {
                let star = nav::side_star_at(a, rc.right, x, y);
                let line = star.or_else(|| nav::side_at(a, rc.right, x, y))?;
                match a.side_items.get(line) {
                    Some(nav::SideItem::Page { page, .. }) => Some((*page, star.is_some())),
                    _ => None,
                }
            });
            if let Some((page, star)) = hit {
                SetFocus(hwnd);
                if star {
                    toggle_favorite_page(hwnd, page);
                } else {
                    goto(hwnd, page);
                }
            }
            return 0;
        }
        // search results: a star favorites the page, the row opens it
        if APP.with_borrow(|a| !a.nav_query.trim().is_empty()) {
            let hit = APP.with_borrow(|a| {
                let star = nav::search_star_at(a, rc.right, x, y);
                let at = star.or_else(|| nav::search_at(a, rc.right, x, y))?;
                a.search_hits.get(at).map(|h| (at, h.page, star.is_some()))
            });
            if let Some((at, page, star)) = hit {
                SetFocus(hwnd);
                if star {
                    toggle_favorite_page(hwnd, page);
                } else {
                    activate_search(hwnd, at);
                }
            }
            return 0;
        }
        // a finished Wi-Fi message goes with the next click; a prompt or a running connection keeps its own
        APP.with_borrow_mut(|a| {
            if a.prompt.is_none() && a.connecting.is_none() && a.msg.take().is_some() {
                KillTimer(hwnd, MSG_TIMER);
            }
        });
        match click(x, y, rc.right) {
            Some(Act::Do(Op::Radio)) => {
                wifi::set_radio(!RADIO.get().is_some_and(|r| r.0));
                SetTimer(hwnd, 2, 1500, None);
            }
            Some(Act::Do(Op::Hidden)) => open_prompt(hwnd, Prompt::Ssid),
            Some(Act::Do(op)) => {
                display_or_mute(hwnd, op);
                refresh_page(hwnd); // the row's value was read when it was built: read it again after the click
            }
            Some(Act::Pick(op, row)) => open_pick(hwnd, op, row),
            Some(Act::Volume(v, src)) => {
                audio::set_volume(src, v);
                SetCapture(hwnd);
                APP.with_borrow_mut(|a| a.drag = Some(src));
            }
            Some(Act::Cmd(cmd)) => {
                let label = APP.with_borrow(|a| row_at_scrolled(a, (lp >> 16) as i16 as i32).and_then(|i| match a.pages.get(a.page)?.rows.get(i)? {
                    Row::Item(l, ..) => Some(l.clone()),
                    _ => None,
                }));
                run_cmd(hwnd, &label.unwrap_or_default(), cmd);
            }
            Some(Act::Gallery(x, slot)) => {
                let (l, r) = col(rc.right, APP.with_borrow(|a| a.dpi));
                look::pick_style(x, l, r, slot);
                InvalidateRect(hwnd, null(), 0);
            }
            Some(Act::ThemeGallery(x, slot)) => {
                let (l, r) = col(rc.right, APP.with_borrow(|a| a.dpi));
                look::pick_theme(x, l, r, slot);
                refresh_page(hwnd);
            }
            Some(Act::TemplateGallery(x, slot)) => {
                let (l, r) = col(rc.right, APP.with_borrow(|a| a.dpi));
                personal::pick_template(x, l, r, slot);
                refresh_page(hwnd);
            }
            Some(Act::PhotoGallery(x, slot)) => {
                let (l, r) = col(rc.right, APP.with_borrow(|a| a.dpi));
                gallery::pick(x, l, r, slot);
            }
            Some(Act::Swatch(x)) => {
                let (l, r) = col(rc.right, APP.with_borrow(|a| a.dpi));
                look::pick_color(hwnd, x, l, r);
                InvalidateRect(hwnd, null(), 0);
            }
            Some(Act::Arr(x, y)) => {
                let started = APP.with_borrow_mut(|a| {
                    let bx = arr_box(a, rc.right)?;
                    let (px, py) = arr_map(&a.layout, bx).desk(x, y);
                    let i = a.layout.iter().position(|m| px >= m.x && px < m.x + m.w && py >= m.y && py < m.y + m.h)?;
                    let m = a.layout[i];
                    a.arr = Some(ArrDrag { idx: i, grab: (px - m.x, py - m.y), cur: (m.x, m.y), moved: false });
                    Some(())
                });
                if started.is_some() {
                    SetCapture(hwnd);
                }
            }
            Some(Act::Home) => go_back(hwnd),
            Some(Act::Flip(k, n, v)) => {
                backup::record_old(&k, n); // the value before WinRust touched it, for the uninstaller
                if sys::set_hkcu_dword(&k, n, v) {
                    // update the row in place: rebuilding the page would re-read everything
                    // (Personalization re-scans the live videos) for one switch
                    APP.with_borrow_mut(|a| {
                        let page = a.page;
                        if let Some(p) = a.pages.get_mut(page) {
                            for row in &mut p.rows {
                                if let Row::Toggle { key, name, on_when, on, .. } = row {
                                    if *key == k && *name == n {
                                        *on = v == *on_when;
                                    }
                                }
                            }
                        }
                    });
                    if k == PERSONALIZE {
                        sys::announce_theme();
                    } else if k == ext::INET {
                        ext::proxy_changed();
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            Some(Act::Menu(clsid, on)) => {
                menu::set(&clsid, on);
                // update the row in place: refresh_page re-enumerates every handler in the
                // registry for one switch, which was the visible lag after the click
                APP.with_borrow_mut(|a| {
                    let page = a.page;
                    if let Some(p) = a.pages.get_mut(page) {
                        for row in &mut p.rows {
                            if let Row::Menu(e) = row {
                                if e.clsid == clsid {
                                    e.on = on;
                                }
                            }
                        }
                    }
                });
                InvalidateRect(hwnd, null(), 0);
            }
            Some(Act::Startup(entry)) => {
                let on = !entry.on;
                let done = startup::set(&entry, on);
                if done && !entry.admin {
                    // written synchronously: flip the row in place instead of re-enumerating
                    // every Run key and Startup folder. An all-users entry goes through UAC
                    // in the background and its ping/note re-reads the real state.
                    APP.with_borrow_mut(|a| {
                        let page = a.page;
                        if let Some(p) = a.pages.get_mut(page) {
                            for row in &mut p.rows {
                                if let Row::Startup(e) = row {
                                    if e.name == entry.name && e.source == entry.source && e.detail == entry.detail {
                                        e.on = on;
                                    }
                                }
                            }
                        }
                    });
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    refresh_page(hwnd);
                }
            }
            Some(Act::Wifi(n)) => wifi_click(hwnd, n),
            Some(Act::Adapter(name)) => {
                EXPANDED.with_borrow_mut(|e| *e = if e.as_deref() == Some(name.as_str()) { None } else { Some(name) });
                refresh_page(hwnd);
            }
            Some(Act::SecCard(idx)) => {
                if security::click_card(hwnd, idx) {
                    APP.with_borrow_mut(|a| { (a.scroll, a.hover, a.armed) = (0, None, None); });
                    refresh_page(hwnd);
                }
            }
            None => {}
        }
        InvalidateRect(hwnd, null(), 0);
        0
}

pub(super) unsafe fn on_keydown(hwnd: HWND, wp: WPARAM) -> LRESULT {
        match wp as u16 {
            VK_ESCAPE | VK_UP | VK_DOWN | VK_RETURN if APP.with_borrow(|a| a.pick.is_some()) => {
                // keys in an open list: arrows move, Enter chooses, Esc closes
                let key = wp as u16;
                let go = APP.with_borrow_mut(|a| {
                    let pk = a.pick.as_mut()?;
                    let n = pk.items.len();
                    match key {
                        VK_UP | VK_DOWN => {
                            let h = pk.hover.map_or(0, |h| if key == VK_UP { h.saturating_sub(1) } else { (h + 1).min(n - 1) });
                            pk.hover = Some(h);
                            pk.top = pk.top.min(h).max((h + 1).saturating_sub(PICK_MAX));
                            None
                        }
                        VK_RETURN => a.pick.take().and_then(|pk| pk.hover.map(|h| (pk.op, h))),
                        _ => {
                            a.pick = None;
                            None
                        }
                    }
                });
                if let Some((op, i)) = go {
                    choose(hwnd, op, i);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            VK_F if GetKeyState(VK_CONTROL as i32) < 0 => {
                // Ctrl+F: the Apps filter on its page, the sidebar search elsewhere
                let id = if APP.with_borrow(|a| a.page == APPS_PAGE && a.nav_query.trim().is_empty()) { APPS_FILTER } else { APP_SEARCH };
                let field = GetDlgItem(hwnd, id);
                if !field.is_null() {
                    SetFocus(field);
                    SendMessageW(field, EM_SETSEL, 0, -1);
                }
            }
            VK_ESCAPE => {
                if APP.with_borrow(|a| a.pending > 0) {
                    finish_confirm(hwnd, false);
                } else if APP.with_borrow(|a| a.prompt.is_some()) {
                    close_prompt(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                } else if APP.with_borrow(|a| a.page == APPS_PAGE && !a.app_query.is_empty()) {
                    let filter = GetDlgItem(hwnd, APPS_FILTER);
                    if !filter.is_null() {
                        SetWindowTextW(filter, wide("").as_ptr());
                        SetFocus(filter);
                    }
                } else if APP.with_borrow(|a| !a.nav_query.trim().is_empty()) {
                    clear_search(hwnd);
                    let search = GetDlgItem(hwnd, APP_SEARCH);
                    if !search.is_null() {
                        SetFocus(search);
                    }
                } else if APP.with_borrow(|a| a.page == SECURITY_PAGE) && !security::is_home() {
                    go_back(hwnd);
                } else {
                    DestroyWindow(hwnd);
                }
            }
            VK_BACK if APP.with_borrow(|a| a.prompt.is_none() && a.nav_query.trim().is_empty() && a.page == SECURITY_PAGE) && !security::is_home() => {
                go_back(hwnd);
            }
            VK_RETURN if APP.with_borrow(|a| a.pending > 0) => finish_confirm(hwnd, true),
            VK_RETURN | VK_SPACE if APP.with_borrow(|a| !a.nav_query.trim().is_empty() && a.pending == 0 && a.prompt.is_none()) => {
                let at = APP.with_borrow(|a| a.focus.filter(|&i| i < a.search_hits.len()).or_else(|| (!a.search_hits.is_empty()).then_some(0)));
                if let Some(at) = at {
                    activate_search(hwnd, at);
                }
            }
            k @ (VK_UP | VK_DOWN) if APP.with_borrow(|a| a.pending == 0 && a.prompt.is_none()) => {
                if APP.with_borrow(|a| !a.nav_query.trim().is_empty()) {
                    // walk the search results, scrolling the picked one into view
                    let mut rc: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rc);
                    APP.with_borrow_mut(|a| {
                        if a.search_hits.is_empty() {
                            return;
                        }
                        let last = a.search_hits.len() - 1;
                        let at = match a.focus {
                            Some(i) if k == VK_UP => i.saturating_sub(1),
                            Some(i) => (i + 1).min(last),
                            None if k == VK_UP => last,
                            None => 0,
                        };
                        a.focus = Some(at);
                        let view = rc.bottom * 96 / a.dpi.max(1);
                        let top = ROWS_TOP + ROW_H * at as i32;
                        if top - a.scroll < ROWS_TOP {
                            a.scroll = top - ROWS_TOP;
                        } else if top + ROW_H - a.scroll > view - 12 {
                            a.scroll = top + ROW_H - (view - 12);
                        }
                        a.scroll = a.scroll.clamp(0, nav::search_max_scroll(a.search_hits.len(), rc.bottom, a.dpi.max(1)));
                    });
                    InvalidateRect(hwnd, null(), 0);
                } else {
                    let to = APP.with_borrow(|a| if k == VK_UP { a.page.saturating_sub(1) } else { (a.page + 1).min(a.pages.len().saturating_sub(1)) });
                    goto(hwnd, to);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            _ => {}
        }
        0
}
