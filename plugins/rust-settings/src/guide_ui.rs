//! The guided demo on the real UI: a click-through highlight ring
//! springs over the actual Settings row / island / bar the step names
//! (`winrust_common::help_guide` is the brain), and a small card beside
//! it explains, with Close / Try now / Back / Next. Try now does the
//! feasible thing — open the Settings page, or ask the island to open
//! on its tab — and says so plainly when there is no surface to open
//! (desktop, tray, a shortcut). Nothing here runs while the guide
//! switch (`help-guide`) is off: the demo row only exists then.

use super::*;
use winrust_common::help_guide::{self as guide, DemoEvent, DemoSession, GuideButton, RectF, Spotlight, Target, Wait};

const RING_CLASS: &str = "winrust_guide_ring";
const CARD_CLASS: &str = "winrust_guide_card";
const CARD_W: i32 = 372;
const CARD_H: i32 = 248;
const TIMER: usize = 1;

struct Guide {
    session: DemoSession,
    spot: Option<Spotlight>,
    ring: isize,
    card: isize,
    step_at: std::time::Instant,
    navigated: Option<usize>, // step whose page/row was already opened+scrolled
    note: Option<String>,     // honest fallback line after a Try now with no surface
    was_down: bool,
    was_esc: bool,
}

thread_local! {
    static GUIDE: RefCell<Option<Guide>> = const { RefCell::new(None) };
}

/// Starts (or restarts) the demo for one catalog feature.
pub(super) fn start(feature_id: &'static str) {
    close();
    let Some(session) = DemoSession::start(feature_id) else { return };
    unsafe {
        let hi = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ring_proc), hInstance: hi, lpszClassName: wide(RING_CLASS).as_ptr(), ..std::mem::zeroed() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(card_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: wide(CARD_CLASS).as_ptr(), ..std::mem::zeroed() });
        // the ring: layered, colour-keyed, click-through, never takes focus
        let ring = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wide(RING_CLASS).as_ptr(), null(), WS_POPUP, 0, 0, 10, 10, null_mut(), null_mut(), hi, null(),
        );
        SetLayeredWindowAttributes(ring, 0x00FF_00FF, 0, LWA_COLORKEY);
        let card = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            wide(CARD_CLASS).as_ptr(), null(), WS_POPUP | WS_VISIBLE, 0, 0, CARD_W, CARD_H, null_mut(), null_mut(), hi, null(),
        );
        if ring.is_null() || card.is_null() {
            if !ring.is_null() { DestroyWindow(ring); }
            if !card.is_null() { DestroyWindow(card); }
            return;
        }
        GUIDE.with_borrow_mut(|g| {
            *g = Some(Guide {
                session, spot: None, ring: ring as isize, card: card as isize,
                step_at: std::time::Instant::now(), navigated: None, note: None,
                was_down: false, was_esc: false,
            });
        });
        SetTimer(card, TIMER, 50, None);
        on_step();
    }
}

fn close() {
    let old = GUIDE.with_borrow_mut(|g| g.take());
    if let Some(g) = old {
        unsafe {
            KillTimer(g.card as HWND, TIMER);
            DestroyWindow(g.ring as HWND);
            DestroyWindow(g.card as HWND);
        }
    }
}

/// The Settings page a slug opens (legacy indices, see main.rs).
fn page_of(slug: &str) -> Option<usize> {
    Some(match slug {
        "personalization" | "widgets" | "island" => WIDGETS_PAGE,
        "theme" => THEME_PAGE,
        "wallpaper" => WALLPAPER_PAGE,
        "clipboard" => CLIP_PAGE,
        "about" => 11,
        "taskbar" | "dock" => PERS_PAGE,
        "shortcuts" => SHORTCUTS_PAGE,
        _ => return None,
    })
}

/// The personal row a feature's Settings step points at, when one row
/// is plainly its switch; otherwise the page's first content row.
fn feature_row(feature_id: &str) -> Option<u8> {
    Some(match feature_id {
        "prayer-azan" => 255,   // the city picker
        "help-guide" => 239,
        "agent-activity" => 238,
        "perf-log" => 196,
        "point-ask" => 197,
        _ => return None,
    })
}

fn window_rect(class: &str) -> Option<RECT> {
    unsafe {
        let h = FindWindowW(wide(class).as_ptr(), null());
        if h.is_null() {
            return None;
        }
        let mut r: RECT = std::mem::zeroed();
        (GetWindowRect(h, &mut r) != 0 && r.right > r.left && r.bottom > r.top).then_some(r)
    }
}

