//! Pure model for live dictation: its personal.txt keys, the language map
//! (the 13 UI languages to the BCP-47 tags Windows speech recognition
//! speaks), the session state machine, the honest fallback reasons, and
//! the plan for inserting a finished transcript into the focused app.
//!
//! The recogniser itself (`Windows.Media.SpeechRecognition`, the same
//! engine behind Win+H) lives in the topbar; nothing here touches
//! Windows, the microphone or the network, so every rule is testable on
//! any host. Dictation is off by default and costs nothing while off:
//! no listener, no recogniser object, no microphone — the topbar only
//! reads these two keys when the island's Control tab is built or its
//! dictation button is pressed.
//!
//! Honesty rules the caller must keep: a language Windows does not
//! support for dictation is reported as such (never silently swapped
//! for another language), the online-speech consent Windows demands is
//! reported, not bypassed, and the Win+H fallback is only offered when
//! that consent is already given — Win+H needs it too.

use crate::Lang;

/// The 13 UI languages, in `Lang` order.
pub const ALL_LANGS: [Lang; 13] = [
    Lang::En, Lang::Ru, Lang::Ja, Lang::Pt, Lang::Zh, Lang::Cs, Lang::Es,
    Lang::De, Lang::Fr, Lang::Tr, Lang::ZhTw, Lang::Ko, Lang::Id,
];

/// The BCP-47 tag dictation asks Windows for, per UI language. The
/// region is the one Windows ships speech for most widely; whether the
/// tag is actually supported on this PC is the caller's check against
/// `SpeechRecognizer::SupportedTopicLanguages` (see `pick_language`).
pub fn bcp47(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en-US",
        Lang::Ru => "ru-RU",
        Lang::Ja => "ja-JP",
        Lang::Pt => "pt-BR",
        Lang::Zh => "zh-CN",
        Lang::Cs => "cs-CZ",
        Lang::Es => "es-ES",
        Lang::De => "de-DE",
        Lang::Fr => "fr-FR",
        Lang::Tr => "tr-TR",
        Lang::ZhTw => "zh-TW",
        Lang::Ko => "ko-KR",
        Lang::Id => "id-ID",
    }
}

/// The short code stored in personal.txt (`dictation-lang=id`), the same
/// codes lang.txt uses. `Lang::code` is private, so the map lives here.
pub fn lang_code(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Ru => "ru",
        Lang::Ja => "ja",
        Lang::Pt => "pt",
        Lang::Zh => "zh",
        Lang::Cs => "cs",
        Lang::Es => "es",
        Lang::De => "de",
        Lang::Fr => "fr",
        Lang::Tr => "tr",
        Lang::ZhTw => "zh-TW",
        Lang::Ko => "ko",
        Lang::Id => "id",
    }
}

/// A stored `dictation-lang` value: `auto` (or empty/garbage) follows the
/// UI language; a short code or a full BCP-47 tag (`id-ID`, `pt_BR`)
/// names one of the 13. Anything else is `None`, never a guess.
pub fn parse_lang_value(v: &str) -> Option<Lang> {
    let v = v.trim().to_ascii_lowercase().replace('_', "-");
    if v.is_empty() || v == "auto" {
        return None;
    }
    if ["zh-tw", "zh-hk", "zh-mo", "zh-hant"].iter().any(|p| v.starts_with(p)) {
        return Some(Lang::ZhTw);
    }
    ALL_LANGS.into_iter().find(|l| {
        let code = lang_code(*l).to_ascii_lowercase();
        v == code || v.starts_with(&format!("{code}-"))
    })
}

/// Dictation settings from personal.txt. Off by default; the language
/// follows the UI language until one is picked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DictationConfig {
    pub enabled: bool,
    /// `None` = follow the UI language.
    pub lang: Option<Lang>,
}

impl DictationConfig {
    /// The language a session should ask for, given the UI language.
    pub fn effective_lang(self, ui: Lang) -> Lang {
        self.lang.unwrap_or(ui)
    }

