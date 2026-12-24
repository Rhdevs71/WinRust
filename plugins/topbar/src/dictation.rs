//! Live dictation: `Windows.Media.SpeechRecognition` (the engine behind
//! Win+H) driven from the island's Control tab, inserting each finished
//! phrase into the focused app. The pure rules — config, the 13
//! languages to BCP-47, the state machine, fallback reasons, the
//! insert plan — are `winrust_common::dictation`; this module is only
//! the Windows wiring.
//!
//! Off is truly off: with `dictation=0` (the default) no thread, no
//! recogniser and no microphone exist, and the island button only
//! says where to turn it on. Turning it off in Settings while a
//! session runs stops that session (the config is re-read on the
//! engine's own slow tick). A session runs on its own thread; the
//! island reads a snapshot, never the recogniser.
//!
//! Honest failure: a language Windows does not dictate in, missing
//! online-speech consent, a denied/absent microphone and a network
//! failure each surface as themselves. Only then, and only when the
//! consent Win+H also needs is already given, does the session hand
//! over to Windows' own dictation (`tepi_glass::dictation_start`) and
//! say so — in the system speech language, which may differ from the
//! picked one.

use super::*;
use std::sync::Mutex;
use winrust_common::dictation::{
    DictationConfig, DictationEvent, DictationState, Fallback, FallbackReason, InsertMethod,
    InsertPlan, Session, bcp47, fallback_plan, parse_dictation_config, pick_language,
};

/// What the island shows: the session, the language tag actually in
/// use, and the last failure detail (an HRESULT, kept verbatim).
struct Snapshot {
    session: Session,
    tag: String,
    detail: String,
    /// The Win+H hand-over happened: the status line must say the
    /// system language is in charge, not the picked one.
    handed_over: bool,
}

static SNAP: Mutex<Option<Snapshot>> = Mutex::new(None);
static STOP: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// The Settings toggle and language, read fresh: the island builds
/// its rows from this and the engine re-reads it while running, so
/// switching dictation off in Settings stops a live session.
pub(crate) fn config() -> DictationConfig {
    i18n::style::data_file("personal.txt")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| parse_dictation_config(&t))
        .unwrap_or_default()
}

fn snap<R>(f: impl FnOnce(&mut Snapshot) -> R) -> R {
    let mut guard = SNAP.lock().unwrap();
    f(guard.get_or_insert_with(|| Snapshot {
        session: Session::new(false),
        tag: String::new(),
        detail: String::new(),
        handed_over: false,
    }))
}

pub(crate) fn state() -> DictationState {
    snap(|s| s.session.state)
}

/// The island row's value and icon, in the UI language. The hypothesis
/// is shown while listening so the user sees words landing before
/// they are typed; it is never inserted itself.
pub(crate) fn row_value() -> (String, VecIcon) {
    let cfg = config();
    if !cfg.enabled {
        return (on_off_text(false), VecIcon::MicOff);
    }
    snap(|s| {
        let value = match s.session.state {
            DictationState::Off | DictationState::Idle => {
                format!("{} · {}", bcp47(cfg.effective_lang(lang!())), on_off_text(true))
            }
            DictationState::Starting => starting_text(),
            DictationState::Listening | DictationState::Processing | DictationState::Inserting => {
                if s.handed_over {
                    "Win+H".to_string()
                } else if s.session.hypothesis.is_empty() {
                    format!("{} · {}", s.tag, listening_text())
                } else {
                    s.session.hypothesis.clone()
                }
            }
            DictationState::Failed(reason) => reason_text(reason, &s.detail),
        };
        let icon = if s.session.state.is_active() { VecIcon::Mic } else { VecIcon::MicOff };
        (value, icon)
    })
}

fn on_off_text(on: bool) -> String {
    if on {
        t!("Вкл", "On", ja: "オン", pt: "Ligado", zh: "开", cs: "Zap", es: "Sí", de: "An", fr: "Oui", tr: "Açık", tw: "開", ko: "켬", id: "Nyala").to_string()
    } else {
        t!("Выкл", "Off", ja: "オフ", pt: "Desligado", zh: "关", cs: "Vyp", es: "No", de: "Aus", fr: "Non", tr: "Kapalı", tw: "關", ko: "끔", id: "Mati").to_string()
    }
}

