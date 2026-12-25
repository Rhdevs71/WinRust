//! rust-settings: the current values shown as text.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

pub(super) fn lang_text() -> String {
    lang!().name().to_string()
}

pub(super) fn is_on(val: Option<u32>, on_when: u32, default: u32) -> bool {
    val.unwrap_or(default) == on_when
}

pub(super) fn row_at(y: i32, top: i32, h: i32, n: usize) -> Option<usize> {
    if y < top {
        return None;
    }
    let i = ((y - top) / h) as usize;
    (i < n).then_some(i)
}

pub(super) fn os_name(product: &str, build: u32) -> String {
    // the registry still says "Windows 10" on Windows 11
    if build >= 22000 { product.replace("Windows 10", "Windows 11") } else { product.to_string() }
}

pub(super) fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

/// The page a name or an ms-settings: address points at; the first page when nothing matches.
pub(super) fn page_for(arg: &str) -> usize {
    // Nine-category catalog first: slugs, keywords and ms-settings: routes of
    // the new sub-pages resolve to their legacy parent page here.
    if let Some(page) = winrust_common::settings_nav::resolve_route(arg) {
        let info = winrust_common::settings_nav::page_info(page);
        if let Some(i) = info.legacy_index {
            return i;
        }
        if let Some(parent) = info.parent {
            if let Some(i) = winrust_common::settings_nav::page_info(parent).legacy_index {
                return i;
            }
        }
    }
    let a = arg.to_ascii_lowercase();
    // the longest matching word wins: "startupapps" contains "apps" but is its own page
    PAGE_KEYS.iter().enumerate().filter_map(|(i, ks)| ks.iter().filter(|k| a.contains(**k)).map(|k| (k.len(), i)).max()).max().map_or(0, |(_, i)| i)
}

// The Display page's values come from the helper's snapshot (display.rs):
// building rows must not run EnumDisplaySettings/QueryDisplayConfig on the
// window thread, which is where that page used to die.
pub(super) fn res_text() -> String {
    display::snapshot().and_then(|s| s.current).map_or("?".into(), |m| format!("{} x {}", m.w, m.h))
}

pub(super) fn hz_text() -> String {
    display::snapshot().and_then(|s| s.current).map_or("?".into(), |m| format!("{} Hz", m.hz))
}

pub(super) fn monitor_text() -> String {
    match display::snapshot() {
        Some(s) if s.total > 1 => format!("{}/{} · {}", s.sel + 1, s.total, s.name),
        Some(s) if !s.name.is_empty() => s.name,
        _ => "?".into(),
    }
}

pub(super) fn topo_text() -> String {
    let snap = display::snapshot();
    if snap.as_ref().map_or(0, |s| s.connected) < 2 {
        return t!("Один экран", "Single display", ja: "単一ディスプレイ", pt: "Tela única", zh: "单显示器", es: "Una sola pantalla", de: "Einzelner Bildschirm", fr: "Écran unique", tr: "Tek ekran", tw: "單一顯示器").into();
    }
    snap.and_then(|s| s.topo).map_or("?".into(), |t| topo_name(t).into())
}

pub(super) fn topo_name(t: display::Topo) -> &'static str {
    use display::Topo::*;
    match t {
        Extend => t!("Расширить", "Extend", ja: "拡張", pt: "Estender", zh: "扩展", es: "Extender", de: "Erweitern", fr: "Étendre", tr: "Genişlet", tw: "延伸"),
        Duplicate => t!("Повторять", "Duplicate", ja: "複製", pt: "Duplicar", zh: "复制", es: "Duplicar", de: "Duplizieren", fr: "Dupliquer", tr: "Çoğalt", tw: "同步顯示"),
        PcOnly => t!("Только этот ПК", "PC screen only", ja: "PC 画面のみ", pt: "Somente a tela do PC", zh: "仅电脑屏幕", es: "Solo la pantalla del PC", de: "Nur PC-Bildschirm", fr: "Écran du PC uniquement", tr: "Yalnızca bilgisayar ekranı", tw: "僅限電腦螢幕"),
        SecondOnly => t!("Только второй экран", "Second screen only", ja: "2 番目の画面のみ", pt: "Somente a segunda tela", zh: "仅第二屏幕", es: "Solo la segunda pantalla", de: "Nur zweiter Bildschirm", fr: "Second écran uniquement", tr: "Yalnızca ikinci ekran", tw: "僅限第二個螢幕"),
    }
}

