//! The Cloud panel (Fase 5 + 7): the user's own Telegram account as a drive, off by default.
//!
//! Clicking the Cloud row in the navigation pane opens this panel — it does not start anything.
//! Only when the user enables Cloud here may the separate `rs-cloud` helper process run, and it
//! connects to Telegram lazily, only on an explicit sign-in / refresh / transfer action. With
//! Cloud off there is no helper, no polling and no network. Credentials are saved through
//! `rs_cloud::creds` (DPAPI, current user), are never shown back, and can be deleted here;
//! deleting or replacing them restarts the helper so no stale connection survives. The phone,
//! login code and 2FA password typed here go to the helper over its local pipe once and are
//! cleared from their edit boxes immediately.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::ui::{pal, sc, ui_face};
use rs_cloud::ipc::{Request, Response};
use std::cell::RefCell;
use std::sync::mpsc::{channel, Sender};
use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetTextColor};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const WM_HELPER: u32 = WM_APP + 41; // worker -> panel: lp = Box<(generation, Kind, Response)>
/// Pid of the one rs-cloud helper that may exist. A second helper on the same stored
/// session would fight the first over one MTProto auth key, so spawning waits for the
/// previous helper to actually exit (see `pending_spawn`), never runs two at once.
static HELPER_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const TIMER: usize = 41;
const ID_ENABLE: usize = 101;
const ID_API_ID: usize = 102;
const ID_API_HASH: usize = 103;
const ID_SAVE: usize = 104;
const ID_DELETE: usize = 105;
const ID_STATUS: usize = 106;
const ID_PHONE: usize = 107;
const ID_SEND_CODE: usize = 108;
const ID_CODE: usize = 109;
const ID_SIGN_IN: usize = 110;
const ID_PASSWORD: usize = 111;
const ID_SIGN_OUT: usize = 112;
const ID_ENTRIES: usize = 113;
const ID_SHOW_TRASH: usize = 114;
const ID_REFRESH: usize = 115;
const ID_UPLOAD: usize = 116;
const ID_DOWNLOAD: usize = 117;
const ID_TRASH: usize = 118;
const ID_PURGE: usize = 119;
const ID_JOBS: usize = 120;
const ID_JOB_PAUSE: usize = 121;
const ID_JOB_RESUME: usize = 122;
const ID_JOB_CANCEL: usize = 123;
const ES_PASSWORD: u32 = 0x0020;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;
const LBN_DBLCLK: usize = 2;
const BS_OWNERDRAW: u32 = 0x000B;
const LBS_OWNERDRAWFIXED: u32 = 0x0010;
const LBS_HASSTRINGS: u32 = 0x0040;
const WM_DRAWITEM: u32 = 0x002B;
const WM_CTLCOLORBTN: u32 = 0x0135;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;
const ODS_FOCUS: u32 = 0x0010;

/// Which request a response belongs to, so the panel knows how to read it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Status,
    Auth,
    List,
    Transfer,
    JobCtl,
    Jobs,
    Other,
}

fn kind_of(req: &Request) -> Kind {
    match req {
        Request::Status => Kind::Status,
        Request::AuthBegin { .. } | Request::AuthCode { .. } | Request::AuthPassword { .. } | Request::SignOut => Kind::Auth,
        Request::List { .. } => Kind::List,
        Request::Upload { .. } | Request::Download { .. } | Request::Trash { .. } | Request::Restore { .. } | Request::Purge { .. } => Kind::Transfer,
        Request::JobPause { .. } | Request::JobResume { .. } | Request::JobCancel { .. } => Kind::JobCtl,
        Request::Jobs => Kind::Jobs,
        _ => Kind::Other,
    }
}

struct Panel {
    done: bool,
    brush: isize,
    font: isize,
    helper: Option<Sender<Request>>,
    in_flight: usize,
    auth: String,
    entries: Vec<u64>,
    jobs: Vec<u64>,
    auto_listed: bool,
    /// Bumped on every helper start/stop; answers from an older helper are dropped.
    generation: u64,
    /// A helper start is waiting for the previous helper process to exit.
    pending_spawn: bool,
    /// Job ids already seen done, so the file list refreshes once per finished transfer.
    done_seen: Vec<u64>,
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

fn fmt_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Unix seconds -> YYYY-MM-DD (UTC), civil-from-days; no date crate for one label.
fn fmt_date(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    let days = unix.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

unsafe fn set_status(win: HWND, text: &str) {
    let item = GetDlgItem(win, ID_STATUS as i32);
    if !item.is_null() {
        SetWindowTextW(item, w(text).as_ptr());
    }
}

fn field<'a>(fields: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// The status line for an auth state, localized; `hint`/`phone` come from the helper.
fn auth_status(auth: &str, phone: Option<&str>, hint: Option<&str>) -> String {
    match auth {
        "awaiting-code" => tf!(
            "Код отправлен на {}. Введите его ниже.",
            "Code sent to {}. Enter it below.",
            ja: "{} にコードを送信しました。下に入力してください。",
            pt: "Código enviado para {}. Digite-o abaixo.",
            zh: "验证码已发送至 {}。请在下方输入。",
            cs: "Kód byl odeslán na {}. Zadejte ho níže.",
            es: "Código enviado a {}. Introdúcelo abajo.",
            de: "Code an {} gesendet. Unten eingeben.",
            fr: "Code envoyé à {}. Saisissez-le ci-dessous.",
            tr: "Kod {} numarasına gönderildi. Aşağıya girin.",
            tw: "驗證碼已傳送至 {}。請在下方輸入。",
            ko: "{}로 코드를 보냈습니다. 아래에 입력하세요.",
            phone.unwrap_or("•••")
        ),
        "awaiting-password" => match hint {
            Some(hint) if !hint.is_empty() => tf!(
                "Нужен пароль двухэтапной проверки. Подсказка: {}",
                "Two-step verification password needed. Hint: {}",
                ja: "2段階認証のパスワードが必要です。ヒント: {}",
                pt: "É necessária a senha de verificação em duas etapas. Dica: {}",
                zh: "需要两步验证密码。提示：{}",
                cs: "Je potřeba heslo dvoufázového ověření. Nápověda: {}",
                es: "Se necesita la contraseña de verificación en dos pasos. Pista: {}",
                de: "Passwort für die Zwei-Schritte-Verifizierung nötig. Hinweis: {}",
                fr: "Mot de passe de vérification en deux étapes requis. Indice : {}",
                tr: "İki adımlı doğrulama parolası gerekli. İpucu: {}",
                tw: "需要兩步驟驗證密碼。提示：{}",
                ko: "2단계 인증 비밀번호가 필요합니다. 힌트: {}",
                hint
            ),
            _ => t!(
                "Нужен пароль двухэтапной проверки.",
                "Two-step verification password needed.",
                ja: "2段階認証のパスワードが必要です。",
                pt: "É necessária a senha de verificação em duas etapas.",
                zh: "需要两步验证密码。",
                cs: "Je potřeba heslo dvoufázového ověření.",
                es: "Se necesita la contraseña de verificación en dos pasos.",
                de: "Passwort für die Zwei-Schritte-Verifizierung nötig.",
                fr: "Mot de passe de vérification en deux étapes requis.",
                tr: "İki adımlı doğrulama parolası gerekli.",
                tw: "需要兩步驟驗證密碼。",
                ko: "2단계 인증 비밀번호가 필요합니다."
            )
            .into(),
        },
        "signed-in" => t!(
            "Вход выполнен. Файлы лежат в вашем закрытом канале TeleDrive.",
            "Signed in. Files live in your private TeleDrive channel.",
            ja: "サインイン済み。ファイルは非公開の TeleDrive チャンネルにあります。",
            pt: "Login feito. Os arquivos ficam no seu canal privado TeleDrive.",
            zh: "已登录。文件存放在您的私人 TeleDrive 频道中。",
            cs: "Přihlášeno. Soubory jsou ve vašem soukromém kanálu TeleDrive.",
            es: "Sesión iniciada. Los archivos viven en tu canal privado TeleDrive.",
            de: "Angemeldet. Dateien liegen in Ihrem privaten TeleDrive-Kanal.",
            fr: "Connecté. Les fichiers vivent dans votre canal privé TeleDrive.",
            tr: "Giriş yapıldı. Dosyalar özel TeleDrive kanalınızda.",
            tw: "已登入。檔案存放在您的私人 TeleDrive 頻道中。",
            ko: "로그인했습니다. 파일은 비공개 TeleDrive 채널에 있습니다."
        )
        .into(),
        _ => t!(
            "Вход не выполнен. Введите номер телефона и запросите код.",
            "Signed out. Enter your phone number and request a code.",
            ja: "サインアウト中。電話番号を入力してコードをリクエストしてください。",
            pt: "Desconectado. Digite seu telefone e solicite um código.",
            zh: "未登录。请输入手机号并请求验证码。",
            cs: "Odhlášeno. Zadejte telefonní číslo a vyžádejte kód.",
            es: "Sesión cerrada. Introduce tu teléfono y solicita un código.",
            de: "Abgemeldet. Telefonnummer eingeben und Code anfordern.",
            fr: "Déconnecté. Saisissez votre numéro et demandez un code.",
            tr: "Çıkış yapıldı. Telefon numaranızı girip kod isteyin.",
            tw: "未登入。請輸入手機號碼並請求驗證碼。",
            ko: "로그아웃 상태입니다. 전화번호를 입력하고 코드를 요청하세요."
        )
        .into(),
    }
}

/// Start the helper and its pipe thread. Only called while Cloud is enabled and the panel open.
/// If the previous helper has not exited yet, the start is deferred to the panel timer
/// instead of running two helpers on one stored session.
unsafe fn spawn_helper(win: HWND) {
    if HELPER_PID.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        PANEL.with_borrow_mut(|p| {
            if let Some(p) = p {
                p.pending_spawn = true;
            }
        });
        set_status(win, t!(
            "Предыдущий помощник ещё завершается…",
            "The previous helper is still stopping…",
            ja: "前のヘルパーがまだ終了中です…",
            pt: "O ajudante anterior ainda está parando…",
            zh: "上一个辅助程序仍在停止…",
            cs: "Předchozí pomocník se ještě ukončuje…",
            es: "El ayudante anterior aún se está deteniendo…",
            de: "Der vorherige Helfer beendet sich noch…",
            fr: "L'assistant précédent est encore en train de s'arrêter…",
            tr: "Önceki yardımcı hâlâ duruyor…",
            tw: "上一個輔助程式仍在停止…",
            ko: "이전 도우미가 아직 종료 중입니다…"
        ));
        return;
    }
    let generation = PANEL.with_borrow_mut(|p| match p {
        Some(p) => {
            p.generation += 1;
            p.pending_spawn = false;
            p.generation
        }
        None => 0,
    });
    let (tx, rx) = channel::<Request>();
    let win_isize = win as isize;
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        use std::os::windows::process::CommandExt;
        let child = std::env::current_exe()
            .ok()
            .map(|exe| exe.with_file_name("rs-cloud.exe"))
            .and_then(|exe| {
                std::process::Command::new(exe)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
                    .spawn()
                    .ok()
            });
        let Some(mut child) = child else {
            let resp = rs_cloud::ipc::err("helper-missing", "rs-cloud helper not found");
            unsafe { PostMessageW(win_isize as HWND, WM_HELPER, 0, Box::into_raw(Box::new((generation, Kind::Status, resp))) as isize) };
            return;
        };
        HELPER_PID.store(child.id(), std::sync::atomic::Ordering::SeqCst);
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        while let Ok(req) = rx.recv() {
            let kind = kind_of(&req);
            let quit = req == Request::Quit;
            if writeln!(stdin, "{}", rs_cloud::ipc::encode_request(&req)).is_err() || stdin.flush().is_err() {
                break;
            }
            let mut line = String::new();
            let resp = match stdout.read_line(&mut line) {
                Ok(0) | Err(_) => rs_cloud::ipc::err("helper-died", "rs-cloud helper stopped"),
                Ok(_) => rs_cloud::ipc::decode_response(&line)
                    .unwrap_or_else(|| rs_cloud::ipc::err("helper-died", "rs-cloud helper answered nonsense")),
            };
            unsafe { PostMessageW(win_isize as HWND, WM_HELPER, 0, Box::into_raw(Box::new((generation, kind, resp))) as isize) };
            if quit {
                break;
            }
        }
        drop(stdin);
        // The helper has its quit (or a closed pipe) and is exiting; a successor may start.
        HELPER_PID.store(0, std::sync::atomic::Ordering::SeqCst);
        let _ = child.wait();
    });
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.helper = Some(tx);
            p.in_flight = 0;
        }
    });
}

