# rs-cloud — WinRust Cloud (Fase 5 + 7)

The user's own Telegram account as a file drive, inside the WinRust suite, in Rust.
Behaviour reference: TeleDrive-style Telegram drives. No Kotlin, no TDLib, no foreign runtime.

## Shape

- **Off by default.** The Cloud row in rust-explorer's navigation pane opens a panel; nothing
  runs, polls or touches the network until the user enables Cloud there. The helper connects
  to Telegram lazily, only on an explicit sign-in / refresh / transfer action, and `status`
  never connects. Before sign-in there is no background process doing anything.
- **Separate helper process.** `rs-cloud.exe` is started by the explorer only while the Cloud
  panel is open and enabled, speaks a line protocol on stdin/stdout (`src/ipc.rs`), and exits
  on `quit` or when the pipe closes. The Telegram MTProto client (grammers) lives in this
  process behind the `telegram` cargo feature (off by default), never in the file manager,
  so its weight and any crash stay out of the shell. `scripts/build-plugins.ps1` builds the
  shipped helper with the feature; a plain build honestly reports `telegram=not-connected`.
- **Credentials** (the user's own api_id/api_hash from my.telegram.org, the Telegram session,
  the drive channel id) are DPAPI-encrypted for the current Windows user in
  `%APPDATA%\WinRust\cloud\creds.bin`, never logged, never sent anywhere except Telegram, and
  never carried over the explorer↔helper pipe (the helper reads the store itself). The session
  is kept in memory + DPAPI only; grammers' plaintext session file is never used. The phone,
  login code and 2FA password are the one exception on the pipe: typed in the panel, sent to
  the helper once, cleared from the edit boxes, redacted from `Debug` and error text.
- **Drive layout.** One private channel ("WinRust Cloud", created on first use, no username).
  One document message per chunk (caption `winrust-cloud chunk v1 entry=<id> index=<n>`,
  neutral document name), one text message per entry holding its metadata record. Trash and
  restore edit the record; purge deletes the record plus chunk messages no other entry
  references (deduped entries share chunks, so purge is refcounted). Orphan chunks from an
  interrupted upload are counted and reported, never auto-deleted.
- **Transfers** run as queue jobs (2 parallel) with pause/resume/cancel. Upload pause parks
  the reader feeding the MTProto upload, so it bites mid-chunk (default chunk 512 MiB), and
  the bytes fed to Telegram are hashed again so a file changed mid-upload is refused before
  its record is written; download pause holds the stream mid-chunk. Downloads write a
  `.partial-<job>` file and rename only after size + SHA-256 verify. Dedup by size+hash
  uploads nothing for a second copy. Closing the panel stops the helper and therefore any
  transfer in flight; interrupted uploads leave orphan chunks (reported, not deleted), and
  re-uploading starts the file again — there is no cross-restart chunk resume yet.
- **Pure logic, unit-tested** (`cargo test -p rs-cloud`, no Windows or account needed):
  sign-in state machine (`auth`), drive index/record/purge rules (`drive`, incl. a full
  upload→browse→dedup→trash→download→purge loop on a fake channel), chunk planning (`plan`),
  transfer queue (`queue`), metadata (`meta`), SHA-256 (`hash`), IPC (`ipc`), settings,
  credential encode/decode incl. the Fase 5 v1 format (`creds`).

## Stage

Fase 7 connects Telegram for real in the helper: sign-in (phone → code → optional 2FA),
private-channel browse, upload/download with the queue, large-file splitting, dedup, trash /
restore / purge. What is **not** proven until the owner signs in on Windows: the live MTProto
session, channel creation, and real transfers — everything here is compile/clippy/unit-test
evidence plus code reading of grammers 0.7.0, not a live account test.

Not in this stage: per-drive AES-256-GCM encryption and scheduled folder backup. Both wait
until the connected basics prove out with a real sign-in; file encryption will use an audited
crate, never hand-rolled crypto.

Known limits, honestly:

- The panel is the drive UI for now; the explorer listing itself does not browse the channel
  yet (that integration waits for the Fase 6 explorer work to land, to avoid merge conflicts).
- An entry record fits one Telegram message (≤ 4000 bytes), which at 512 MiB chunks covers
  files well over 100 GiB; beyond that the upload is refused, not truncated.
- First channel lookup scans up to 1000 dialogs; afterwards the stored channel id is used.
  Index rebuild scans up to 100 000 channel messages and refuses beyond that.
- A wrong 2FA password is retryable only if Telegram accepts the cloned SRP token again;
  if it does not, the flow restarts with a fresh code. Unproven without an account.
- grammers has panic paths on some server answers (`check_password` parameter checks,
  `request_login_code` unexpected success). They are inside the helper process, so the worst
  case is the helper dying and the panel reporting it — the shell and the drive data survive.

## MTProto evaluation (Fase 5, re-checked Fase 7)

Alternatives considered: TDLib (C++ foreign runtime — rejected by the owner), hand-writing
MTProto (DH exchange, RSA, AES-IGE, SRP, the full TL schema — hand-rolled crypto, rejected),
other Rust clients (unmaintained), grammers (pure Rust, MIT OR Apache-2.0, actively the
maintained option). Decision: grammers in the helper only, feature off by default.

`grammers-client 0.7.0` with no html/markdown/proxy features + tokio (rt/fs/io-util/
sync/time/net), measured offline from the local registry cache:

- 65 dependency crates in the Linux tree (66 lines incl. the scratch root), 108 packages in
  the all-platform lockfile. Still by far the heaviest dependency the suite carries — which
  is exactly why it is feature-gated out of the library and the explorer.
- Crypto surface: `aes`, `sha1`, `sha2`, `hmac`, `pbkdf2`, `num-bigint`, `glass_pumpkin`
  (prime generation), `getrandom`, `rand`. RustCrypto-family primitives, but grammers itself
  is pre-1.0 and unaudited; treat the session as a credential and keep it DPAPI-only.
- The grammers crates declare no `rust-version`; MSRV against the suite's Rust 1.85 must be
  proven by building with that toolchain, not assumed.
- Binary size on Windows is unproven until CI builds the feature; the Fase 5 Linux floor was
  ≈ 512 KiB stripped for a config-only binary, which understates a connected client.

