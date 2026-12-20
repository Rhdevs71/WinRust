# rs-cloud — WinRust Cloud (Fase 5)

The user's own Telegram account as a file drive, inside the WinRust suite, in Rust.
Behaviour reference: TeleDrive-style Telegram drives. No Kotlin, no TDLib, no foreign runtime.

## Shape

- **Off by default.** The Cloud row in rust-explorer's navigation pane opens a panel; nothing
  runs, polls or touches the network until the user enables Cloud there and stores credentials.
- **Separate helper process.** `rs-cloud.exe` is started by the explorer only while the Cloud
  node is open and enabled, speaks a line protocol on stdin/stdout (`src/ipc.rs`), and exits on
  `quit` or when the pipe closes. The Telegram MTProto client will live in this process, never
  in the file manager, so its weight and any crash stay out of the shell.
- **Credentials** (the user's own api_id/api_hash from my.telegram.org, later the session) are
  DPAPI-encrypted for the current Windows user in `%APPDATA%\WinRust\cloud\creds.bin`, never
  logged, never sent anywhere except Telegram, and never carried over the explorer↔helper pipe
  (the helper reads the store itself). They can be deleted from the panel.
- **Pure logic, unit-tested** (`cargo test -p rs-cloud`, no Windows needed): chunk planning for
  files over Telegram's per-document cap (`plan`), the transfer queue state machine with
  pause/resume (`queue`), drive metadata parse/serialize with trash and dedup (`meta`), SHA-256
  content hashing (`hash`), the IPC protocol (`ipc`), settings (`settings`).

## Stage

This stage is the safe foundation: node + panel + toggle, DPAPI credential store, tested logic,
helper skeleton. The helper honestly reports `telegram=not-connected`; there is no sign-in and
no file transfer yet.

Next stages, in order: evaluate/ship the MTProto client inside the helper (grammers is the
candidate — see below), sign-in flow, upload/download with the queue and metadata, then
AES-256-GCM file encryption and automatic backup.

## grammers evaluation (2026-12-20, scratch crate outside the repo)

`grammers-client 0.7.0` + tokio, release profile matching the workspace (`opt-level = "s"`,
LTO, `panic = "abort"`, stripped), Linux x86-64:

- 86 unique crates in `cargo tree`, 108 packages in the lockfile — by far the heaviest
  dependency the suite would carry; cold build ≈ 72 s on this machine.
- A binary that constructs a client config and links `Client::connect` is ≈ 512 KiB stripped.
  That is a floor, not the shipped size: code paths only reached while actually connected
  (sender, crypto, update handling) are partly dead-stripped in that test, and Windows size is
  unverified.
- The grammers crates declare no `rust-version`; edition 2021 (tl-parser 2024). MSRV against
  the suite's Rust 1.85 is therefore unverified, and the crypto is unaudited and pre-1.0.

Conclusion: plausible inside the separate helper (never in the explorer), but not proven light
or safe enough to vendor into the workspace yet. It stays out until a connected prototype in
the helper measures real size/CPU on Windows.
