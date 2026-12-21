//! Sign-in state machine (Fase 7): phone -> login code -> optional 2FA password -> signed in.
//!
//! Pure logic, no network: the helper drives the real Telegram calls and reports each outcome
//! back here, so an out-of-order, expired or brute-forced attempt is refused the same way in
//! tests and in production. Secrets (code, password) are validated and handed back to the caller
//! for the one Telegram call; they are never stored in the machine, never in `Debug`, and error
//! text from the network layer is passed through [`redact`] before it can reach a log or the UI.

/// How long a requested login code may be submitted before a fresh one must be requested.
/// Telegram expires codes on its own schedule too; this is our local, stricter bound.
pub const CODE_TTL_SECS: i64 = 600;
/// Minimum gap between two code requests, so the panel cannot spam codes at a phone number.
pub const RESEND_COOLDOWN_SECS: i64 = 30;
/// Wrong codes (or wrong 2FA passwords) allowed before the flow resets to signed out.
pub const MAX_ATTEMPTS: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthState {
    SignedOut,
    /// Code requested from Telegram, answer not back yet.
    RequestingCode,
    AwaitingCode,
    AwaitingPassword,
    SignedIn,
}

impl AuthState {
    /// Stable wire name for the IPC status reply.
    pub fn wire(self) -> &'static str {
        match self {
            AuthState::SignedOut => "signed-out",
            AuthState::RequestingCode => "requesting-code",
            AuthState::AwaitingCode => "awaiting-code",
            AuthState::AwaitingPassword => "awaiting-password",
            AuthState::SignedIn => "signed-in",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    BadPhone,
    BadCode,
    BadPassword,
    /// The step does not fit the current state (e.g. a code before one was requested).
    WrongState,
    CodeExpired,
    TooManyAttempts,
    /// Seconds to wait before requesting another code.
    ResendTooSoon(i64),
}

/// Normalize a phone number to `+<digits>` (E.164 shape): spaces, dashes, dots and parentheses
/// are dropped, a leading `00` becomes `+`. A bare national number without a country code is
/// refused rather than guessed at — sending a login code to the wrong country is worse than
/// asking again.
pub fn normalize_phone(raw: &str) -> Option<String> {
    let mut digits = String::new();
    let mut plus = false;
    for c in raw.trim().chars() {
        match c {
            '+' if digits.is_empty() && !plus => plus = true,
            '0'..='9' => digits.push(c),
            ' ' | '-' | '.' | '(' | ')' => {}
            _ => return None,
        }
    }
    if !plus {
        // No country code: do not guess.
        digits = digits.strip_prefix("00")?.to_string();
    }
    if !(7..=15).contains(&digits.len()) || digits.starts_with('0') {
        return None;
    }
    Some(format!("+{digits}"))
}

/// `+62•••890` shape for status lines: enough for the user to recognize their number,
/// not enough to copy it out of a screenshot.
pub fn mask_phone(phone: &str) -> String {
    let digits: Vec<char> = phone.chars().collect();
    if digits.len() <= 6 {
        return "•••".into();
    }
    let head: String = digits[..3].iter().collect();
    let tail: String = digits[digits.len() - 3..].iter().collect();
    format!("{head}•••{tail}")
}

/// A Telegram login code: digits only (five today; accept a small range so a format change
/// does not lock the user out), surrounding whitespace trimmed.
pub fn normalize_code(raw: &str) -> Option<String> {
    let code = raw.trim();
    if (4..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit()) {
        Some(code.to_string())
    } else {
        None
    }
}

/// A 2FA password is whatever the user set in Telegram: any non-empty text without NUL,
/// bounded so a paste accident cannot send megabytes at the SRP calculation.
pub fn valid_password(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= 512 && !raw.contains('\0')
}

/// Remove secret values from a message before it is shown or logged. Network errors should
/// never contain them, but "should" is not a guarantee worth a leaked login code.
pub fn redact(message: &str, secrets: &[&str]) -> String {
    let mut out = message.to_string();
    for secret in secrets {
        if secret.len() >= 4 {
            out = out.replace(secret, "•••");
        }
    }
    if out.len() > 300 {
        let mut cut = 300;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push('…');
    }
    out
}

pub struct AuthMachine {
    state: AuthState,
    /// Normalized phone of the in-flight attempt; cleared on sign-in, reset and expiry.
    phone: Option<String>,
    /// The user's own 2FA hint from Telegram, shown while awaiting the password. Not a secret.
    hint: Option<String>,
    attempts: u8,
    code_deadline: i64,
    last_code_request: i64,
    /// Hash of the last number a code was requested for: the cooldown is per number, so
    /// fixing a typo is instant but re-requesting for the same number is not.
    last_code_phone: Option<[u8; 32]>,
}

impl Default for AuthMachine {
    fn default() -> Self {
        AuthMachine {
            state: AuthState::SignedOut,
            phone: None,
            hint: None,
            attempts: 0,
            code_deadline: 0,
            last_code_request: i64::MIN / 2,
            last_code_phone: None,
        }
    }
}

impl std::fmt::Debug for AuthMachine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The phone is masked and there is nothing else secret to show.
        write!(
            f,
            "AuthMachine {{ state: {:?}, phone: {}, attempts: {} }}",
            self.state,
            self.phone.as_deref().map(mask_phone).unwrap_or_else(|| "<none>".into()),
            self.attempts
        )
    }
}