fn send(req: Request) {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            if let Some(tx) = &p.helper {
                if tx.send(req).is_ok() {
                    p.in_flight += 1;
                }
            }
        }
    });
}

/// Stop the helper (Cloud off, credentials changed, panel closing): quit, then drop the pipe.
fn stop_helper() {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            if let Some(tx) = p.helper.take() {
                let _ = tx.send(Request::Quit);
            }
            p.in_flight = 0;
            p.auth = "signed-out".into();
            p.entries.clear();
            p.jobs.clear();
            p.auto_listed = false;
            p.generation += 1; // late answers from this helper are now stale
            p.pending_spawn = false;
            p.done_seen.clear();
        }
    });
}

unsafe fn refresh_toggle(win: HWND) {
    let check = GetDlgItem(win, ID_ENABLE as i32);
    if !check.is_null() {
        SendMessageW(check, BM_SETCHECK, usize::from(rs_cloud::settings::load().enabled), 0);
    }
}

unsafe fn edit_text(win: HWND, id: usize) -> String {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let n = GetWindowTextW(item, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

unsafe fn clear_edit(win: HWND, id: usize) {
    let item = GetDlgItem(win, id as i32);
    if !item.is_null() {
        SetWindowTextW(item, w("").as_ptr());
    }
}

unsafe fn selected(win: HWND, id: usize) -> Option<usize> {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return None;
    }
    let sel = SendMessageW(item, LB_GETCURSEL, 0, 0);
    if sel < 0 { None } else { Some(sel as usize) }
}

unsafe fn fill_list(win: HWND, id: usize, rows: &[String]) {
    let item = GetDlgItem(win, id as i32);
    if item.is_null() {
        return;
    }
    let keep = selected(win, id);
    SendMessageW(item, LB_RESETCONTENT, 0, 0);
    for row in rows {
        SendMessageW(item, LB_ADDSTRING, 0, w(row).as_ptr() as isize);
    }
    if let Some(sel) = keep {
        if sel < rows.len() {
            SendMessageW(item, LB_SETCURSEL, sel, 0);
        }
    }
}

fn job_state_text(state: &str) -> &'static str {
    match state {
        "queued" => t!("в очереди", "queued", ja: "待機中", pt: "na fila", zh: "排队中", cs: "ve frontě", es: "en cola", de: "wartend", fr: "en file", tr: "sırada", tw: "排隊中", ko: "대기 중"),
        "active" => t!("идёт", "active", ja: "実行中", pt: "ativo", zh: "进行中", cs: "běží", es: "activo", de: "aktiv", fr: "actif", tr: "etkin", tw: "進行中", ko: "진행 중"),
        "paused" => t!("пауза", "paused", ja: "一時停止", pt: "pausado", zh: "已暂停", cs: "pozastaveno", es: "pausado", de: "pausiert", fr: "en pause", tr: "duraklatıldı", tw: "已暫停", ko: "일시 중지"),
        "done" => t!("готово", "done", ja: "完了", pt: "concluído", zh: "完成", cs: "hotovo", es: "listo", de: "fertig", fr: "terminé", tr: "bitti", tw: "完成", ko: "완료"),
        "failed" => t!("ошибка", "failed", ja: "失敗", pt: "falhou", zh: "失败", cs: "chyba", es: "falló", de: "fehlgeschlagen", fr: "échoué", tr: "başarısız", tw: "失敗", ko: "실패"),
        "cancelled" => t!("отменено", "cancelled", ja: "キャンセル", pt: "cancelado", zh: "已取消", cs: "zrušeno", es: "cancelado", de: "abgebrochen", fr: "annulé", tr: "iptal", tw: "已取消", ko: "취소됨"),
        _ => "?",
    }
}

