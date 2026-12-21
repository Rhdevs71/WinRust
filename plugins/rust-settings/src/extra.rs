//! The pages Windows Settings has that rust-settings was missing: Notifications, Accounts,
//! Time & language, Accessibility, Gaming and Clipboard, plus the privacy capability switches
//! and the mouse/printer rows of Bluetooth & devices. What can be set through a documented
//! registry value or Win32 call is set here for real (the old value goes to `backup.rs` first,
//! and `journal::settings_restorable` allowlists it for the uninstaller). Fase 9 revisited the
//! rows that used to only open Windows' Settings: Do not disturb now shows its real state
//! (SHQueryUserNotificationState), accounts list the local users (NetUserEnum), time shows the
//! NTP server and automatic time zone, high contrast is a real SPI switch, clipboard sync and
//! background recording are their real registry switches, and privacy is the ConsentStore.
//! What still needs Windows' own Settings (the DND schedule itself, PIN/Hello, choosing a
//! contrast theme, adding a language pack) says so and opens that page instead of pretending.

use super::*;
use windows_sys::Win32::UI::Accessibility::{FILTERKEYS, HCF_HIGHCONTRASTON, HIGHCONTRASTW, STICKYKEYS};

const PUSH: &str = r"Software\Microsoft\Windows\CurrentVersion\PushNotifications";
const NOTIF: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const GAMEBAR: &str = r"Software\Microsoft\GameBar";
const GAMEDVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const GAMESTORE: &str = r"System\GameConfigStore";
const CLIPKEY: &str = r"Software\Microsoft\Clipboard";
const DESKTOP: &str = r"Control Panel\Desktop";
const WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const ACCESS: &str = r"Software\Microsoft\Accessibility";
const CP_ACCESS: &str = r"Control Panel\Accessibility";
const INTL: &str = r"Control Panel\International";
const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

fn head(s: &str) -> Row {
    Row::Header(s.into())
}

/// "in Windows Settings": the honest value of a row that only opens that page.
fn in_windows() -> String {
    t!("в параметрах Windows", "in Windows Settings", ja: "Windows の設定で", pt: "nas Configurações do Windows", zh: "在 Windows 设置中", cs: "v Nastavení Windows", es: "en Configuración de Windows", de: "in den Windows-Einstellungen", fr: "dans les paramètres Windows", tr: "Windows Ayarları'nda", tw: "在 Windows 設定中", ko: "Windows 설정에서").into()
}

fn open_row(label: String, uri: &'static str) -> Row {
    Row::Item(label, in_windows(), Cmd::OpenSettings(uri))
}

// ---- Notifications ----

/// "Microsoft.WindowsStore_8wekyb3d8bbwe!App" -> "Microsoft WindowsStore"; a plain sender name stays as it is.
fn app_label(key: &str) -> String {
    let name = key.split('!').next().unwrap_or(key);
    let name = match name.rsplit_once('_') {
        // the package family suffix: 13 lower-case letters/digits after the last underscore
        Some((head, tail)) if tail.len() == 13 && tail.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) => head,
        _ => name,
    };
    name.replace('.', " ")
}

/// QUNS_* as words: what Windows itself reports about notifications right now.
fn quns_text(state: i32) -> String {
    match state {
        6 => t!("тихий час: уведомления приглушены", "quiet time: notifications are hushed", ja: "サイレント時間：通知は抑制中", pt: "hora silenciosa: notificações silenciadas", zh: "安静时段：通知已静默", cs: "tichý čas: oznámení jsou ztišená", es: "hora tranquila: notificaciones silenciadas", de: "Ruhezeit: Benachrichtigungen sind stumm", fr: "heure calme : notifications réduites au silence", tr: "sessiz saat: bildirimler susturuldu", tw: "安靜時段：通知已靜音", ko: "조용한 시간: 알림이 억제됨"),
        5 => t!("уведомления принимаются", "notifications are accepted", ja: "通知を受け付けています", pt: "notificações são aceitas", zh: "正在接受通知", cs: "oznámení se přijímají", es: "se aceptan notificaciones", de: "Benachrichtigungen werden angenommen", fr: "les notifications sont acceptées", tr: "bildirimler kabul ediliyor", tw: "正在接受通知", ko: "알림을 받는 중"),
        2 => t!("занято: полноэкранное приложение", "busy: a full-screen app", ja: "ビジー：全画面アプリ", pt: "ocupado: aplicativo em tela cheia", zh: "忙碌：全屏应用", cs: "zaneprázdněno: aplikace na celou obrazovku", es: "ocupado: aplicación a pantalla completa", de: "beschäftigt: Vollbild-App", fr: "occupé : application plein écran", tr: "meşgul: tam ekran uygulama", tw: "忙碌：全螢幕應用程式", ko: "사용 중: 전체 화면 앱"),
        3 => t!("игра или видео на весь экран", "a full-screen game or video", ja: "全画面のゲームまたは動画", pt: "jogo ou vídeo em tela cheia", zh: "全屏游戏或视频", cs: "hra nebo video na celou obrazovku", es: "juego o vídeo a pantalla completa", de: "Vollbild-Spiel oder -Video", fr: "jeu ou vidéo plein écran", tr: "tam ekran oyun veya video", tw: "全螢幕遊戲或影片", ko: "전체 화면 게임 또는 동영상"),
        4 => t!("режим презентации", "presentation mode", ja: "プレゼンテーション モード", pt: "modo de apresentação", zh: "演示模式", cs: "režim prezentace", es: "modo de presentación", de: "Präsentationsmodus", fr: "mode présentation", tr: "sunum modu", tw: "簡報模式", ko: "프레젠테이션 모드"),
        1 => t!("пользователя нет за компьютером", "the user is away", ja: "ユーザーは離席中", pt: "o usuário está ausente", zh: "用户不在电脑前", cs: "uživatel je pryč", es: "el usuario está ausente", de: "der Benutzer ist weg", fr: "l’utilisateur est absent", tr: "kullanıcı uzakta", tw: "使用者不在電腦前", ko: "사용자가 자리를 비움"),
        _ => t!("неизвестно", "unknown", ja: "不明", pt: "desconhecido", zh: "未知", cs: "neznámé", es: "desconocido", de: "unbekannt", fr: "inconnu", tr: "bilinmiyor", tw: "未知", ko: "알 수 없음"),
    }
    .into()
}

fn notification_state_text() -> String {
    use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
    let mut state = 0i32;
    if unsafe { SHQueryUserNotificationState(&mut state) } < 0 {
        return quns_text(0);
    }
    quns_text(state)
}