/// The real screen rectangle a step points at, or None when there is
/// no element to frame (desktop, wallpaper, a shortcut): the card
/// then says so instead of framing something unrelated.
fn target_rect(target: Target, feature_id: &str) -> Option<RECT> {
    match target {
        Target::Settings(slug) => settings_row_rect(page_of(slug)?, feature_id),
        Target::Wallpaper => settings_row_rect(WALLPAPER_PAGE, feature_id),
        Target::Island | Target::IslandTab(_) => window_rect("topbar_island"),
        Target::Bar | Target::Dock | Target::Tray | Target::Start => window_rect("topbar"),
        Target::Desktop | Target::None => None,
    }
}

/// A row's screen rectangle on a Settings page, computed exactly as
/// draw.rs paints it (same column, row height and scroll).
fn settings_row_rect(page: usize, feature_id: &str) -> Option<RECT> {
    let main = input::MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
    if main.is_null() {
        return None;
    }
    APP.with_borrow(|a| {
        if a.page != page {
            return None; // on_step navigates first; the ring follows next tick
        }
        let rows = &a.pages.get(page)?.rows;
        let want = feature_row(feature_id);
        let idx = want
            .and_then(|id| rows.iter().position(|r| matches!(r, Row::Cycle(_, _, Op::Personal(x)) if *x == id)))
            .or_else(|| rows.iter().position(|r| !matches!(r, Row::Header(_))))?;
        let mut cr: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(main, &mut cr) };
        let (cl, crx) = draw::col(cr.right, a.dpi);
        let p = |v: i32| v * a.dpi / 96;
        let top = p(ROWS_TOP + ROW_H * idx as i32) - p(a.scroll);
        let mut origin = POINT { x: 0, y: 0 };
        unsafe { ClientToScreen(main, &mut origin) };
        Some(RECT {
            left: origin.x + cl,
            top: origin.y + top,
            right: origin.x + crx,
            bottom: origin.y + top + p(ROW_H - 6),
        })
    })
}

/// Step entry: open the page the step lives on, scroll its row into
/// view once, place the card, reset the observe clock.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn on_step() {
    let Some((target, feature_id, step)) = GUIDE.with_borrow(|g| {
        let g = g.as_ref()?;
        let card = g.session.card()?;
        Some((card.target, g.session.feature_id, g.session.step))
    }) else {
        close();
        return;
    };
    if let Target::Settings(slug) = target {
        if let Some(page) = page_of(slug) {
            let main = input::MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
            if !main.is_null() && APP.with_borrow(|a| a.page) != page {
                input::goto(main, page);
            }
        }
    }
    if let Target::Wallpaper = target {
        let main = input::MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
        if !main.is_null() && APP.with_borrow(|a| a.page) != WALLPAPER_PAGE {
            input::goto(main, WALLPAPER_PAGE);
        }
    }
    // scroll the pointed row into view (once per step; the ring then
    // tracks the live rect every tick, so async page loads still land)
    if let Target::Settings(slug) = target {
        if let Some(page) = page_of(slug) {
            scroll_row_into_view(page, feature_id);
        }
    }
    GUIDE.with_borrow_mut(|g| {
        if let Some(g) = g.as_mut() {
            g.step_at = std::time::Instant::now();
            g.navigated = Some(step);
            g.note = None;
        }
    });
    place_card_window(target, feature_id);
    let card = GUIDE.with_borrow(|g| g.as_ref().map(|g| g.card as HWND));
    if let Some(card) = card {
        InvalidateRect(card, null(), 1);
    }
}

fn scroll_row_into_view(page: usize, feature_id: &str) {
    let main = input::MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
    if main.is_null() {
        return;
    }
    APP.with_borrow_mut(|a| {
        if a.page != page {
            return;
        }
        let Some(rows) = a.pages.get(page).map(|p| p.rows.len()) else { return };
        let want = feature_row(feature_id);
        let idx = want
            .and_then(|id| a.pages[page].rows.iter().position(|r| matches!(r, Row::Cycle(_, _, Op::Personal(x)) if *x == id)))
            .or_else(|| a.pages[page].rows.iter().position(|r| !matches!(r, Row::Header(_))));
        let Some(idx) = idx else { return };
        let mut cr: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(main, &mut cr) };
        let visible_h = (cr.bottom * 96 / a.dpi.max(1) - ROWS_TOP).max(ROW_H);
        let row_top = ROW_H * idx as i32;
        if row_top < a.scroll || row_top + ROW_H > a.scroll + visible_h {
            a.scroll = (row_top - ROW_H).max(0);
        }
        let max = (ROWS_TOP + ROW_H * rows as i32 + 24 - cr.bottom * 96 / a.dpi.max(1)).max(0);
        a.scroll = a.scroll.min(max);
    });
    unsafe { InvalidateRect(main, null(), 0) };
}

