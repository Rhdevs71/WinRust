//! The agent permission diff, whole: the island's Tools tab shows the
//! first lines inline and this window shows every line the request
//! carries (the model caps it at `MAX_DIFF_LINES`), coloured by kind,
//! scrollable by wheel and keys, Esc closes. It is a plain window on
//! the island's thread, opened from the Diff button (act 533); the
//! Allow / Always / Deny decision stays on the island.

use super::*;
use std::sync::Mutex;
use winrust_common::agent_activity::{DiffKind, DiffLine};

struct View {
    lines: Vec<DiffLine>,
    scroll: i32, // first visible line
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);
const CLASS: &str = "topbar_agent_diff";
const LINE_H: i32 = 18;

/// Opens (or refills and raises) the diff window for one request.
pub(crate) unsafe fn open(title: String, lines: Vec<DiffLine>) {
    *VIEW.lock().unwrap() = Some(View { lines, scroll: 0 });
    let existing = FindWindowW(wide(CLASS).as_ptr(), null());
    if !existing.is_null() {
        SetWindowTextW(existing, wide(&title).as_ptr());
        ShowWindow(existing, SW_SHOW);
        SetForegroundWindow(existing);
        InvalidateRect(existing, null(), 1);
        return;
    }
    let hi = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hi,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: wide(CLASS).as_ptr(),
    });
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let (w, h) = (780.min(sw - 40).max(320), 540.min(sh - 80).max(240));
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        wide(CLASS).as_ptr(),
        wide(&title).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        (sw - w) / 2,
        (sh - h) / 2,
        w,
        h,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    if !hwnd.is_null() {
        SetForegroundWindow(hwnd);
    }
}

fn max_scroll(client_h: i32) -> i32 {
    let lines = VIEW.lock().unwrap().as_ref().map_or(0, |v| v.lines.len() as i32);
    let visible = (client_h / LINE_H).max(1);
    (lines - visible).max(0)
}

unsafe fn scroll_by(hwnd: HWND, delta: i32) {
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let max = max_scroll(cr.bottom);
    let changed = {
        let mut view = VIEW.lock().unwrap();
        match view.as_mut() {
            Some(v) => {
                let next = (v.scroll + delta).clamp(0, max);
                let changed = next != v.scroll;
                v.scroll = next;
                changed
            }
            None => false,
        }
    };
    if changed {
        InvalidateRect(hwnd, null(), 1);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut cr: RECT = zeroed();
            GetClientRect(hwnd, &mut cr);
            let p = pal();
            let brush = CreateSolidBrush(p.bg);
            FillRect(dc, &cr, brush);
            DeleteObject(brush);
            SetBkMode(dc, TRANSPARENT as i32);
            let font = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Consolas").as_ptr());
            let old = SelectObject(dc, font);
            let view = VIEW.lock().unwrap();
            if let Some(v) = view.as_ref() {
                let visible = (cr.bottom / LINE_H).max(1);
                for (i, line) in v.lines.iter().skip(v.scroll.max(0) as usize).take(visible as usize).enumerate() {
                    let color = match line.kind {
                        DiffKind::Add => rgb(46, 160, 67),
                        DiffKind::Del => rgb(207, 34, 46),
                        DiffKind::Context => p.dim,
                    };
                    SetTextColor(dc, color);
                    let text = format!("{} {}", line.sign(), line.text);
                    let mut r = RECT { left: 10, top: i as i32 * LINE_H + 2, right: cr.right - 10, bottom: (i as i32 + 1) * LINE_H + 2 };
                    DrawTextW(dc, wide(&text).as_ptr(), -1, &mut r, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
                }
                if v.lines.is_empty() {
                    SetTextColor(dc, p.dim);
                    let text = t!("Нет diff", "No diff in this request", ja: "このリクエストに diff はありません", pt: "Sem diff neste pedido", zh: "此请求没有 diff", cs: "V tomto požadavku není diff", es: "Sin diff en esta solicitud", de: "Kein Diff in dieser Anfrage", fr: "Aucun diff dans cette demande", tr: "Bu istekte diff yok", tw: "此請求沒有 diff", ko: "이 요청에는 diff가 없습니다", id: "Tidak ada diff di permintaan ini");
                    let mut r = RECT { left: 10, top: 8, right: cr.right - 10, bottom: 8 + LINE_H };
                    DrawTextW(dc, wide(text).as_ptr(), -1, &mut r, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
                }
            }
            SelectObject(dc, old);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16 as i32) / 120;
            scroll_by(hwnd, -delta * 3);
            0
        }
        WM_KEYDOWN => {
            match wp as u32 {
                0x1B => {
                    DestroyWindow(hwnd); // Esc
                }
                0x26 => scroll_by(hwnd, -1),   // Up
                0x28 => scroll_by(hwnd, 1),    // Down
                0x21 => scroll_by(hwnd, -20),  // PgUp
                0x22 => scroll_by(hwnd, 20),   // PgDn
                0x24 => scroll_by(hwnd, -100_000), // Home
                0x23 => scroll_by(hwnd, 100_000),  // End
                _ => {}
            }
            0
        }
        WM_SIZE => {
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            *VIEW.lock().unwrap() = None;
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