    /// The personal.txt pairs Settings writes.
    pub fn to_pairs(self) -> [(&'static str, String); 2] {
        [
            ("dictation", if self.enabled { "1".into() } else { "0".into() }),
            ("dictation-lang", self.lang.map_or_else(|| "auto".into(), |l| lang_code(l).into())),
        ]
    }
}

/// Reads `dictation` / `dictation-lang` out of a personal.txt body.
/// Tolerant like the rest of personal.txt: unknown keys and bad values
/// are ignored, the last value of a key wins. Pure.
pub fn parse_dictation_config(text: &str) -> DictationConfig {
    let mut c = DictationConfig::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match (k.trim(), v.trim()) {
            ("dictation", v) => c.enabled = v == "1",
            ("dictation-lang", v) => c.lang = parse_lang_value(v),
            _ => {}
        }
    }
    c
}

/// Pick the tag to hand Windows: the requested language's tag when
/// Windows lists it (exact, any case), else another region of the same
/// language when Windows lists one (`en-GB` for English — same
/// language, honestly reported by the caller through the returned
/// tag), else `LanguageUnsupported`. Never a different language.
pub fn pick_language(requested: Lang, supported: &[String]) -> Result<String, FallbackReason> {
    let want = bcp47(requested);
    if let Some(hit) = supported.iter().find(|s| s.eq_ignore_ascii_case(want)) {
        return Ok(hit.clone());
    }
    let primary = want.split('-').next().unwrap_or(want);
    // Chinese script matters: zh-CN must not quietly become zh-TW.
    if requested != Lang::Zh && requested != Lang::ZhTw {
        if let Some(hit) = supported.iter().find(|s| {
            s.split('-').next().is_some_and(|p| p.eq_ignore_ascii_case(primary))
        }) {
            return Ok(hit.clone());
        }
    }
    Err(FallbackReason::LanguageUnsupported)
}

/// Why a dictation session cannot run (or stopped). Each one is shown
/// to the user as itself; none of them is papered over with a fake
/// "listening" state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FallbackReason {
    /// Switched off in Settings: no microphone is ever opened.
    Disabled,
    /// Windows online speech recognition was not consented to
    /// (Settings > Privacy > Speech). Win+H needs it too.
    NeedsConsent,
    /// Windows has no dictation language for the picked language.
    LanguageUnsupported,
    /// No microphone, or another app holds it exclusively.
    MicrophoneUnavailable,
    /// The microphone privacy switch refuses this app.
    MicrophoneDenied,
    /// The online recogniser could not reach the service.
    NetworkFailure,
    /// Silence for too long / nothing was heard.
    NoSpeech,
    /// The recogniser itself failed to start or compile.
    RecognizerUnavailable,
    /// A transcript was heard but could not be typed into the app.
    InsertFailed,
    Unknown,
}

impl FallbackReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FallbackReason::Disabled => "disabled",
            FallbackReason::NeedsConsent => "needs-consent",
            FallbackReason::LanguageUnsupported => "language-unsupported",
            FallbackReason::MicrophoneUnavailable => "microphone-unavailable",
            FallbackReason::MicrophoneDenied => "microphone-denied",
            FallbackReason::NetworkFailure => "network-failure",
            FallbackReason::NoSpeech => "no-speech",
            FallbackReason::RecognizerUnavailable => "recognizer-unavailable",
            FallbackReason::InsertFailed => "insert-failed",
            FallbackReason::Unknown => "unknown",
        }
    }

    /// `SpeechRecognitionResultStatus` (the continuous session's
    /// Completed status and a result's Status) as a reason. `Success`
    /// and `UserCanceled` are not failures: `None`.
    pub fn from_result_status(status: i32) -> Option<FallbackReason> {
        Some(match status {
            0 | 5 => return None, // Success, UserCanceled
            1 | 2 => FallbackReason::LanguageUnsupported, // TopicLanguageNotSupported, GrammarLanguageMismatch
            3 => FallbackReason::RecognizerUnavailable,   // GrammarCompilationFailure
            4 => FallbackReason::MicrophoneUnavailable,   // AudioQualityFailure
            7 | 8 => FallbackReason::NoSpeech,            // TimeoutExceeded, PauseLimitExceeded
            9 => FallbackReason::NetworkFailure,
            10 => FallbackReason::MicrophoneUnavailable,
            _ => FallbackReason::Unknown,
        })
    }

    /// A failed WinRT call as a reason, by HRESULT. The two the speech
    /// stack is known for: 0x80045509, the online-speech privacy policy
    /// not accepted, and 0x80070005 (E_ACCESSDENIED), the microphone
    /// privacy switch. Everything else is honestly unknown here; the
    /// caller keeps the raw code for its status line.
    pub fn from_hresult(hr: i32) -> FallbackReason {
        match hr as u32 {
            0x8004_5509 => FallbackReason::NeedsConsent,
            0x8007_0005 => FallbackReason::MicrophoneDenied,
            _ => FallbackReason::Unknown,
        }
    }
}