fn starting_text() -> String {
    t!("Запуск…", "Starting…", ja: "起動中…", pt: "Iniciando…", zh: "启动中…", cs: "Spouštění…", es: "Iniciando…", de: "Startet…", fr: "Démarrage…", tr: "Başlatılıyor…", tw: "啟動中…", ko: "시작 중…", id: "Memulai…").to_string()
}

fn listening_text() -> String {
    t!("Слушаю", "Listening", ja: "聞き取り中", pt: "Ouvindo", zh: "聆听中", cs: "Naslouchám", es: "Escuchando", de: "Hört zu", fr: "Écoute", tr: "Dinliyor", tw: "聆聽中", ko: "듣는 중", id: "Mendengarkan").to_string()
}

/// One honest line per failure reason, in all 13 UI languages.
pub(crate) fn reason_text(reason: FallbackReason, detail: &str) -> String {
    let base = match reason {
        FallbackReason::Disabled => t!("Диктовка выключена в настройках", "Dictation is off in Settings", ja: "設定で音声入力がオフ", pt: "Ditado desligado nas Configurações", zh: "设置中已关闭听写", cs: "Diktování je v Nastavení vypnuté", es: "Dictado desactivado en Ajustes", de: "Diktat ist in den Einstellungen aus", fr: "Dictée désactivée dans les paramètres", tr: "Dikte Ayarlar'da kapalı", tw: "設定中已關閉聽寫", ko: "설정에서 받아쓰기 꺼짐", id: "Dikte mati di Pengaturan"),
        FallbackReason::NeedsConsent => t!("нужно согласие в параметрах речи Windows", "needs consent in Windows speech settings", ja: "Windowsの音声設定で同意が必要", pt: "precisa de consentimento nas configurações de voz", zh: "需要在Windows语音设置中同意", cs: "vyžaduje souhlas v nastavení řeči Windows", es: "necesita consentimiento en los ajustes de voz", de: "Zustimmung in den Windows-Spracheinstellungen nötig", fr: "consentement requis dans les paramètres vocaux", tr: "Windows konuşma ayarlarında onay gerekli", tw: "需要在Windows語音設定中同意", ko: "Windows 음성 설정 동의 필요", id: "perlu persetujuan di pengaturan suara Windows"),
        FallbackReason::LanguageUnsupported => t!("Windows не диктует на этом языке", "Windows does not dictate in this language", ja: "Windowsはこの言語の音声入力に未対応", pt: "o Windows não dita neste idioma", zh: "Windows不支持此语言听写", cs: "Windows v tomto jazyce nediktuje", es: "Windows no dicta en este idioma", de: "Windows diktiert nicht in dieser Sprache", fr: "Windows ne dicte pas dans cette langue", tr: "Windows bu dilde dikte yapmıyor", tw: "Windows不支援此語言聽寫", ko: "Windows가 이 언어로 받아쓰지 않음", id: "Windows tidak bisa dikte bahasa ini"),
        FallbackReason::MicrophoneUnavailable => t!("микрофон недоступен", "microphone unavailable", ja: "マイクが使えません", pt: "microfone indisponível", zh: "麦克风不可用", cs: "mikrofon není dostupný", es: "micrófono no disponible", de: "Mikrofon nicht verfügbar", fr: "micro indisponible", tr: "mikrofon kullanılamıyor", tw: "麥克風不可用", ko: "마이크 사용 불가", id: "mikrofon tidak tersedia"),
        FallbackReason::MicrophoneDenied => t!("доступ к микрофону запрещён", "microphone access denied", ja: "マイクへのアクセスが拒否されました", pt: "acesso ao microfone negado", zh: "麦克风访问被拒绝", cs: "přístup k mikrofonu odepřen", es: "acceso al micrófono denegado", de: "Mikrofonzugriff verweigert", fr: "accès au micro refusé", tr: "mikrofon erişimi reddedildi", tw: "麥克風存取被拒絕", ko: "마이크 접근 거부됨", id: "akses mikrofon ditolak"),
        FallbackReason::NetworkFailure => t!("нет связи со службой распознавания", "no connection to the speech service", ja: "音声サービスに接続できません", pt: "sem conexão com o serviço de voz", zh: "无法连接语音服务", cs: "bez spojení se službou rozpoznávání", es: "sin conexión con el servicio de voz", de: "keine Verbindung zum Sprachdienst", fr: "pas de connexion au service vocal", tr: "konuşma hizmetine bağlantı yok", tw: "無法連接語音服務", ko: "음성 서비스 연결 없음", id: "tidak terhubung ke layanan suara"),
        FallbackReason::NoSpeech => t!("ничего не услышано", "nothing was heard", ja: "何も聞き取れませんでした", pt: "nada foi ouvido", zh: "未听到任何内容", cs: "nic nebylo slyšet", es: "no se oyó nada", de: "nichts gehört", fr: "rien entendu", tr: "hiçbir şey duyulmadı", tw: "未聽到任何內容", ko: "아무것도 들리지 않음", id: "tidak ada yang terdengar"),
        FallbackReason::RecognizerUnavailable => t!("распознаватель не запустился", "the recogniser did not start", ja: "認識エンジンが起動しませんでした", pt: "o reconhecedor não iniciou", zh: "识别器未能启动", cs: "rozpoznávač se nespustil", es: "el reconocedor no se inició", de: "Erkennung startete nicht", fr: "le moteur de reconnaissance n'a pas démarré", tr: "tanıyıcı başlatılamadı", tw: "辨識器未能啟動", ko: "인식기가 시작되지 않음", id: "pengenal suara gagal mulai"),
        FallbackReason::InsertFailed => t!("не удалось вставить текст", "could not insert the text", ja: "テキストを挿入できませんでした", pt: "não foi possível inserir o texto", zh: "无法插入文本", cs: "text se nepodařilo vložit", es: "no se pudo insertar el texto", de: "Text konnte nicht eingefügt werden", fr: "impossible d'insérer le texte", tr: "metin eklenemedi", tw: "無法插入文字", ko: "텍스트를 넣을 수 없음", id: "gagal menyisipkan teks"),
        FallbackReason::Unknown => t!("диктовка остановилась", "dictation stopped", ja: "音声入力が停止しました", pt: "ditado interrompido", zh: "听写已停止", cs: "diktování se zastavilo", es: "dictado detenido", de: "Diktat gestoppt", fr: "dictée arrêtée", tr: "dikte durdu", tw: "聽寫已停止", ko: "받아쓰기 중단됨", id: "dikte berhenti"),
    };
    if detail.is_empty() { base.to_string() } else { format!("{base} ({detail})") }
}