/// Localized text for the helper's stable error codes; unknown codes fall back to the
/// helper's English message (never blank, never a raw code alone).
fn error_text(code: &str, message: &str) -> String {
    let text = match code {
        "bad-phone" => t!("Номер телефона нужен с кодом страны, например +62…", "The phone number needs a country code, like +62…", ja: "電話番号には国番号が必要です（例: +62…）", pt: "O telefone precisa do código do país, como +62…", zh: "手机号需要国家代码，例如 +62…", cs: "Telefonní číslo potřebuje předvolbu země, např. +62…", es: "El teléfono necesita código de país, como +62…", de: "Die Telefonnummer braucht eine Ländervorwahl, z. B. +62…", fr: "Le numéro a besoin d'un indicatif pays, comme +62…", tr: "Telefon numarasına ülke kodu gerekir, örn. +62…", tw: "手機號碼需要國碼，例如 +62…", ko: "전화번호에 국가 코드가 필요합니다(예: +62…)"),
        "bad-code" => t!("Код входа не принят. Проверьте и попробуйте ещё раз.", "The login code was not accepted. Check it and try again.", ja: "ログインコードが受け付けられませんでした。確認して再試行してください。", pt: "O código de login não foi aceito. Verifique e tente de novo.", zh: "登录验证码未被接受。请检查后重试。", cs: "Přihlašovací kód nebyl přijat. Zkontrolujte ho a zkuste znovu.", es: "El código de acceso no fue aceptado. Revísalo e inténtalo otra vez.", de: "Der Anmeldecode wurde nicht akzeptiert. Prüfen und erneut versuchen.", fr: "Le code de connexion n'a pas été accepté. Vérifiez et réessayez.", tr: "Giriş kodu kabul edilmedi. Kontrol edip tekrar deneyin.", tw: "登入驗證碼未被接受。請檢查後重試。", ko: "로그인 코드가 수락되지 않았습니다. 확인하고 다시 시도하세요."),
        "bad-password" => t!("Пароль двухэтапной проверки не принят.", "The two-step verification password was not accepted.", ja: "2段階認証のパスワードが受け付けられませんでした。", pt: "A senha de verificação em duas etapas não foi aceita.", zh: "两步验证密码未被接受。", cs: "Heslo dvoufázového ověření nebylo přijato.", es: "La contraseña de verificación en dos pasos no fue aceptada.", de: "Das Passwort für die Zwei-Schritte-Verifizierung wurde nicht akzeptiert.", fr: "Le mot de passe de vérification en deux étapes n'a pas été accepté.", tr: "İki adımlı doğrulama parolası kabul edilmedi.", tw: "兩步驟驗證密碼未被接受。", ko: "2단계 인증 비밀번호가 수락되지 않았습니다."),
        "code-expired" => t!("Код входа истёк. Запросите новый.", "The login code expired. Request a new one.", ja: "ログインコードの有効期限が切れました。新しいコードをリクエストしてください。", pt: "O código de login expirou. Solicite um novo.", zh: "登录验证码已过期。请请求新的。", cs: "Přihlašovací kód vypršel. Vyžádejte si nový.", es: "El código de acceso caducó. Solicita uno nuevo.", de: "Der Anmeldecode ist abgelaufen. Neuen anfordern.", fr: "Le code de connexion a expiré. Demandez-en un nouveau.", tr: "Giriş kodunun süresi doldu. Yeni kod isteyin.", tw: "登入驗證碼已過期。請請求新的。", ko: "로그인 코드가 만료됐습니다. 새 코드를 요청하세요."),
        "too-many-attempts" => t!("Слишком много неверных попыток. Запросите новый код.", "Too many wrong attempts. Request a new code.", ja: "間違いが多すぎます。新しいコードをリクエストしてください。", pt: "Tentativas erradas demais. Solicite um novo código.", zh: "错误尝试次数过多。请请求新验证码。", cs: "Příliš mnoho chybných pokusů. Vyžádejte si nový kód.", es: "Demasiados intentos fallidos. Solicita un código nuevo.", de: "Zu viele Fehlversuche. Neuen Code anfordern.", fr: "Trop de tentatives incorrectes. Demandez un nouveau code.", tr: "Çok fazla yanlış deneme. Yeni kod isteyin.", tw: "錯誤嘗試次數過多。請請求新驗證碼。", ko: "잘못된 시도가 너무 많습니다. 새 코드를 요청하세요."),
        "resend-too-soon" => t!("Подождите немного перед запросом нового кода.", "Wait a little before requesting another code.", ja: "新しいコードをリクエストする前に少し待ってください。", pt: "Espere um pouco antes de solicitar outro código.", zh: "请稍等再请求新验证码。", cs: "Před vyžádáním dalšího kódu chvíli počkejte.", es: "Espera un poco antes de solicitar otro código.", de: "Kurz warten, bevor ein neuer Code angefordert wird.", fr: "Attendez un peu avant de demander un autre code.", tr: "Yeni kod istemeden önce biraz bekleyin.", tw: "請稍等再請求新驗證碼。", ko: "새 코드를 요청하기 전에 잠시 기다리세요."),
        "no-credentials" | "bad-api-credentials" => t!("Сначала сохраните верные api_id и api_hash с my.telegram.org.", "First save a valid api_id and api_hash from my.telegram.org.", ja: "まず my.telegram.org の正しい api_id と api_hash を保存してください。", pt: "Primeiro salve um api_id e api_hash válidos de my.telegram.org.", zh: "请先保存 my.telegram.org 的有效 api_id 和 api_hash。", cs: "Nejprve uložte platné api_id a api_hash z my.telegram.org.", es: "Primero guarda un api_id y api_hash válidos de my.telegram.org.", de: "Zuerst gültige api_id und api_hash von my.telegram.org speichern.", fr: "Enregistrez d'abord un api_id et un api_hash valides depuis my.telegram.org.", tr: "Önce my.telegram.org adresinden geçerli api_id ve api_hash kaydedin.", tw: "請先儲存 my.telegram.org 的有效 api_id 和 api_hash。", ko: "먼저 my.telegram.org의 유효한 api_id와 api_hash를 저장하세요."),
        "not-signed-in" | "session-revoked" => t!("Вход не выполнен. Запросите код и войдите.", "Signed out. Request a code and sign in.", ja: "サインアウト中です。コードをリクエストしてサインインしてください。", pt: "Desconectado. Solicite um código e entre.", zh: "未登录。请请求验证码并登录。", cs: "Odhlášeno. Vyžádejte si kód a přihlaste se.", es: "Sesión cerrada. Solicita un código e inicia sesión.", de: "Abgemeldet. Code anfordern und anmelden.", fr: "Déconnecté. Demandez un code et connectez-vous.", tr: "Çıkış yapıldı. Kod isteyip giriş yapın.", tw: "未登入。請請求驗證碼並登入。", ko: "로그아웃 상태입니다. 코드를 요청해 로그인하세요."),
        "already-exists" => t!("Файл с таким именем уже есть там; ничего не перезаписано.", "A file with that name already exists there; nothing was overwritten.", ja: "その名前のファイルが既にあります。上書きはされていません。", pt: "Já existe um arquivo com esse nome lá; nada foi sobrescrito.", zh: "那里已有同名文件；没有覆盖任何内容。", cs: "Soubor s tímto názvem tam už existuje; nic nebylo přepsáno.", es: "Ya existe un archivo con ese nombre allí; no se sobrescribió nada.", de: "Eine Datei mit diesem Namen existiert dort bereits; nichts wurde überschrieben.", fr: "Un fichier portant ce nom existe déjà là ; rien n'a été écrasé.", tr: "Orada bu adda bir dosya zaten var; hiçbir şeyin üzerine yazılmadı.", tw: "那裡已有同名檔案；沒有覆寫任何內容。", ko: "그 이름의 파일이 이미 있습니다. 덮어쓴 것은 없습니다."),
        "not-trashed" => t!("Сначала отправьте файл в корзину, потом удаляйте навсегда.", "Trash the file first, then purge it.", ja: "まずファイルをゴミ箱へ入れ、それから完全削除してください。", pt: "Mova o arquivo para a lixeira primeiro, depois exclua de vez.", zh: "请先将文件移至回收站，再永久删除。", cs: "Nejprve soubor přesuňte do koše, pak ho smažte natrvalo.", es: "Mueve el archivo a la papelera primero y luego elimínalo para siempre.", de: "Datei zuerst in den Papierkorb, dann endgültig löschen.", fr: "Mettez d'abord le fichier à la corbeille, puis supprimez-le définitivement.", tr: "Önce dosyayı çöp kutusuna taşıyın, sonra kalıcı silin.", tw: "請先將檔案移至回收筒，再永久刪除。", ko: "먼저 파일을 휴지통으로 옮긴 뒤 영구 삭제하세요."),
        "flood-wait" => t!("Telegram просит подождать. Попробуйте позже.", "Telegram asks to wait. Try again later.", ja: "Telegram が待機を求めています。後で再試行してください。", pt: "O Telegram pede para esperar. Tente mais tarde.", zh: "Telegram 要求等待。请稍后重试。", cs: "Telegram žádá o počkání. Zkuste to později.", es: "Telegram pide esperar. Inténtalo más tarde.", de: "Telegram bittet zu warten. Später erneut versuchen.", fr: "Telegram demande d'attendre. Réessayez plus tard.", tr: "Telegram beklemenizi istiyor. Daha sonra tekrar deneyin.", tw: "Telegram 要求等待。請稍後重試。", ko: "Telegram이 대기를 요청합니다. 나중에 다시 시도하세요."),
        "channel-missing" => t!("Канал TeleDrive не найден в этом аккаунте; возможно, он удалён в Telegram.", "The TeleDrive channel was not found in this account; it may have been deleted in Telegram.", ja: "このアカウントに TeleDrive チャンネルが見つかりません。Telegram で削除された可能性があります。", pt: "O canal TeleDrive não foi encontrado nesta conta; pode ter sido excluído no Telegram.", zh: "此账户中未找到 TeleDrive 频道；它可能已在 Telegram 中被删除。", cs: "Kanál TeleDrive nebyl v tomto účtu nalezen; možná byl v Telegramu smazán.", es: "No se encontró el canal TeleDrive en esta cuenta; puede haberse eliminado en Telegram.", de: "Der TeleDrive-Kanal wurde in diesem Konto nicht gefunden; er wurde vielleicht in Telegram gelöscht.", fr: "Le canal TeleDrive est introuvable dans ce compte ; il a peut-être été supprimé dans Telegram.", tr: "TeleDrive kanalı bu hesapta bulunamadı; Telegram'da silinmiş olabilir.", tw: "此帳戶中未找到 TeleDrive 頻道；它可能已在 Telegram 中被刪除。", ko: "이 계정에서 TeleDrive 채널을 찾을 수 없습니다. Telegram에서 삭제됐을 수 있습니다."),
        "channel-ambiguous" => t!("Несколько закрытых каналов называются TeleDrive; переименуйте лишние в Telegram и повторите.", "More than one private channel is titled TeleDrive; rename the others in Telegram, then retry.", ja: "TeleDrive という非公開チャンネルが複数あります。他を Telegram で改名して再試行してください。", pt: "Mais de um canal privado se chama TeleDrive; renomeie os outros no Telegram e tente de novo.", zh: "有多个私人频道名为 TeleDrive；请在 Telegram 中重命名其他频道后重试。", cs: "Více soukromých kanálů se jmenuje TeleDrive; ostatní v Telegramu přejmenujte a zkuste znovu.", es: "Más de un canal privado se llama TeleDrive; renombra los demás en Telegram y reintenta.", de: "Mehrere private Kanäle heißen TeleDrive; die anderen in Telegram umbenennen und erneut versuchen.", fr: "Plusieurs canaux privés s'appellent TeleDrive ; renommez les autres dans Telegram, puis réessayez.", tr: "Birden çok özel kanalın adı TeleDrive; diğerlerini Telegram'da yeniden adlandırıp tekrar deneyin.", tw: "有多個私人頻道名為 TeleDrive；請在 Telegram 中重新命名其他頻道後重試。", ko: "TeleDrive라는 비공개 채널이 여러 개입니다. 나머지를 Telegram에서 이름 변경하고 다시 시도하세요."),
        "helper-died" => t!("Помощник rs-cloud остановился. Закройте и снова откройте панель.", "The rs-cloud helper stopped. Close and reopen the panel.", ja: "rs-cloud ヘルパーが停止しました。パネルを閉じて開き直してください。", pt: "O ajudante rs-cloud parou. Feche e reabra o painel.", zh: "rs-cloud 辅助程序已停止。请关闭并重新打开面板。", cs: "Pomocník rs-cloud se zastavil. Zavřete a znovu otevřete panel.", es: "El ayudante rs-cloud se detuvo. Cierra y reabre el panel.", de: "Der rs-cloud-Helfer wurde beendet. Panel schließen und erneut öffnen.", fr: "L'assistant rs-cloud s'est arrêté. Fermez et rouvrez le panneau.", tr: "rs-cloud yardımcısı durdu. Paneli kapatıp yeniden açın.", tw: "rs-cloud 輔助程式已停止。請關閉並重新開啟面板。", ko: "rs-cloud 도우미가 중지됐습니다. 패널을 닫았다가 다시 여세요."),
        "sign-up-required" => t!("У этого номера ещё нет аккаунта Telegram; сначала зарегистрируйтесь в официальном приложении.", "This number has no Telegram account yet; register in the official Telegram app first.", ja: "この番号にはまだ Telegram アカウントがありません。まず公式アプリで登録してください。", pt: "Este número ainda não tem conta no Telegram; registre-se primeiro no aplicativo oficial.", zh: "此号码还没有 Telegram 账户；请先在官方应用中注册。", cs: "Toto číslo ještě nemá účet Telegram; nejprve se zaregistrujte v oficiální aplikaci.", es: "Este número aún no tiene cuenta de Telegram; regístrate primero en la aplicación oficial.", de: "Diese Nummer hat noch kein Telegram-Konto; zuerst in der offiziellen App registrieren.", fr: "Ce numéro n'a pas encore de compte Telegram ; inscrivez-vous d'abord dans l'application officielle.", tr: "Bu numaranın henüz Telegram hesabı yok; önce resmi uygulamada kayıt olun.", tw: "此號碼還沒有 Telegram 帳戶；請先在官方應用程式中註冊。", ko: "이 번호에는 아직 Telegram 계정이 없습니다. 먼저 공식 앱에서 가입하세요."),
        _ => return message.to_string(),
    };
    text.to_string()
}