impl AuthMachine {
    pub fn state(&self) -> AuthState {
        self.state
    }

    pub fn hint(&self) -> Option<&str> {
        self.hint.as_deref()
    }

    pub fn masked_phone(&self) -> Option<String> {
        self.phone.as_deref().map(mask_phone)
    }

    /// A stored session turned out to be authorized already (no code needed).
    pub fn session_authorized(&mut self) {
        self.state = AuthState::SignedIn;
        self.phone = None;
        self.hint = None;
        self.attempts = 0;
    }

    /// Validate the phone and reserve the attempt. Returns the normalized number the caller
    /// passes to Telegram; then exactly one of `code_sent` / `code_request_failed` follows.
    pub fn begin(&mut self, raw_phone: &str, now: i64) -> Result<String, AuthError> {
        if self.state == AuthState::SignedIn || self.state == AuthState::RequestingCode {
            return Err(AuthError::WrongState);
        }
        let phone = normalize_phone(raw_phone).ok_or(AuthError::BadPhone)?;
        let wait = self.last_code_request + RESEND_COOLDOWN_SECS - now;
        if wait > 0 && self.last_code_phone == Some(crate::hash::sha256(phone.as_bytes())) {
            return Err(AuthError::ResendTooSoon(wait));
        }
        self.state = AuthState::RequestingCode;
        self.phone = Some(phone.clone());
        self.hint = None;
        self.attempts = 0;
        self.last_code_request = now;
        self.last_code_phone = Some(crate::hash::sha256(phone.as_bytes()));
        Ok(phone)
    }

    pub fn code_sent(&mut self, now: i64) -> Result<(), AuthError> {
        if self.state != AuthState::RequestingCode {
            return Err(AuthError::WrongState);
        }
        self.state = AuthState::AwaitingCode;
        self.code_deadline = now + CODE_TTL_SECS;
        Ok(())
    }

    /// Telegram refused to send the code (bad number, flood wait, network): back to signed
    /// out, but the cooldown clock keeps running so retries cannot hammer the number.
    pub fn code_request_failed(&mut self) {
        if self.state == AuthState::RequestingCode {
            self.state = AuthState::SignedOut;
            self.phone = None;
        }
    }