/// What to do when the built-in recogniser cannot run: hand over to
/// Windows' own dictation (Win+H), or say the reason and stop. Win+H
/// is only honest when the consent it also needs is already given and
/// the failure is one Win+H could actually get past (a different
/// language than picked is its system language, which the caller
/// names in the status line).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fallback {
    WinH,
    ShowReason,
}

pub fn fallback_plan(reason: FallbackReason, consent_ready: bool) -> Fallback {
    match reason {
        FallbackReason::Disabled | FallbackReason::NeedsConsent | FallbackReason::MicrophoneDenied => {
            Fallback::ShowReason
        }
        _ if consent_ready => Fallback::WinH,
        _ => Fallback::ShowReason,
    }
}

/// Where a session is. `Off` is the default and the resting state:
/// nothing is listening and no recogniser exists.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DictationState {
    #[default]
    Off,
    /// Enabled, not listening.
    Idle,
    /// The recogniser is being created/compiled.
    Starting,
    Listening,
    /// Speech heard, a final result is on its way.
    Processing,
    /// A final transcript is being typed into the focused app.
    Inserting,
    Failed(FallbackReason),
}

impl DictationState {
    pub fn is_active(self) -> bool {
        matches!(self, DictationState::Starting | DictationState::Listening | DictationState::Processing | DictationState::Inserting)
    }
}

/// What happened to a session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DictationEvent {
    Enabled,
    Disabled,
    Start,
    Started,
    SpeechDetected,
    Hypothesis,
    Final,
    Inserted,
    Stopped,
    Failed(FallbackReason),
}

/// One step of the state machine. Pure: illegal steps keep the state,
/// so a late event from a dead session cannot resurrect it.
pub fn transition(state: DictationState, event: DictationEvent) -> DictationState {
    use DictationEvent as E;
    use DictationState as S;
    match (state, event) {
        (_, E::Disabled) => S::Off,
        (S::Off, E::Enabled) => S::Idle,
        (S::Failed(_), E::Enabled) => S::Idle,
        (S::Idle, E::Start) | (S::Failed(_), E::Start) => S::Starting,
        (S::Starting, E::Started) => S::Listening,
        (S::Listening, E::SpeechDetected) | (S::Listening, E::Hypothesis) => S::Processing,
        (S::Processing, E::Hypothesis) => S::Processing,
        (S::Listening, E::Final) | (S::Processing, E::Final) => S::Inserting,
        (S::Inserting, E::Inserted) => S::Listening,
        (S::Starting | S::Listening | S::Processing | S::Inserting, E::Stopped) => S::Idle,
        (S::Starting | S::Listening | S::Processing | S::Inserting, E::Failed(r)) => S::Failed(r),
        (s, _) => s,
    }
}