pub(super) fn primary_text() -> String {
    match display::snapshot() {
        Some(s) if s.primary => t!("Этот дисплей основной", "This is the main display", ja: "これがメイン ディスプレイです", pt: "Esta é a tela principal", zh: "这是主显示器", es: "Esta es la pantalla principal", de: "Das ist der Hauptbildschirm", fr: "Ceci est l’écran principal", tr: "Bu ana ekran", tw: "這是主顯示器").into(),
        Some(_) => t!("Сделать основным", "Make main", ja: "メインにする", pt: "Tornar principal", zh: "设为主显示器", es: "Convertir en principal", de: "Zum Hauptbildschirm machen", fr: "Définir comme écran principal", tr: "Ana ekran yap", tw: "設為主顯示器").into(),
        None => "?".into(),
    }
}

pub(super) fn scale_text() -> String {
    display::snapshot().and_then(|s| s.scale).map_or("?".into(), |p| format!("{p}%"))
}

/// The HDR switch: None (drawn disabled) when the display cannot do HDR.
pub(super) fn hdr_on() -> Option<bool> {
    display::snapshot().and_then(|s| s.hdr)
}

thread_local! {
    // (read at, selected display, the switch): the row is painted on every hover frame, the display list need not be read each time
    static BAR_HERE: std::cell::Cell<Option<(std::time::Instant, usize, Option<bool>)>> = const { std::cell::Cell::new(None) };
}

/// The taskbar switch of the selected display: None (drawn disabled) on the main display, which always keeps its bar.
pub(super) fn bar_here_on() -> Option<bool> {
    let sel = display::snapshot_sel();
    if let Some(c) = BAR_HERE.get().filter(|c| c.1 == sel && c.0.elapsed().as_millis() < 500) {
        return c.2;
    }
    let on = display::snapshot().and_then(|s| s.selected_key).map(|k| !winrust_common::bar_displays::listed(&winrust_common::bar_displays::list(), &k));
    BAR_HERE.set(Some((std::time::Instant::now(), sel, on)));
    on
}

/// The switch was flipped: read it again at the next paint.
pub(super) fn bar_here_changed() {
    BAR_HERE.set(None);
}

pub(super) fn orient_text() -> String {
    display::snapshot().and_then(|s| s.orientation).and_then(|o| orient_names().get(o as usize).copied()).unwrap_or("?").into()
}

pub(super) fn orient_names() -> [&'static str; 4] {
    [t!("Альбомная", "Landscape", ja: "横", pt: "Paisagem", zh: "横向", es: "Horizontal", de: "Querformat", fr: "Paysage", tr: "Yatay", tw: "橫向"), t!("Книжная", "Portrait", ja: "縦", pt: "Retrato", zh: "纵向", es: "Vertical", de: "Hochformat", tr: "Dikey", tw: "直向"), t!("Альбомная (перевёрнутая)", "Landscape (flipped)", ja: "横 (反転)", pt: "Paisagem (invertida)", zh: "横向（翻转）", es: "Horizontal (volteada)", de: "Querformat (umgedreht)", fr: "Paysage (retourné)", tr: "Yatay (ters)", tw: "橫向（翻轉）"), t!("Книжная (перевёрнутая)", "Portrait (flipped)", ja: "縦 (反転)", pt: "Retrato (invertido)", zh: "纵向（翻转）", es: "Vertical (volteada)", de: "Hochformat (umgedreht)", fr: "Portrait (retourné)", tr: "Dikey (ters)", tw: "直向（翻轉）")]
}

/// Rows whose value is picked from a list (the others act on a click). Screen modes need a second screen.
pub(super) fn listed(op: Op) -> bool {
    listed_static(op) && (!matches!(op, Op::Topology) || display::snapshot().is_some_and(|s| s.connected > 1))
}

/// `listed` without asking the system: paint uses this (the topology row only opens its list
/// with a second display, but paint must not run QueryDisplayConfig to draw a chevron).
pub(super) fn listed_static(op: Op) -> bool {
    matches!(op, Op::Res | Op::Hz | Op::Orient | Op::Scale | Op::Monitor | Op::Plan | Op::Screen | Op::Sleep | Op::OutDev | Op::InDev | Op::AppOut(_) | Op::AppMic(_) | Op::Night | Op::UiLang | Op::Look(_) | Op::Personal(_) | Op::Topology | Op::Dns(_) | Op::PhotoCat)
        || extra::listed(op)
}

