//! The Cloud panel (Fase 5): the user's own Telegram account as a drive, off by default.
//!
//! Clicking the Cloud row in the navigation pane opens this panel — it does not start anything.
//! Only when the user enables Cloud here (and opens the node) may the separate `rs-cloud` helper
//! process run; with Cloud off or no credentials stored there is no background process, no
//! polling and no network. Credentials are saved through `rs_cloud::creds` (DPAPI, current user),
//! are never shown back, and can be deleted here. Telegram sign-in itself is the next stage, and
//! the panel says so instead of pretending to be a working drive.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::ui::{pal, sc, ui_face};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetTextColor};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const WM_HELPER: u32 = WM_APP + 41; // worker -> panel: lp = Box<String> status line
const ID_ENABLE: usize = 101;
const ID_API_ID: usize = 102;
const ID_API_HASH: usize = 103;
const ID_SAVE: usize = 104;
const ID_DELETE: usize = 105;
const ID_STATUS: usize = 106;
const ES_PASSWORD: u32 = 0x0020;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;

struct Panel {
    done: bool,
    brush: isize,
    font: isize,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

fn status_text() -> String {
    let s = rs_cloud::settings::load();
    let creds = rs_cloud::creds::exists();
    match (s.enabled, creds) {
        (false, _) => t!("Облако выключено: фоновых процессов и сети нет.", "Cloud is off: no background process, no network.", ja: "クラウドはオフです。バックグラウンド処理も通信もありません。", pt: "A nuvem está desligada: sem processo em segundo plano, sem rede.", zh: "云盘已关闭：无后台进程，无网络。", es: "La nube está desactivada: sin proceso en segundo plano ni red.", de: "Cloud ist aus: kein Hintergrundprozess, kein Netzwerk.", fr: "Le cloud est désactivé : aucun processus en arrière-plan, aucun réseau.", tr: "Bulut kapalı: arka plan işlemi ve ağ yok.", tw: "雲端已關閉：無背景程序，無網路。", ko: "클라우드가 꺼져 있습니다. 백그라운드 프로세스도 네트워크도 없습니다.").into(),
        (true, false) => t!("Облако включено, но ключи Telegram ещё не сохранены.", "Cloud is on, but no Telegram credentials are stored yet.", ja: "クラウドはオンですが、Telegram の認証情報がまだ保存されていません。", pt: "A nuvem está ligada, mas ainda não há credenciais do Telegram salvas.", zh: "云盘已开启，但尚未保存 Telegram 凭据。", es: "La nube está activada, pero aún no hay credenciales de Telegram guardadas.", de: "Cloud ist an, aber es sind noch keine Telegram-Zugangsdaten gespeichert.", fr: "Le cloud est activé, mais aucun identifiant Telegram n'est encore enregistré.", tr: "Bulut açık ancak henüz Telegram kimlik bilgisi kaydedilmedi.", tw: "雲端已開啟，但尚未儲存 Telegram 憑證。", ko: "클라우드가 켜져 있지만 아직 저장된 Telegram 자격 증명이 없습니다.").into(),
        (true, true) => t!("Ключи сохранены (DPAPI). Вход в Telegram — следующий этап.", "Credentials stored (DPAPI). Telegram sign-in is the next stage.", ja: "認証情報は保存済みです（DPAPI）。Telegram へのサインインは次の段階です。", pt: "Credenciais salvas (DPAPI). O login no Telegram é a próxima etapa.", zh: "凭据已保存（DPAPI）。登录 Telegram 是下一阶段。", es: "Credenciales guardadas (DPAPI). Iniciar sesión en Telegram es la siguiente etapa.", de: "Zugangsdaten gespeichert (DPAPI). Die Telegram-Anmeldung ist die nächste Stufe.", fr: "Identifiants enregistrés (DPAPI). La connexion à Telegram est l'étape suivante.", tr: "Kimlik bilgileri kaydedildi (DPAPI). Telegram girişi bir sonraki aşama.", tw: "憑證已儲存（DPAPI）。登入 Telegram 是下一階段。", ko: "자격 증명이 저장되었습니다(DPAPI). Telegram 로그인은 다음 단계입니다.").into(),
    }
}

unsafe fn set_status(win: HWND, text: &str) {
    let item = GetDlgItem(win, ID_STATUS as i32);
    if !item.is_null() {
        SetWindowTextW(item, w(text).as_ptr());
    }
}

unsafe fn refresh(win: HWND) {
    let check = GetDlgItem(win, ID_ENABLE as i32);
    if !check.is_null() {
        SendMessageW(check, BM_SETCHECK, usize::from(rs_cloud::settings::load().enabled), 0);
    }
    set_status(win, &status_text());
}

/// Ask the helper for its status, on a worker so a broken helper cannot freeze the panel.
/// Only called when Cloud is enabled: off means the process is never started at all.
fn ping_helper(win: HWND) {
    let win = win as isize;
    std::thread::spawn(move || {
        let line = helper_status().unwrap_or_else(|| {
            t!("Помощник rs-cloud не найден рядом с проводником.", "The rs-cloud helper was not found next to the explorer.", ja: "rs-cloud ヘルパーがエクスプローラーの隣に見つかりません。", pt: "O ajudante rs-cloud não foi encontrado ao lado do explorador.", zh: "在文件管理器旁未找到 rs-cloud 辅助程序。", es: "No se encontró el asistente rs-cloud junto al explorador.", de: "Der rs-cloud-Helfer wurde neben dem Explorer nicht gefunden.", fr: "L'assistant rs-cloud est introuvable à côté de l'explorateur.", tr: "rs-cloud yardımcısı gezginin yanında bulunamadı.", tw: "在檔案總管旁未找到 rs-cloud 輔助程式。", ko: "탐색기 옆에서 rs-cloud 도우미를 찾을 수 없습니다.").into()
        });
        unsafe { PostMessageW(win as HWND, WM_HELPER, 0, Box::into_raw(Box::new(line)) as isize) };
    });
}

fn helper_status() -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().ok()?.with_file_name("rs-cloud.exe");
    let mut child = std::process::Command::new(exe)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = BufReader::new(child.stdout.take()?);
    let _ = writeln!(stdin, "{}", rs_cloud::ipc::encode_request(&rs_cloud::ipc::Request::Status));
    let _ = writeln!(stdin, "{}", rs_cloud::ipc::encode_request(&rs_cloud::ipc::Request::Quit));
    drop(stdin);
    let mut line = String::new();
    let read = stdout.read_line(&mut line).unwrap_or(0);
    let _ = child.wait();
    if read == 0 {
        return None;
    }
    let resp = rs_cloud::ipc::decode_response(&line)?;
    let telegram = rs_cloud::ipc::fields(&resp).into_iter().find(|(k, _)| *k == "telegram").map(|(_, v)| v.to_string());
    Some(match telegram.as_deref() {
        Some("not-connected") => status_text(),
        _ => line.trim().to_string(),
    })
}