unsafe fn on_response(win: HWND, kind: Kind, resp: Response) {
    PANEL.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.in_flight = p.in_flight.saturating_sub(1);
        }
    });
    match resp {
        Response::Err { code, message } => {
            if code == "not-connected" || code == "helper-missing" {
                set_status(win, t!(
                    "В этой сборке нет подключения к Telegram (помощник rs-cloud без функции telegram).",
                    "This build has no Telegram connection (rs-cloud helper without the telegram feature).",
                    ja: "このビルドには Telegram 接続がありません（telegram 機能なしの rs-cloud ヘルパー）。",
                    pt: "Esta compilação não tem conexão com o Telegram (ajudante rs-cloud sem o recurso telegram).",
                    zh: "此版本没有 Telegram 连接（rs-cloud 辅助程序未启用 telegram 功能）。",
                    cs: "Tato verze nemá připojení k Telegramu (pomocník rs-cloud bez funkce telegram).",
                    es: "Esta compilación no tiene conexión con Telegram (ayudante rs-cloud sin la función telegram).",
                    de: "Dieser Build hat keine Telegram-Verbindung (rs-cloud-Helfer ohne telegram-Funktion).",
                    fr: "Cette version n'a pas de connexion Telegram (assistant rs-cloud sans la fonction telegram).",
                    tr: "Bu derlemede Telegram bağlantısı yok (telegram özelliği olmayan rs-cloud yardımcısı).",
                    tw: "此版本沒有 Telegram 連線（rs-cloud 輔助程式未啟用 telegram 功能）。",
                    ko: "이 빌드에는 Telegram 연결이 없습니다(telegram 기능 없는 rs-cloud 도우미)."
                ));
                return;
            }
            if matches!(code.as_str(), "code-expired" | "too-many-attempts" | "sign-up-required" | "session-revoked" | "not-signed-in") {
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.auth = "signed-out".into();
                        p.auto_listed = false;
                    }
                });
            }
            set_status(win, &tf!(
                "Ошибка: {}",
                "Error: {}",
                ja: "エラー: {}",
                pt: "Erro: {}",
                zh: "错误：{}",
                cs: "Chyba: {}",
                es: "Error: {}",
                de: "Fehler: {}",
                fr: "Erreur : {}",
                tr: "Hata: {}",
                tw: "錯誤：{}",
                ko: "오류: {}",
                error_text(&code, &message)
            ));
        }
        Response::Ok(fields) => {
            let ok = Response::Ok(fields.clone());
            let pairs = rs_cloud::ipc::fields(&ok);
            if let Some(auth) = field(&pairs, "auth") {
                PANEL.with_borrow_mut(|p| {
                    if let Some(p) = p {
                        p.auth = auth.to_string();
                    }
                });
                set_status(win, &auth_status(auth, field(&pairs, "phone"), field(&pairs, "hint")));
                if auth == "signed-in" && kind == Kind::Auth {
                    send(Request::List { trashed: false, refresh: true });
                    send(Request::Jobs);
                }
            }
            match kind {
                Kind::Status => {
                    // A stored session + opening the node = show the drive; connecting here
                    // is the explicit act of opening Cloud, not background work.
                    let should_list = field(&pairs, "session") == Some("stored")
                        && PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| !p.auto_listed && p.auth != "signed-in"));
                    if should_list {
                        PANEL.with_borrow_mut(|p| {
                            if let Some(p) = p {
                                p.auto_listed = true;
                            }
                        });
                        send(Request::List { trashed: false, refresh: true });
                        send(Request::Jobs);
                    } else if field(&pairs, "credentials") == Some("none") {
                        set_status(win, t!(
                            "Сначала сохраните api_id и api_hash с my.telegram.org.",
                            "First save your api_id and api_hash from my.telegram.org.",
                            ja: "まず my.telegram.org の api_id と api_hash を保存してください。",
                            pt: "Primeiro salve seu api_id e api_hash de my.telegram.org.",
                            zh: "请先保存 my.telegram.org 的 api_id 和 api_hash。",
                            cs: "Nejprve uložte api_id a api_hash z my.telegram.org.",
                            es: "Primero guarda tu api_id y api_hash de my.telegram.org.",
                            de: "Zuerst api_id und api_hash von my.telegram.org speichern.",
                            fr: "Enregistrez d'abord votre api_id et api_hash depuis my.telegram.org.",
                            tr: "Önce my.telegram.org adresinden api_id ve api_hash değerlerini kaydedin.",
                            tw: "請先儲存 my.telegram.org 的 api_id 和 api_hash。",
                            ko: "먼저 my.telegram.org의 api_id와 api_hash를 저장하세요."
                        ));
                    }
                }
                Kind::List => {
                    let mut ids = Vec::new();
                    let mut rows = Vec::new();
                    for f in &fields {
                        let parts: Vec<&str> = f.split('\t').collect();
                        if parts.len() == 6 && parts[0] == "entry" {
                            if let Ok(id) = parts[1].parse::<u64>() {
                                ids.push(id);
                                let size: u64 = parts[3].parse().unwrap_or(0);
                                let modified: i64 = parts[4].parse().unwrap_or(0);
                                rows.push(format!("{}   {}   {}", parts[2], fmt_size(size), fmt_date(modified)));
                            }
                        }
                    }
                    PANEL.with_borrow_mut(|p| {
                        if let Some(p) = p {
                            p.entries = ids;
                        }
                    });
                    fill_list(win, ID_ENTRIES, &rows);
                    if let Some(orphans) = field(&pairs, "orphans") {
                        if orphans != "0" {
                            set_status(win, &tf!(
                                "Вход выполнен. Незавершённых частей в канале: {} (остатки прерванных загрузок, не удалены).",
                                "Signed in. Unfinished chunk messages in the channel: {} (leftovers of interrupted uploads, not deleted).",
                                ja: "サインイン済み。チャンネル内の未完了チャンク: {}（中断したアップロードの残り、未削除）。",
                                pt: "Login feito. Partes inacabadas no canal: {} (restos de envios interrompidos, não excluídos).",
                                zh: "已登录。频道中未完成的块消息：{}（中断上传的残留，未删除）。",
                                cs: "Přihlášeno. Nedokončených částí v kanálu: {} (zbytky přerušených nahrávání, nesmazáno).",
                                es: "Sesión iniciada. Partes sin terminar en el canal: {} (restos de subidas interrumpidas, no eliminados).",
                                de: "Angemeldet. Unfertige Chunk-Nachrichten im Kanal: {} (Reste abgebrochener Uploads, nicht gelöscht).",
                                fr: "Connecté. Morceaux inachevés dans le canal : {} (restes d'envois interrompus, non supprimés).",
                                tr: "Giriş yapıldı. Kanalda yarım parça mesajı: {} (yarıda kalan yüklemelerin artıkları, silinmedi).",
                                tw: "已登入。頻道中未完成的區塊訊息：{}（中斷上傳的殘留，未刪除）。",
                                ko: "로그인했습니다. 채널의 미완성 청크 메시지: {}(중단된 업로드 잔여물, 삭제되지 않음).",
                                orphans
                            ));
                        }
                    }
                }
                Kind::Jobs => {
                    let mut ids = Vec::new();
                    let mut rows = Vec::new();
                    let mut newly_done = false;
                    for f in &fields {
                        let parts: Vec<&str> = f.split('\t').collect();
                        if parts.len() == 8 && parts[0] == "job" {
                            if let Ok(id) = parts[1].parse::<u64>() {
                                ids.push(id);
                                let done: u64 = parts[4].parse().unwrap_or(0);
                                let total: u64 = parts[5].parse().unwrap_or(0);
                                let pct = if total == 0 { 100 } else { done * 100 / total };
                                let arrow = if parts[2] == "upload" { "↑" } else { "↓" };
                                if parts[3] == "done" {
                                    newly_done |= PANEL.with_borrow_mut(|p| match p {
                                        Some(p) if !p.done_seen.contains(&id) => {
                                            p.done_seen.push(id);
                                            true
                                        }
                                        _ => false,
                                    });
                                }
                                let mut row = format!("{arrow} {}   {pct}%   {}", parts[6], job_state_text(parts[3]));
                                if !parts[7].is_empty() {
                                    row.push_str("   ");
                                    row.push_str(parts[7]);
                                }
                                rows.push(row);
                            }
                        }
                    }
                    PANEL.with_borrow_mut(|p| {
                        if let Some(p) = p {
                            p.jobs = ids;
                        }
                    });
                    fill_list(win, ID_JOBS, &rows);
                    if newly_done {
                        // A finished upload/download changes the listing; show it without
                        // making the user press Refresh (cached index, no channel rescan).
                        send(Request::List { trashed: show_trash(win), refresh: false });
                    }
                }
                Kind::Transfer => {
                    send(Request::List { trashed: show_trash(win), refresh: false });
                    send(Request::Jobs);
                }
                Kind::JobCtl => send(Request::Jobs),
                _ => {}
            }
        }
    }
}