pub(super) fn notifications_rows() -> Vec<Row> {
    let mut rows = vec![
        head(t!("Уведомления", "Notifications", ja: "通知", pt: "Notificações", zh: "通知", cs: "Oznámení", es: "Notificaciones", de: "Benachrichtigungen", fr: "Notifications", tr: "Bildirimler", tw: "通知", ko: "알림")),
        toggle_row(t!("Получать уведомления", "Get notifications", ja: "通知を受け取る", pt: "Receber notificações", zh: "接收通知", cs: "Dostávat oznámení", es: "Recibir notificaciones", de: "Benachrichtigungen erhalten", fr: "Recevoir les notifications", tr: "Bildirim al", tw: "接收通知", ko: "알림 받기"), PUSH, "ToastEnabled", 1, 1),
        toggle_row(t!("Звук уведомлений", "Notification sound", ja: "通知音", pt: "Som das notificações", zh: "通知声音", cs: "Zvuk oznámení", es: "Sonido de notificaciones", de: "Benachrichtigungston", fr: "Son des notifications", tr: "Bildirim sesi", tw: "通知音效", ko: "알림 소리"), NOTIF, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND", 1, 1),
        // The schedule itself is a CloudStore blob with no documented switch, but the current
        // state is documented (SHQueryUserNotificationState): show it for real, no fake switch.
        Row::Info(
            t!("Состояние сейчас", "State right now", ja: "現在の状態", pt: "Estado agora", zh: "当前状态", cs: "Aktuální stav", es: "Estado ahora", de: "Zustand jetzt", fr: "État actuel", tr: "Şu anki durum", tw: "目前狀態", ko: "현재 상태").into(),
            notification_state_text(),
        ),
        open_row(t!("Не беспокоить и фокусировка", "Do not disturb and focus", ja: "応答不可とフォーカス", pt: "Não perturbe e foco", zh: "请勿打扰和专注", cs: "Nerušit a soustředění", es: "No molestar y concentración", de: "Nicht stören und Fokus", fr: "Ne pas déranger et concentration", tr: "Rahatsız etmeyin ve odaklanma", tw: "請勿打擾與專注", ko: "방해 금지 및 집중").into(), "ms-settings:notifications"),
        head(t!("Приложения и другие отправители", "Apps and other senders", ja: "アプリとその他の送信者", pt: "Apps e outros remetentes", zh: "应用和其他发送者", cs: "Aplikace a další odesílatelé", es: "Aplicaciones y otros remitentes", de: "Apps und andere Absender", fr: "Applications et autres expéditeurs", tr: "Uygulamalar ve diğer gönderenler", tw: "應用程式與其他傳送者", ko: "앱 및 기타 발신자")),
    ];
    let mut apps: Vec<String> = sys::subkeys(HKEY_CURRENT_USER, NOTIF);
    apps.sort_by_key(|a| app_label(a).to_lowercase());
    if apps.is_empty() {
        rows.push(Row::Info(
            t!("Отправителей пока нет", "No senders yet", ja: "送信者はまだありません", pt: "Nenhum remetente ainda", zh: "尚无发送者", cs: "Zatím žádní odesílatelé", es: "Aún no hay remitentes", de: "Noch keine Absender", fr: "Aucun expéditeur pour le moment", tr: "Henüz gönderen yok", tw: "尚無傳送者", ko: "아직 발신자 없음").into(),
            t!("появятся после первого уведомления", "they appear after their first notification", ja: "最初の通知の後に表示されます", pt: "aparecem após a primeira notificação", zh: "会在第一次通知后出现", cs: "objeví se po prvním oznámení", es: "aparecen tras su primera notificación", de: "erscheinen nach ihrer ersten Benachrichtigung", fr: "ils apparaissent après leur première notification", tr: "ilk bildirimlerinden sonra görünürler", tw: "會在第一次通知後出現", ko: "첫 알림 후에 나타납니다").into(),
        ));
    }
    rows.extend(apps.iter().take(200).map(|a| toggle_row(&app_label(a), &format!(r"{NOTIF}\{a}"), "Enabled", 1, 1)));
    rows
}

// ---- Accounts ----

/// "Require sign-in after being away" (DelayLockInterval, seconds; u32::MAX = never).
const DELAY_LOCK: [u32; 6] = [0, 60, 180, 300, 900, u32::MAX];

fn delay_lock_labels() -> Vec<String> {
    vec![
        t!("Каждый раз", "Every time", ja: "毎回", pt: "Sempre", zh: "每次", cs: "Pokaždé", es: "Siempre", de: "Jedes Mal", fr: "À chaque fois", tr: "Her seferinde", tw: "每次", ko: "매번").into(),
        t!("Через 1 минуту", "After 1 minute", ja: "1 分後", pt: "Após 1 minuto", zh: "1 分钟后", cs: "Po 1 minutě", es: "Tras 1 minuto", de: "Nach 1 Minute", fr: "Après 1 minute", tr: "1 dakika sonra", tw: "1 分鐘後", ko: "1분 후").into(),
        t!("Через 3 минуты", "After 3 minutes", ja: "3 分後", pt: "Após 3 minutos", zh: "3 分钟后", cs: "Po 3 minutách", es: "Tras 3 minutos", de: "Nach 3 Minuten", fr: "Après 3 minutes", tr: "3 dakika sonra", tw: "3 分鐘後", ko: "3분 후").into(),
        t!("Через 5 минут", "After 5 minutes", ja: "5 分後", pt: "Após 5 minutos", zh: "5 分钟后", cs: "Po 5 minutách", es: "Tras 5 minutos", de: "Nach 5 Minuten", fr: "Après 5 minutes", tr: "5 dakika sonra", tw: "5 分鐘後", ko: "5분 후").into(),
        t!("Через 15 минут", "After 15 minutes", ja: "15 分後", pt: "Após 15 minutos", zh: "15 分钟后", cs: "Po 15 minutách", es: "Tras 15 minutos", de: "Nach 15 Minuten", fr: "Après 15 minutes", tr: "15 dakika sonra", tw: "15 分鐘後", ko: "15분 후").into(),
        t!("Никогда", "Never", ja: "なし", pt: "Nunca", zh: "从不", cs: "Nikdy", es: "Nunca", de: "Nie", fr: "Jamais", tr: "Asla", tw: "永不", ko: "안 함").into(),
    ]
}

fn delay_lock_cur() -> usize {
    let v = sys::dword(HKEY_CURRENT_USER, DESKTOP, "DelayLockInterval").unwrap_or(0);
    DELAY_LOCK.iter().position(|&x| x == v).unwrap_or(0)
}

/// The normal local accounts (NetUserEnum, read-only): creating or deleting users stays in
/// Windows' own page, but who exists on this machine is shown here for real.
fn local_users() -> Vec<String> {
    use windows_sys::Win32::NetworkManagement::NetManagement::{FILTER_NORMAL_ACCOUNT, NetApiBufferFree, NetUserEnum, USER_INFO_0};
    unsafe {
        let (mut buf, mut read, mut total) = (null_mut::<u8>(), 0u32, 0u32);
        // MAX_PREFERRED_LENGTH: Windows allocates, NetApiBufferFree releases
        if NetUserEnum(null(), 0, FILTER_NORMAL_ACCOUNT, &mut buf, u32::MAX, &mut read, &mut total, null_mut()) != 0 || buf.is_null() {
            return vec![];
        }
        let infos = std::slice::from_raw_parts(buf as *const USER_INFO_0, read as usize);
        let mut names: Vec<String> = infos
            .iter()
            .filter(|i| !i.usri0_name.is_null())
            .map(|i| {
                let n = (0..).take_while(|&k| *i.usri0_name.add(k) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(i.usri0_name, n))
            })
            .collect();
        NetApiBufferFree(buf as _);
        names.sort_by_key(|n| n.to_lowercase());
        names.truncate(20);
        names
    }
}

pub(super) fn accounts_rows() -> Vec<Row> {
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| "?".into());
    let mut rows = vec![
        head(t!("Учётная запись", "Account", ja: "アカウント", pt: "Conta", zh: "帐户", cs: "Účet", es: "Cuenta", de: "Konto", fr: "Compte", tr: "Hesap", tw: "帳戶", ko: "계정")),
        Row::Info(t!("Пользователь", "User", ja: "ユーザー", pt: "Usuário", zh: "用户", cs: "Uživatel", es: "Usuario", de: "Benutzer", fr: "Utilisateur", tr: "Kullanıcı", tw: "使用者", ko: "사용자").into(), env("USERNAME")),
        Row::Info(t!("Компьютер / домен", "Computer / domain", ja: "コンピューター / ドメイン", pt: "Computador / domínio", zh: "计算机 / 域", cs: "Počítač / doména", es: "Equipo / dominio", de: "Computer / Domäne", fr: "Ordinateur / domaine", tr: "Bilgisayar / etki alanı", tw: "電腦 / 網域", ko: "컴퓨터 / 도메인").into(), env("USERDOMAIN")),
        Row::Info(t!("Папка профиля", "Profile folder", ja: "プロファイル フォルダー", pt: "Pasta do perfil", zh: "配置文件文件夹", cs: "Složka profilu", es: "Carpeta del perfil", de: "Profilordner", fr: "Dossier du profil", tr: "Profil klasörü", tw: "設定檔資料夾", ko: "프로필 폴더").into(), env("USERPROFILE")),
        head(t!("Вход в систему", "Sign-in", ja: "サインイン", pt: "Entrada", zh: "登录", cs: "Přihlášení", es: "Inicio de sesión", de: "Anmeldung", fr: "Connexion", tr: "Oturum açma", tw: "登入", ko: "로그인")),
        Row::Cycle(
            t!("Требовать вход после отсутствия", "Require sign-in after being away", ja: "離席後のサインインを要求", pt: "Exigir entrada após ausência", zh: "离开后要求登录", cs: "Vyžadovat přihlášení po nepřítomnosti", es: "Exigir inicio de sesión tras ausentarse", de: "Anmeldung nach Abwesenheit verlangen", fr: "Exiger une connexion après une absence", tr: "Uzak kaldıktan sonra oturum açmayı iste", tw: "離開後要求登入", ko: "자리 비움 후 로그인 요구").into(),
            delay_lock_labels().swap_remove(delay_lock_cur()),
            Op::DelayLock,
        ),
        Row::Info(
            t!("Когда действует", "Applies to", ja: "適用範囲", pt: "Vale para", zh: "适用于", cs: "Platí pro", es: "Se aplica a", de: "Gilt für", fr: "S’applique à", tr: "Şunun için geçerli", tw: "適用於", ko: "적용 대상").into(),
            t!("пробуждение из современного ожидания", "waking from Modern Standby", ja: "モダン スタンバイからの復帰", pt: "acordar do Modern Standby", zh: "从现代待机唤醒", cs: "probuzení z Modern Standby", es: "despertar de Modern Standby", de: "Aufwachen aus Modern Standby", fr: "sortie de veille moderne", tr: "Modern Bekleme'den uyanma", tw: "從現代待命喚醒", ko: "모던 스탠바이에서 깨어날 때").into(),
        ),
        toggle_row(
            t!("Перезапускать приложения после входа", "Restart apps after sign-in", ja: "サインイン後にアプリを再起動", pt: "Reiniciar apps após entrar", zh: "登录后重启应用", cs: "Po přihlášení restartovat aplikace", es: "Reiniciar aplicaciones tras iniciar sesión", de: "Apps nach Anmeldung neu starten", fr: "Redémarrer les applications après la connexion", tr: "Oturum açtıktan sonra uygulamaları yeniden başlat", tw: "登入後重新啟動應用程式", ko: "로그인 후 앱 다시 시작"),
            WINLOGON,
            "RestartApps",
            1,
            0,
        ),
        Row::Item(t!("Заблокировать сейчас", "Lock now", ja: "今すぐロック", pt: "Bloquear agora", zh: "立即锁定", cs: "Zamknout nyní", es: "Bloquear ahora", de: "Jetzt sperren", fr: "Verrouiller maintenant", tr: "Şimdi kilitle", tw: "立即鎖定", ko: "지금 잠그기").into(), String::new(), Cmd::LockNow),
        // PIN, Windows Hello and the password itself live in Windows' own sign-in machinery
        open_row(t!("PIN-код, Windows Hello и пароль", "PIN, Windows Hello and password", ja: "PIN、Windows Hello、パスワード", pt: "PIN, Windows Hello e senha", zh: "PIN、Windows Hello 和密码", cs: "PIN, Windows Hello a heslo", es: "PIN, Windows Hello y contraseña", de: "PIN, Windows Hello und Kennwort", fr: "Code PIN, Windows Hello et mot de passe", tr: "PIN, Windows Hello ve parola", tw: "PIN、Windows Hello 與密碼", ko: "PIN, Windows Hello 및 암호").into(), "ms-settings:signinoptions"),
        open_row(t!("Ваши данные и другие пользователи", "Your info and other users", ja: "ユーザー情報と他のユーザー", pt: "Suas informações e outros usuários", zh: "你的信息和其他用户", cs: "Vaše informace a další uživatelé", es: "Tu información y otros usuarios", de: "Ihre Infos und andere Benutzer", fr: "Vos informations et autres utilisateurs", tr: "Bilgileriniz ve diğer kullanıcılar", tw: "您的資訊與其他使用者", ko: "내 정보 및 다른 사용자").into(), "ms-settings:yourinfo"),
    ];

    rows.push(head(t!("Пользователи этого компьютера", "Users of this computer", ja: "このコンピューターのユーザー", pt: "Usuários deste computador", zh: "此电脑的用户", cs: "Uživatelé tohoto počítače", es: "Usuarios de este equipo", de: "Benutzer dieses Computers", fr: "Utilisateurs de cet ordinateur", tr: "Bu bilgisayarın kullanıcıları", tw: "此電腦的使用者", ko: "이 컴퓨터의 사용자")));
    let me = env("USERNAME");
    let users = local_users();
    if users.is_empty() {
        rows.push(Row::Info(t!("Список пользователей", "User list", ja: "ユーザー一覧", pt: "Lista de usuários", zh: "用户列表", cs: "Seznam uživatelů", es: "Lista de usuarios", de: "Benutzerliste", fr: "Liste des utilisateurs", tr: "Kullanıcı listesi", tw: "使用者清單", ko: "사용자 목록").into(), t!("не удалось прочитать", "could not be read", ja: "読み取れませんでした", pt: "não foi possível ler", zh: "无法读取", cs: "nepodařilo se přečíst", es: "no se pudo leer", de: "konnte nicht gelesen werden", fr: "lecture impossible", tr: "okunamadı", tw: "無法讀取", ko: "읽을 수 없음").into()));
    }
    for u in users {
        let mark = if u.eq_ignore_ascii_case(&me) {
            t!("вы сейчас", "you, signed in", ja: "あなた（サインイン中）", pt: "você, conectado", zh: "你，已登录", cs: "vy, přihlášeno", es: "tú, con sesión iniciada", de: "Sie, angemeldet", fr: "vous, connecté", tr: "siz, oturum açık", tw: "你，已登入", ko: "본인, 로그인됨").into()
        } else {
            String::new()
        };
        rows.push(Row::Info(u, mark));
    }
    rows
}