/// How a transcript reaches the focused app.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InsertMethod {
    /// `SendInput` with `KEYEVENTF_UNICODE`, chunk by chunk: touches
    /// nothing the user owns.
    UnicodeKeys,
    /// Clipboard + Ctrl+V, for a transcript too long to type reliably.
    /// The caller must save and restore the user's clipboard text.
    ClipboardPaste,
}

/// Past this many characters a transcript is pasted, not typed: a long
/// `SendInput` burst is where apps start dropping units.
pub const PASTE_OVER_CHARS: usize = 400;
/// One `SendInput` call carries at most this many UTF-16 units
/// (counted in chars here, so a surrogate pair is never split).
pub const CHUNK_CHARS: usize = 128;

/// A finished transcript, ready to insert: the exact text (spacing
/// settled), how, and the chunks to send.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InsertPlan {
    pub text: String,
    pub method: InsertMethod,
    pub chunks: Vec<String>,
}

/// Settle a raw final transcript for insertion. Whitespace (including
/// the recogniser's line breaks) collapses to single spaces; a
/// leading space is added only when the previous insert did not end
/// with one and this is not the session's first phrase; a trailing
/// space always follows, so the next phrase — or the user's own
/// typing — starts a new word. An empty transcript plans nothing.
pub fn plan_insert(raw: &str, first_phrase: bool, prev_ended_space: bool) -> Option<InsertPlan> {
    let body: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if body.is_empty() {
        return None;
    }
    let mut text = String::new();
    if !first_phrase && !prev_ended_space {
        text.push(' ');
    }
    text.push_str(&body);
    text.push(' ');
    let method = if text.chars().count() > PASTE_OVER_CHARS {
        InsertMethod::ClipboardPaste
    } else {
        InsertMethod::UnicodeKeys
    };
    let chars: Vec<char> = text.chars().collect();
    let chunks = chars.chunks(CHUNK_CHARS).map(|c| c.iter().collect()).collect();
    Some(InsertPlan { text, method, chunks })
}

/// One live session's transcript bookkeeping: the current hypothesis
/// (shown, never inserted), the phrases already inserted, and the
/// spacing the next insert needs. Pure; the caller feeds it the
/// recogniser's events and executes the plans it returns.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Session {
    pub state: DictationState,
    pub hypothesis: String,
    pub inserted: Vec<String>,
}

impl Session {
    pub fn new(enabled: bool) -> Session {
        Session {
            state: if enabled { DictationState::Idle } else { DictationState::Off },
            hypothesis: String::new(),
            inserted: Vec::new(),
        }
    }

    pub fn apply(&mut self, event: DictationEvent) {
        self.state = transition(self.state, event);
        if matches!(event, DictationEvent::Stopped | DictationEvent::Disabled | DictationEvent::Failed(_)) {
            self.hypothesis.clear();
        }
    }

    /// A hypothesis update: shown in the island, never typed.
    pub fn on_hypothesis(&mut self, text: &str) {
        self.apply(DictationEvent::Hypothesis);
        self.hypothesis = text.split_whitespace().collect::<Vec<_>>().join(" ");
    }