unsafe fn show_trash(win: HWND) -> bool {
    let check = GetDlgItem(win, ID_SHOW_TRASH as i32);
    !check.is_null() && SendMessageW(check, BM_GETCHECK, 0, 0) == 1
}

unsafe fn save_creds(win: HWND) {
    let api_id: i32 = edit_text(win, ID_API_ID).trim().parse().unwrap_or(0);
    let api_hash = edit_text(win, ID_API_HASH);
    // The hash leaves the edit box into the DPAPI store only; both boxes are cleared either way.
    // Re-saving the same keys keeps the session and channel; different keys start clean.
    let result = rs_cloud::creds::Creds::new(api_id, &api_hash).and_then(|mut c| {
        if let Ok(Some(old)) = rs_cloud::creds::load() {
            if old.api_id == c.api_id && old.api_hash == c.api_hash {
                c.session_hex = old.session_hex;
                c.channel_id = old.channel_id;
                c.channel_access_hash = old.channel_access_hash;
            }
        }
        rs_cloud::creds::save(&c)
    });
    clear_edit(win, ID_API_ID);
    clear_edit(win, ID_API_HASH);
    match result {
        Ok(()) => {
            // New keys mean a new helper: no connection may survive on the old credentials.
            stop_helper();
            if rs_cloud::settings::load().enabled {
                spawn_helper(win);
                send(Request::Status);
            }
            set_status(win, &auth_status("signed-out", None, None));
        }
        Err(_) => warn(win, t!(
            "Не удалось сохранить: api_id — положительное число, api_hash — 32 шестнадцатеричных символа с my.telegram.org.",
            "Could not save: api_id is a positive number and api_hash is 32 hex characters, both from my.telegram.org.",
            ja: "保存できませんでした。api_id は正の数、api_hash は my.telegram.org の 32 桁の16進数です。",
            pt: "Não foi possível salvar: api_id é um número positivo e api_hash são 32 caracteres hexadecimais, ambos de my.telegram.org.",
            zh: "无法保存：api_id 为正数，api_hash 为 my.telegram.org 的 32 位十六进制字符。",
            cs: "Nepodařilo se uložit: api_id je kladné číslo a api_hash 32 hex znaků z my.telegram.org.",
            es: "No se pudo guardar: api_id es un número positivo y api_hash son 32 caracteres hexadecimales, ambos de my.telegram.org.",
            de: "Speichern fehlgeschlagen: api_id ist eine positive Zahl, api_hash sind 32 Hex-Zeichen, beides von my.telegram.org.",
            fr: "Enregistrement impossible : api_id est un nombre positif et api_hash compte 32 caractères hexadécimaux, tous deux depuis my.telegram.org.",
            tr: "Kaydedilemedi: api_id pozitif bir sayı, api_hash ise my.telegram.org adresinden 32 onaltılık karakterdir.",
            tw: "無法儲存：api_id 為正數，api_hash 為 my.telegram.org 的 32 位十六進位字元。",
            ko: "저장할 수 없습니다. api_id는 양수이고 api_hash는 my.telegram.org의 16진수 32자입니다."
        )),
    }
}

unsafe fn delete_creds(win: HWND) {
    let prompt = t!(
        "Удалить сохранённые ключи и сессию Telegram с этого компьютера?",
        "Delete the stored Telegram credentials and session from this PC?",
        ja: "この PC に保存された Telegram の認証情報とセッションを削除しますか？",
        pt: "Excluir as credenciais e a sessão do Telegram salvas neste PC?",
        zh: "删除此电脑上保存的 Telegram 凭据和会话？",
        cs: "Smazat uložené přihlašovací údaje a relaci Telegramu z tohoto PC?",
        es: "¿Eliminar las credenciales y la sesión de Telegram guardadas en este PC?",
        de: "Die gespeicherten Telegram-Zugangsdaten und die Sitzung von diesem PC löschen?",
        fr: "Supprimer les identifiants et la session Telegram enregistrés sur ce PC ?",
        tr: "Bu bilgisayarda kayıtlı Telegram kimlik bilgileri ve oturumu silinsin mi?",
        tw: "刪除此電腦上儲存的 Telegram 憑證和工作階段？",
        ko: "이 PC에 저장된 Telegram 자격 증명과 세션을 삭제하시겠습니까?"
    );
    if MessageBoxW(win, w(prompt).as_ptr(), w("TeleDrive").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        return;
    }
    // Stop the helper first: deleting the store under a live connection would leave the
    // session usable in memory after the user asked for it to be gone.
    stop_helper();
    match rs_cloud::creds::delete() {
        Ok(()) => {
            fill_list(win, ID_ENTRIES, &[]);
            fill_list(win, ID_JOBS, &[]);
            if rs_cloud::settings::load().enabled {
                spawn_helper(win);
                send(Request::Status);
            }
            set_status(win, &auth_status("signed-out", None, None));
        }
        Err(_) => warn(win, t!(
            "Не удалось удалить ключи.",
            "Could not delete the credentials.",
            ja: "認証情報を削除できませんでした。",
            pt: "Não foi possível excluir as credenciais.",
            zh: "无法删除凭据。",
            cs: "Nepodařilo se smazat přihlašovací údaje.",
            es: "No se pudieron eliminar las credenciales.",
            de: "Die Zugangsdaten konnten nicht gelöscht werden.",
            fr: "Impossible de supprimer les identifiants.",
            tr: "Kimlik bilgileri silinemedi.",
            tw: "無法刪除憑證。",
            ko: "자격 증명을 삭제할 수 없습니다."
        )),
    }
}

unsafe fn pick_file(win: HWND) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut file = [0u16; 1024];
    let filter: Vec<u16> = "All files\0*.*\0\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = win;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    (GetOpenFileNameW(&mut ofn) != 0)
        .then(|| String::from_utf16_lossy(&file[..file.iter().position(|&c| c == 0).unwrap_or(0)]))
}

unsafe fn pick_folder(win: HWND) -> Option<String> {
    use windows_sys::Win32::UI::Shell::{BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW, SHGetPathFromIDListW};
    let mut info: BROWSEINFOW = std::mem::zeroed();
    info.hwndOwner = win;
    info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    let mut path = [0u16; 260];
    let item = SHBrowseForFolderW(&info);
    if item.is_null() {
        return None;
    }
    let ok = SHGetPathFromIDListW(item, path.as_mut_ptr()) != 0;
    windows_sys::Win32::System::Com::CoTaskMemFree(item as _);
    ok.then(|| String::from_utf16_lossy(&path[..path.iter().position(|&c| c == 0).unwrap_or(0)]))
}

unsafe fn selected_entry(win: HWND) -> Option<u64> {
    let sel = selected(win, ID_ENTRIES)?;
    PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.entries.get(sel).copied()))
}