// ---- Time & language ----

/// The date formats the list offers (sShortDate values).
const DATE_FORMATS: [&str; 5] = ["dd.MM.yyyy", "dd/MM/yyyy", "MM/dd/yyyy", "yyyy-MM-dd", "d MMM yyyy"];

fn date_format_cur() -> Option<usize> {
    let v = sys::string(HKEY_CURRENT_USER, INTL, "sShortDate")?;
    DATE_FORMATS.iter().position(|&f| f.eq_ignore_ascii_case(&v))
}

fn time_24h() -> bool {
    // iTime is a REG_SZ "1" (24-hour) / "0" (12-hour)
    sys::string(HKEY_CURRENT_USER, INTL, "iTime").is_none_or(|v| v.trim() != "0")
}

fn time_fmt_text() -> String {
    if time_24h() {
        t!("24 часа", "24-hour", ja: "24 時間", pt: "24 horas", zh: "24 小时", cs: "24 hodin", es: "24 horas", de: "24 Stunden", fr: "24 heures", tr: "24 saat", tw: "24 小時", ko: "24시간").into()
    } else {
        t!("12 часов", "12-hour", ja: "12 時間", pt: "12 horas", zh: "12 小时", cs: "12 hodin", es: "12 horas", de: "12 Stunden", fr: "12 heures", tr: "12 saat", tw: "12 小時", ko: "12시간").into()
    }
}

/// "UTC+7" / "UTC-5:30" from a TIME_ZONE_INFORMATION bias (minutes west of UTC).
fn utc_offset_text(bias: i32) -> String {
    let east = -bias;
    let (sign, a) = if east < 0 { ("-", -east) } else { ("+", east) };
    if a % 60 == 0 { format!("UTC{sign}{}", a / 60) } else { format!("UTC{sign}{}:{:02}", a / 60, a % 60) }
}

fn now_and_zone() -> (String, String) {
    use windows_sys::Win32::System::{SystemInformation::GetLocalTime, Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION}};
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        let now = format!("{:04}-{:02}-{:02} {:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute);
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let kind = GetTimeZoneInformation(&mut tz);
        let name = String::from_utf16_lossy(&tz.StandardName).trim_end_matches('\0').to_string();
        let bias = tz.Bias + if kind == 2 { tz.DaylightBias } else { 0 }; // 2 = daylight time in effect
        (now, format!("{} · {}", utc_offset_text(bias), name))
    }
}

/// A keyboard layout id ("00000409") as a name; the common ones, the id itself otherwise.
fn klid_name(id: &str) -> String {
    let name = match id.to_ascii_lowercase().as_str() {
        "00000409" => "English (US)",
        "00000809" => "English (UK)",
        "00000419" => "Русский",
        "00000407" => "Deutsch",
        "0000040c" => "Français",
        "00000c0a" | "0000040a" => "Español",
        "00000410" => "Italiano",
        "00000416" => "Português (Brasil)",
        "00000816" => "Português (Portugal)",
        "00000411" => "日本語",
        "00000412" => "한국어",
        "00000804" => "中文（简体）",
        "00000404" => "中文（繁體）",
        "0000041f" => "Türkçe",
        "00000405" => "Čeština",
        "00000421" => "Bahasa Indonesia",
        "00000413" => "Nederlands",
        "00000415" => "Polski",
        "00000422" => "Українська",
        "0000041d" => "Svenska",
        "00000401" => "العربية",
        "0000041e" => "ไทย",
        "0000042a" => "Tiếng Việt",
        _ => return id.to_string(),
    };
    name.into()
}

fn input_language_list() -> Vec<String> {
    let mut preload: Vec<(String, String)> = winrust_common::reg::values(r"HKCU\Keyboard Layout\Preload")
        .into_iter()
        .filter_map(|(n, ty, b)| winrust_common::reg::text(ty, &b).map(|v| (n, v)))
        .collect();
    preload.sort();
    preload.into_iter().map(|(_, v)| klid_name(v.trim())).collect()
}