/// The island button: start when idle, stop when listening, and when
/// the Settings toggle is off say so instead of touching the mic.
/// Returns the island's status line.
pub(crate) fn toggle() -> String {
    let cfg = config();
    if !cfg.enabled {
        snap(|s| {
            s.session.apply(DictationEvent::Disabled);
            s.handed_over = false;
        });
        return reason_text(FallbackReason::Disabled, "");
    }
    if RUNNING.load(Relaxed) {
        STOP.store(true, Relaxed);
        return t!("Диктовка: остановка…", "Dictation: stopping…", ja: "音声入力：停止中…", pt: "Ditado: parando…", zh: "听写：停止中…", cs: "Diktování: zastavování…", es: "Dictado: deteniendo…", de: "Diktat: stoppt…", fr: "Dictée : arrêt…", tr: "Dikte: durduruluyor…", tw: "聽寫：停止中…", ko: "받아쓰기: 중지 중…", id: "Dikte: berhenti…").to_string();
    }
    STOP.store(false, Relaxed);
    RUNNING.store(true, Relaxed);
    snap(|s| {
        s.session = Session::new(true);
        s.session.apply(DictationEvent::Start);
        s.tag.clear();
        s.detail.clear();
        s.handed_over = false;
    });
    std::thread::spawn(move || {
        let outcome = run(cfg);
        RUNNING.store(false, Relaxed);
        snap(|s| match outcome {
            Ok(()) => {
                if s.session.state.is_active() {
                    s.session.apply(DictationEvent::Stopped);
                }
            }
            Err((reason, detail)) => {
                s.detail = detail;
                s.session.apply(DictationEvent::Failed(reason));
            }
        });
    });
    starting_text()
}