/// The values a list offers and the index of the current one. None when there is nothing to choose.
pub(super) fn choices(op: Op) -> Option<(Vec<String>, Option<usize>)> {
    if let Some(list) = extra::choices(op) {
        return (!list.0.is_empty()).then_some(list);
    }
    let list = match op {
        Op::PhotoCat => gallery::choices(),
        Op::UiLang => (LANGS.iter().map(|l| l.name().to_string()).collect(), LANGS.iter().position(|l| *l == lang!())),
        Op::Look(id) => look::choices(id),
        Op::Personal(id) => personal::choices(id)?,
        Op::Res => {
            let snap = display::snapshot()?;
            let (modes, c) = (snap.modes.clone(), snap.current?);
            let r = display::resolutions(&modes);
            (r.iter().map(|(w, h)| format!("{w} x {h}")).collect(), r.iter().position(|&x| x == (c.w, c.h)))
        }
        Op::Hz => {
            let snap = display::snapshot()?;
            let (modes, c) = (snap.modes.clone(), snap.current?);
            let r = display::rates_at(&modes, c);
            (r.iter().map(|h| format!("{h} Hz")).collect(), r.iter().position(|&h| h == c.hz))
        }
        Op::Orient => (orient_names().iter().map(|s| s.to_string()).collect(), display::snapshot().and_then(|s| s.orientation).map(|o| o as usize)),
        Op::Scale => {
            let (v, i) = display::snapshot().and_then(|s| s.scales)?;
            (v.iter().map(|p| format!("{p}%")).collect(), Some(i))
        }
        Op::Monitor => {
            let snap = display::snapshot()?;
            (snap.names.clone(), Some(snap.sel))
        }
        Op::Topology if display::snapshot().is_some_and(|s| s.connected > 1) => {
            let cur = display::snapshot().and_then(|s| s.topo);
            (display::Topo::ALL.iter().map(|&t| topo_name(t).to_string()).collect(), display::Topo::ALL.iter().position(|&t| Some(t) == cur))
        }
        Op::OutDev | Op::InDev => {
            // the worker's last device list; opening this list enumerates nothing
            let st = audio::state();
            let d = if matches!(op, Op::InDev) { &st.inputs } else { &st.outputs };
            (d.iter().map(|d| d.1.clone()).collect(), d.iter().position(|d| d.2))
        }
        Op::AppOut(pid) => {
            // Default first (clears the per-app route), then every active output device
            let st = audio::state();
            let cur = st.routed.iter().find(|(p, _)| *p == pid).and_then(|(_, id)| id.as_ref());
            let at = cur.and_then(|id| st.outputs.iter().position(|x| &x.0 == id)).map(|i| i + 1).unwrap_or(0);
            let mut names = vec![t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값").to_string()];
            names.extend(st.outputs.iter().map(|x| x.1.clone()));
            (names, Some(at))
        }
        Op::AppMic(pid) => {
            // Default first (clears the per-app route), then every active microphone
            let st = audio::state();
            let cur = st.routed_mic.iter().find(|(p, _)| *p == pid).and_then(|(_, id)| id.as_ref());
            let at = cur.and_then(|id| st.inputs.iter().position(|x| &x.0 == id)).map(|i| i + 1).unwrap_or(0);
            let mut names = vec![t!("По умолчанию", "Default", ja: "既定", pt: "Padrão", zh: "默认", cs: "Výchozí", es: "Predeterminado", de: "Standard", fr: "Par défaut", tr: "Varsayılan", tw: "預設", ko: "기본값").to_string()];
            names.extend(st.inputs.iter().map(|x| x.1.clone()));
            (names, Some(at))
        }
        Op::Night => (night_labels(), ext::NIGHT_STEPS.iter().position(|&k| k == ext::night_kelvin())),
        Op::Dns(key) => {
            let a = net::adapter_by_key(key)?;
            let mut items = vec![net::dns_automatic_text()];
            items.extend(net::DNS_PRESETS.iter().map(|(name, v4, _)| format!("{name} · {}", v4[0])));
            items.push(t!("Вручную…", "Manual…", ja: "手動…", pt: "Manual…", zh: "手动…", cs: "Ručně…", es: "Manual…", de: "Manuell…", fr: "Manuel…", tr: "Elle…", tw: "手動…", ko: "수동…").into());
            let cur = match &a.dns_manual {
                Some(m) if m.is_empty() => Some(0),
                Some(m) => Some(net::dns_preset(m).map_or(4, |i| i + 1)),
                None => None,
            };
            (items, cur)
        }
        Op::Plan => power::plans(),
        Op::Screen => power::timeouts(power::Timeout::Screen),
        Op::Sleep => power::timeouts(power::Timeout::Sleep),
        _ => return None,
    };
    (!list.0.is_empty()).then_some(list)
}

/// Applies entry `i` of `choices(op)`. Display modes are temporary until confirmed (the 15 s countdown in the bottom bar).
pub(super) unsafe fn choose(hwnd: HWND, op: Op, i: usize) {
    let confirm = || unsafe {
        APP.with_borrow_mut(|a| a.pending = CONFIRM_SECS);
        SetTimer(hwnd, 1, 1000, None);
    };
    if extra::listed(op) {
        extra::choose(op, i);
        unsafe { refresh_page(hwnd) };
        return;
    }
    let snap = display::snapshot();
    let (modes, cur) = snap.map_or((Vec::new(), None), |s| (s.modes.clone(), s.current));
    match (op, cur) {
        (Op::Res, Some(c)) => {
            if let Some(&(w, h)) = display::resolutions(&modes).get(i) {
                let m = display::with_res(&modes, c, w, h);
                if m != c && display::apply(m, false) {
                    confirm();
                }
            }
        }
        (Op::Hz, Some(c)) => {
            if let Some(&hz) = display::rates_at(&modes, c).get(i) {
                if hz != c.hz && display::apply(display::Mode { hz, ..c }, false) {
                    confirm();
                }
            }
        }
        (Op::Orient, _) if display::snapshot().and_then(|s| s.orientation) != Some(i as u32) && display::set_orientation(i as u32, false) => confirm(),
        (Op::Scale, _) => {
            if display::set_scale_index(i) {
                confirm();
            }
        }
        (Op::Monitor, _) => {
            display::select_monitor(i);
            display::refresh_async(true); // the rows below act on the new display: read it in the helper
        }
        (Op::Look(id), _) => look::choose(id, i),
        (Op::Personal(id), _) => personal::choose(id, i),
        (Op::PhotoCat, _) => gallery::choose(i),
        (Op::UiLang, _) => {
            if let Some(&l) = LANGS.get(i) {
                if l != lang!() {
                    let written = winrust_common::set_lang(l);
                    // the titles and rows of this window are read again right away; the other programs follow the broadcast
                    APP.with_borrow_mut(|a| {
                        a.pages = pages();
                        nav::rebuild_side(a);
                        nav::rebuild_search(a);
                    });
                    unsafe { refresh_search_hint(hwnd) };
                    unsafe { refresh_page(hwnd) };
                    note(if written {
                        t!(
                            "Язык изменён во всех программах WinRust.",
                            "Language changed in every WinRust program.",
                            ja: "すべての WinRust プログラムの言語を変更しました。",
                            pt: "Idioma alterado em todos os programas da WinRust.",
                            zh: "所有 WinRust 程序的语言都已切换。", es: "Idioma cambiado en todos los programas de WinRust.", de: "Die Sprache wurde in allen WinRust-Programmen geändert.", fr: "La langue a été changée dans tous les programmes WinRust.", tr: "Dil bütün WinRust programlarında değiştirildi.", tw: "所有 WinRust 程式的語言均已切換。", ko: "모든 WinRust 프로그램의 언어가 변경되었습니다."
                        )
                    } else {
                        t!(
                            "Язык изменён только в этом окне. Запустите установку WinRust от имени администратора, чтобы применить его везде.",
                            "Language changed in this window only. Run the WinRust setup as administrator to use it everywhere.",
                            ja: "このウィンドウだけ言語が変わりました。すべてに反映するには、WinRust のセットアップを管理者として実行してください。",
                            pt: "O idioma mudou somente nesta janela. Execute a instalação do WinRust como administrador para usá-lo em tudo.",
                            zh: "仅此窗口切换了语言。请以管理员身份运行 WinRust 安装程序，才能在所有程序中使用。",
                            cs: "Jazyk se změnil jen v tomto okně. Spusťte instalaci WinRust jako správce, aby platil všude.",
                            es: "El idioma cambió solo en esta ventana. Ejecuta la instalación de WinRust como administrador para usarlo en todo.",
                            de: "Die Sprache wurde nur in diesem Fenster geändert. Führen Sie das WinRust-Setup als Administrator aus, um sie überall zu verwenden.",
                            fr: "La langue n’a changé que dans cette fenêtre. Lancez l’installation de WinRust en tant qu’administrateur pour l’utiliser partout.",
                            tr: "Dil yalnızca bu pencerede değişti. Her yerde kullanmak için WinRust kurulumunu yönetici olarak çalıştırın.",
                            tw: "僅此視窗切換了語言。請以系統管理員身分執行 WinRust 安裝程式，以在所有程式中使用。",
                            ko: "이 창에만 언어가 적용되었습니다. 모든 프로그램에 적용하려면 WinRust 설치를 관리자 권한으로 실행하세요."
                        )
                    }.to_string());
                }
            }
        }
        (Op::Topology, _) => {
            if display::Topo::ALL.get(i).is_some_and(|&t| display::set_topology_to(t)) {
                confirm();
            }
        }
        (Op::OutDev | Op::InDev, _) => {
            let st = audio::state();
            let d = if matches!(op, Op::InDev) { &st.inputs } else { &st.outputs };
            if let Some(d) = d.get(i) {
                audio::set_default(&d.0);
                audio::refresh_async(true);
            }
        }
        (Op::AppOut(pid), _) => {
            // the undocumented call runs in the helper, in the background;
            // its outcome is reported there and the page re-reads after it
            let st = audio::state();
            let id = if i == 0 { Some("-".to_string()) } else { st.outputs.get(i - 1).map(|d| d.0.clone()) };
            if let Some(id) = id {
                audio::set_app_route_async(pid, id, false);
            }
        }
        (Op::AppMic(pid), _) => {
            let st = audio::state();
            let id = if i == 0 { Some("-".to_string()) } else { st.inputs.get(i - 1).map(|d| d.0.clone()) };
            if let Some(id) = id {
                audio::set_app_route_async(pid, id, true);
            }
        }
        (Op::Dns(key), _) => {
            if let Some(a) = net::adapter_by_key(key) {
                match i {
                    0 => net::apply_dns_async(a.guid, a.name, vec![]),
                    1..=3 => {
                        let (_, v4, v6) = net::DNS_PRESETS[i - 1];
                        let servers: Vec<std::net::IpAddr> = v4.iter().chain(v6.iter()).filter_map(|s| s.parse().ok()).collect();
                        net::apply_dns_async(a.guid, a.name, servers);
                    }
                    _ => unsafe { open_prompt(hwnd, Prompt::Dns(a.guid, a.name)) },
                }
            }
        }
        (Op::Night, _) => ext::set_night(ext::NIGHT_STEPS.get(i).copied().unwrap_or(0)),
        (Op::Plan, _) => power::set_plan(i),
        (Op::Screen, _) => power::set_timeout(power::Timeout::Screen, i),
        (Op::Sleep, _) => power::set_timeout(power::Timeout::Sleep, i),
        _ => {}
    }
    if !matches!(op, Op::UiLang) {
        // the row's value was read when it was built: read the page again after the pick
        // (UiLang already rebuilt the titles and refreshed above)
        unsafe { refresh_page(hwnd) };
    }
}

pub(super) unsafe fn open_pick(hwnd: HWND, op: Op, row: usize) {
    let Some((items, cur)) = choices(op) else { return };
    let top = cur.unwrap_or(0).saturating_sub(PICK_MAX / 2).min(items.len().saturating_sub(PICK_MAX));
    APP.with_borrow_mut(|a| a.pick = Some(Pick { op, row, items, cur, hover: cur, top, t0: std::time::Instant::now() }));
    unsafe { SetTimer(hwnd, 4, 15, None) }; // animation frames
}

/// Where the open list sits (device px), how many items show, and whether it opens downward from its row.
pub(super) fn pick_geom(a: &App, cw: i32, ch: i32) -> Option<(RECT, usize, bool)> {
    let pk = a.pick.as_ref()?;
    let p = |v: i32| (v as f64 * (a.dpi as f64 / 96.0)) as i32;
    let (cl, cr) = col(cw, a.dpi);
    let scroll = a.scroll.min(max_scroll(a.pages.get(a.page).map_or(0, |pg| pg.rows.len()), ch * 96 / a.dpi.max(1)));
    let row_top = p(ROWS_TOP + ROW_H * pk.row as i32 - scroll);
    let n = pk.items.len().min(PICK_MAX);
    let (w, h) = (p(280).min(cr - cl), p(12 + PICK_ROW * n as i32));
    // a mixer output list opens beside its output button; other lists keep
    // the right edge of the content column
    let left = match a.pages.get(a.page).and_then(|pg| pg.rows.get(pk.row)) {
        Some(Row::Mixer { out, .. }) => {
            let inner = RECT { left: cl + p(16), top: 0, right: cr - p(16), bottom: p(ROW_H) };
            let btn = mixer_geom(inner, a.dpi, out.is_some()).out;
            btn.map_or(cr - w - p(6), |b| b.left.clamp(cl + p(6), (cr - w - p(6)).max(cl + p(6))))
        }
        _ => cr - w - p(6),
    };
    let down = row_top + p(ROW_H) + h + p(12) <= ch || row_top - h < p(12);
    let top = if down { row_top + p(ROW_H) - p(2) } else { row_top - h + p(2) };
    Some((RECT { left, top, right: left + w, bottom: top + h }, n, down))
}

/// The list item under (x, y), as an index into its items.
pub(super) fn pick_item(a: &App, cw: i32, ch: i32, x: i32, y: i32) -> Option<usize> {
    let (r, n, _) = pick_geom(a, cw, ch)?;
    let row = (a.dpi * PICK_ROW / 96).max(1);
    let pad = a.dpi * 6 / 96;
    let top = a.pick.as_ref()?.top;
    (row > 0 && x >= r.left && x < r.right && y >= r.top + pad && y < r.top + pad + row * n as i32).then(|| top + ((y - r.top - pad) / row) as usize)
}

pub(super) fn night_labels() -> Vec<String> {
    ext::NIGHT_STEPS
        .iter()
        .map(|&k| match k {
            0 => t!("Выкл.", "Off", ja: "オフ", pt: "Desligado", zh: "关", es: "Desactivado", de: "Aus", fr: "Désactivé", tr: "Kapalı", tw: "關閉").to_string(),
            5500 => tf!("Слабый · {} K", "Low · {} K", ja: "弱 · {} K", pt: "Fraco · {} K", zh: "弱 · {} K", es: "Baja · {} K", de: "Schwach · {} K", fr: "Faible · {} K", tr: "Düşük · {} K", tw: "低 · {} K", k),
            4800 => tf!("Средний · {} K", "Medium · {} K", ja: "中 · {} K", pt: "Médio · {} K", zh: "中 · {} K", es: "Media · {} K", de: "Mittel · {} K", fr: "Moyen · {} K", tr: "Orta · {} K", tw: "中 · {} K", k),
            4200 => tf!("Сильный · {} K", "Strong · {} K", ja: "強 · {} K", pt: "Forte · {} K", zh: "强 · {} K", es: "Fuerte · {} K", de: "Stark · {} K", fr: "Fort · {} K", tr: "Güçlü · {} K", tw: "強 · {} K", k),
            3600 => tf!("Очень сильный · {} K", "Very strong · {} K", ja: "とても強 · {} K", pt: "Muito forte · {} K", zh: "很强 · {} K", es: "Muy fuerte · {} K", de: "Sehr stark · {} K", fr: "Très fort · {} K", tr: "Çok güçlü · {} K", tw: "很強 · {} K", k),
            _ => tf!("Максимальный · {} K", "Maximum · {} K", ja: "最大 · {} K", pt: "Máximo · {} K", zh: "最高 · {} K", es: "Máxima · {} K", de: "Maximal · {} K", fr: "Maximal · {} K", tr: "En yüksek · {} K", tw: "最高 · {} K", k),
        })
        .collect()
}


pub(super) fn bt_on() -> Option<bool> {
    bt::state().bt
}

pub(super) fn air_on() -> Option<bool> {
    bt::state().air
}

pub(super) fn hot_on() -> Option<bool> {
    hotspot::state().on
}

pub(super) fn hot_name() -> String {
    hotspot::state().ssid
}

pub(super) fn hot_pass() -> String {
    hotspot::state().pass
}

pub(super) fn screen_text() -> String {
    power::timeout_text(power::Timeout::Screen)
}

pub(super) fn sleep_text() -> String {
    power::timeout_text(power::Timeout::Sleep)
}

/// The Wi-Fi switch: None (drawn disabled) without an adapter or with the hardware switch off.
pub(super) fn radio_on() -> Option<bool> {
    RADIO.get().filter(|r| r.1).map(|r| r.0)
}

pub(super) fn sound_muted() -> Option<bool> {
    audio::muted(false)
}

pub(super) fn mic_muted() -> Option<bool> {
    audio::muted(true)
}