/// The NTP server Windows syncs from and whether the automatic time zone service is enabled
/// (tzautoupdate Start: 4 = disabled, anything else = allowed). Read-only here: changing them
/// is an administrator's job in Windows' own page, but their state is shown for real.
fn ntp_and_auto_zone() -> (String, String) {
    let ntp = sys::string_long(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Services\W32Time\Parameters", "NtpServer")
        .map(|v| v.split(',').next().unwrap_or("").trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "?".into());
    let auto = match sys::dword(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Services\tzautoupdate", "Start") {
        Some(4) => t!("выключен", "off", ja: "オフ", pt: "desligado", zh: "关闭", cs: "vypnuto", es: "apagado", de: "aus", fr: "désactivé", tr: "kapalı", tw: "關閉", ko: "꺼짐"),
        Some(_) => t!("включён", "on", ja: "オン", pt: "ligado", zh: "开启", cs: "zapnuto", es: "encendido", de: "an", fr: "activé", tr: "açık", tw: "開啟", ko: "켜짐"),
        None => "?",
    };
    (ntp, auto.into())
}

pub(super) fn time_rows() -> Vec<Row> {
    let (now, zone) = now_and_zone();
    let (ntp, auto_zone) = ntp_and_auto_zone();
    let mut rows = vec![
        head(t!("Дата и время", "Date and time", ja: "日付と時刻", pt: "Data e hora", zh: "日期和时间", cs: "Datum a čas", es: "Fecha y hora", de: "Datum und Uhrzeit", fr: "Date et heure", tr: "Tarih ve saat", tw: "日期與時間", ko: "날짜 및 시간")),
        Row::Info(t!("Сейчас", "Now", ja: "現在", pt: "Agora", zh: "现在", cs: "Nyní", es: "Ahora", de: "Jetzt", fr: "Maintenant", tr: "Şimdi", tw: "現在", ko: "지금").into(), now),
        Row::Info(t!("Часовой пояс", "Time zone", ja: "タイム ゾーン", pt: "Fuso horário", zh: "时区", cs: "Časové pásmo", es: "Zona horaria", de: "Zeitzone", fr: "Fuseau horaire", tr: "Saat dilimi", tw: "時區", ko: "시간대").into(), zone),
        Row::Cycle(t!("Формат времени", "Time format", ja: "時刻の形式", pt: "Formato de hora", zh: "时间格式", cs: "Formát času", es: "Formato de hora", de: "Zeitformat", fr: "Format de l’heure", tr: "Saat biçimi", tw: "時間格式", ko: "시간 형식").into(), time_fmt_text(), Op::TimeFmt),
        Row::Cycle(
            t!("Формат даты", "Date format", ja: "日付の形式", pt: "Formato de data", zh: "日期格式", cs: "Formát data", es: "Formato de fecha", de: "Datumsformat", fr: "Format de date", tr: "Tarih biçimi", tw: "日期格式", ko: "날짜 형식").into(),
            sys::string(HKEY_CURRENT_USER, INTL, "sShortDate").unwrap_or_else(|| "?".into()),
            Op::DateFmt,
        ),
        Row::Info(t!("Сервер времени (NTP)", "Time server (NTP)", ja: "時刻サーバー (NTP)", pt: "Servidor de hora (NTP)", zh: "时间服务器 (NTP)", cs: "Časový server (NTP)", es: "Servidor de hora (NTP)", de: "Zeitserver (NTP)", fr: "Serveur de temps (NTP)", tr: "Saat sunucusu (NTP)", tw: "時間伺服器 (NTP)", ko: "시간 서버(NTP)").into(), ntp),
        Row::Info(t!("Автоматический часовой пояс", "Automatic time zone", ja: "タイム ゾーンの自動設定", pt: "Fuso horário automático", zh: "自动时区", cs: "Automatické časové pásmo", es: "Zona horaria automática", de: "Automatische Zeitzone", fr: "Fuseau horaire automatique", tr: "Otomatik saat dilimi", tw: "自動時區", ko: "자동 시간대").into(), auto_zone),
        // setting the clock and the zone itself is an administrator's job in Windows' own page
        open_row(t!("Автоматические время и часовой пояс", "Automatic time and time zone", ja: "時刻とタイム ゾーンの自動設定", pt: "Hora e fuso automáticos", zh: "自动时间和时区", cs: "Automatický čas a časové pásmo", es: "Hora y zona horaria automáticas", de: "Automatische Uhrzeit und Zeitzone", fr: "Heure et fuseau automatiques", tr: "Otomatik saat ve saat dilimi", tw: "自動時間與時區", ko: "자동 시간 및 시간대").into(), "ms-settings:dateandtime"),
        head(t!("Язык", "Language", ja: "言語", pt: "Idioma", zh: "语言", cs: "Jazyk", es: "Idioma", de: "Sprache", fr: "Langue", tr: "Dil", tw: "語言", ko: "언어")),
        Row::Cycle(t!("Язык интерфейса WinRust", "WinRust interface language", ja: "WinRust の表示言語", pt: "Idioma da interface WinRust", zh: "WinRust 界面语言", cs: "Jazyk rozhraní WinRust", es: "Idioma de la interfaz de WinRust", de: "Sprache der WinRust-Oberfläche", fr: "Langue de l’interface WinRust", tr: "WinRust arayüz dili", tw: "WinRust 介面語言", ko: "WinRust 인터페이스 언어").into(), lang_text(), Op::UiLang),
        head(t!("Языки ввода", "Input languages", ja: "入力言語", pt: "Idiomas de entrada", zh: "输入语言", cs: "Vstupní jazyky", es: "Idiomas de entrada", de: "Eingabesprachen", fr: "Langues de saisie", tr: "Giriş dilleri", tw: "輸入語言", ko: "입력 언어")),
    ];
    // one row per installed layout, the default marked; switching stays Win+Space / the bar's
    // language button (input language is per-window in Windows, a switch here would lie)
    for (i, name) in input_language_list().into_iter().enumerate() {
        let mark = if i == 0 {
            t!("по умолчанию · переключение Win+Пробел", "default · switch with Win+Space", ja: "既定 · Win+Space で切替", pt: "padrão · alternar com Win+Espaço", zh: "默认 · 用 Win+空格切换", cs: "výchozí · přepínání Win+mezerník", es: "predeterminado · cambiar con Win+Espacio", de: "Standard · wechseln mit Win+Leertaste", fr: "par défaut · basculer avec Win+Espace", tr: "varsayılan · Win+Boşluk ile değiştir", tw: "預設 · 用 Win+空格切換", ko: "기본값 · Win+스페이스로 전환").into()
        } else {
            String::new()
        };
        rows.push(Row::Info(name, mark));
    }
    rows.push(
        open_row(t!("Добавить язык или раскладку", "Add a language or keyboard layout", ja: "言語やキーボード レイアウトを追加", pt: "Adicionar idioma ou layout", zh: "添加语言或键盘布局", cs: "Přidat jazyk nebo rozložení klávesnice", es: "Añadir un idioma o distribución", de: "Sprache oder Tastaturlayout hinzufügen", fr: "Ajouter une langue ou une disposition", tr: "Dil veya klavye düzeni ekle", tw: "新增語言或鍵盤配置", ko: "언어 또는 키보드 레이아웃 추가").into(), "ms-settings:regionlanguage"),
    );
    rows
}

// ---- Accessibility ----

/// The text sizes the list offers (TextScaleFactor, percent).
const TEXT_SCALES: [u32; 6] = [100, 125, 150, 175, 200, 225];

fn text_scale_cur() -> usize {
    let v = sys::dword(HKEY_CURRENT_USER, ACCESS, "TextScaleFactor").unwrap_or(100);
    TEXT_SCALES.iter().position(|&x| x == v).unwrap_or(0)
}

fn animations_on() -> Option<bool> {
    let mut on: i32 = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as _, 0) };
    Some(on != 0)
}

fn sticky_on() -> Option<bool> {
    let mut k = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: 0 };
    Some(unsafe { SystemParametersInfoW(SPI_GETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, 0) != 0 && k.dwFlags & 1 != 0 })
}

fn filter_on() -> Option<bool> {
    let mut k = FILTERKEYS { cbSize: size_of::<FILTERKEYS>() as u32, dwFlags: 0, iWaitMSec: 0, iDelayMSec: 0, iRepeatMSec: 0, iBounceMSec: 0 };
    Some(unsafe { SystemParametersInfoW(SPI_GETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, 0) != 0 && k.dwFlags & 1 != 0 })
}

fn contrast_on() -> Option<bool> {
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, dwFlags: 0, lpszDefaultScheme: null_mut() };
    Some(unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, &mut hc as *mut _ as _, 0) != 0 && hc.dwFlags & HCF_HIGHCONTRASTON != 0 })
}

