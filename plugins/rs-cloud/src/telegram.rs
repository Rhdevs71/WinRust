//! The Telegram layer of the helper (feature `telegram`, off by default): grammers, a pure
//! Rust MTProto client, inside this process only — never in rust-explorer.
//!
//! Rules kept here:
//! - Lazy: constructing the helper touches no network. A connection is opened only by an
//!   explicit sign-in / list / transfer request while Cloud is enabled, and `status` never
//!   connects. Before sign-in there is no background process doing anything.
//! - The session (MTProto auth keys) lives only in memory and in the DPAPI credential store
//!   (`creds::session_hex`). grammers' plaintext session file is never used.
//! - Phone, login code and 2FA password arrive over the local pipe, go to Telegram, and are
//!   never logged, echoed or put in an error (`auth::redact` on every network message).
//! - Drive layout and rules are `drive`'s; this file only moves messages and bytes.

use grammers_client::session::{PackedChat, Session};
use grammers_client::types::{Chat, Downloadable, LoginToken, Media, PasswordToken};
use grammers_client::{grammers_tl_types as tl, Client, Config, FixedReconnect, InitParams, InputMessage, InvocationError, SignInError};
use rs_cloud::auth::{self, AuthError, AuthMachine, AuthState};
use rs_cloud::creds::{self, CredError, Creds};
use rs_cloud::drive::{self, DriveError, DriveIndex, UploadDecision};
use rs_cloud::hash::Sha256;
use rs_cloud::ipc::{self, Request, Response};
use rs_cloud::meta::{ChunkRef, Entry};
use rs_cloud::queue::{Kind, Queue, State as JobState};
use rs_cloud::{plan, settings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Dialogs scanned when looking for the drive channel the first time. After that the channel
/// id is stored (DPAPI) and no scan is needed.
const MAX_DIALOG_SCAN: usize = 1000;
/// Messages scanned to rebuild the index. Chunk + record messages; far beyond a personal
/// drive, and hitting it is reported instead of silently truncating the listing.
const MAX_MESSAGE_SCAN: usize = 100_000;

static RECONNECT: FixedReconnect = FixedReconnect { attempts: 3, delay: Duration::from_secs(2) };

struct Fail {
    code: &'static str,
    message: String,
}

impl Fail {
    fn new(code: &'static str, message: impl Into<String>) -> Fail {
        Fail { code, message: message.into() }
    }
    fn response(self) -> Response {
        ipc::err(self.code, &self.message)
    }
}

type Outcome = Result<Response, Fail>;

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn auth_fail(e: AuthError) -> Fail {
    match e {
        AuthError::BadPhone => Fail::new("bad-phone", "phone number needs a country code, like +62…"),
        AuthError::BadCode => Fail::new("bad-code", "the login code was not accepted"),
        AuthError::BadPassword => Fail::new("bad-password", "the 2FA password was not accepted"),
        AuthError::WrongState => Fail::new("wrong-state", "that step does not fit the current sign-in state"),
        AuthError::CodeExpired => Fail::new("code-expired", "the login code expired; request a new one"),
        AuthError::TooManyAttempts => Fail::new("too-many-attempts", "too many wrong attempts; request a new code"),
        AuthError::ResendTooSoon(wait) => Fail::new("resend-too-soon", format!("wait {wait} seconds before requesting another code")),
    }
}

/// Map a Telegram RPC failure to a stable code, with secrets redacted from the message.
fn rpc_fail(e: &InvocationError, secrets: &[&str]) -> Fail {
    let (code, message) = match e {
        InvocationError::Rpc(rpc) => {
            let code = match rpc.name.as_str() {
                "PHONE_NUMBER_INVALID" => "bad-phone",
                "PHONE_NUMBER_BANNED" => "phone-banned",
                "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => "bad-api-credentials",
                "FLOOD_WAIT" => "flood-wait",
                "SESSION_PASSWORD_NEEDED" => "password-needed",
                "AUTH_KEY_UNREGISTERED" | "SESSION_REVOKED" | "USER_DEACTIVATED" => "session-revoked",
                _ => "telegram-error",
            };
            let message = if rpc.name == "FLOOD_WAIT" {
                format!("Telegram asks to wait {} seconds", rpc.value.unwrap_or(0))
            } else {
                format!("Telegram refused the request ({})", rpc.name)
            };
            (code, message)
        }
        InvocationError::Dropped => ("connection-dropped", "the Telegram connection dropped; try again".into()),
        InvocationError::Read(_) => ("connection-error", "the Telegram connection failed; try again".into()),
    };
    Fail::new(code, auth::redact(&message, secrets))
}

fn io_fail(what: &str, e: &std::io::Error) -> Fail {
    Fail::new("io-error", format!("{what}: {}", e.kind()))
}

#[derive(Default)]
struct Control {
    paused: AtomicBool,
    cancelled: AtomicBool,
}

#[derive(Default)]
struct Inner {
    auth: AuthMachine,
    client: Option<Client>,
    login: Option<LoginToken>,
    password: Option<PasswordToken>,
    channel: Option<PackedChat>,
    index: Option<DriveIndex>,
    orphans: usize,
    queue: Queue,
    controls: HashMap<u64, Arc<Control>>,
    /// Highest entry id handed to an in-flight upload, so two parallel uploads can never
    /// plan the same id (and the same chunk captions) from the same index snapshot.
    reserved_entry: u64,
    /// Entry ids whose upload is in flight: their chunk captions are not orphans yet.
    uploading: std::collections::HashSet<u64>,
}

#[derive(Clone, Default)]
pub struct Helper {
    inner: Arc<Mutex<Inner>>,
}

impl Helper {
    pub fn new() -> Helper {
        Helper::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn enabled() -> Result<(), Fail> {
        if settings::load().enabled {
            Ok(())
        } else {
            Err(Fail::new("disabled", "Cloud is off"))
        }
    }

    fn load_creds() -> Result<Creds, Fail> {
        match creds::load() {
            Ok(Some(c)) => Ok(c),
            Ok(None) => Err(Fail::new("no-credentials", "no Telegram api_id/api_hash stored yet")),
            Err(CredError::Unreadable) => {
                Err(Fail::new("credentials-unreadable", "stored credentials cannot be read on this PC/user; delete and save them again"))
            }
            Err(CredError::Unsupported) => Err(Fail::new("unsupported", "credential storage needs Windows DPAPI")),
            Err(_) => Err(Fail::new("io-error", "could not read the credential store")),
        }
    }

    /// Persist the session (and channel, when known) back into the DPAPI store. Always
    /// reloads first, so a panel change (delete, new keys) is never overwritten blindly.
    fn persist(client: &Client, channel: Option<PackedChat>) -> Result<(), Fail> {
        let mut stored = Self::load_creds()?;
        stored.set_session_bytes(&client.session().save());
        if let Some(channel) = channel {
            stored.channel_id = channel.id;
            stored.channel_access_hash = channel.access_hash.unwrap_or(0);
        }
        creds::save(&stored).map_err(|_| Fail::new("io-error", "could not store the Telegram session (DPAPI)"))
    }

    /// Connect if needed. The only place a socket opens, and only called from explicit
    /// sign-in / list / transfer requests while Cloud is enabled.
    async fn connect(&self) -> Result<Client, Fail> {
        Self::enabled()?;
        if let Some(client) = &self.lock().client {
            return Ok(client.clone());
        }
        let stored = Self::load_creds()?;
        let session = if stored.has_session() {
            let bytes = stored.session_bytes().ok_or_else(|| Fail::new("session-corrupt", "the stored Telegram session is damaged; sign out and sign in again"))?;
            Session::load(&bytes).map_err(|_| Fail::new("session-corrupt", "the stored Telegram session is damaged; sign out and sign in again"))?
        } else {
            Session::new()
        };
        let client = Client::connect(Config {
            session,
            api_id: stored.api_id,
            api_hash: stored.api_hash.clone(),
            params: InitParams {
                device_model: "TeleDrive".into(),
                system_version: "Windows".into(),
                app_version: env!("CARGO_PKG_VERSION").into(),
                system_lang_code: "en".into(),
                lang_code: "en".into(),
                catch_up: false,
                server_addr: None,
                // Surface flood waits to the user instead of silently sleeping in the helper.
                flood_sleep_threshold: 0,
                // The drive does not process updates; do not buffer them.
                update_queue_limit: Some(0),
                reconnection_policy: &RECONNECT,
            },
        })
        .await
        .map_err(|e| Fail::new("connect-failed", auth::redact(&format!("could not connect to Telegram: {e}"), &[&stored.api_hash])))?;
        // Store the (possibly fresh) auth key right away, so the next start reuses it.
        Self::persist(&client, None)?;
        self.lock().client = Some(client.clone());
        Ok(client)
    }

    async fn authorized_client(&self) -> Result<Client, Fail> {
        let client = self.connect().await?;
        if self.lock().auth.state() == AuthState::SignedIn {
            return Ok(client);
        }
        match client.is_authorized().await {
            Ok(true) => {
                self.lock().auth.session_authorized();
                Ok(client)
            }
            Ok(false) => Err(Fail::new("not-signed-in", "sign in to Telegram first")),
            Err(e) => Err(rpc_fail(&e, &[])),
        }
    }

    /// Find or create the private drive channel. A stored channel id that no longer resolves
    /// is an error, never a silent new empty drive hiding the old files.
    async fn channel(&self) -> Result<(Client, PackedChat), Fail> {
        let client = self.authorized_client().await?;
        if let Some(channel) = self.lock().channel {
            return Ok((client, channel));
        }
        let stored = Self::load_creds()?;
        let channel = if stored.channel_id != 0 {
            // Verify the stored id still resolves before trusting it; the scan also
            // refreshes the access hash if Telegram rotated it.
            match self.find_channel(&client, Some(stored.channel_id)).await? {
                Some(found) => found,
                None => {
                    return Err(Fail::new(
                        "channel-missing",
                        "the TeleDrive channel was not found in this account; it may have been deleted in Telegram",
                    ));
                }
            }
        } else {
            match self.find_channel(&client, None).await? {
                Some(found) => found,
                None => self.create_channel(&client).await?,
            }
        };
        Self::persist(&client, Some(channel))?;
        self.lock().channel = Some(channel);
        Ok((client, channel))
    }

    /// Scan dialogs for our channel: by stored id, or (first time) by exact title, created by
    /// this account, private (no username). More than one title match is ambiguous: refuse
    /// rather than guess which one holds the drive.
    async fn find_channel(&self, client: &Client, by_id: Option<i64>) -> Result<Option<PackedChat>, Fail> {
        let mut dialogs = client.iter_dialogs().limit(MAX_DIALOG_SCAN);
        let mut matches = Vec::new();
        while let Some(dialog) = dialogs.next().await.map_err(|e| rpc_fail(&e, &[]))? {
            if let Chat::Channel(channel) = dialog.chat() {
                let ours = channel.raw.creator && channel.username().is_none() && drive::is_channel_title(channel.title());
                let by_stored_id = by_id == Some(channel.id());
                if by_stored_id || (by_id.is_none() && ours) {
                    matches.push(channel.pack());
                }
            }
        }
        match matches.len() {
            0 => Ok(None),
            1 => Ok(matches.pop()),
            _ => Err(Fail::new(
                "channel-ambiguous",
                "more than one private channel is titled TeleDrive; rename the others in Telegram, then retry",
            )),
        }
    }

    async fn create_channel(&self, client: &Client) -> Result<PackedChat, Fail> {
        let updates = client
            .invoke(&tl::functions::channels::CreateChannel {
                broadcast: true,
                megagroup: false,
                for_import: false,
                forum: false,
                title: drive::CHANNEL_TITLE.into(),
                about: drive::CHANNEL_ABOUT.into(),
                geo_point: None,
                address: None,
                ttl_period: None,
            })
            .await
            .map_err(|e| rpc_fail(&e, &[]))?;
        let chats = match updates {
            tl::enums::Updates::Updates(u) => u.chats,
            tl::enums::Updates::Combined(u) => u.chats,
            _ => Vec::new(),
        };
        for chat in chats {
            if let Chat::Channel(channel) = Chat::from_raw(chat) {
                if drive::is_channel_title(channel.title()) {
                    return Ok(channel.pack());
                }
            }
        }
        // The channel was created but not in the update payload; find it by scanning.
        self.find_channel(client, None)
            .await?
            .ok_or_else(|| Fail::new("channel-missing", "the TeleDrive channel was created but could not be found again"))
    }

    /// The drive index, from cache or by scanning the channel's record messages.
    async fn index(&self, refresh: bool) -> Result<(Client, PackedChat, DriveIndex), Fail> {
        let (client, channel) = self.channel().await?;
        if !refresh {
            if let Some(index) = &self.lock().index {
                return Ok((client, channel, index.clone()));
            }
        }
        let mut index = DriveIndex::new();
        let mut captions: Vec<(i64, String)> = Vec::new();
        let mut seen: Vec<drive::ChunkSeen> = Vec::new();
        let mut scanned = 0usize;
        let mut messages = client.iter_messages(channel).limit(MAX_MESSAGE_SCAN);
        while let Some(message) = messages.next().await.map_err(|e| rpc_fail(&e, &[]))? {
            scanned += 1;
            let text = message.text();
            if let Some(entry) = drive::parse_record(text) {
                index.ingest(message.id() as i64, entry);
            } else if drive::parse_chunk_caption(text).is_some() {
                captions.push((message.id() as i64, text.to_string()));
                let (doc_name, doc_len) = match message.media() {
                    Some(Media::Document(doc)) => (doc.name().to_string(), doc.size().max(0) as u64),
                    _ => (String::new(), 0),
                };
                seen.push(drive::ChunkSeen { message_id: message.id() as i64, caption: text.to_string(), doc_name, doc_len });
            }
        }
        if scanned >= MAX_MESSAGE_SCAN {
            return Err(Fail::new("drive-too-large", "the drive channel has too many messages to scan safely"));
        }
        let uploading = self.lock().uploading.clone();
        // A completed upload whose record never landed (or cannot be read back) is
        // rebuilt from its parts and written back, so the file is listed for good
        // instead of sitting in the channel invisible.
        for entry in drive::recover_entries(&index, &seen, &uploading) {
            match drive::record_text(&entry) {
                Ok(text) => match client.send_message(channel, InputMessage::text(text).silent(true)).await {
                    Ok(message) => index.upsert(message.id() as i64, entry),
                    Err(_) => index.insert_recovered(entry),
                },
                Err(_) => index.insert_recovered(entry),
            }
        }
        let orphans = index
            .orphans(captions.iter().filter(|(_, c)| drive::parse_chunk_caption(c).is_none_or(|(entry, _)| !uploading.contains(&entry))).map(|(m, c)| (*m, c.as_str())))
            .len();
        {
            let mut inner = self.lock();
            inner.index = Some(index.clone());
            inner.orphans = orphans;
        }
        Ok((client, channel, index))
    }

    fn status(&self) -> Response {
        let enabled = settings::load().enabled;
        let stored = creds::exists();
        let session = match creds::load() {
            Ok(Some(c)) if c.has_session() => "stored",
            Ok(_) => "none",
            Err(_) => "unreadable",
        };
        let inner = self.lock();
        let mut fields = vec![
            format!("protocol={}", ipc::PROTOCOL),
            format!("enabled={}", u8::from(enabled)),
            format!("credentials={}", if stored { "stored" } else { "none" }),
            format!("session={session}"),
            "telegram=ready".into(),
            format!("auth={}", inner.auth.state().wire()),
        ];
        if let Some(phone) = inner.auth.masked_phone() {
            fields.push(format!("phone={phone}"));
        }
        if let Some(hint) = inner.auth.hint() {
            if !hint.is_empty() {
                fields.push(format!("hint={hint}"));
            }
        }
        Response::Ok(fields)
    }

    async fn auth_begin(&self, phone: &str) -> Outcome {
        Self::enabled()?;
        Self::load_creds()?;
        if self.lock().auth.state() == AuthState::SignedIn {
            return Ok(Response::Ok(vec!["auth=signed-in".into()]));
        }
        let normalized = {
            let mut inner = self.lock();
            inner.auth.begin(phone, now_unix()).map_err(auth_fail)?
        };
        let client = match self.connect().await {
            Ok(c) => c,
            Err(e) => {
                self.lock().auth.code_request_failed();
                return Err(e);
            }
        };
        // A stored session may already be signed in: then no code is sent at all.
        match client.is_authorized().await {
            Ok(true) => {
                self.lock().auth.session_authorized();
                return Ok(Response::Ok(vec!["auth=signed-in".into()]));
            }
            Ok(false) => {}
            Err(e) => {
                self.lock().auth.code_request_failed();
                return Err(rpc_fail(&e, &[&normalized]));
            }
        }
        match client.request_login_code(&normalized).await {
            Ok(token) => {
                let mut inner = self.lock();
                inner.login = Some(token);
                inner.auth.code_sent(now_unix()).map_err(auth_fail)?;
                Ok(Response::Ok(vec![
                    "auth=awaiting-code".into(),
                    format!("phone={}", auth::mask_phone(&normalized)),
                ]))
            }
            Err(e) => {
                self.lock().auth.code_request_failed();
                Err(Fail::new("telegram-error", auth::redact(&format!("Telegram did not send a code: {e}"), &[&normalized])))
            }
        }
    }

    async fn auth_code(&self, code: &str) -> Outcome {
        Self::enabled()?;
        let code = {
            let mut inner = self.lock();
            inner.auth.submit_code(code, now_unix()).map_err(auth_fail)?
        };
        let (client, token) = {
            let mut inner = self.lock();
            let client = inner.client.clone().ok_or_else(|| Fail::new("wrong-state", "request a login code first"))?;
            let token = inner.login.take().ok_or_else(|| Fail::new("wrong-state", "request a login code first"))?;
            (client, token)
        };
        match client.sign_in(&token, &code).await {
            Ok(_user) => {
                self.finish_sign_in(&client).await?;
                Ok(Response::Ok(vec!["auth=signed-in".into()]))
            }
            Err(SignInError::PasswordRequired(password)) => {
                let hint = password.hint().unwrap_or("").to_string();
                let mut inner = self.lock();
                inner.password = Some(password);
                inner.auth.code_accepted(Some(hint.clone()));
                let mut fields = vec!["auth=awaiting-password".into()];
                if !hint.is_empty() {
                    fields.push(format!("hint={hint}"));
                }
                Ok(Response::Ok(fields))
            }
            Err(SignInError::InvalidCode) => {
                let rejected = self.lock().auth.code_rejected();
                if rejected != AuthError::TooManyAttempts {
                    self.lock().login = Some(token); // a wrong code does not consume the token
                }
                Err(auth_fail(rejected))
            }
            Err(SignInError::SignUpRequired { .. }) => {
                self.lock().auth.reset();
                Err(Fail::new("sign-up-required", "this number has no Telegram account yet; register in the official Telegram app first"))
            }
            Err(e) => {
                self.lock().login = Some(token);
                Err(Fail::new("telegram-error", auth::redact(&format!("sign-in failed: {e}"), &[&code])))
            }
        }
    }

    async fn auth_password(&self, password: &str) -> Outcome {
        Self::enabled()?;
        {
            let mut inner = self.lock();
            inner.auth.submit_password(password).map_err(auth_fail)?;
        }
        let (client, token) = {
            let inner = self.lock();
            let client = inner.client.clone().ok_or_else(|| Fail::new("wrong-state", "sign in with a code first"))?;
            // Clone: a wrong password must be retryable without a fresh code.
            let token = inner.password.clone().ok_or_else(|| Fail::new("wrong-state", "sign in with a code first"))?;
            (client, token)
        };
        match client.check_password(token, password.as_bytes().to_vec()).await {
            Ok(_user) => {
                self.lock().password = None;
                self.finish_sign_in(&client).await?;
                Ok(Response::Ok(vec!["auth=signed-in".into()]))
            }
            Err(SignInError::InvalidPassword) => {
                let rejected = self.lock().auth.password_rejected();
                if rejected == AuthError::TooManyAttempts {
                    self.lock().password = None;
                }
                Err(auth_fail(rejected))
            }
            Err(e) => Err(Fail::new("telegram-error", auth::redact(&format!("2FA check failed: {e}"), &[password]))),
        }
    }

    /// After Telegram accepted us: persist the session, or sign back out if we cannot —
    /// an authorized session we cannot store would strand a live login we cannot reach.
    async fn finish_sign_in(&self, client: &Client) -> Result<(), Fail> {
        if let Err(e) = Self::persist(client, None) {
            let _ = client.sign_out().await;
            self.lock().auth.reset();
            return Err(e);
        }
        self.lock().auth.session_authorized();
        Ok(())
    }

    async fn sign_out(&self) -> Outcome {
        // Explicit user action: connecting to revoke the session server-side is expected.
        let mut server = "not-connected";
        if let Ok(client) = self.connect().await {
            server = if client.sign_out().await.is_ok() { "revoked" } else { "unreachable" };
        }
        if let Ok(mut stored) = Self::load_creds() {
            stored.clear_session();
            let _ = creds::save(&stored);
        }
        {
            let mut inner = self.lock();
            inner.auth.reset();
            inner.client = None;
            inner.login = None;
            inner.password = None;
            inner.channel = None;
            inner.index = None;
            // Transfers hold a cloned client: sign-out must stop them, not just forget them.
            for control in inner.controls.values() {
                control.cancelled.store(true, Ordering::SeqCst);
                control.paused.store(false, Ordering::SeqCst);
            }
            let live: Vec<u64> = inner.queue.jobs().iter().filter(|j| !j.state.terminal() && j.state != JobState::Failed).map(|j| j.id).collect();
            for job in live {
                let _ = inner.queue.cancel(job);
            }
        }
        Ok(Response::Ok(vec!["auth=signed-out".into(), format!("server={server}")]))
    }

    async fn list(&self, trashed: bool, refresh: bool) -> Outcome {
        let (_client, _channel, index) = self.index(refresh).await?;
        let mut fields = vec!["auth=signed-in".into(), format!("orphans={}", self.lock().orphans)];
        for e in index.listing(trashed) {
            fields.push(format!("entry\t{}\t{}\t{}\t{}\t{}\t{}", e.id, e.name, e.size, e.modified, u8::from(e.trashed), e.chunks.len()));
        }
        Ok(Response::Ok(fields))
    }

    async fn set_trashed(&self, entry_id: u64, trashed: bool) -> Outcome {
        let (client, channel, index) = self.index(false).await?;
        let entry = index.with_trashed(entry_id, trashed).map_err(drive_fail)?;
        let record_msg = index.record_message(entry_id).ok_or_else(|| Fail::new("no-such-entry", "that file is not in the drive"))?;
        let text = drive::record_text(&entry).map_err(drive_fail)?;
        client
            .edit_message(channel, msg_id(record_msg)?, InputMessage::text(text))
            .await
            .map_err(|e| rpc_fail(&e, &[]))?;
        if let Some(cached) = &mut self.lock().index {
            cached.upsert(record_msg, entry);
        }
        Ok(Response::Ok(vec![format!("entry={entry_id}"), format!("trashed={}", u8::from(trashed))]))
    }

    async fn purge(&self, entry_id: u64) -> Outcome {
        let (client, channel, index) = self.index(false).await?;
        let messages = index.purge_plan(entry_id).map_err(drive_fail)?;
        let ids: Vec<i32> = messages.iter().map(|m| msg_id(*m)).collect::<Result<_, _>>()?;
        for batch in ids.chunks(100) {
            client.delete_messages(channel, batch).await.map_err(|e| rpc_fail(&e, &[]))?;
        }
        if let Some(cached) = &mut self.lock().index {
            cached.remove(entry_id);
        }
        Ok(Response::Ok(vec![format!("entry={entry_id}"), "purged=1".into()]))
    }

    fn jobs(&self) -> Response {
        let inner = self.lock();
        let mut fields = Vec::new();
        for job in inner.queue.jobs() {
            let kind = match job.kind {
                Kind::Upload => "upload",
                Kind::Download => "download",
            };
            let state = match job.state {
                JobState::Queued => "queued",
                JobState::Active => "active",
                JobState::Paused => "paused",
                JobState::Done => "done",
                JobState::Failed => "failed",
                JobState::Cancelled => "cancelled",
            };
            fields.push(format!(
                "job\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                job.id,
                kind,
                state,
                job.done,
                job.total,
                job.name,
                job.error.clone().unwrap_or_default()
            ));
        }
        Response::Ok(fields)
    }

    fn job_control(&self, job: u64, action: &str) -> Outcome {
        let mut inner = self.lock();
        let control = inner.controls.get(&job).cloned();
        let result = match action {
            "pause" => inner.queue.pause(job),
            "resume" => inner.queue.resume(job),
            _ => inner.queue.cancel(job),
        };
        result.map_err(|_| Fail::new("bad-job-state", "that job cannot do that now"))?;
        if let Some(control) = control {
            match action {
                "pause" => control.paused.store(true, Ordering::SeqCst),
                "resume" => control.paused.store(false, Ordering::SeqCst),
                _ => {
                    control.cancelled.store(true, Ordering::SeqCst);
                    control.paused.store(false, Ordering::SeqCst);
                }
            }
        }
        Ok(Response::Ok(vec![format!("job={job}")]))
    }
}

/// Telegram message ids are i32; a record claiming a bigger one is corrupt or hostile and
/// must never truncate into deleting/downloading a different message.
fn msg_id(id: i64) -> Result<i32, Fail> {
    i32::try_from(id).map_err(|_| Fail::new("bad-record", "a drive record contains an impossible message id"))
}

fn drive_fail(e: DriveError) -> Fail {
    match e {
        DriveError::NoSuchEntry => Fail::new("no-such-entry", "that file is not in the drive"),
        DriveError::BadName => Fail::new("bad-name", "that file name cannot be stored in the drive"),
        DriveError::RecordTooLarge => Fail::new("record-too-large", "that file needs too many chunks for one drive record"),
        DriveError::NotTrashed => Fail::new("not-trashed", "trash the file first, then purge it"),
    }
}

impl Helper {
    async fn start_upload(&self, path: &str, wanted_name: &str) -> Outcome {
        let (client, channel, index) = self.index(false).await?;
        let path = PathBuf::from(path);
        // Auto backup names the file after its folder path; a plain upload keeps its own
        // name. Either way the stored name must be one a download can write back safely.
        let name = if wanted_name.is_empty() {
            path.file_name().map(|n| n.to_string_lossy().to_string())
        } else {
            Some(wanted_name.to_string())
        }
        .filter(|n| drive::safe_download_name(n).is_some())
        .ok_or_else(|| Fail::new("bad-name", "that file name cannot be stored in the drive"))?;
        let meta = tokio::fs::metadata(&path).await.map_err(|e| io_fail("cannot read the file", &e))?;
        if !meta.is_file() {
            return Err(Fail::new("bad-name", "only files can be uploaded, not folders"));
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (job, control, entry_id) = {
            let mut inner = self.lock();
            let job = inner.queue.push(Kind::Upload, 0, name.clone(), meta.len());
            let control = Arc::new(Control::default());
            inner.controls.insert(job, control.clone());
            let entry_id = index.next_id().max(inner.reserved_entry + 1);
            inner.reserved_entry = entry_id;
            inner.uploading.insert(entry_id);
            (job, control, entry_id)
        };
        let helper = self.clone();
        tokio::spawn(async move {
            let result = helper.run_upload(job, &control, client, channel, index, entry_id, path, name, meta.len(), modified).await;
            helper.lock().uploading.remove(&entry_id);
            helper.finish_job(job, result);
        });
        Ok(Response::Ok(vec![format!("job={job}")]))
    }

    async fn start_download(&self, entry_id: u64, dest_dir: &str) -> Outcome {
        let (client, channel, index) = self.index(false).await?;
        let entry = index.get(entry_id).cloned().ok_or_else(|| Fail::new("no-such-entry", "that file is not in the drive"))?;
        let name = drive::safe_download_name(&entry.name)
            .ok_or_else(|| Fail::new("bad-name", "that file name cannot be written safely"))?
            .to_string();
        let dest_dir = PathBuf::from(dest_dir);
        if !dest_dir.is_dir() {
            return Err(Fail::new("io-error", "the destination folder does not exist"));
        }
        let dest = dest_dir.join(&name);
        if dest.exists() {
            return Err(Fail::new("already-exists", "a file with that name already exists there; nothing was overwritten"));
        }
        let (job, control) = {
            let mut inner = self.lock();
            let job = inner.queue.push(Kind::Download, entry_id, name, entry.size);
            let control = Arc::new(Control::default());
            inner.controls.insert(job, control.clone());
            (job, control)
        };
        let helper = self.clone();
        tokio::spawn(async move {
            let result = helper.run_download(job, &control, client, channel, entry, dest).await;
            helper.finish_job(job, result);
        });
        Ok(Response::Ok(vec![format!("job={job}")]))
    }

    fn finish_job(&self, job: u64, result: Result<(), Fail>) {
        let mut inner = self.lock();
        match result {
            Ok(()) => {
                let _ = inner.queue.complete(job);
            }
            Err(f) if f.code == "cancelled" => {
                let _ = inner.queue.cancel(job);
            }
            Err(f) => {
                let _ = inner.queue.fail(job, f.message);
            }
        }
    }

    /// Wait until this job may run (parallel limit + not paused), marking it Active.
    /// Also the resume path: a paused job re-queues and waits its turn again.
    async fn wait_turn(&self, job: u64, control: &Control) -> Result<(), Fail> {
        loop {
            if control.cancelled.load(Ordering::SeqCst) {
                return Err(Fail::new("cancelled", "cancelled"));
            }
            {
                let mut inner = self.lock();
                let state = inner.queue.get(job).map(|j| j.state);
                match state {
                    Some(JobState::Cancelled) => return Err(Fail::new("cancelled", "cancelled")),
                    Some(JobState::Paused) if !control.paused.load(Ordering::SeqCst) => {
                        let _ = inner.queue.resume(job);
                    }
                    Some(JobState::Queued) if !control.paused.load(Ordering::SeqCst) => {
                        if inner.queue.runnable().contains(&job) {
                            let _ = inner.queue.start(job);
                            return Ok(());
                        }
                    }
                    Some(JobState::Active) => return Ok(()),
                    _ => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Pause checkpoint between chunks: parks the job in Paused until resumed/cancelled.
    async fn checkpoint(&self, job: u64, control: &Control) -> Result<(), Fail> {
        if control.cancelled.load(Ordering::SeqCst) {
            return Err(Fail::new("cancelled", "cancelled"));
        }
        if control.paused.load(Ordering::SeqCst) {
            {
                let mut inner = self.lock();
                let _ = inner.queue.pause(job);
            }
            self.wait_turn(job, control).await?;
        }
        Ok(())
    }

    fn progress(&self, job: u64, done: u64) {
        let mut inner = self.lock();
        let _ = inner.queue.progress(job, done);
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_upload(
        &self,
        job: u64,
        control: &Arc<Control>,
        client: Client,
        channel: PackedChat,
        index: DriveIndex,
        entry_id: u64,
        path: PathBuf,
        name: String,
        size: u64,
        modified: i64,
    ) -> Result<(), Fail> {
        self.wait_turn(job, control).await?;
        // Hash first: dedup can then skip the upload entirely, and the record is honest.
        let sha256 = self.hash_file(job, control, &path).await?;
        // Re-check the size: a file changing under us must not produce a lying record.
        let now_size = tokio::fs::metadata(&path).await.map_err(|e| io_fail("cannot read the file", &e))?.len();
        if now_size != size {
            return Err(Fail::new("file-changed", "the file changed while it was being read; upload it again"));
        }
        let entries: Vec<Entry> = index.all().into_iter().cloned().collect();
        let chunks = match drive::upload_decision(&entries, size, &sha256) {
            UploadDecision::Duplicate(existing) => {
                let twin = index.get(existing).ok_or_else(|| Fail::new("no-such-entry", "the duplicate entry vanished"))?;
                self.progress(job, size);
                twin.chunks.clone()
            }
            UploadDecision::New => {
                let planned = plan::plan(size, 0).map_err(|_| Fail::new("record-too-large", "that file needs too many chunks"))?;
                let total_parts = planned.len() as u32;
                let mut refs = Vec::with_capacity(planned.len());
                let mut done = 0u64;
                let mut uploaded_hasher = Sha256::new();
                for chunk in planned {
                    self.checkpoint(job, control).await?;
                    let mut file = tokio::fs::File::open(&path).await.map_err(|e| io_fail("cannot read the file", &e))?;
                    file.seek(std::io::SeekFrom::Start(chunk.offset)).await.map_err(|e| io_fail("cannot read the file", &e))?;
                    let mut reader = UploadReader {
                        inner: file.take(chunk.len),
                        helper: self.clone(),
                        job,
                        control: control.clone(),
                        base_done: done,
                        read: 0,
                        hasher: uploaded_hasher,
                    };
                    let doc_name = drive::chunk_doc_name(&name, chunk.index, total_parts);
                    let uploaded = match client.upload_stream(&mut reader, chunk.len as usize, doc_name).await {
                        Ok(uploaded) => uploaded,
                        Err(_e) if control.cancelled.load(Ordering::SeqCst) => return Err(Fail::new("cancelled", "cancelled")),
                        Err(e) => return Err(Fail::new("upload-failed", format!("uploading a chunk failed: {}", e.kind()))),
                    };
                    uploaded_hasher = reader.hasher;
                    let message = client
                        .send_message(channel, InputMessage::text(drive::chunk_caption(&name, entry_id, chunk.index, total_parts, size, &sha256, modified)).file(uploaded).silent(true))
                        .await
                        .map_err(|e| rpc_fail(&e, &[]))?;
                    refs.push(ChunkRef { message_id: message.id() as i64, len: chunk.len });
                    done += chunk.len;
                    self.progress(job, done);
                }
                // The bytes Telegram received must be the bytes that were hashed for dedup;
                // a file changed mid-upload leaves orphan chunks, never a lying record.
                if uploaded_hasher.finish() != sha256 {
                    return Err(Fail::new("file-changed", "the file changed while it was being uploaded; upload it again"));
                }
                refs
            }
        };
        self.checkpoint(job, control).await?;
        let entry = Entry { id: entry_id, name, size, sha256, modified, trashed: false, chunks };
        let text = drive::record_text(&entry).map_err(drive_fail)?;
        // The listing record is verified by reading it back: an upload is only done
        // when the file will actually show in TeleDrive. One retry, then an honest
        // failure — the parts are complete, so the next scan recovers the listing.
        let mut confirmed = None;
        for _ in 0..2 {
            let message = client
                .send_message(channel, InputMessage::text(text.clone()).silent(true))
                .await
                .map_err(|e| rpc_fail(&e, &[]))?;
            let read_back = client.get_messages_by_id(channel, &[message.id()]).await;
            if let Ok(messages) = read_back {
                if messages.into_iter().next().flatten().is_some_and(|m| drive::parse_record(m.text()).is_some_and(|e| e.id == entry_id)) {
                    confirmed = Some(message.id() as i64);
                    break;
                }
            }
        }
        {
            let mut inner = self.lock();
            let cached = inner.index.get_or_insert_with(DriveIndex::new);
            match confirmed {
                Some(record_msg) => cached.upsert(record_msg, entry),
                None => cached.insert_recovered(entry),
            }
        }
        match confirmed {
            Some(_) => Ok(()),
            None => Err(Fail::new(
                "record-unconfirmed",
                "the file parts are in TeleDrive, but its listing could not be confirmed; refresh TeleDrive and it will be recovered",
            )),
        }
    }

    async fn run_download(
        &self,
        job: u64,
        control: &Control,
        client: Client,
        channel: PackedChat,
        entry: Entry,
        dest: PathBuf,
    ) -> Result<(), Fail> {
        self.wait_turn(job, control).await?;
        // Write beside the destination and rename only after size + hash verify, so a
        // dropped download never leaves a half file pretending to be the real one.
        let partial = dest.with_extension(format!("partial-{job}"));
        let result = self.download_into(job, control, &client, channel, &entry, &partial).await;
        let result = match result {
            Ok(()) => self.checkpoint(job, control).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => {
                if dest.exists() {
                    let _ = tokio::fs::remove_file(&partial).await;
                    Err(Fail::new("already-exists", "a file with that name appeared there; nothing was overwritten"))
                } else {
                    tokio::fs::rename(&partial, &dest).await.map_err(|e| io_fail("cannot finish the download", &e))
                }
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&partial).await;
                Err(e)
            }
        }
    }

    async fn download_into(
        &self,
        job: u64,
        control: &Control,
        client: &Client,
        channel: PackedChat,
        entry: &Entry,
        partial: &Path,
    ) -> Result<(), Fail> {
        let mut out = tokio::fs::File::create(partial).await.map_err(|e| io_fail("cannot create the download file", &e))?;
        let mut hasher = Sha256::new();
        let mut done = 0u64;
        for chunk in &entry.chunks {
            self.checkpoint(job, control).await?;
            let messages = client
                .get_messages_by_id(channel, &[msg_id(chunk.message_id)?])
                .await
                .map_err(|e| rpc_fail(&e, &[]))?;
            let media = messages
                .into_iter()
                .next()
                .flatten()
                .and_then(|m| m.media())
                .ok_or_else(|| Fail::new("chunk-missing", "a chunk of this file is missing from the drive channel"))?;
            let downloadable = Downloadable::Media(media);
            let mut download = client.iter_download(&downloadable);
            let mut chunk_done = 0u64;
            while let Some(bytes) = download.next().await.map_err(|e| rpc_fail(&e, &[]))? {
                // Pause holds the stream open mid-chunk; resume continues where it stopped.
                self.checkpoint(job, control).await?;
                out.write_all(&bytes).await.map_err(|e| io_fail("cannot write the download", &e))?;
                hasher.update(&bytes);
                chunk_done += bytes.len() as u64;
                self.progress(job, done + chunk_done.min(chunk.len));
            }
            if chunk_done != chunk.len {
                return Err(Fail::new("chunk-missing", "a chunk of this file arrived incomplete"));
            }
            done += chunk.len;
            self.progress(job, done);
        }
        out.flush().await.map_err(|e| io_fail("cannot write the download", &e))?;
        drop(out);
        if done != entry.size || hasher.finish() != entry.sha256 {
            return Err(Fail::new("verify-failed", "the downloaded file does not match its drive record; it was not kept"));
        }
        Ok(())
    }

    pub async fn handle(&self, req: Request) -> Response {
        let outcome: Outcome = match req {
            Request::Hello { .. } => Ok(Response::Ok(vec![format!("protocol={}", ipc::PROTOCOL), "helper=rs-cloud".into()])),
            Request::Status => Ok(self.status()),
            Request::AuthBegin { phone } => self.auth_begin(&phone).await,
            Request::AuthCode { code } => self.auth_code(&code).await,
            Request::AuthPassword { password } => self.auth_password(&password).await,
            Request::AuthCancel => {
                let mut inner = self.lock();
                inner.auth.reset();
                inner.login = None;
                inner.password = None;
                Ok(Response::Ok(vec!["auth=signed-out".into()]))
            }
            Request::SignOut => self.sign_out().await,
            Request::List { trashed, refresh } => self.list(trashed, refresh).await,
            Request::Upload { path, name } => self.start_upload(&path, &name).await,
            Request::Download { entry, dest_dir } => self.start_download(entry, &dest_dir).await,
            Request::Trash { entry } => self.set_trashed(entry, true).await,
            Request::Restore { entry } => self.set_trashed(entry, false).await,
            Request::Purge { entry } => self.purge(entry).await,
            Request::Jobs => Ok(self.jobs()),
            Request::JobPause { job } => self.job_control(job, "pause"),
            Request::JobResume { job } => self.job_control(job, "resume"),
            Request::JobCancel { job } => self.job_control(job, "cancel"),
            Request::Quit => Ok(Response::Ok(vec!["bye".into()])),
        };
        if let Err(f) = &outcome {
            if f.code == "session-revoked" {
                // The stored session is dead server-side: forget it so status and the
                // panel stop claiming signed-in and the next sign-in starts clean.
                {
                    let mut inner = self.lock();
                    inner.auth.reset();
                    inner.client = None;
                    inner.channel = None;
                    inner.index = None;
                }
                if let Ok(mut stored) = Self::load_creds() {
                    stored.clear_session();
                    let _ = creds::save(&stored);
                }
            }
        }
        outcome.unwrap_or_else(|f| f.response())
    }
}

impl Helper {
    /// Hash with pause/cancel checkpoints: hashing a multi-GiB file is part of the job,
    /// so the queue controls must bite during it too, not only between chunks.
    async fn hash_file(&self, job: u64, control: &Control, path: &Path) -> Result<[u8; 32], Fail> {
        let mut file = tokio::fs::File::open(path).await.map_err(|e| io_fail("cannot read the file", &e))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            self.checkpoint(job, control).await?;
            let n = file.read(&mut buf).await.map_err(|e| io_fail("cannot read the file", &e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hasher.finish())
    }
}

/// Reader wrapper for one chunk upload: pause parks the MTProto upload mid-chunk (not
/// only at 512 MiB boundaries), cancel aborts it, progress is reported as bytes are read,
/// and every byte fed to Telegram is hashed again so a file changed under the upload is
/// caught before its record is written. Parking polls the control flags; the wake is
/// scheduled, never a busy loop.
struct UploadReader<R> {
    inner: R,
    helper: Helper,
    job: u64,
    control: Arc<Control>,
    base_done: u64,
    read: u64,
    hasher: Sha256,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for UploadReader<R> {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        if self.control.cancelled.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled")));
        }
        if self.control.paused.load(Ordering::SeqCst) || !self.helper.try_activate(self.job) {
            let waker = cx.waker().clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                waker.wake();
            });
            return std::task::Poll::Pending;
        }
        let before = buf.filled().len();
        let result = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if let std::task::Poll::Ready(Ok(())) = result {
            let fresh = &buf.filled()[before..];
            if !fresh.is_empty() {
                self.hasher.update(fresh);
                self.read += fresh.len() as u64;
                let done = self.base_done + self.read;
                self.helper.progress(self.job, done);
            }
        }
        result
    }
}

impl Helper {
    /// A resumed job re-enters through the parallel limit: start it if a slot is free,
    /// report whether it may move bytes now. Active jobs always may.
    fn try_activate(&self, job: u64) -> bool {
        let mut inner = self.lock();
        match inner.queue.get(job).map(|j| j.state) {
            Some(JobState::Active) => true,
            Some(JobState::Queued) if inner.queue.runnable().contains(&job) => inner.queue.start(job).is_ok(),
            Some(JobState::Paused) => {
                // Resume raced the checkpoint: re-queue, then the same slot rule.
                let _ = inner.queue.resume(job);
                if inner.queue.runnable().contains(&job) {
                    inner.queue.start(job).is_ok()
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_cloud::hash::sha256;
    use tokio::io::AsyncReadExt;

    fn active_job(helper: &Helper, total: u64) -> u64 {
        let mut inner = helper.lock();
        let job = inner.queue.push(Kind::Upload, 0, "f.bin".into(), total);
        inner.queue.start(job).unwrap();
        job
    }

    #[test]
    fn upload_reader_reports_progress_and_hashes_what_it_reads() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let helper = Helper::new();
            let data = vec![7u8; 100_000];
            let job = active_job(&helper, data.len() as u64);
            let mut reader = UploadReader {
                inner: std::io::Cursor::new(data.clone()),
                helper: helper.clone(),
                job,
                control: Arc::new(Control::default()),
                base_done: 0,
                read: 0,
                hasher: Sha256::new(),
            };
            let mut out = Vec::new();
            reader.read_to_end(&mut out).await.unwrap();
            assert_eq!(out, data);
            assert_eq!(reader.hasher.finish(), sha256(&data));
            assert_eq!(helper.lock().queue.get(job).unwrap().done, data.len() as u64);
        });
    }

    #[test]
    fn upload_reader_parks_while_paused_and_aborts_when_cancelled() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let helper = Helper::new();
            let job = active_job(&helper, 10);
            let control = Arc::new(Control::default());
            control.paused.store(true, Ordering::SeqCst);
            let mut reader = UploadReader {
                inner: std::io::Cursor::new(vec![1u8; 10]),
                helper: helper.clone(),
                job,
                control: control.clone(),
                base_done: 0,
                read: 0,
                hasher: Sha256::new(),
            };
            let mut buf = [0u8; 10];
            // Paused: no bytes move.
            assert!(tokio::time::timeout(Duration::from_millis(450), reader.read(&mut buf)).await.is_err());
            assert_eq!(reader.read, 0);
            // Resumed: bytes flow again.
            control.paused.store(false, Ordering::SeqCst);
            assert_eq!(reader.read(&mut buf).await.unwrap(), 10);
            // Cancelled: the read fails instead of feeding Telegram more bytes.
            control.cancelled.store(true, Ordering::SeqCst);
            assert!(reader.read(&mut buf).await.is_err());
        });
    }
}
