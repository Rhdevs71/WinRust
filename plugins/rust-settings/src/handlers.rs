//! rust-settings: the window's message handlers
//! (one function per arm of `proc`; shares the parent's items through `super::*`).
#![allow(unsafe_op_in_unsafe_fn)] // the arms sat inside an unsafe block

use super::*;

pub(super) unsafe fn on_mousemove(hwnd: HWND, lp: LPARAM) -> LRESULT {
        if let Some(src) = APP.with_borrow(|a| a.drag) {
            let (mut rc, dpi) = (std::mem::zeroed::<RECT>(), APP.with_borrow(|a| a.dpi));
            GetClientRect(hwnd, &mut rc);
            let (l, r) = track(rc.right, dpi);
            audio::set_volume(src, slider_value((lp & 0xFFFF) as i16 as i32, l, r));
            InvalidateRect(hwnd, null(), 0);
        }
        if APP.with_borrow(|a| a.arr.is_some()) {
            let mut rc = std::mem::zeroed::<RECT>();
            GetClientRect(hwnd, &mut rc);
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            APP.with_borrow_mut(|a| {
                let Some(bx) = arr_box(a, rc.right) else { return };
                let (px, py) = arr_map(&a.layout, bx).desk(x, y);
                if let Some(d) = a.arr.as_mut() {
                    d.cur = (px - d.grab.0, py - d.grab.1);
                    let m = a.layout[d.idx];
                    d.moved |= (d.cur.0 - m.x).abs() + (d.cur.1 - m.y).abs() > 60;
                }
            });
            InvalidateRect(hwnd, null(), 0);
        }
        let mut te = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
        TrackMouseEvent(&mut te);
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let over = APP.with_borrow_mut(|a| {
            let it = pick_item(a, rc.right, rc.bottom, x, y);
            let pk = a.pick.as_mut()?;
            let old = pk.hover;
            pk.hover = it.or(old);
            Some(old != pk.hover)
        });
        if over.is_some() {
            if over == Some(true) {
                InvalidateRect(hwnd, null(), 0);
            }
            return 0; // rows under an open list do not light up
        }
        let tile = tile_under(rc.right, x, y);
        let (changed, on_back) = APP.with_borrow_mut(|a| {
            let now = if a.home {
                tile
            } else if a.page == SECURITY_PAGE && security::is_home() {
                security::card_at(rc.right, a.dpi, a.scroll, x, y)
            } else {
                a.pages.get(a.page).and_then(|pg| row_at_scrolled(a, y).filter(|&i| !matches!(pg.rows[i], Row::Info(..) | Row::Header(_) | Row::Arrange(_) | Row::Styles(_) | Row::Themes(_) | Row::Swatches(_) | Row::ThemePreview(_) | Row::Preview(_))))
            };
            if a.home && now.is_some() {
                a.focus = None; // the pointer takes over from the arrow keys
            }
            let b = if a.home { nav::back_rect(rc.right, a.dpi) } else { home::back_rect(rc.right, a.dpi) };
            (std::mem::replace(&mut a.hover, now) != now, (!a.home || a.cat.is_some()) && PtInRect(&b, POINT { x, y }) != 0)
        });
        let back = home::FX.with_borrow_mut(|f| std::mem::replace(&mut f.back_hover, on_back) != on_back);
        if changed || back {
            InvalidateRect(hwnd, null(), 0);
        }
        0
}