unsafe fn selected_job(win: HWND) -> Option<u64> {
    let sel = selected(win, ID_JOBS)?;
    PANEL.with_borrow(|p| p.as_ref().and_then(|p| p.jobs.get(sel).copied()))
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
        WM_TIMER => {
            // A deferred helper start (previous helper still exiting) lands here.
            let pending = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.pending_spawn));
            if pending && rs_cloud::settings::load().enabled && HELPER_PID.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                spawn_helper(h);
                send(Request::Status);
            }
            // Job progress while the panel is open; skipped while a request is in flight so
            // a slow channel scan cannot pile up polls behind it.
            let poll = PANEL.with_borrow(|p| {
                p.as_ref().is_some_and(|p| p.helper.is_some() && p.in_flight == 0 && p.auth == "signed-in")
            });
            if poll {
                send(Request::Jobs);
            }
            0
        }
        WM_HELPER => {
            let (generation, kind, resp) = *Box::from_raw(lp as *mut (u64, Kind, Response));
            // Only from the current helper while still enabled: a late answer must not
            // resurrect a status after disabling or overwrite a restarted helper's state.
            let current = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.generation == generation));
            if current && rs_cloud::settings::load().enabled {
                on_response(h, kind, resp);
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            SetTextColor(wp as _, pal().text);
            SetBkColor(wp as _, pal().bg);
            PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.brush)) as LRESULT
        }
        WM_DRAWITEM => {
            draw_item(lp);
            1
        }
        WM_COMMAND => {
            let (id, code) = (wp & 0xffff, (wp >> 16) & 0xffff);
            match (id, code) {
                (ID_ENABLE, 0) => {
                    let on = SendMessageW(GetDlgItem(h, ID_ENABLE as i32), BM_GETCHECK, 0, 0) == 1;
                    let _ = rs_cloud::settings::save(&rs_cloud::settings::Settings { enabled: on });
                    if on {
                        spawn_helper(h);
                        send(Request::Status);
                    } else {
                        stop_helper();
                        fill_list(h, ID_ENTRIES, &[]);
                        fill_list(h, ID_JOBS, &[]);
                        set_status(h, t!(
                            "TeleDrive выключен: фоновых процессов и сети нет.",
                            "TeleDrive is off: no background process, no network.",
                            ja: "クラウドはオフです。バックグラウンド処理も通信もありません。",
                            pt: "A nuvem está desligada: sem processo em segundo plano, sem rede.",
                            zh: "云盘已关闭：无后台进程，无网络。",
                            cs: "Cloud je vypnutý: žádný proces na pozadí, žádná síť.",
                            es: "La nube está desactivada: sin proceso en segundo plano ni red.",
                            de: "Cloud ist aus: kein Hintergrundprozess, kein Netzwerk.",
                            fr: "Le cloud est désactivé : aucun processus en arrière-plan, aucun réseau.",
                            tr: "Bulut kapalı: arka plan işlemi ve ağ yok.",
                            tw: "雲端已關閉：無背景程序，無網路。",
                            ko: "클라우드가 꺼져 있습니다. 백그라운드 프로세스도 네트워크도 없습니다."
                        ));
                    }
                }
                (ID_SAVE, 0) => save_creds(h),
                (ID_DELETE, 0) => delete_creds(h),
                (ID_SEND_CODE, 0) => {
                    let phone = edit_text(h, ID_PHONE);
                    send(Request::AuthBegin { phone });
                }
                (ID_SIGN_IN, 0) => {
                    let awaiting_password = PANEL.with_borrow(|p| p.as_ref().is_some_and(|p| p.auth == "awaiting-password"));
                    if awaiting_password {
                        let password = edit_text(h, ID_PASSWORD);
                        clear_edit(h, ID_PASSWORD);
                        send(Request::AuthPassword { password });
                    } else {
                        let code = edit_text(h, ID_CODE);
                        clear_edit(h, ID_CODE);
                        send(Request::AuthCode { code });
                    }
                }
                (ID_SIGN_OUT, 0) => send(Request::SignOut),
                (ID_SHOW_TRASH, 0) => {
                    let trash = show_trash(h);
                    let item = GetDlgItem(h, ID_TRASH as i32);
                    if !item.is_null() {
                        SetWindowTextW(item, w(if trash { restore_text() } else { trash_text() }).as_ptr());
                    }
                    send(Request::List { trashed: trash, refresh: false });
                }
                (ID_REFRESH, 0) => send(Request::List { trashed: show_trash(h), refresh: true }),
                (ID_UPLOAD, 0) => {
                    if let Some(path) = pick_file(h) {
                        send(Request::Upload { path });
                    }
                }
                (ID_DOWNLOAD, 0) | (ID_ENTRIES, LBN_DBLCLK) => {
                    if let Some(entry) = selected_entry(h) {
                        if let Some(dest_dir) = pick_folder(h) {
                            send(Request::Download { entry, dest_dir });
                        }
                    }
                }
                (ID_TRASH, 0) => {
                    if let Some(entry) = selected_entry(h) {
                        if show_trash(h) {
                            send(Request::Restore { entry });
                        } else {
                            send(Request::Trash { entry });
                        }
                    }
                }
                (ID_PURGE, 0) => {
                    if let Some(entry) = selected_entry(h) {
                        let prompt = t!(
                            "Удалить этот файл из TeleDrive навсегда? Части, нужные другим копиям, останутся.",
                            "Permanently delete this file from TeleDrive? Chunks other copies need will stay.",
                            ja: "このファイルをクラウドから完全に削除しますか？他のコピーに必要なチャンクは残ります。",
                            pt: "Excluir este arquivo da nuvem permanentemente? As partes de que outras cópias precisam ficam.",
                            zh: "从云盘永久删除此文件？其他副本需要的块会保留。",
                            cs: "Trvale smazat tento soubor z cloudu? Části potřebné pro jiné kopie zůstanou.",
                            es: "¿Eliminar este archivo de la nube para siempre? Las partes que otras copias necesitan se quedan.",
                            de: "Diese Datei endgültig aus der Cloud löschen? Chunks, die andere Kopien brauchen, bleiben.",
                            fr: "Supprimer définitivement ce fichier du cloud ? Les morceaux nécessaires aux autres copies resteront.",
                            tr: "Bu dosya buluttan kalıcı olarak silinsin mi? Diğer kopyaların ihtiyaç duyduğu parçalar kalır.",
                            tw: "從雲端永久刪除此檔案？其他副本需要的區塊會保留。",
                            ko: "이 파일을 클라우드에서 영구 삭제하시겠습니까? 다른 사본에 필요한 청크는 남습니다."
                        );
                        if MessageBoxW(h, w(prompt).as_ptr(), w("TeleDrive").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES {
                            send(Request::Purge { entry });
                        }
                    }
                }
                (ID_JOB_PAUSE, 0) => {
                    if let Some(job) = selected_job(h) {
                        send(Request::JobPause { job });
                    }
                }
                (ID_JOB_RESUME, 0) => {
                    if let Some(job) = selected_job(h) {
                        send(Request::JobResume { job });
                    }
                }
                (ID_JOB_CANCEL, 0) => {
                    if let Some(job) = selected_job(h) {
                        send(Request::JobCancel { job });
                    }
                }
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

fn trash_text() -> &'static str {
    t!("В корзину", "Trash", ja: "ゴミ箱へ", pt: "Lixeira", zh: "移至回收站", cs: "Do koše", es: "Papelera", de: "Papierkorb", fr: "Corbeille", tr: "Çöp kutusu", tw: "移至回收筒", ko: "휴지통")
}

fn restore_text() -> &'static str {
    t!("Восстановить", "Restore", ja: "復元", pt: "Restaurar", zh: "恢复", cs: "Obnovit", es: "Restaurar", de: "Wiederherstellen", fr: "Restaurer", tr: "Geri yükle", tw: "還原", ko: "복원")
}

/// Explorer-style owner drawing: themed rounded buttons (accent for the primary
/// actions) and file rows on the palette surface, instead of plain Win32 gray.
unsafe fn draw_item(lp: LPARAM) {
    use windows_sys::Win32::Graphics::Gdi::{DrawTextW, SelectObject, SetBkMode, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, TRANSPARENT};
    #[repr(C)]
    struct DrawItem {
        ctl_type: u32, ctl_id: u32, item_id: u32, item_action: u32, item_state: u32,
        hwnd_item: HWND, hdc: isize, rc: RECT, item_data: usize,
    }
    let di = &*(lp as *const DrawItem);
    let pal = pal();
    let primary = matches!(di.ctl_id as usize, ID_SIGN_IN | ID_UPLOAD);
    let selected = di.item_state & ODS_SELECTED != 0;
    let disabled = di.item_state & ODS_DISABLED != 0;
    let bg = if primary && !disabled { pal.accent } else if selected { pal.active } else { pal.hover };
    let fg = if disabled { pal.dim } else if primary { 0x00FF_FFFF } else { pal.text };
    ui::fill(di.hdc as _, di.rc, bg, sc(6));
    if di.item_state & ODS_FOCUS != 0 {
        let mut r = di.rc;
        r.left += 2; r.top += 2; r.right -= 2; r.bottom -= 2;
        ui::fill(di.hdc as _, r, bg, sc(5));
    }
    let font = PANEL.with_borrow(|p| p.as_ref().map_or(0, |p| p.font));
    if font != 0 {
        SelectObject(di.hdc as _, font as _);
    }
    SetBkMode(di.hdc as _, TRANSPARENT as i32);
    SetTextColor(di.hdc as _, fg);
    let mut text = String::new();
    if di.ctl_id as usize == ID_ENTRIES || di.ctl_id as usize == ID_JOBS {
        // List rows carry their text in the listbox itself.
        let len = SendMessageW(di.hwnd_item, 0x018A, di.item_id as usize, 0); // LB_GETTEXTLEN
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            SendMessageW(di.hwnd_item, 0x0189, di.item_id as usize, buf.as_mut_ptr() as isize); // LB_GETTEXT
            text = String::from_utf16_lossy(&buf[..len as usize]);
        }
    } else {
        let len = GetWindowTextLengthW(di.hwnd_item);
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            GetWindowTextW(di.hwnd_item, buf.as_mut_ptr(), buf.len() as i32);
            text = String::from_utf16_lossy(&buf[..len as usize]);
        }
    }
    let mut r = di.rc;
    let flags = if di.ctl_id as usize == ID_ENTRIES || di.ctl_id as usize == ID_JOBS {
        r.left += sc(10);
        DT_LEFT | DT_SINGLELINE | DT_VCENTER
    } else {
        DT_CENTER | DT_SINGLELINE | DT_VCENTER
    };
    DrawTextW(di.hdc as _, w(&text).as_ptr(), -1, &mut r, flags);
}