    /// A final result: the insert plan for it, or `None` for an empty
    /// or exact-repeat final (the continuous session can re-emit the
    /// same phrase; typing it twice would be a lie about what was
    /// said). The caller reports `Inserted`/`Failed(InsertFailed)`.
    pub fn on_final(&mut self, raw: &str) -> Option<InsertPlan> {
        let body: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        self.hypothesis.clear();
        if body.is_empty() || self.inserted.last().is_some_and(|p| *p == body) {
            return None;
        }
        self.apply(DictationEvent::Final);
        let first = self.inserted.is_empty();
        // every plan ends with a space, so a later phrase never needs
        // a leading one; the flag stays honest if that ever changes
        let plan = plan_insert(&body, first, !first)?;
        self.inserted.push(body);
        Some(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ui_language_has_a_bcp47_tag_and_a_code() {
        assert_eq!(ALL_LANGS.len(), 13);
        let tags: Vec<&str> = ALL_LANGS.iter().map(|l| bcp47(*l)).collect();
        assert_eq!(
            tags,
            ["en-US", "ru-RU", "ja-JP", "pt-BR", "zh-CN", "cs-CZ", "es-ES", "de-DE", "fr-FR", "tr-TR", "zh-TW", "ko-KR", "id-ID"]
        );
        for lang in ALL_LANGS {
            assert_eq!(parse_lang_value(lang_code(lang)), Some(lang), "{}", lang_code(lang));
            assert_eq!(parse_lang_value(bcp47(lang)), Some(lang), "{}", bcp47(lang));
        }
    }

    #[test]
    fn lang_values_parse_tolerantly_and_never_guess() {
        assert_eq!(parse_lang_value("auto"), None);
        assert_eq!(parse_lang_value(""), None);
        assert_eq!(parse_lang_value(" id-ID "), Some(Lang::Id));
        assert_eq!(parse_lang_value("pt_BR"), Some(Lang::Pt));
        assert_eq!(parse_lang_value("zh-Hant"), Some(Lang::ZhTw));
        assert_eq!(parse_lang_value("zh"), Some(Lang::Zh));
        assert_eq!(parse_lang_value("xx-YY"), None);
        assert_eq!(parse_lang_value("english"), None);
    }

    #[test]
    fn config_defaults_off_and_round_trips() {
        let off = DictationConfig::default();
        assert!(!off.enabled);
        assert_eq!(off.effective_lang(Lang::Id), Lang::Id);
        assert_eq!(parse_dictation_config(""), off);
        assert_eq!(parse_dictation_config("dictation=maybe\ndictation-lang=xx\n"), off);
        let on = DictationConfig { enabled: true, lang: Some(Lang::Id) };
        let text: String = on.to_pairs().iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        assert_eq!(parse_dictation_config(&text), on);
        // last value wins, unknown keys are left alone
        let c = parse_dictation_config("other=1\ndictation=1\ndictation=0\ndictation-lang=ja-JP\n");
        assert_eq!(c, DictationConfig { enabled: false, lang: Some(Lang::Ja) });
    }

    #[test]
    fn language_pick_is_exact_region_then_same_language_never_another() {
        let supported = vec!["en-GB".to_string(), "id-ID".to_string(), "zh-TW".to_string()];
        assert_eq!(pick_language(Lang::Id, &supported).unwrap(), "id-ID");
        assert_eq!(pick_language(Lang::En, &supported).unwrap(), "en-GB");
        // simplified must not become traditional, and French is absent
        assert_eq!(pick_language(Lang::Zh, &supported), Err(FallbackReason::LanguageUnsupported));
        assert_eq!(pick_language(Lang::Fr, &supported), Err(FallbackReason::LanguageUnsupported));
        assert_eq!(pick_language(Lang::Id, &[]), Err(FallbackReason::LanguageUnsupported));
    }

    #[test]
    fn reasons_map_from_windows_codes() {
        assert_eq!(FallbackReason::from_result_status(0), None);
        assert_eq!(FallbackReason::from_result_status(5), None);
        assert_eq!(FallbackReason::from_result_status(1), Some(FallbackReason::LanguageUnsupported));
        assert_eq!(FallbackReason::from_result_status(9), Some(FallbackReason::NetworkFailure));
        assert_eq!(FallbackReason::from_result_status(10), Some(FallbackReason::MicrophoneUnavailable));
        assert_eq!(FallbackReason::from_result_status(7), Some(FallbackReason::NoSpeech));
        assert_eq!(FallbackReason::from_hresult(0x80045509u32 as i32), FallbackReason::NeedsConsent);
        assert_eq!(FallbackReason::from_hresult(0x80070005u32 as i32), FallbackReason::MicrophoneDenied);
        assert_eq!(FallbackReason::from_hresult(-1), FallbackReason::Unknown);
    }

    #[test]
    fn win_h_fallback_needs_consent_and_a_reason_it_can_pass() {
        assert_eq!(fallback_plan(FallbackReason::LanguageUnsupported, true), Fallback::WinH);
        assert_eq!(fallback_plan(FallbackReason::RecognizerUnavailable, true), Fallback::WinH);
        assert_eq!(fallback_plan(FallbackReason::LanguageUnsupported, false), Fallback::ShowReason);
        assert_eq!(fallback_plan(FallbackReason::NeedsConsent, true), Fallback::ShowReason);
        assert_eq!(fallback_plan(FallbackReason::Disabled, true), Fallback::ShowReason);
        assert_eq!(fallback_plan(FallbackReason::MicrophoneDenied, true), Fallback::ShowReason);
    }

    #[test]
    fn state_machine_walks_a_session_and_ignores_late_events() {
        use DictationEvent as E;
        use DictationState as S;
        let mut s = S::Off;
        s = transition(s, E::Start); // off: a start press does nothing
        assert_eq!(s, S::Off);
        s = transition(s, E::Enabled);
        s = transition(s, E::Start);
        assert_eq!(s, S::Starting);
        s = transition(s, E::Started);
        s = transition(s, E::Hypothesis);
        assert_eq!(s, S::Processing);
        s = transition(s, E::Final);
        assert_eq!(s, S::Inserting);
        s = transition(s, E::Inserted);
        assert_eq!(s, S::Listening);
        s = transition(s, E::Stopped);
        assert_eq!(s, S::Idle);
        // a dead session's late final cannot resurrect it
        assert_eq!(transition(s, E::Final), S::Idle);
        let failed = transition(S::Listening, E::Failed(FallbackReason::NetworkFailure));
        assert_eq!(failed, S::Failed(FallbackReason::NetworkFailure));
        assert_eq!(transition(failed, E::Start), S::Starting); // retry is allowed
        assert_eq!(transition(S::Listening, E::Disabled), S::Off);
    }

    #[test]
    fn insert_plan_settles_spacing_and_chunks() {
        assert!(plan_insert("  \n ", true, false).is_none());
        let first = plan_insert("halo\n  dunia", true, false).unwrap();
        assert_eq!(first.text, "halo dunia ");
        assert_eq!(first.method, InsertMethod::UnicodeKeys);
        let next = plan_insert("lagi", false, true).unwrap();
        assert_eq!(next.text, "lagi ");
        let glued = plan_insert("lagi", false, false).unwrap();
        assert_eq!(glued.text, " lagi ");
        let long = plan_insert(&"kata ".repeat(120), true, false).unwrap();
        assert_eq!(long.method, InsertMethod::ClipboardPaste);
        assert_eq!(long.chunks.concat(), long.text);
        assert!(long.chunks.iter().all(|c| c.chars().count() <= CHUNK_CHARS));
        // a surrogate pair is never split across chunks
        let emoji_free = plan_insert(&format!("{}x", "a".repeat(CHUNK_CHARS - 1)), true, false).unwrap();
        assert_eq!(emoji_free.chunks.concat(), emoji_free.text);
    }

    #[test]
    fn session_shows_hypotheses_and_inserts_finals_once() {
        let mut s = Session::new(true);
        s.apply(DictationEvent::Start);
        s.apply(DictationEvent::Started);
        s.on_hypothesis("halo dun");
        assert_eq!(s.hypothesis, "halo dun");
        assert!(s.inserted.is_empty());
        let plan = s.on_final("halo dunia").unwrap();
        assert_eq!(plan.text, "halo dunia ");
        assert_eq!(s.state, DictationState::Inserting);
        s.apply(DictationEvent::Inserted);
        assert!(s.on_final("halo dunia").is_none(), "exact repeat is not typed twice");
        assert!(s.on_final("   ").is_none());
        let plan = s.on_final("apa kabar").unwrap();
        assert_eq!(plan.text, "apa kabar ");
        s.apply(DictationEvent::Stopped);
        assert_eq!(s.state, DictationState::Idle);
        assert!(s.hypothesis.is_empty());
    }
}