unsafe fn edit_text(win: HWND, id: usize) -> String {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(item, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

unsafe fn clear_edit(win: HWND, id: usize) {
    let item = GetDlgItem(win, id as i32);
    if !item.is_null() {
        SetWindowTextW(item, w("").as_ptr());
    }
}

unsafe fn save_creds(win: HWND) {
    let api_id: i32 = edit_text(win, ID_API_ID).trim().parse().unwrap_or(0);
    let api_hash = edit_text(win, ID_API_HASH);
    // The hash leaves the edit box into the DPAPI store only; both boxes are cleared either way.
    let result = rs_cloud::creds::Creds::new(api_id, &api_hash).and_then(|c| rs_cloud::creds::save(&c));
    clear_edit(win, ID_API_ID);
    clear_edit(win, ID_API_HASH);
    match result {
        Ok(()) => {
            refresh(win);
            if rs_cloud::settings::load().enabled {
                ping_helper(win);
            }
        }
        Err(_) => warn(win, t!("Не удалось сохранить: api_id — положительное число, api_hash — 32 шестнадцатеричных символа с my.telegram.org.", "Could not save: api_id is a positive number and api_hash is 32 hex characters, both from my.telegram.org.", ja: "保存できませんでした。api_id は正の数、api_hash は my.telegram.org の 32 桁の16進数です。", pt: "Não foi possível salvar: api_id é um número positivo e api_hash são 32 caracteres hexadecimais, ambos de my.telegram.org.", zh: "无法保存：api_id 为正数，api_hash 为 my.telegram.org 的 32 位十六进制字符。", es: "No se pudo guardar: api_id es un número positivo y api_hash son 32 caracteres hexadecimales, ambos de my.telegram.org.", de: "Speichern fehlgeschlagen: api_id ist eine positive Zahl, api_hash sind 32 Hex-Zeichen, beides von my.telegram.org.", fr: "Enregistrement impossible : api_id est un nombre positif et api_hash compte 32 caractères hexadécimaux, tous deux depuis my.telegram.org.", tr: "Kaydedilemedi: api_id pozitif bir sayı, api_hash ise my.telegram.org adresinden 32 onaltılık karakterdir.", tw: "無法儲存：api_id 為正數，api_hash 為 my.telegram.org 的 32 位十六進位字元。", ko: "저장할 수 없습니다. api_id는 양수이고 api_hash는 my.telegram.org의 16진수 32자입니다.")),
    }
}

unsafe fn delete_creds(win: HWND) {
    let prompt = t!("Удалить сохранённые ключи Telegram с этого компьютера?", "Delete the stored Telegram credentials from this PC?", ja: "この PC に保存された Telegram の認証情報を削除しますか？", pt: "Excluir as credenciais do Telegram salvas neste PC?", zh: "删除此电脑上保存的 Telegram 凭据？", es: "¿Eliminar las credenciales de Telegram guardadas en este PC?", de: "Die gespeicherten Telegram-Zugangsdaten von diesem PC löschen?", fr: "Supprimer les identifiants Telegram enregistrés sur ce PC ?", tr: "Bu bilgisayarda kayıtlı Telegram kimlik bilgileri silinsin mi?", tw: "刪除此電腦上儲存的 Telegram 憑證？", ko: "이 PC에 저장된 Telegram 자격 증명을 삭제하시겠습니까?");
    if MessageBoxW(win, w(prompt).as_ptr(), w("WinRust Cloud").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        return;
    }
    match rs_cloud::creds::delete() {
        Ok(()) => refresh(win),
        Err(_) => warn(win, t!("Не удалось удалить ключи.", "Could not delete the credentials.", ja: "認証情報を削除できませんでした。", pt: "Não foi possível excluir as credenciais.", zh: "无法删除凭据。", es: "No se pudieron eliminar las credenciales.", de: "Die Zugangsdaten konnten nicht gelöscht werden.", fr: "Impossible de supprimer les identifiants.", tr: "Kimlik bilgileri silinemedi.", tw: "無法刪除憑證。", ko: "자격 증명을 삭제할 수 없습니다.")),
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(h, &mut r);
            FillRect(wp as _, &r, PANEL.with_borrow(|p| p.as_ref().map_or(ptr::null_mut(), |p| p.brush as _)));
            1
        }
        WM_CLOSE => {
            PANEL.with_borrow_mut(|p| if let Some(p) = p { p.done = true });
            0
        }
        WM_HELPER => {
            let line = *Box::from_raw(lp as *mut String);
            // Only while still enabled: a late answer must not resurrect a status after disabling.
            if rs_cloud::settings::load().enabled {
                set_status(h, &line);
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            SetTextColor(wp as _, pal().text);
            SetBkColor(wp as _, pal().bg);
            PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.brush)) as LRESULT
        }
        WM_COMMAND => {
            let (id, code) = (wp & 0xffff, (wp >> 16) & 0xffff);
            match (id, code) {
                (ID_ENABLE, 0) => {
                    let on = SendMessageW(GetDlgItem(h, ID_ENABLE as i32), BM_GETCHECK, 0, 0) == 1;
                    let _ = rs_cloud::settings::save(&rs_cloud::settings::Settings { enabled: on });
                    refresh(h);
                    if on {
                        ping_helper(h);
                    }
                }
                (ID_SAVE, 0) => save_creds(h),
                (ID_DELETE, 0) => delete_creds(h),
                (2, 0) => {
                    // IDCANCEL (Close button / Esc via IsDialogMessage)
                    PANEL.with_borrow_mut(|p| if let Some(p) = p { p.done = true });
                }
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

unsafe fn control(win: HWND, inst: HINSTANCE, font: isize, class: &str, text: &str, style: u32, x: i32, y: i32, wdt: i32, hgt: i32, id: usize) -> HWND {
    let c = CreateWindowExW(0, w(class).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, sc(x), sc(y), sc(wdt), sc(hgt), win, id as HMENU, inst, ptr::null());
    if !c.is_null() {
        SendMessageW(c, WM_SETFONT, font as usize, 1);
    }
    c
}

/// The Cloud panel, modal over the explorer window `h`.
pub(super) unsafe fn open(h: HWND) {
    if PANEL.with_borrow(|p| p.is_some()) {
        return;
    }
    let (inst, class) = (GetModuleHandleW(ptr::null()), w("RxCloud"));
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: class.as_ptr(), hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), ..std::mem::zeroed() });
    let owner = if desk() { ptr::null_mut() } else { GetAncestor(h, GA_ROOT) };
    let (style, ex) = (WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME);
    let mut r = RECT { left: 0, top: 0, right: sc(470), bottom: sc(492) };
    AdjustWindowRectEx(&mut r, style, 0, ex);
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let mut orc: RECT = std::mem::zeroed();
    GetWindowRect(if owner.is_null() { GetDesktopWindow() } else { owner }, &mut orc);
    let (x, y) = ((orc.left + orc.right - ww) / 2, (orc.top + orc.bottom - wh) / 2);
    let title = w(t!("Облако — ваш Telegram как диск", "Cloud — your Telegram as a drive", ja: "クラウド — あなたの Telegram をドライブに", pt: "Nuvem — seu Telegram como unidade", zh: "云盘 — 将您的 Telegram 用作磁盘", es: "Nube — tu Telegram como unidad", de: "Cloud — Ihr Telegram als Laufwerk", fr: "Cloud — votre Telegram comme disque", tr: "Bulut — Telegram'ınız bir sürücü olarak", tw: "雲端 — 將您的 Telegram 用作磁碟", ko: "클라우드 — 내 Telegram을 드라이브로"));
    let win = CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), style, x, y, ww, wh, owner, ptr::null_mut(), inst, ptr::null());
    if win.is_null() {
        return;
    }
    let font = ui::font(13, 400, ui_face());
    let brush = CreateSolidBrush(pal().bg) as isize;
    PANEL.set(Some(Panel { done: false, brush, font }));

    let intro = t!(
        "Файлы будут храниться документами в вашем собственном аккаунте Telegram — не на серверах WinRust. Нужны api_id и api_hash с my.telegram.org (API development tools); они шифруются DPAPI для вашей учётной записи Windows и отправляются только в Telegram.\n\nПределы — правила Telegram: файл до 2 ГБ (Premium — 4 ГБ), большие файлы режутся на части, скорость зависит от Telegram, а аккаунт должен соблюдать его условия. Облако выключено по умолчанию: помощник rs-cloud запускается только при включённом облаке и открытом узле. Вход в Telegram и сами файлы — следующий этап; сейчас панель только включает облако и хранит ключи.",
        "Files will be stored as documents in your own Telegram account — not on WinRust servers. You need an api_id and api_hash from my.telegram.org (API development tools); they are DPAPI-encrypted for your Windows user and sent only to Telegram.\n\nThe limits are Telegram's rules: up to 2 GB per file (4 GB with Premium), big files are split into chunks, speed depends on Telegram, and the account must follow its terms. Cloud is off by default: the rs-cloud helper runs only while Cloud is enabled and its node is open. Telegram sign-in and the files themselves are the next stage; for now this panel only switches Cloud on and stores the credentials."
    );
    control(win, inst, font, "STATIC", intro, 0, 18, 14, 434, 188, 0);
    control(win, inst, font, "BUTTON", t!("Включить облако", "Enable Cloud", ja: "クラウドを有効にする", pt: "Ativar a nuvem", zh: "启用云盘", es: "Activar la nube", de: "Cloud aktivieren", fr: "Activer le cloud", tr: "Bulutu etkinleştir", tw: "啟用雲端", ko: "클라우드 사용"), BS_AUTOCHECKBOX | WS_TABSTOP, 18, 210, 220, 24, ID_ENABLE);
    control(win, inst, font, "STATIC", "api_id", 0, 18, 246, 90, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, 112, 242, 340, 26, ID_API_ID);
    control(win, inst, font, "STATIC", "api_hash", 0, 18, 280, 90, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, 112, 276, 340, 26, ID_API_HASH);
    control(win, inst, font, "BUTTON", t!("Сохранить ключи", "Save credentials", ja: "認証情報を保存", pt: "Salvar credenciais", zh: "保存凭据", es: "Guardar credenciales", de: "Zugangsdaten speichern", fr: "Enregistrer les identifiants", tr: "Kimlik bilgilerini kaydet", tw: "儲存憑證", ko: "자격 증명 저장"), WS_TABSTOP, 112, 314, 164, 30, ID_SAVE);
    control(win, inst, font, "BUTTON", t!("Удалить ключи…", "Delete credentials…", ja: "認証情報を削除…", pt: "Excluir credenciais…", zh: "删除凭据…", es: "Eliminar credenciales…", de: "Zugangsdaten löschen…", fr: "Supprimer les identifiants…", tr: "Kimlik bilgilerini sil…", tw: "刪除憑證…", ko: "자격 증명 삭제…"), WS_TABSTOP, 286, 314, 166, 30, ID_DELETE);
    control(win, inst, font, "STATIC", "", 0, 18, 358, 434, 44, ID_STATUS);
    control(win, inst, font, "BUTTON", t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉", ko: "닫기"), WS_TABSTOP, 352, 440, 100, 30, 2);
    refresh(win);
    ui::dark_title(win);
    if !owner.is_null() {
        EnableWindow(owner, 0);
    }
    ShowWindow(win, SW_SHOW);
    SetForegroundWindow(win);
    if rs_cloud::settings::load().enabled {
        ping_helper(win);
    }
    let mut msg: MSG = std::mem::zeroed();
    while !PANEL.with_borrow(|p| p.as_ref().is_none_or(|p| p.done)) {
        let got = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
        if got <= 0 {
            if got == 0 {
                PostQuitMessage(msg.wParam as i32);
            }
            break;
        }
        if IsDialogMessageW(win, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if !owner.is_null() {
        EnableWindow(owner, 1);
    }
    DestroyWindow(win);
    if !owner.is_null() {
        SetForegroundWindow(owner);
    }
    if let Some(p) = PANEL.take() {
        DeleteObject(p.brush as _);
        DeleteObject(p.font as _);
    }
}