pub(super) fn access_rows() -> Vec<Row> {
    vec![
        head(t!("Текст и экран", "Text and display", ja: "テキストとディスプレイ", pt: "Texto e tela", zh: "文本和显示", cs: "Text a zobrazení", es: "Texto y pantalla", de: "Text und Anzeige", fr: "Texte et affichage", tr: "Metin ve ekran", tw: "文字與顯示", ko: "텍스트 및 디스플레이")),
        Row::Cycle(t!("Размер текста", "Text size", ja: "テキスト サイズ", pt: "Tamanho do texto", zh: "文本大小", cs: "Velikost textu", es: "Tamaño del texto", de: "Textgröße", fr: "Taille du texte", tr: "Metin boyutu", tw: "文字大小", ko: "텍스트 크기").into(), format!("{}%", TEXT_SCALES[text_scale_cur()]), Op::TextScale),
        Row::Info(
            t!("Где подействует", "Where it applies", ja: "適用先", pt: "Onde vale", zh: "适用范围", cs: "Kde platí", es: "Dónde se aplica", de: "Wo es gilt", fr: "Où ça s’applique", tr: "Nerede geçerli", tw: "適用範圍", ko: "적용 범위").into(),
            t!("в программах, следующих размеру текста Windows", "in apps that follow the Windows text size", ja: "Windows のテキスト サイズに従うアプリで", pt: "em apps que seguem o tamanho de texto do Windows", zh: "在遵循 Windows 文本大小的应用中", cs: "v aplikacích, které respektují velikost textu Windows", es: "en aplicaciones que siguen el tamaño de texto de Windows", de: "in Apps, die der Windows-Textgröße folgen", fr: "dans les applications qui suivent la taille de texte Windows", tr: "Windows metin boyutunu izleyen uygulamalarda", tw: "在遵循 Windows 文字大小的應用程式中", ko: "Windows 텍스트 크기를 따르는 앱에서").into(),
        ),
        toggle_row(t!("Всегда показывать полосы прокрутки", "Always show scrollbars", ja: "スクロール バーを常に表示", pt: "Sempre mostrar barras de rolagem", zh: "始终显示滚动条", cs: "Vždy zobrazovat posuvníky", es: "Mostrar siempre las barras de desplazamiento", de: "Bildlaufleisten immer anzeigen", fr: "Toujours afficher les barres de défilement", tr: "Kaydırma çubuklarını her zaman göster", tw: "一律顯示捲軸", ko: "스크롤 막대 항상 표시"), CP_ACCESS, "DynamicScrollbars", 0, 1),
        Row::Switch(t!("Эффекты анимации", "Animation effects", ja: "アニメーション効果", pt: "Efeitos de animação", zh: "动画效果", cs: "Efekty animace", es: "Efectos de animación", de: "Animationseffekte", fr: "Effets d’animation", tr: "Animasyon efektleri", tw: "動畫效果", ko: "애니메이션 효과").into(), animations_on(), Op::AnimFx),
        Row::Switch(t!("Высокая контрастность", "High contrast", ja: "ハイコントラスト", pt: "Alto contraste", zh: "高对比度", cs: "Vysoký kontrast", es: "Contraste alto", de: "Hoher Kontrast", fr: "Contraste élevé", tr: "Yüksek kontrast", tw: "高對比", ko: "고대비").into(), contrast_on(), Op::Contrast),
        // which contrast theme (the .theme file Windows applies) is still chosen in Windows' page
        open_row(t!("Выбор контрастной темы", "Choose a contrast theme", ja: "コントラスト テーマの選択", pt: "Temas de contraste", zh: "对比度主题", cs: "Motivy s vysokým kontrastem", es: "Temas de contraste", de: "Kontrastdesigns", fr: "Thèmes à contraste élevé", tr: "Kontrast temaları", tw: "對比主題", ko: "대비 테마").into(), "ms-settings:easeofaccess-highcontrast"),
        head(t!("Клавиатура", "Keyboard", ja: "キーボード", pt: "Teclado", zh: "键盘", cs: "Klávesnice", es: "Teclado", de: "Tastatur", fr: "Clavier", tr: "Klavye", tw: "鍵盤", ko: "키보드")),
        Row::Switch(t!("Залипание клавиш", "Sticky keys", ja: "固定キー", pt: "Teclas de aderência", zh: "粘滞键", cs: "Jedním prstem", es: "Teclas especiales", de: "Einrastfunktion", fr: "Touches rémanentes", tr: "Yapışkan tuşlar", tw: "相黏鍵", ko: "고정 키").into(), sticky_on(), Op::StickyKeys),
        Row::Switch(t!("Фильтрация ввода", "Filter keys", ja: "フィルター キー", pt: "Teclas de filtragem", zh: "筛选键", cs: "Filtrování kláves", es: "Teclas de filtro", de: "Anschlagverzögerung", fr: "Touches filtres", tr: "Filtre tuşları", tw: "篩選鍵", ko: "필터 키").into(), filter_on(), Op::FilterKeys),
        Row::Item(t!("Экранная клавиатура", "On-screen keyboard", ja: "スクリーン キーボード", pt: "Teclado virtual", zh: "屏幕键盘", cs: "Klávesnice na obrazovce", es: "Teclado en pantalla", de: "Bildschirmtastatur", fr: "Clavier visuel", tr: "Ekran klavyesi", tw: "螢幕小鍵盤", ko: "화상 키보드").into(), String::new(), Cmd::Launch("osk.exe")),
        head(t!("Средства", "Tools", ja: "ツール", pt: "Ferramentas", zh: "工具", cs: "Nástroje", es: "Herramientas", de: "Werkzeuge", fr: "Outils", tr: "Araçlar", tw: "工具", ko: "도구")),
        Row::Item(t!("Экранный диктор", "Narrator", ja: "ナレーター", pt: "Narrador", zh: "讲述人", cs: "Předčítání", es: "Narrador", de: "Sprachausgabe", fr: "Narrateur", tr: "Ekran Okuyucusu", tw: "朗讀程式", ko: "내레이터").into(), String::new(), Cmd::Launch("narrator.exe")),
        Row::Item(t!("Экранная лупа", "Magnifier", ja: "拡大鏡", pt: "Lupa", zh: "放大镜", cs: "Lupa", es: "Lupa", de: "Bildschirmlupe", fr: "Loupe", tr: "Büyüteç", tw: "放大鏡", ko: "돋보기").into(), String::new(), Cmd::Launch("magnify.exe")),
    ]
}

// ---- Gaming ----

fn game_mode_on() -> Option<bool> {
    Some(sys::dword(HKEY_CURRENT_USER, GAMEBAR, "AutoGameModeEnabled") != Some(0) && sys::dword(HKEY_CURRENT_USER, GAMEBAR, "AllowAutoGameMode") != Some(0))
}

fn overlay_on() -> Option<bool> {
    Some(sys::dword(HKEY_CURRENT_USER, GAMEBAR, "UseNexusForGameBarEnabled") != Some(0))
}

fn capture_on() -> Option<bool> {
    Some(sys::dword(HKEY_CURRENT_USER, GAMEDVR, "AppCaptureEnabled") != Some(0) && sys::dword(HKEY_CURRENT_USER, GAMESTORE, "GameDVR_Enabled") != Some(0))
}

fn bg_record_on() -> Option<bool> {
    Some(sys::dword(HKEY_CURRENT_USER, GAMEDVR, "HistoricalCaptureEnabled") == Some(1))
}

pub(super) fn gaming_rows() -> Vec<Row> {
    vec![
        head(t!("Игры", "Gaming", ja: "ゲーム", pt: "Jogos", zh: "游戏", cs: "Hraní", es: "Juegos", de: "Spiele", fr: "Jeux", tr: "Oyun", tw: "遊戲", ko: "게임")),
        Row::Switch(t!("Игровой режим", "Game Mode", ja: "ゲーム モード", pt: "Modo de Jogo", zh: "游戏模式", cs: "Herní režim", es: "Modo de juego", de: "Spielmodus", fr: "Mode jeu", tr: "Oyun Modu", tw: "遊戲模式", ko: "게임 모드").into(), game_mode_on(), Op::GameMode),
        Row::Switch(t!("Панель Xbox Game Bar (Win+G)", "Xbox Game Bar overlay (Win+G)", ja: "Xbox Game Bar オーバーレイ (Win+G)", pt: "Sobreposição Xbox Game Bar (Win+G)", zh: "Xbox Game Bar 叠加层 (Win+G)", cs: "Překryvná vrstva Xbox Game Bar (Win+G)", es: "Superposición Xbox Game Bar (Win+G)", de: "Xbox Game Bar-Overlay (Win+G)", fr: "Superposition Xbox Game Bar (Win+G)", tr: "Xbox Game Bar katmanı (Win+G)", tw: "Xbox Game Bar 重疊層 (Win+G)", ko: "Xbox Game Bar 오버레이 (Win+G)").into(), overlay_on(), Op::GameOverlay),
        Row::Switch(t!("Запись игр (Game DVR)", "Game recording (Game DVR)", ja: "ゲーム録画 (Game DVR)", pt: "Gravação de jogos (Game DVR)", zh: "游戏录制 (Game DVR)", cs: "Nahrávání her (Game DVR)", es: "Grabación de juegos (Game DVR)", de: "Spielaufzeichnung (Game DVR)", fr: "Enregistrement de jeu (Game DVR)", tr: "Oyun kaydı (Game DVR)", tw: "遊戲錄製 (Game DVR)", ko: "게임 녹화 (Game DVR)").into(), capture_on(), Op::GameCapture),
        Row::Switch(t!("Записывать в фоне", "Record in the background", ja: "バックグラウンドで録画", pt: "Gravar em segundo plano", zh: "在后台录制", cs: "Nahrávat na pozadí", es: "Grabar en segundo plano", de: "Im Hintergrund aufzeichnen", fr: "Enregistrer en arrière-plan", tr: "Arka planda kaydet", tw: "在背景錄製", ko: "백그라운드에서 녹화").into(), bg_record_on(), Op::GameBgRecord),
        Row::Item(t!("Папка записей", "Captures folder", ja: "キャプチャ フォルダー", pt: "Pasta de capturas", zh: "捕获文件夹", cs: "Složka záznamů", es: "Carpeta de capturas", de: "Aufzeichnungen-Ordner", fr: "Dossier des captures", tr: "Yakalama klasörü", tw: "擷取資料夾", ko: "캡처 폴더").into(), "Videos\\Captures".into(), Cmd::CapturesFolder),
        open_row(t!("Ещё параметры игр", "More gaming settings", ja: "その他のゲーム設定", pt: "Mais configurações de jogos", zh: "更多游戏设置", cs: "Další nastavení hraní", es: "Más configuración de juegos", de: "Weitere Spieleinstellungen", fr: "Plus de paramètres de jeu", tr: "Diğer oyun ayarları", tw: "更多遊戲設定", ko: "기타 게임 설정").into(), "ms-settings:gaming-gamemode"),
    ]
}