    /// Validate a submitted code and hand it back for the one Telegram call. A malformed code
    /// is refused locally and does not burn an attempt; an expired one resets the flow.
    pub fn submit_code(&mut self, raw_code: &str, now: i64) -> Result<String, AuthError> {
        if self.state != AuthState::AwaitingCode {
            return Err(AuthError::WrongState);
        }
        if now > self.code_deadline {
            self.reset();
            return Err(AuthError::CodeExpired);
        }
        normalize_code(raw_code).ok_or(AuthError::BadCode)
    }

    /// Telegram rejected the code. After [`MAX_ATTEMPTS`] the flow resets: request a new code.
    pub fn code_rejected(&mut self) -> AuthError {
        self.attempts += 1;
        if self.attempts >= MAX_ATTEMPTS {
            self.reset();
            AuthError::TooManyAttempts
        } else {
            AuthError::BadCode
        }
    }

    /// The code was accepted; `password_hint` is `Some` when the account has 2FA.
    pub fn code_accepted(&mut self, password_hint: Option<String>) {
        self.attempts = 0;
        match password_hint {
            Some(hint) => {
                self.state = AuthState::AwaitingPassword;
                self.hint = Some(hint);
            }
            None => self.session_authorized(),
        }
    }

    pub fn submit_password(&mut self, raw_password: &str) -> Result<(), AuthError> {
        if self.state != AuthState::AwaitingPassword {
            return Err(AuthError::WrongState);
        }
        if !valid_password(raw_password) {
            return Err(AuthError::BadPassword);
        }
        Ok(())
    }

    pub fn password_rejected(&mut self) -> AuthError {
        self.attempts += 1;
        if self.attempts >= MAX_ATTEMPTS {
            self.reset();
            AuthError::TooManyAttempts
        } else {
            AuthError::BadPassword
        }
    }

    pub fn password_accepted(&mut self) {
        self.session_authorized();
    }

    /// Abandon the attempt (panel cancel, sign-out, expiry). The resend cooldown survives a
    /// reset so cancel-and-retry cannot be used to spam codes either.
    pub fn reset(&mut self) {
        let (last, phone) = (self.last_code_request, self.last_code_phone);
        *self = AuthMachine::default();
        self.last_code_request = last;
        self.last_code_phone = phone;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_normalization_requires_a_country_code() {
        assert_eq!(normalize_phone("+62 812-3456-7890").as_deref(), Some("+6281234567890"));
        assert_eq!(normalize_phone("0062 (812) 3456.7890").as_deref(), Some("+6281234567890"));
        assert_eq!(normalize_phone("+1 415 555 0132").as_deref(), Some("+14155550132"));
        for bad in ["081234567890", "81234567890", "+0 1234567", "+62", "+62 abc", "", "+", "+6281234567890123456"] {
            assert_eq!(normalize_phone(bad), None, "{bad}");
        }
    }

    #[test]
    fn phone_masking_and_debug_hide_the_number() {
        assert_eq!(mask_phone("+6281234567890"), "+62•••890");
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 1000).unwrap();
        let shown = format!("{m:?}");
        assert!(!shown.contains("8123456"), "{shown}");
        assert_eq!(m.masked_phone().as_deref(), Some("+62•••890"));
    }

    #[test]
    fn happy_path_without_2fa() {
        let mut m = AuthMachine::default();
        assert_eq!(m.submit_code("12345", 0), Err(AuthError::WrongState));
        let phone = m.begin("+62 812 3456 7890", 1000).unwrap();
        assert_eq!(phone, "+6281234567890");
        assert_eq!(m.begin("+6281234567890", 1001), Err(AuthError::WrongState)); // one at a time
        m.code_sent(1002).unwrap();
        assert_eq!(m.state(), AuthState::AwaitingCode);
        assert_eq!(m.submit_code(" 12345 ", 1100).unwrap(), "12345");
        m.code_accepted(None);
        assert_eq!(m.state(), AuthState::SignedIn);
        assert_eq!(m.masked_phone(), None);
        assert_eq!(m.begin("+6281234567890", 2000), Err(AuthError::WrongState));
    }