pub(super) unsafe fn on_lbuttondown(hwnd: HWND, lp: LPARAM) -> LRESULT {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        // an open list takes the click: an item is chosen, anywhere else only closes it
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            let search = GetDlgItem(hwnd, APP_SEARCH);
            if !search.is_null() {
                let dpi = APP.with_borrow(|a| a.dpi);
                let r = if APP.with_borrow(|a| a.home) { nav::search_rect(rc.right, dpi).0 } else { search_rect(rc.right, dpi).0 };
                if PtInRect(&r, POINT { x, y }) != 0 {
                    SetFocus(search);
                    return 0;
                }
            }
        // the category view's back button and a page tile's star act on the press
        if APP.with_borrow(|a| a.home) {
            let (cat, dpi) = APP.with_borrow(|a| (a.cat, a.dpi));
            if cat.is_some() && PtInRect(&nav::back_rect(rc.right, dpi), POINT { x, y }) != 0 {
                go_back(hwnd);
                return 0;
            }
            if let Some(idx) = APP.with_borrow(|a| nav::star_at(a, rc.right, x, y)) {
                toggle_favorite(hwnd, idx);
                return 0;
            }
        }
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
        // a finished Wi-Fi message goes with the next click; a prompt or a running connection keeps its own
        APP.with_borrow_mut(|a| {
            if a.prompt.is_none() && a.connecting.is_none() && a.msg.take().is_some() {
                KillTimer(hwnd, MSG_TIMER);
            }
        });
        if let Some(i) = tile_under(rc.right, x, y) {
            home::FX.with_borrow_mut(|f| f.pressed = Some(i));
            SetCapture(hwnd);
        }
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
            VK_F if GetKeyState(VK_CONTROL as i32) < 0 && APP.with_borrow(|a| a.home || a.page == APPS_PAGE) => {
                let search = GetDlgItem(hwnd, APP_SEARCH);
                SetFocus(search);
                SendMessageW(search, EM_SETSEL, 0, -1);
            }
            VK_ESCAPE if APP.with_borrow(|a| a.page == APPS_PAGE && !a.app_query.is_empty()) => {
                let search = GetDlgItem(hwnd, APP_SEARCH);
                SetWindowTextW(search, wide("").as_ptr());
                SetFocus(search);
            }
            k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_RETURN | VK_SPACE) if APP.with_borrow(|a| a.home && a.pending == 0 && a.prompt.is_none()) => {
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let open = APP.with_borrow_mut(|a| {
                    if a.nav_tiles.is_empty() {
                        return None;
                    }
                    let Some(at) = a.focus.filter(|&i| i < a.nav_tiles.len()) else {
                        // the first key shows the focus; Enter in a search jumps to its first result
                        if k == VK_RETURN && !a.nav_query.trim().is_empty() {
                            return Some(0);
                        }
                        a.focus = Some(0);
                        return None;
                    };
                    match k {
                        VK_LEFT => a.focus = Some(nav::neighbor(&a.nav_tiles, rc.right, a.dpi, at, -1, 0)),
                        VK_RIGHT => a.focus = Some(nav::neighbor(&a.nav_tiles, rc.right, a.dpi, at, 1, 0)),
                        VK_UP => a.focus = Some(nav::neighbor(&a.nav_tiles, rc.right, a.dpi, at, 0, -1)),
                        VK_DOWN => a.focus = Some(nav::neighbor(&a.nav_tiles, rc.right, a.dpi, at, 0, 1)),
                        _ => return Some(at),
                    }
                    None
                });
                if let Some(i) = open {
                    activate_tile(hwnd, i);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            VK_BACK if APP.with_borrow(|a| a.prompt.is_none() && (!a.home || a.cat.is_some())) => {
                go_back(hwnd);
            }
            VK_ESCAPE => {
                if APP.with_borrow(|a| a.pending > 0) {
                    finish_confirm(hwnd, false);
                } else if APP.with_borrow(|a| a.prompt.is_some()) {
                    close_prompt(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                } else if APP.with_borrow(|a| a.home && !a.nav_query.is_empty()) {
                    let search = GetDlgItem(hwnd, APP_SEARCH);
                    if !search.is_null() {
                        SetWindowTextW(search, wide("").as_ptr()); // EN_CHANGE: back to the normal view
                        SetFocus(search);
                    } else {
                        APP.with_borrow_mut(|a| { a.nav_query.clear(); nav::rebuild(a); });
                        InvalidateRect(hwnd, null(), 0);
                    }
                } else if APP.with_borrow(|a| !a.home || a.cat.is_some()) {
                    go_back(hwnd);
                } else {
                    DestroyWindow(hwnd);
                }
            }
            VK_RETURN if APP.with_borrow(|a| a.pending > 0) => finish_confirm(hwnd, true),
            k @ (VK_UP | VK_DOWN) => {
                let to = APP.with_borrow(|a| if k == VK_UP { a.page.saturating_sub(1) } else { (a.page + 1).min(a.pages.len() - 1) });
                goto(hwnd, to);
                InvalidateRect(hwnd, null(), 0);
            }
            _ => {}
        }
        0
}