// ---- Clipboard ----

pub(super) fn clipboard_rows() -> Vec<Row> {
    vec![
        head(t!("Буфер обмена", "Clipboard", ja: "クリップボード", pt: "Área de transferência", zh: "剪贴板", cs: "Schránka", es: "Portapapeles", de: "Zwischenablage", fr: "Presse-papiers", tr: "Pano", tw: "剪貼簿", ko: "클립보드")),
        Row::Switch(t!("Журнал буфера обмена (Win+V)", "Clipboard history (Win+V)", ja: "クリップボード履歴 (Win+V)", pt: "Histórico da área de transferência (Win+V)", zh: "剪贴板历史记录 (Win+V)", cs: "Historie schránky (Win+V)", es: "Historial del portapapeles (Win+V)", de: "Zwischenablageverlauf (Win+V)", fr: "Historique du presse-papiers (Win+V)", tr: "Pano geçmişi (Win+V)", tw: "剪貼簿歷程記錄 (Win+V)", ko: "클립보드 기록 (Win+V)").into(), Some(winrust_common::clipboard::Clip::load().history), Op::ClipHistory),
        Row::Item(
            t!("Очистить журнал", "Clear history", ja: "履歴をクリア", pt: "Limpar histórico", zh: "清除历史记录", cs: "Vymazat historii", es: "Borrar historial", de: "Verlauf löschen", fr: "Effacer l’historique", tr: "Geçmişi temizle", tw: "清除歷程記錄", ko: "기록 지우기").into(),
            t!("закреплённое останется", "pinned items stay", ja: "ピン留めは残ります", pt: "itens fixados ficam", zh: "已固定的项目保留", cs: "připnuté položky zůstanou", es: "los elementos anclados se quedan", de: "angeheftete Einträge bleiben", fr: "les éléments épinglés restent", tr: "sabitlenenler kalır", tw: "已釘選的項目保留", ko: "고정한 항목은 유지").into(),
            Cmd::ClearClip,
        ),
        Row::Info(
            t!("Где хранится", "Where it is kept", ja: "保存場所", pt: "Onde fica", zh: "存储位置", cs: "Kde se ukládá", es: "Dónde se guarda", de: "Wo es liegt", fr: "Où il est conservé", tr: "Nerede saklanır", tw: "儲存位置", ko: "저장 위치").into(),
            t!("в памяти панели WinRust, не на диске", "in the WinRust bar's memory, not on disk", ja: "WinRust バーのメモリ内、ディスクにはなし", pt: "na memória da barra WinRust, não no disco", zh: "在 WinRust 任务栏内存中，不在磁盘上", cs: "v paměti panelu WinRust, ne na disku", es: "en la memoria de la barra WinRust, no en el disco", de: "im Speicher der WinRust-Leiste, nicht auf der Platte", fr: "dans la mémoire de la barre WinRust, pas sur le disque", tr: "WinRust çubuğunun belleğinde, diskte değil", tw: "在 WinRust 工作列記憶體中，不在磁碟上", ko: "WinRust 작업 표시줄 메모리에, 디스크에는 없음").into(),
        ),
        Row::Switch(t!("Синхронизация между устройствами", "Sync across devices", ja: "デバイス間の同期", pt: "Sincronizar entre dispositivos", zh: "跨设备同步", cs: "Synchronizace mezi zařízeními", es: "Sincronizar entre dispositivos", de: "Geräteübergreifende Synchronisierung", fr: "Synchronisation entre appareils", tr: "Cihazlar arası eşitleme", tw: "跨裝置同步", ko: "디바이스 간 동기화").into(), Some(sys::dword(HKEY_CURRENT_USER, CLIPKEY, "EnableCloudClipboard") == Some(1)), Op::ClipCloud),
        Row::Switch(t!("Отправлять автоматически", "Upload automatically", ja: "自動的にアップロード", pt: "Enviar automaticamente", zh: "自动上传", cs: "Nahrávat automaticky", es: "Subir automáticamente", de: "Automatisch hochladen", fr: "Envoyer automatiquement", tr: "Otomatik yükle", tw: "自動上傳", ko: "자동으로 업로드").into(), Some(sys::dword(HKEY_CURRENT_USER, CLIPKEY, "CloudClipboardAutomaticUpload") == Some(1)), Op::ClipCloudAuto),
        Row::Info(
            t!("Что нужно для синхронизации", "What sync needs", ja: "同期に必要なもの", pt: "O que a sincronização precisa", zh: "同步所需条件", cs: "Co synchronizace potřebuje", es: "Qué necesita la sincronización", de: "Was die Synchronisierung braucht", fr: "Ce qu’il faut pour synchroniser", tr: "Eşitleme için gereken", tw: "同步所需條件", ko: "동기화에 필요한 것").into(),
            t!("учётная запись Microsoft в Windows", "a Microsoft account signed in to Windows", ja: "Windows にサインインした Microsoft アカウント", pt: "uma conta Microsoft conectada ao Windows", zh: "已登录 Windows 的 Microsoft 帐户", cs: "účet Microsoft přihlášený ve Windows", es: "una cuenta Microsoft iniciada en Windows", de: "ein in Windows angemeldetes Microsoft-Konto", fr: "un compte Microsoft connecté à Windows", tr: "Windows'ta oturum açmış bir Microsoft hesabı", tw: "已登入 Windows 的 Microsoft 帳戶", ko: "Windows에 로그인한 Microsoft 계정").into(),
        ),
        // the account itself is signed in through Windows' own page
        open_row(t!("Учётная запись для синхронизации", "Account for sync", ja: "同期用アカウント", pt: "Conta para sincronização", zh: "同步帐户", cs: "Účet pro synchronizaci", es: "Cuenta para sincronizar", de: "Konto für die Synchronisierung", fr: "Compte pour la synchronisation", tr: "Eşitleme hesabı", tw: "同步帳戶", ko: "동기화 계정").into(), "ms-settings:clipboard"),
    ]
}

// ---- Privacy (capability consent) ----

/// The capabilities Windows' Privacy page switches, as ConsentStore key names.
pub(super) const CAPS: [&str; 10] = ["webcam", "microphone", "location", "contacts", "appointments", "email", "documentsLibrary", "picturesLibrary", "videosLibrary", "broadFileSystemAccess"];

fn cap_label(i: usize) -> String {
    match i {
        0 => t!("Камера", "Camera", ja: "カメラ", pt: "Câmera", zh: "相机", cs: "Kamera", es: "Cámara", de: "Kamera", fr: "Caméra", tr: "Kamera", tw: "相機", ko: "카메라"),
        1 => t!("Микрофон", "Microphone", ja: "マイク", pt: "Microfone", zh: "麦克风", cs: "Mikrofon", es: "Micrófono", de: "Mikrofon", fr: "Microphone", tr: "Mikrofon", tw: "麥克風", ko: "마이크"),
        2 => t!("Геолокация", "Location", ja: "位置情報", pt: "Localização", zh: "位置", cs: "Poloha", es: "Ubicación", de: "Standort", fr: "Position", tr: "Konum", tw: "位置", ko: "위치"),
        3 => t!("Контакты", "Contacts", ja: "連絡先", pt: "Contatos", zh: "联系人", cs: "Kontakty", es: "Contactos", de: "Kontakte", fr: "Contacts", tr: "Kişiler", tw: "連絡人", ko: "연락처"),
        4 => t!("Календарь", "Calendar", ja: "カレンダー", pt: "Calendário", zh: "日历", cs: "Kalendář", es: "Calendario", de: "Kalender", fr: "Calendrier", tr: "Takvim", tw: "行事曆", ko: "일정"),
        5 => t!("Электронная почта", "Email", ja: "メール", pt: "E-mail", zh: "电子邮件", cs: "E-mail", es: "Correo electrónico", de: "E-Mail", fr: "E-mail", tr: "E-posta", tw: "電子郵件", ko: "전자 메일"),
        6 => t!("Документы", "Documents", ja: "ドキュメント", pt: "Documentos", zh: "文档", cs: "Dokumenty", es: "Documentos", de: "Dokumente", fr: "Documents", tr: "Belgeler", tw: "文件", ko: "문서"),
        7 => t!("Изображения", "Pictures", ja: "画像", pt: "Imagens", zh: "图片", cs: "Obrázky", es: "Imágenes", de: "Bilder", fr: "Images", tr: "Resimler", tw: "圖片", ko: "사진"),
        8 => t!("Видео", "Videos", ja: "ビデオ", pt: "Vídeos", zh: "视频", cs: "Videa", es: "Vídeos", de: "Videos", fr: "Vidéos", tr: "Videolar", tw: "影片", ko: "동영상"),
        _ => t!("Файловая система", "File system", ja: "ファイル システム", pt: "Sistema de arquivos", zh: "文件系统", cs: "Systém souborů", es: "Sistema de archivos", de: "Dateisystem", fr: "Système de fichiers", tr: "Dosya sistemi", tw: "檔案系統", ko: "파일 시스템"),
    }
    .into()
}