    #[test]
    fn happy_path_with_2fa_and_hint() {
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 0).unwrap();
        m.code_sent(1).unwrap();
        m.submit_code("12345", 2).unwrap();
        m.code_accepted(Some("kucing".into()));
        assert_eq!(m.state(), AuthState::AwaitingPassword);
        assert_eq!(m.hint(), Some("kucing"));
        assert_eq!(m.submit_password(""), Err(AuthError::BadPassword));
        m.submit_password("kata sandi rahasia").unwrap();
        m.password_accepted();
        assert_eq!(m.state(), AuthState::SignedIn);
        assert_eq!(m.hint(), None);
    }

    #[test]
    fn wrong_codes_burn_attempts_then_reset() {
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 0).unwrap();
        m.code_sent(0).unwrap();
        // Malformed codes are refused locally, no attempt burned.
        assert_eq!(m.submit_code("12a45", 1), Err(AuthError::BadCode));
        assert_eq!(m.submit_code("123", 1), Err(AuthError::BadCode));
        for i in 1..MAX_ATTEMPTS {
            m.submit_code("00000", 1).unwrap();
            assert_eq!(m.code_rejected(), AuthError::BadCode, "attempt {i}");
            assert_eq!(m.state(), AuthState::AwaitingCode);
        }
        m.submit_code("00000", 1).unwrap();
        assert_eq!(m.code_rejected(), AuthError::TooManyAttempts);
        assert_eq!(m.state(), AuthState::SignedOut);
    }

    #[test]
    fn expired_code_and_resend_cooldown() {
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 1000).unwrap();
        m.code_sent(1000).unwrap();
        // Resend inside the cooldown is refused with the wait.
        assert_eq!(m.begin("+6281234567890", 1010), Err(AuthError::ResendTooSoon(20)));
        // After the cooldown a resend is allowed and restarts the deadline.
        m.begin("+6281234567890", 1031).unwrap();
        m.code_sent(1031).unwrap();
        assert_eq!(m.submit_code("12345", 1031 + CODE_TTL_SECS + 1), Err(AuthError::CodeExpired));
        assert_eq!(m.state(), AuthState::SignedOut);
    }

    #[test]
    fn failed_code_request_keeps_the_cooldown() {
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 100).unwrap();
        m.code_request_failed();
        assert_eq!(m.state(), AuthState::SignedOut);
        // The same number stays in cooldown; a corrected (different) number does not.
        assert_eq!(m.begin("+6281234567890", 101), Err(AuthError::ResendTooSoon(29)));
        assert!(m.begin("+6281234567891", 101).is_ok());
    }

    #[test]
    fn password_attempts_are_limited_too() {
        let mut m = AuthMachine::default();
        m.begin("+6281234567890", 0).unwrap();
        m.code_sent(0).unwrap();
        m.code_accepted(Some(String::new()));
        for _ in 1..MAX_ATTEMPTS {
            assert_eq!(m.password_rejected(), AuthError::BadPassword);
        }
        assert_eq!(m.password_rejected(), AuthError::TooManyAttempts);
        assert_eq!(m.state(), AuthState::SignedOut);
    }

    #[test]
    fn redact_removes_secrets_and_bounds_length() {
        let msg = "PHONE_CODE_INVALID for +6281234567890 code 12345 password hunter2";
        let out = redact(msg, &["+6281234567890", "12345", "hunter2"]);
        assert!(!out.contains("6281234567890") && !out.contains("12345") && !out.contains("hunter2"), "{out}");
        let long = "x".repeat(1000);
        assert!(redact(&long, &[]).chars().count() <= 301);
        // Truncation must not panic on a multibyte boundary.
        let wide = "☁".repeat(200);
        assert!(redact(&wide, &[]).len() <= 303);
    }
}