/// Consent as Windows records it: the same registry read the Win+H
/// row always used, now shared instead of hardcoded on.
fn consent_ready() -> bool {
    crate::tepi_glass::dictation_state(true) == crate::tepi_glass::DictationState::Ready
}

/// Hand over to Windows' own dictation when the model allows it.
/// True when Win+H was actually sent.
fn hand_over(reason: FallbackReason) -> bool {
    if fallback_plan(reason, consent_ready()) != Fallback::WinH {
        return false;
    }
    unsafe { crate::tepi_glass::dictation_start() };
    snap(|s| {
        s.handed_over = true;
        s.session.apply(DictationEvent::Started);
    });
    true
}

type Failure = (FallbackReason, String);

fn run(cfg: DictationConfig) -> Result<(), Failure> {
    if !consent_ready() {
        return Err((FallbackReason::NeedsConsent, String::new()));
    }
    let lang = cfg.effective_lang(lang!());
    let result = recognise(lang);
    match result {
        Ok(()) => Ok(()),
        Err((reason, _)) if hand_over(reason) => {
            // Win+H owns the microphone now; this thread only watches
            // for the stop press / the Settings toggle going off, and
            // a second Win+H closes Windows' dictation again.
            while !STOP.load(Relaxed) && config().enabled {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            unsafe { crate::tepi_glass::dictation_start() };
            snap(|s| s.handed_over = false);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// The recogniser session proper. Blocks until stopped, the toggle
/// goes off, or Windows ends the session with a status.
fn recognise(lang: i18n::Lang) -> Result<(), Failure> {
    use windows::Foundation::TypedEventHandler;
    use windows::Globalization::Language;
    use windows::Media::SpeechRecognition::{
        SpeechContinuousRecognitionCompletedEventArgs, SpeechContinuousRecognitionResultGeneratedEventArgs,
        SpeechContinuousRecognitionSession, SpeechRecognitionHypothesisGeneratedEventArgs,
        SpeechRecognitionScenario, SpeechRecognitionTopicConstraint,
        SpeechRecognizer,
    };
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let fail = |e: windows::core::Error| {
        let hr = e.code().0;
        (FallbackReason::from_hresult(hr), format!("0x{:08X}", hr as u32))
    };
    // What Windows can actually dictate in on this PC.
    let supported: Vec<String> = SpeechRecognizer::SupportedTopicLanguages()
        .map(|v| v.into_iter().filter_map(|l| l.LanguageTag().ok().map(|t| t.to_string())).collect())
        .unwrap_or_default();
    let tag = pick_language(lang, &supported).map_err(|r| (r, bcp47(lang).to_string()))?;
    snap(|s| s.tag = tag.clone());
    let language = Language::CreateLanguage(&windows::core::HSTRING::from(&tag)).map_err(fail)?;
    let recognizer = SpeechRecognizer::Create(&language).map_err(fail)?;
    let constraint = SpeechRecognitionTopicConstraint::Create(
        SpeechRecognitionScenario::Dictation,
        &windows::core::HSTRING::from("dictation"),
    )
    .map_err(fail)?;
    recognizer.Constraints().and_then(|c| c.Append(&constraint)).map_err(fail)?;
    let compiled = recognizer.CompileConstraintsAsync().and_then(|a| a.join()).map_err(fail)?;
    if let Some(reason) = FallbackReason::from_result_status(compiled.Status().map(|s| s.0).unwrap_or(6)) {
        return Err((reason, tag));
    }
    let session: SpeechContinuousRecognitionSession =
        recognizer.ContinuousRecognitionSession().map_err(fail)?;
    // Hypotheses only paint the island row; finals are inserted.
    let _ = recognizer.HypothesisGenerated(&TypedEventHandler::new(|_, args: windows::core::Ref<SpeechRecognitionHypothesisGeneratedEventArgs>| {
        if let Some(args) = args.as_ref() {
            if let Ok(text) = args.Hypothesis().and_then(|h| h.Text()) {
                snap(|s| s.session.on_hypothesis(&text.to_string()));
            }
        }
        Ok(())
    }));
    let _ = session.ResultGenerated(&TypedEventHandler::new(|_, args: windows::core::Ref<SpeechContinuousRecognitionResultGeneratedEventArgs>| {
        if let Some(args) = args.as_ref() {
            if let Ok(result) = args.Result() {
                let status = result.Status().map(|s| s.0).unwrap_or(6);
                if FallbackReason::from_result_status(status).is_none() {
                    if let Ok(text) = result.Text() {
                        let plan = snap(|s| s.session.on_final(&text.to_string()));
                        if let Some(plan) = plan {
                            let ok = unsafe { insert(&plan) };
                            snap(|s| {
                                if ok {
                                    s.session.apply(DictationEvent::Inserted);
                                } else {
                                    s.detail = plan.text.chars().take(48).collect();
                                    s.session.apply(DictationEvent::Failed(FallbackReason::InsertFailed));
                                }
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }));
    // The Completed status is the session's honest end: silence,
    // network, microphone — each kept as its own reason.
    let completed: std::sync::Arc<Mutex<Option<i32>>> = std::sync::Arc::new(Mutex::new(None));
    let done = completed.clone();
    let _ = session.Completed(&TypedEventHandler::new(move |_, args: windows::core::Ref<SpeechContinuousRecognitionCompletedEventArgs>| {
        let status = args.as_ref().and_then(|a| a.Status().ok()).map(|s| s.0).unwrap_or(6);
        *done.lock().unwrap() = Some(status);
        Ok(())
    }));
    session.StartAsync().and_then(|a| a.join()).map_err(fail)?;
    snap(|s| s.session.apply(DictationEvent::Started));
    // Until the user stops it, Settings turns it off, an insert
    // fails, or Windows ends it. The config re-read is the toggle's
    // teeth; 200 ms is far below anything the user can feel.
    loop {
        if STOP.load(Relaxed) || !config().enabled {
            let _ = session.StopAsync().and_then(|a| a.join());
            snap(|s| s.session.apply(DictationEvent::Stopped));
            return Ok(());
        }
        if state() == DictationState::Failed(FallbackReason::InsertFailed) {
            let _ = session.CancelAsync().and_then(|a| a.join());
            return Err((FallbackReason::InsertFailed, String::new()));
        }
        if let Some(status) = *completed.lock().unwrap() {
            return match FallbackReason::from_result_status(status) {
                Some(reason) => Err((reason, String::new())),
                None => Ok(()),
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Type a finished phrase into the focused app (the island is
/// NOACTIVATE, so focus never left it). Long phrases paste instead,
/// with the user's clipboard text saved and restored around it.
/// # Safety
/// Sends synthetic input; the island must not hold focus.
unsafe fn insert(plan: &InsertPlan) -> bool {
    match plan.method {
        InsertMethod::UnicodeKeys => plan.chunks.iter().all(|chunk| unsafe { type_unicode(chunk) }),
        InsertMethod::ClipboardPaste => unsafe {
            let bar = BAR.load(Relaxed) as HWND;
            let saved = crate::hist::get_text_capped(bar, 1_000_000);
            if !crate::hist::set_text(bar, &plan.text) {
                return plan.chunks.iter().all(|chunk| type_unicode(chunk));
            }
            crate::keys(&[VK_CONTROL, b'V' as u16]);
            std::thread::sleep(std::time::Duration::from_millis(120));
            if let Some(old) = saved {
                crate::hist::set_text(bar, &old);
            }
            true
        },
    }
}

/// One chunk as `KEYEVENTF_UNICODE` down/up pairs, surrogate pairs
/// included; true only when Windows took every unit.
unsafe fn type_unicode(text: &str) -> bool {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            let mut input: INPUT = unsafe { zeroed() };
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous = INPUT_0 {
                ki: KEYBDINPUT { wVk: 0, wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            };
            inputs.push(input);
        }
    }
    !inputs.is_empty()
        && unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) }
            == inputs.len() as u32
}