/// Allowed unless Windows recorded a Deny (a missing value is Windows' own default: allowed).
fn cap_on(cap: &str) -> bool {
    sys::string(HKEY_CURRENT_USER, &format!(r"{CONSENT}\{cap}"), "Value").is_none_or(|v| !v.eq_ignore_ascii_case("Deny"))
}

/// The privacy section of the Security page: the same ConsentStore switches Windows' Privacy
/// page writes, for packaged apps and (NonPackaged) desktop apps alike.
pub(super) fn privacy_rows() -> Vec<Row> {
    let mut rows = vec![
        head(t!("Конфиденциальность: доступ приложений", "Privacy: app access", ja: "プライバシー：アプリのアクセス", pt: "Privacidade: acesso de apps", zh: "隐私：应用访问", cs: "Soukromí: přístup aplikací", es: "Privacidad: acceso de aplicaciones", de: "Datenschutz: App-Zugriff", fr: "Confidentialité : accès des applications", tr: "Gizlilik: uygulama erişimi", tw: "隱私權：應用程式存取", ko: "개인 정보: 앱 액세스")),
        Row::Info(
            t!("Что выключает переключатель", "What a switch turns off", ja: "スイッチが切るもの", pt: "O que um interruptor desliga", zh: "开关关闭什么", cs: "Co přepínač vypíná", es: "Qué apaga un interruptor", de: "Was ein Schalter abschaltet", fr: "Ce qu’un interrupteur coupe", tr: "Anahtarın kapattığı şey", tw: "開關關閉什麼", ko: "스위치가 끄는 것").into(),
            t!("доступ для всех приложений сразу", "access for every app at once", ja: "すべてのアプリのアクセスを一度に", pt: "o acesso de todos os apps de uma vez", zh: "一次性关闭所有应用的访问", cs: "přístup všech aplikací najednou", es: "el acceso de todas las aplicaciones a la vez", de: "den Zugriff aller Apps auf einmal", fr: "l’accès de toutes les applications à la fois", tr: "tüm uygulamaların erişimini birden", tw: "一次關閉所有應用程式的存取", ko: "모든 앱의 액세스를 한 번에").into(),
        ),
    ];
    rows.extend(CAPS.iter().enumerate().map(|(i, cap)| Row::Switch(cap_label(i), Some(cap_on(cap)), Op::Privacy(i as u8))));
    rows
}

// ---- Mouse and printers (Bluetooth & devices page) ----

const MOUSE_SPEEDS: [u32; 6] = [1, 4, 7, 10, 14, 20];
const WHEEL_LINES: [u32; 5] = [1, 3, 5, 10, u32::MAX]; // last = a page at a time

fn spi_get(action: u32) -> u32 {
    let mut v = 0u32;
    unsafe { SystemParametersInfoW(action, 0, &mut v as *mut u32 as _, 0) };
    v
}

fn mouse_speed() -> u32 {
    spi_get(SPI_GETMOUSESPEED).clamp(1, 20)
}

fn wheel_lines() -> u32 {
    spi_get(SPI_GETWHEELSCROLLLINES)
}

fn wheel_label(n: u32) -> String {
    if n == u32::MAX {
        t!("страница", "a page", ja: "1 ページ", pt: "uma página", zh: "一页", cs: "stránka", es: "una página", de: "eine Seite", fr: "une page", tr: "bir sayfa", tw: "一頁", ko: "한 페이지").into()
    } else {
        tf!("{} строк", "{} lines", ja: "{} 行", pt: "{} linhas", zh: "{} 行", cs: "{} řádků", es: "{} líneas", de: "{} Zeilen", fr: "{} lignes", tr: "{} satır", tw: "{} 行", ko: "{}줄", n)
    }
}

/// Installed printers and which one is the default (EnumPrinters level 4, read-only: adding a
/// printer and its driver stays in Windows' own page).
fn printers() -> (Vec<String>, String) {
    use windows_sys::Win32::Graphics::Printing::{EnumPrintersW, GetDefaultPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W};
    unsafe {
        let mut def = [0u16; 256];
        let mut n = def.len() as u32;
        let default = if GetDefaultPrinterW(def.as_mut_ptr(), &mut n) != 0 {
            String::from_utf16_lossy(&def[..def.iter().position(|&c| c == 0).unwrap_or(0)])
        } else {
            String::new()
        };
        let (mut needed, mut count) = (0u32, 0u32);
        EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, null(), 4, null_mut(), 0, &mut needed, &mut count);
        if needed == 0 {
            return (vec![], default);
        }
        let mut buf = vec![0u64; needed as usize / 8 + 8];
        if EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, null(), 4, buf.as_mut_ptr() as *mut u8, needed, &mut needed, &mut count) == 0 {
            return (vec![], default);
        }
        let infos = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
        let mut names: Vec<String> = infos
            .iter()
            .filter(|i| !i.pPrinterName.is_null())
            .map(|i| {
                let n = (0..).take_while(|&k| *i.pPrinterName.add(k) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(i.pPrinterName, n))
            })
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.truncate(20);
        (names, default)
    }
}

pub(super) fn mouse_printer_rows() -> Vec<Row> {
    let mut rows = vec![
        head(t!("Мышь", "Mouse", ja: "マウス", pt: "Mouse", zh: "鼠标", cs: "Myš", es: "Ratón", de: "Maus", fr: "Souris", tr: "Fare", tw: "滑鼠", ko: "마우스")),
        Row::Cycle(t!("Скорость указателя", "Pointer speed", ja: "ポインターの速度", pt: "Velocidade do ponteiro", zh: "指针速度", cs: "Rychlost ukazatele", es: "Velocidad del puntero", de: "Zeigergeschwindigkeit", fr: "Vitesse du pointeur", tr: "İşaretçi hızı", tw: "指標速度", ko: "포인터 속도").into(), mouse_speed().to_string(), Op::MouseSpeed),
        Row::Switch(t!("Основная кнопка справа", "Primary button on the right", ja: "主ボタンを右に", pt: "Botão principal à direita", zh: "主按钮在右侧", cs: "Hlavní tlačítko vpravo", es: "Botón principal a la derecha", de: "Haupttaste rechts", fr: "Bouton principal à droite", tr: "Birincil düğme sağda", tw: "主要按鈕在右側", ko: "기본 단추가 오른쪽").into(), Some(unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0), Op::MouseSwap),
        Row::Cycle(t!("Прокрутка колесом", "Wheel scrolling", ja: "ホイール スクロール", pt: "Rolagem da roda", zh: "滚轮滚动", cs: "Posouvání kolečkem", es: "Desplazamiento con la rueda", de: "Radlauf", fr: "Défilement à la molette", tr: "Tekerlek kaydırma", tw: "滾輪捲動", ko: "휠 스크롤").into(), wheel_label(wheel_lines()), Op::WheelLines),
        head(t!("Принтеры", "Printers", ja: "プリンター", pt: "Impressoras", zh: "打印机", cs: "Tiskárny", es: "Impresoras", de: "Drucker", fr: "Imprimantes", tr: "Yazıcılar", tw: "印表機", ko: "프린터")),
    ];
    let (names, default) = printers();
    if names.is_empty() {
        rows.push(Row::Info(t!("Принтеры", "Printers", ja: "プリンター", pt: "Impressoras", zh: "打印机", cs: "Tiskárny", es: "Impresoras", de: "Drucker", fr: "Imprimantes", tr: "Yazıcılar", tw: "印表機", ko: "프린터").into(), t!("не установлены", "none installed", ja: "未インストール", pt: "nenhuma instalada", zh: "未安装", cs: "žádné nainstalované", es: "ninguna instalada", de: "keine installiert", fr: "aucune installée", tr: "kurulu değil", tw: "未安裝", ko: "설치된 프린터 없음").into()));
    }
    for name in names {
        let mark = if name.eq_ignore_ascii_case(&default) {
            t!("по умолчанию", "default", ja: "既定", pt: "padrão", zh: "默认", cs: "výchozí", es: "predeterminada", de: "Standard", fr: "par défaut", tr: "varsayılan", tw: "預設", ko: "기본값").into()
        } else {
            String::new()
        };
        rows.push(Row::Info(name, mark));
    }
    rows
}

// ---- the switches and lists of these pages ----

fn set_dword(key: &str, name: &'static str, v: u32) {
    backup::record_old(key, name);
    sys::set_hkcu_dword(key, name, v);
}