unsafe fn control(win: HWND, inst: HINSTANCE, font: isize, class: &str, text: &str, style: u32, x: i32, y: i32, wdt: i32, hgt: i32, id: usize) -> HWND {
    // Push buttons and lists are owner-drawn in the explorer palette; checkboxes stay
    // native so their tick remains the system one.
    let style = if class == "BUTTON" && style & BS_AUTOCHECKBOX == 0 {
        style | BS_OWNERDRAW
    } else if class == "LISTBOX" {
        style | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS
    } else {
        style
    };
    let c = CreateWindowExW(0, w(class).as_ptr(), w(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, sc(x), sc(y), sc(wdt), sc(hgt), win, id as HMENU, inst, ptr::null());
    if class == "LISTBOX" && !c.is_null() {
        SendMessageW(c, 0x01A0, 0, sc(26) as isize); // LB_SETITEMHEIGHT: explorer-like rows
    }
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
    let mut r = RECT { left: 0, top: 0, right: sc(560), bottom: sc(748) };
    AdjustWindowRectEx(&mut r, style, 0, ex);
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let mut orc: RECT = std::mem::zeroed();
    GetWindowRect(if owner.is_null() { GetDesktopWindow() } else { owner }, &mut orc);
    let (x, y) = ((orc.left + orc.right - ww) / 2, (orc.top + orc.bottom - wh) / 2);
    let title = w(t!(
        "TeleDrive — ваш Telegram как диск",
        "TeleDrive — your Telegram as a drive",
        ja: "TeleDrive — あなたの Telegram をドライブに",
        pt: "TeleDrive — seu Telegram como unidade",
        zh: "TeleDrive — 将您的 Telegram 用作磁盘",
        cs: "TeleDrive — váš Telegram jako disk",
        es: "TeleDrive — tu Telegram como unidad",
        de: "TeleDrive — Ihr Telegram als Laufwerk",
        fr: "TeleDrive — votre Telegram comme disque",
        tr: "TeleDrive — Telegram'ınız bir sürücü olarak",
        tw: "TeleDrive — 將您的 Telegram 用作磁碟",
        ko: "TeleDrive — 내 Telegram을 드라이브로"
    ));
    let win = CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), style, x, y, ww, wh, owner, ptr::null_mut(), inst, ptr::null());
    if win.is_null() {
        return;
    }
    let font = ui::font(13, 400, ui_face());
    let brush = CreateSolidBrush(pal().bg) as isize;
    PANEL.set(Some(Panel {
        done: false,
        brush,
        font,
        helper: None,
        in_flight: 0,
        auth: "signed-out".into(),
        entries: Vec::new(),
        jobs: Vec::new(),
        auto_listed: false,
        generation: 0,
        pending_spawn: false,
        done_seen: Vec::new(),
    }));

    let intro = t!(
        "Файлы хранятся документами в закрытом канале вашего собственного аккаунта Telegram — не на серверах WinRust. Нужны api_id и api_hash с my.telegram.org; они и сессия шифруются DPAPI. Ограничения на размер файла нет: файл любого размера автоматически режется на части по 512 МБ в Telegram, в списке остаётся исходный размер, а при скачивании части собираются обратно в один файл. TeleDrive выключен по умолчанию.",
        "Files are stored as documents in a private channel of your own Telegram account — not on WinRust servers. You need an api_id and api_hash from my.telegram.org; they and the session are DPAPI-encrypted. There is no per-file size limit: a file of any size is split automatically into 512 MB pieces in Telegram, the list here keeps its original size, and downloading joins the pieces back into one file. TeleDrive is off by default.",
        ja: "ファイルはあなた自身の Telegram アカウントの非公開チャンネルに保存されます。my.telegram.org の api_id と api_hash が必要で、セッションとともに DPAPI で暗号化されます。ファイルサイズの上限はありません。どんな大きさのファイルも Telegram 上で 512 MB ごとに自動分割され、一覧には元のサイズが表示され、ダウンロード時に再び一つのファイルに戻ります。TeleDrive は既定でオフです。",
        pt: "Os arquivos ficam em um canal privado da sua própria conta do Telegram. Você precisa de api_id e api_hash de my.telegram.org, criptografados com DPAPI junto da sessão. Não há limite de tamanho por arquivo: qualquer arquivo é dividido automaticamente em partes de 512 MB no Telegram, a lista mantém o tamanho original e o download junta tudo de volta. O TeleDrive vem desligado.",
        zh: "文件存放在您自己的 Telegram 账户的私人频道中。需要 my.telegram.org 的 api_id 和 api_hash，它们与会话都经 DPAPI 加密。没有单文件大小限制：任何大小的文件都会在 Telegram 中自动拆成 512 MB 的块，列表中保留原始大小，下载时再合并回一个文件。TeleDrive 默认关闭。",
        cs: "Soubory jsou v soukromém kanálu vašeho vlastního účtu Telegram. Potřebujete api_id a api_hash z my.telegram.org, šifrované DPAPI spolu s relací. Limit velikosti souboru není: soubor libovolné velikosti se v Telegramu automaticky dělí na části po 512 MB, seznam ukazuje původní velikost a stažení části zase spojí. TeleDrive je ve výchozím stavu vypnutý.",
        es: "Los archivos viven en un canal privado de tu propia cuenta de Telegram. Necesitas api_id y api_hash de my.telegram.org, cifrados con DPAPI junto a la sesión. No hay límite de tamaño por archivo: cualquier archivo se divide automáticamente en partes de 512 MB en Telegram, la lista conserva el tamaño original y la descarga lo vuelve a unir. TeleDrive viene desactivado.",
        de: "Dateien liegen in einem privaten Kanal Ihres eigenen Telegram-Kontos. Sie brauchen api_id und api_hash von my.telegram.org, mit DPAPI samt Sitzung verschlüsselt. Es gibt kein Größenlimit pro Datei: Jede Datei wird in Telegram automatisch in 512-MB-Stücke geteilt, die Liste zeigt die Originalgröße, und der Download fügt sie wieder zusammen. TeleDrive ist standardmäßig aus.",
        fr: "Les fichiers vivent dans un canal privé de votre propre compte Telegram. Il faut un api_id et un api_hash de my.telegram.org, chiffrés par DPAPI avec la session. Aucune limite de taille par fichier : tout fichier est découpé automatiquement en morceaux de 512 Mo dans Telegram, la liste garde la taille d'origine et le téléchargement recolle les morceaux. TeleDrive est désactivé par défaut.",
        tr: "Dosyalar kendi Telegram hesabınızın özel bir kanalında saklanır. my.telegram.org adresinden api_id ve api_hash gerekir; oturumla birlikte DPAPI ile şifrelenirler. Dosya boyutu sınırı yoktur: her dosya Telegram'da otomatik olarak 512 MB parçalara bölünür, listede özgün boyut görünür, indirme parçaları yeniden birleştirir. TeleDrive varsayılan olarak kapalıdır.",
        tw: "檔案存放在您自己的 Telegram 帳戶的私人頻道中。需要 my.telegram.org 的 api_id 和 api_hash，它們與工作階段都經 DPAPI 加密。沒有單一檔案大小限制：任何大小的檔案都會在 Telegram 中自動拆成 512 MB 的區塊，清單保留原始大小，下載時再合併回一個檔案。TeleDrive 預設關閉。",
        ko: "파일은 본인 Telegram 계정의 비공개 채널에 저장됩니다. my.telegram.org의 api_id와 api_hash가 필요하며 세션과 함께 DPAPI로 암호화됩니다. 파일 크기 제한은 없습니다. 어떤 파일이든 Telegram에서 512MB 조각으로 자동 분할되고, 목록에는 원래 크기가 표시되며, 다운로드하면 다시 하나의 파일로 합쳐집니다. TeleDrive는 기본적으로 꺼져 있습니다."
    );
    control(win, inst, font, "STATIC", intro, 0, 18, 12, 524, 72, 0);
    control(win, inst, font, "BUTTON", t!("Включить TeleDrive", "Enable TeleDrive", ja: "TeleDrive を有効にする", pt: "Ativar o TeleDrive", zh: "启用 TeleDrive", cs: "Povolit TeleDrive", es: "Activar TeleDrive", de: "TeleDrive aktivieren", fr: "Activer TeleDrive", tr: "TeleDrive etkinleştir", tw: "啟用 TeleDrive", ko: "TeleDrive 사용"), BS_AUTOCHECKBOX | WS_TABSTOP, 18, 90, 220, 24, ID_ENABLE);
    control(win, inst, font, "BUTTON", t!("Выйти", "Sign out", ja: "サインアウト", pt: "Sair", zh: "退出登录", cs: "Odhlásit se", es: "Cerrar sesión", de: "Abmelden", fr: "Se déconnecter", tr: "Çıkış yap", tw: "登出", ko: "로그아웃"), WS_TABSTOP, 412, 88, 130, 28, ID_SIGN_OUT);
    control(win, inst, font, "STATIC", "api_id", 0, 18, 124, 110, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, 132, 120, 410, 26, ID_API_ID);
    control(win, inst, font, "STATIC", "api_hash", 0, 18, 156, 110, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, 132, 152, 410, 26, ID_API_HASH);
    control(win, inst, font, "BUTTON", t!("Сохранить ключи", "Save credentials", ja: "認証情報を保存", pt: "Salvar credenciais", zh: "保存凭据", cs: "Uložit přihlašovací údaje", es: "Guardar credenciales", de: "Zugangsdaten speichern", fr: "Enregistrer les identifiants", tr: "Kimlik bilgilerini kaydet", tw: "儲存憑證", ko: "자격 증명 저장"), WS_TABSTOP, 132, 186, 200, 30, ID_SAVE);
    control(win, inst, font, "BUTTON", t!("Удалить ключи…", "Delete credentials…", ja: "認証情報を削除…", pt: "Excluir credenciais…", zh: "删除凭据…", cs: "Smazat přihlašovací údaje…", es: "Eliminar credenciales…", de: "Zugangsdaten löschen…", fr: "Supprimer les identifiants…", tr: "Kimlik bilgilerini sil…", tw: "刪除憑證…", ko: "자격 증명 삭제…"), WS_TABSTOP, 342, 186, 200, 30, ID_DELETE);
    control(win, inst, font, "STATIC", t!("Телефон", "Phone", ja: "電話番号", pt: "Telefone", zh: "手机号", cs: "Telefon", es: "Teléfono", de: "Telefon", fr: "Téléphone", tr: "Telefon", tw: "手機號碼", ko: "전화번호"), 0, 18, 230, 110, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL, 132, 226, 270, 26, ID_PHONE);
    control(win, inst, font, "BUTTON", t!("Отправить код", "Send code", ja: "コードを送信", pt: "Enviar código", zh: "发送验证码", cs: "Odeslat kód", es: "Enviar código", de: "Code senden", fr: "Envoyer le code", tr: "Kod gönder", tw: "傳送驗證碼", ko: "코드 보내기"), WS_TABSTOP, 412, 224, 130, 30, ID_SEND_CODE);
    control(win, inst, font, "STATIC", t!("Код входа", "Login code", ja: "ログインコード", pt: "Código de login", zh: "登录验证码", cs: "Přihlašovací kód", es: "Código de acceso", de: "Anmeldecode", fr: "Code de connexion", tr: "Giriş kodu", tw: "登入驗證碼", ko: "로그인 코드"), 0, 18, 264, 110, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, 132, 260, 180, 26, ID_CODE);
    control(win, inst, font, "BUTTON", t!("Войти", "Sign in", ja: "サインイン", pt: "Entrar", zh: "登录", cs: "Přihlásit se", es: "Iniciar sesión", de: "Anmelden", fr: "Se connecter", tr: "Giriş yap", tw: "登入", ko: "로그인"), WS_TABSTOP, 322, 258, 220, 30, ID_SIGN_IN);
    control(win, inst, font, "STATIC", t!("Пароль 2FA", "2FA password", ja: "2FA パスワード", pt: "Senha 2FA", zh: "2FA 密码", cs: "Heslo 2FA", es: "Contraseña 2FA", de: "2FA-Passwort", fr: "Mot de passe 2FA", tr: "2FA parolası", tw: "2FA 密碼", ko: "2FA 비밀번호"), 0, 18, 298, 110, 20, 0);
    control(win, inst, font, "EDIT", "", WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD, 132, 294, 410, 26, ID_PASSWORD);
    control(win, inst, font, "STATIC", "", 0, 18, 328, 524, 36, ID_STATUS);
    control(win, inst, font, "STATIC", t!("Файлы", "Files", ja: "ファイル", pt: "Arquivos", zh: "文件", cs: "Soubory", es: "Archivos", de: "Dateien", fr: "Fichiers", tr: "Dosyalar", tw: "檔案", ko: "파일"), 0, 18, 370, 110, 20, 0);
    control(win, inst, font, "BUTTON", t!("Показать корзину", "Show trash", ja: "ゴミ箱を表示", pt: "Mostrar lixeira", zh: "显示回收站", cs: "Zobrazit koš", es: "Mostrar papelera", de: "Papierkorb zeigen", fr: "Afficher la corbeille", tr: "Çöp kutusunu göster", tw: "顯示回收筒", ko: "휴지통 표시"), BS_AUTOCHECKBOX | WS_TABSTOP, 132, 368, 200, 24, ID_SHOW_TRASH);
    control(win, inst, font, "BUTTON", t!("Обновить", "Refresh", ja: "更新", pt: "Atualizar", zh: "刷新", cs: "Obnovit", es: "Actualizar", de: "Aktualisieren", fr: "Actualiser", tr: "Yenile", tw: "重新整理", ko: "새로 고침"), WS_TABSTOP, 412, 364, 130, 30, ID_REFRESH);
    control(win, inst, font, "LISTBOX", "", WS_BORDER | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, 18, 400, 524, 148, ID_ENTRIES);
    control(win, inst, font, "BUTTON", t!("Загрузить…", "Upload…", ja: "アップロード…", pt: "Enviar…", zh: "上传…", cs: "Nahrát…", es: "Subir…", de: "Hochladen…", fr: "Envoyer…", tr: "Yükle…", tw: "上傳…", ko: "업로드…"), WS_TABSTOP, 18, 556, 124, 30, ID_UPLOAD);
    control(win, inst, font, "BUTTON", t!("Скачать…", "Download…", ja: "ダウンロード…", pt: "Baixar…", zh: "下载…", cs: "Stáhnout…", es: "Descargar…", de: "Herunterladen…", fr: "Télécharger…", tr: "İndir…", tw: "下載…", ko: "다운로드…"), WS_TABSTOP, 150, 556, 124, 30, ID_DOWNLOAD);
    control(win, inst, font, "BUTTON", trash_text(), WS_TABSTOP, 282, 556, 124, 30, ID_TRASH);
    control(win, inst, font, "BUTTON", t!("Удалить навсегда…", "Purge…", ja: "完全削除…", pt: "Excluir de vez…", zh: "永久删除…", cs: "Smazat natrvalo…", es: "Eliminar para siempre…", de: "Endgültig löschen…", fr: "Supprimer définitivement…", tr: "Kalıcı sil…", tw: "永久刪除…", ko: "영구 삭제…"), WS_TABSTOP, 414, 556, 128, 30, ID_PURGE);
    control(win, inst, font, "STATIC", t!("Передачи", "Transfers", ja: "転送", pt: "Transferências", zh: "传输", cs: "Přenosy", es: "Transferencias", de: "Übertragungen", fr: "Transferts", tr: "Aktarımlar", tw: "傳輸", ko: "전송"), 0, 18, 598, 110, 20, 0);
    control(win, inst, font, "LISTBOX", "", WS_BORDER | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT, 18, 622, 524, 72, ID_JOBS);
    control(win, inst, font, "BUTTON", t!("Пауза", "Pause", ja: "一時停止", pt: "Pausar", zh: "暂停", cs: "Pozastavit", es: "Pausar", de: "Pause", fr: "Pause", tr: "Duraklat", tw: "暫停", ko: "일시 중지"), WS_TABSTOP, 18, 702, 100, 30, ID_JOB_PAUSE);
    control(win, inst, font, "BUTTON", t!("Продолжить", "Resume", ja: "再開", pt: "Retomar", zh: "继续", cs: "Pokračovat", es: "Reanudar", de: "Fortsetzen", fr: "Reprendre", tr: "Sürdür", tw: "繼續", ko: "계속"), WS_TABSTOP, 126, 702, 110, 30, ID_JOB_RESUME);
    control(win, inst, font, "BUTTON", t!("Отменить", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", cs: "Zrušit", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消", ko: "취소"), WS_TABSTOP, 244, 702, 100, 30, ID_JOB_CANCEL);
    control(win, inst, font, "BUTTON", t!("Закрыть", "Close", ja: "閉じる", pt: "Fechar", zh: "关闭", cs: "Zavřít", es: "Cerrar", de: "Schließen", fr: "Fermer", tr: "Kapat", tw: "關閉", ko: "닫기"), WS_TABSTOP, 442, 702, 100, 30, 2);
    refresh_toggle(win);
    ui::dark_title(win);
    if !owner.is_null() {
        EnableWindow(owner, 0);
    }
    ShowWindow(win, SW_SHOW);
    SetForegroundWindow(win);
    SetTimer(win, TIMER, 1000, None);
    if rs_cloud::settings::load().enabled {
        spawn_helper(win);
        send(Request::Status);
    } else {
        set_status(win, t!(
            "TeleDrive выключен: фоновых процессов и сети нет.",
            "TeleDrive is off: no background process, no network.",
            ja: "クラウドはオフです。バックグラウンド処理も通信もありません。",
            pt: "A nuvem está desligada: sem processo em segundo plano, sem rede.",
            zh: "云盘已关闭：无后台进程，无网络。",
            cs: "Cloud je vypnutý: žádný proces na pozadí, žádná síť.",
            es: "La nube está desactivada: sin proceso en segundo plano ni red.",
            de: "Cloud ist aus: kein Hintergrundprozess, kein Netzwerk.",
            fr: "Le cloud est désactivé : aucun processus en arrière-plan, aucun réseau.",
            tr: "Bulut kapalı: arka plan işlemi ve ağ yok.",
            tw: "雲端已關閉：無背景程序，無網路。",
            ko: "클라우드가 꺼져 있습니다. 백그라운드 프로세스도 네트워크도 없습니다."
        ));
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
    KillTimer(win, TIMER);
    stop_helper();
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