fn work_area() -> RectF {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) == 0 {
            r = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        }
        RectF { x: r.left as f32, y: r.top as f32, w: (r.right - r.left) as f32, h: (r.bottom - r.top) as f32 }
    }
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn place_card_window(target: Target, feature_id: &str) {
    let card = GUIDE.with_borrow(|g| g.as_ref().map(|g| g.card as HWND));
    let Some(card) = card else { return };
    let work = work_area();
    let (x, y) = match target_rect(target, feature_id) {
        Some(r) => {
            let spot = RectF { x: r.left as f32, y: r.top as f32, w: (r.right - r.left) as f32, h: (r.bottom - r.top) as f32 };
            let (x, y, _) = guide::place_card(guide::highlight_frame(spot, 6.0), work, CARD_W as f32, CARD_H as f32, 14.0);
            (x as i32, y as i32)
        }
        None => ((work.x + (work.w - CARD_W as f32) / 2.0) as i32, (work.y + (work.h - CARD_H as f32) / 2.0) as i32),
    };
    SetWindowPos(card, HWND_TOPMOST, x, y, CARD_W, CARD_H, SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

fn advance(ev: DemoEvent) {
    let done = GUIDE.with_borrow_mut(|g| match g.as_mut() {
        Some(g) => {
            g.session.event(ev);
            g.session.card().is_none()
        }
        None => true,
    });
    if done {
        close();
    } else {
        unsafe { on_step() };
    }
}

/// Try now: do the feasible thing for the feature's own surface, then
/// move on; with no surface to open, stay and say so on the card.
fn try_now() {
    let Some((route, feature_id)) = GUIDE.with_borrow(|g| {
        let g = g.as_ref()?;
        Some((g.session.card()?.try_now(), g.session.feature_id))
    }) else {
        return;
    };
    let main = input::MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
    let acted = match route {
        Target::Settings(slug) => match page_of(slug) {
            Some(page) if !main.is_null() => {
                unsafe { input::goto(main, page) };
                true
            }
            _ => false,
        },
        Target::Wallpaper if !main.is_null() => {
            unsafe { input::goto(main, WALLPAPER_PAGE) };
            true
        }
        Target::Island | Target::IslandTab(_) => {
            let island = unsafe { FindWindowW(wide("topbar_island").as_ptr(), null()) };
            if island.is_null() {
                false
            } else {
                let tab = match route {
                    Target::IslandTab(key) => guide::island_tab_index(key).unwrap_or(usize::MAX),
                    _ => usize::MAX,
                };
                let msg = unsafe { RegisterWindowMessageW(wide(guide::GUIDE_ISLAND_MSG).as_ptr()) };
                unsafe { PostMessageW(island, msg, tab, 0) };
                true
            }
        }
        _ => false,
    };
    if acted {
        advance(DemoEvent::Next);
    } else {
        let _ = feature_id;
        GUIDE.with_borrow_mut(|g| {
            if let Some(g) = g.as_mut() {
                g.note = Some(t!("Здесь нечего открыть: попробуйте по описанию выше.", "Nothing to open here: try it as described above.", ja: "ここで開くものはありません。上の説明どおり試してください。", pt: "Nada para abrir aqui: tente como descrito acima.", zh: "这里没有可打开的界面：按上面的说明试试。", cs: "Tady není co otevřít: zkuste to podle popisu výše.", es: "Nada que abrir aquí: pruébalo como se describe arriba.", de: "Hier gibt es nichts zu öffnen: wie oben beschrieben ausprobieren.", fr: "Rien à ouvrir ici : essayez comme décrit ci-dessus.", tr: "Burada açılacak bir şey yok: yukarıda anlatıldığı gibi deneyin.", tw: "這裡沒有可開啟的介面：按上面的說明試試。", ko: "여기서 열 것은 없습니다. 위 설명대로 해 보세요.", id: "Tidak ada yang dibuka di sini: coba seperti dijelaskan di atas.").into());
            }
        });
        let card = GUIDE.with_borrow(|g| g.as_ref().map(|g| g.card as HWND));
        if let Some(card) = card {
            unsafe { InvalidateRect(card, null(), 1) };
        }
    }
}

/// The 50 ms tick: spring the ring onto the live target rect, watch
/// for the step's own event (observe elapsed, target clicked), Esc.
#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn tick() {
    let Some((target, feature_id, wait, step_at)) = GUIDE.with_borrow(|g| {
        let g = g.as_ref()?;
        let card = g.session.card()?;
        Some((card.target, g.session.feature_id, card.wait, g.step_at))
    }) else {
        close();
        return;
    };
    // Esc closes, from anywhere
    let esc = GetAsyncKeyState(0x1B) < 0;
    let was_esc = GUIDE.with_borrow_mut(|g| g.as_mut().map(|g| std::mem::replace(&mut g.was_esc, esc)).unwrap_or(false));
    if esc && !was_esc {
        close();
        return;
    }
    // ring follows the live rect (scroll, window moves, async rows)
    let rect = target_rect(target, feature_id);
    let (ring, card) = GUIDE.with_borrow(|g| g.as_ref().map(|g| (g.ring as HWND, g.card as HWND)).unwrap_or((null_mut(), null_mut())));
    match rect {
        Some(r) => {
            let goal = guide::highlight_frame(
                RectF { x: r.left as f32, y: r.top as f32, w: (r.right - r.left) as f32, h: (r.bottom - r.top) as f32 },
                6.0,
            );
            let spot = GUIDE.with_borrow_mut(|g| {
                let g = g.as_mut()?;
                match &mut g.spot {
                    Some(s) => {
                        s.step(goal, 0.05);
                    }
                    None => g.spot = Some(Spotlight::at(goal)),
                }
                g.spot.map(|s| s.rect)
            });
            if let Some(s) = spot {
                SetWindowPos(ring, HWND_TOPMOST, s.x as i32, s.y as i32, s.w.max(8.0) as i32, s.h.max(8.0) as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                InvalidateRect(ring, null(), 1);
            }
        }
        None => {
            ShowWindow(ring, SW_HIDE);
        }
    }
    let _ = card;
    match wait {
        Wait::Observe(secs) if step_at.elapsed().as_secs() >= secs as u64 => advance(DemoEvent::Observed),
        Wait::ClickTarget => {
            let down = GetAsyncKeyState(1) < 0;
            let was = GUIDE.with_borrow_mut(|g| g.as_mut().map(|g| std::mem::replace(&mut g.was_down, down)).unwrap_or(false));
            if down && !was {
                if let Some(r) = rect {
                    let mut pt: POINT = std::mem::zeroed();
                    GetCursorPos(&mut pt);
                    if pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom {
                        advance(DemoEvent::TargetClicked);
                    }
                }
            }
        }
        _ => {}
    }
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe extern "system" fn ring_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut cr);
        // colour-key fill, then the accent ring as the only opaque part
        let key = CreateSolidBrush(0x00FF_00FF);
        FillRect(dc, &cr, key);
        DeleteObject(key);
        let accent = draw::theme().accent;
        let pen = CreatePen(PS_SOLID, 3, accent);
        let brush = GetStockObject(NULL_BRUSH);
        let (old_pen, old_brush) = (SelectObject(dc, pen), SelectObject(dc, brush));
        RoundRect(dc, cr.left + 1, cr.top + 1, cr.right - 1, cr.bottom - 1, 16, 16);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(pen);
        EndPaint(hwnd, &ps);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn button_rects() -> [(GuideButton, RECT); 4] {
    let y = CARD_H - 52;
    let w = (CARD_W - 32 - 3 * 8) / 4;
    let mk = |i: i32| RECT { left: 16 + i * (w + 8), top: y, right: 16 + i * (w + 8) + w, bottom: y + 36 };
    [(GuideButton::Close, mk(0)), (GuideButton::TryNow, mk(1)), (GuideButton::Back, mk(2)), (GuideButton::Next, mk(3))]
}

fn button_label(b: GuideButton) -> &'static str {
    match b {
        GuideButton::Close => t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", cs: "Zavřít", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉", ko: "닫기", id: "Tutup"),
        GuideButton::TryNow => t!("Попробовать", "Try now", ja: "今すぐ試す", pt: "Testar agora", zh: "立即尝试", cs: "Vyzkoušet", es: "Probar ahora", de: "Jetzt testen", fr: "Essayer", tr: "Şimdi dene", tw: "立即嘗試", ko: "지금 해보기", id: "Coba sekarang"),
        GuideButton::Back => t!("Назад", "Back", ja: "戻る", pt: "Voltar", zh: "返回", cs: "Zpět", es: "Atrás", de: "Zurück", fr: "Retour", tr: "Geri", tw: "返回", ko: "뒤로", id: "Kembali"),
        GuideButton::Next => t!("Далее", "Next", ja: "次へ", pt: "Avançar", zh: "下一步", cs: "Další", es: "Siguiente", de: "Weiter", fr: "Suivant", tr: "İleri", tw: "下一步", ko: "다음", id: "Lanjut"),
    }
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER => {
            tick();
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            for (b, r) in button_rects() {
                if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
                    match b {
                        GuideButton::Close => close(),
                        GuideButton::TryNow => try_now(),
                        GuideButton::Back => advance(DemoEvent::Back),
                        GuideButton::Next => advance(DemoEvent::Next),
                    }
                    break;
                }
            }
            0
        }
        WM_PAINT => {
            paint_card(hwnd);
            0
        }
        WM_CLOSE => {
            close();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[allow(unsafe_op_in_unsafe_fn)]
unsafe fn paint_card(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let th = draw::theme();
    let full = RECT { left: 0, top: 0, right: CARD_W, bottom: CARD_H };
    draw::shape(dc, full, th.card, 18);
    let fonts = APP.with_borrow(|a| a.fonts);
    let (body, small, semi) = (fonts[0], fonts[3], fonts[4]);
    let id_lang = winrust_common::lang!() == winrust_common::Lang::Id;
    let data = GUIDE.with_borrow(|g| {
        let g = g.as_ref()?;
        let card = g.session.card()?;
        Some((
            if id_lang { card.position_id() } else { card.position_en() },
            if id_lang { card.explain_id } else { card.explain_en }.to_string(),
            if id_lang { card.if_left_id } else { card.if_left_en }.to_string(),
            card.can_back,
            g.note.clone(),
            card.target,
        ))
    });
    if let Some((position, explain, if_left, can_back, note, target)) = data {
        draw::text(dc, semi, &position, RECT { left: 16, top: 12, right: CARD_W - 16, bottom: 38 }, th.fg, DT_LEFT);
        // wrapped explanation + consequence, drawn with DrawTextW so
        // long catalog sentences wrap instead of ellipsising
        let wrap = |font: isize, s: &str, top: i32, bottom: i32, color: u32| {
            SelectObject(dc, font as _);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, color);
            let mut r = RECT { left: 16, top, right: CARD_W - 16, bottom };
            DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
        };
        wrap(body, &explain, 42, 118, th.fg);
        let left_label = t!("Если ничего не менять:", "If you leave it alone:", ja: "何もしない場合:", pt: "Se deixar como está:", zh: "如果不做任何更改：", cs: "Když to necháte být:", es: "Si lo dejas como está:", de: "Wenn Sie nichts ändern:", fr: "Si vous ne changez rien :", tr: "Hiçbir şey yapmazsanız:", tw: "如果不做任何更改：", ko: "그대로 두면:", id: "Kalau dibiarkan saja:");
        wrap(small, &format!("{left_label} {if_left}"), 120, 168, th.dim);
        if let Some(note) = note {
            wrap(small, &note, 164, CARD_H - 56, th.accent);
        } else if matches!(target, Target::Desktop | Target::None) {
            let hint = t!("Здесь нет элемента для подсветки.", "No on-screen element to highlight for this step.", ja: "このステップで強調する要素はありません。", pt: "Nenhum elemento para destacar neste passo.", zh: "此步骤没有可高亮的元素。", cs: "V tomto kroku není prvek ke zvýraznění.", es: "No hay elemento que resaltar en este paso.", de: "Kein Element zum Hervorheben in diesem Schritt.", fr: "Aucun élément à surligner pour cette étape.", tr: "Bu adımda vurgulanacak öğe yok.", tw: "此步驟沒有可高亮的元素。", ko: "이 단계에는 강조할 요소가 없습니다.", id: "Tidak ada elemen di layar untuk disorot pada langkah ini.");
            wrap(small, hint, 164, CARD_H - 56, th.dim);
        }
        for (b, r) in button_rects() {
            let enabled = b != GuideButton::Back || can_back;
            let fill = if b.primary() { th.accent } else { th.hover };
            draw::shape(dc, r, fill, (r.bottom - r.top) / 2);
            let ink = if b.primary() { winrust_common::style::on_accent() } else if enabled { th.fg } else { th.off };
            draw::text(dc, small, button_label(b), r, ink, DT_CENTER);
        }
    }
    EndPaint(hwnd, &ps);
}