fn set_string(key: &str, name: &'static str, v: &str) {
    backup::record_old(key, name);
    sys::set_hkcu_string(key, name, v);
}

/// A switch row of these pages was clicked.
pub(super) fn toggle(op: Op) {
    match op {
        Op::GameMode => {
            let v = u32::from(game_mode_on() != Some(true));
            set_dword(GAMEBAR, "AutoGameModeEnabled", v);
            set_dword(GAMEBAR, "AllowAutoGameMode", v);
        }
        Op::GameOverlay => set_dword(GAMEBAR, "UseNexusForGameBarEnabled", u32::from(overlay_on() != Some(true))),
        Op::GameCapture => {
            let v = u32::from(capture_on() != Some(true));
            set_dword(GAMEDVR, "AppCaptureEnabled", v);
            set_dword(GAMESTORE, "GameDVR_Enabled", v);
        }
        Op::ClipHistory => {
            let on = !winrust_common::clipboard::Clip::load().history;
            winrust_common::clipboard::set_history(on); // the bar's own history; turning off clears it
            set_dword(CLIPKEY, "EnableClipboardHistory", u32::from(on)); // and Windows' own, for when Explorer is the shell
        }
        Op::AnimFx => {
            backup::record_old(DESKTOP, "UserPreferencesMask");
            let on = animations_on() != Some(true);
            unsafe { SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, on as usize as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
        }
        Op::StickyKeys => {
            backup::record_old(r"Control Panel\Accessibility\StickyKeys", "Flags");
            let mut k = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: 0 };
            unsafe {
                SystemParametersInfoW(SPI_GETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, 0);
                k.dwFlags = if sticky_on() == Some(true) { k.dwFlags & !1 } else { k.dwFlags | 1 };
                SystemParametersInfoW(SPI_SETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
            }
        }
        Op::FilterKeys => {
            backup::record_old(r"Control Panel\Accessibility\Keyboard Response", "Flags");
            let mut k = FILTERKEYS { cbSize: size_of::<FILTERKEYS>() as u32, dwFlags: 0, iWaitMSec: 0, iDelayMSec: 0, iRepeatMSec: 0, iBounceMSec: 0 };
            unsafe {
                SystemParametersInfoW(SPI_GETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, 0);
                k.dwFlags = if filter_on() == Some(true) { k.dwFlags & !1 } else { k.dwFlags | 1 };
                SystemParametersInfoW(SPI_SETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
            }
        }
        Op::Contrast => {
            backup::record_old(r"Control Panel\Accessibility\HighContrast", "Flags");
            let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, dwFlags: 0, lpszDefaultScheme: null_mut() };
            unsafe {
                SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, &mut hc as *mut _ as _, 0);
                hc.dwFlags = if contrast_on() == Some(true) { hc.dwFlags & !HCF_HIGHCONTRASTON } else { hc.dwFlags | HCF_HIGHCONTRASTON };
                SystemParametersInfoW(SPI_SETHIGHCONTRAST, hc.cbSize, &mut hc as *mut _ as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
            }
        }
        Op::GameBgRecord => set_dword(GAMEDVR, "HistoricalCaptureEnabled", u32::from(bg_record_on() != Some(true))),
        Op::ClipCloud => set_dword(CLIPKEY, "EnableCloudClipboard", u32::from(sys::dword(HKEY_CURRENT_USER, CLIPKEY, "EnableCloudClipboard") != Some(1))),
        Op::ClipCloudAuto => set_dword(CLIPKEY, "CloudClipboardAutomaticUpload", u32::from(sys::dword(HKEY_CURRENT_USER, CLIPKEY, "CloudClipboardAutomaticUpload") != Some(1))),
        Op::Privacy(i) => {
            if let Some(cap) = CAPS.get(i as usize) {
                // packaged apps and desktop (NonPackaged) apps: Windows' page writes both
                let v = if cap_on(cap) { "Deny" } else { "Allow" };
                for key in [format!(r"{CONSENT}\{cap}"), format!(r"{CONSENT}\{cap}\NonPackaged")] {
                    backup::record_old(&key, "Value");
                    sys::set_hkcu_string(&key, "Value", v);
                }
            }
        }
        Op::MouseSwap => {
            backup::record_old(r"Control Panel\Mouse", "SwapMouseButtons");
            let on = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } == 0;
            unsafe { SystemParametersInfoW(SPI_SETMOUSEBUTTONSWAP, on as u32, null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
        }
        _ => {}
    }
}

pub(super) fn listed(op: Op) -> bool {
    matches!(op, Op::DelayLock | Op::TextScale | Op::DateFmt | Op::TimeFmt | Op::MouseSpeed | Op::WheelLines)
}

pub(super) fn choices(op: Op) -> Option<(Vec<String>, Option<usize>)> {
    match op {
        Op::DelayLock => Some((delay_lock_labels(), Some(delay_lock_cur()))),
        Op::TextScale => Some((TEXT_SCALES.iter().map(|v| format!("{v}%")).collect(), Some(text_scale_cur()))),
        Op::DateFmt => Some((DATE_FORMATS.iter().map(|f| f.to_string()).collect(), date_format_cur())),
        Op::TimeFmt => Some((vec![
            t!("12 часов", "12-hour", ja: "12 時間", pt: "12 horas", zh: "12 小时", cs: "12 hodin", es: "12 horas", de: "12 Stunden", fr: "12 heures", tr: "12 saat", tw: "12 小時", ko: "12시간").into(),
            t!("24 часа", "24-hour", ja: "24 時間", pt: "24 horas", zh: "24 小时", cs: "24 hodin", es: "24 horas", de: "24 Stunden", fr: "24 heures", tr: "24 saat", tw: "24 小時", ko: "24시간").into(),
        ], Some(time_24h() as usize))),
        Op::MouseSpeed => Some((MOUSE_SPEEDS.iter().map(|v| v.to_string()).collect(), MOUSE_SPEEDS.iter().position(|&v| v >= mouse_speed()))),
        Op::WheelLines => Some((WHEEL_LINES.iter().map(|&v| wheel_label(v)).collect(), WHEEL_LINES.iter().position(|&v| v == wheel_lines()))),
        _ => None,
    }
}

pub(super) fn choose(op: Op, i: usize) {
    match op {
        Op::DelayLock => {
            if let Some(&v) = DELAY_LOCK.get(i) {
                set_dword(DESKTOP, "DelayLockInterval", v);
            }
        }
        Op::TextScale => {
            if let Some(&v) = TEXT_SCALES.get(i) {
                set_dword(ACCESS, "TextScaleFactor", v);
                sys::announce("WindowMetrics");
            }
        }
        Op::DateFmt => {
            if let Some(&f) = DATE_FORMATS.get(i) {
                set_string(INTL, "sShortDate", f);
                sys::announce("intl");
            }
        }
        Op::TimeFmt => {
            let (fmt, itime) = if i == 1 { ("HH:mm:ss", "1") } else { ("h:mm:ss tt", "0") };
            set_string(INTL, "sTimeFormat", fmt);
            set_string(INTL, "iTime", itime);
            sys::announce("intl");
        }
        Op::MouseSpeed => {
            if let Some(&v) = MOUSE_SPEEDS.get(i) {
                backup::record_old(r"Control Panel\Mouse", "MouseSensitivity");
                unsafe { SystemParametersInfoW(SPI_SETMOUSESPEED, 0, v as usize as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
            }
        }
        Op::WheelLines => {
            if let Some(&v) = WHEEL_LINES.get(i) {
                backup::record_old(DESKTOP, "WheelScrollLines");
                unsafe { SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, v, null_mut(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_names_are_readable() {
        assert_eq!(app_label("Microsoft.WindowsStore_8wekyb3d8bbwe!App"), "Microsoft WindowsStore");
        assert_eq!(app_label("Microsoft.SkyDrive.Desktop"), "Microsoft SkyDrive Desktop");
        assert_eq!(app_label("Discord"), "Discord");
        assert_eq!(app_label("Some_App"), "Some_App"); // a short suffix is part of the name
    }

    #[test]
    fn notification_states_and_caps() {
        assert!(quns_text(6).contains("quiet") || !quns_text(6).is_empty());
        assert_ne!(quns_text(5), quns_text(6));
        assert_eq!(CAPS.len(), 10);
        assert!(CAPS.contains(&"webcam") && CAPS.contains(&"broadFileSystemAccess"));
        assert!(!wheel_label(u32::MAX).is_empty());
    }

    #[test]
    fn offsets_and_layouts() {
        assert_eq!(utc_offset_text(-420), "UTC+7");
        assert_eq!(utc_offset_text(300), "UTC-5");
        assert_eq!(utc_offset_text(-330), "UTC+5:30");
        assert_eq!(utc_offset_text(0), "UTC+0");
        assert_eq!(klid_name("00000409"), "English (US)");
        assert_eq!(klid_name("00000421"), "Bahasa Indonesia");
        assert_eq!(klid_name("0000ffff"), "0000ffff");
    }
}
