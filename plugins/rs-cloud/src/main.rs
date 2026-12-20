//! rs-cloud: the Cloud helper process.
//!
//! rust-explorer starts it only while the Cloud node is open and enabled, talks to it over
//! stdin/stdout (see `rs_cloud::ipc`), and it exits on `quit` or when the pipe closes. It never
//! runs in the background on its own. The Telegram MTProto client (grammers, feature
//! `telegram`) lives here — isolated from the file manager, so its weight and any crash stay
//! out of the shell — and connects lazily, only on an explicit sign-in/list/transfer request.
//! Built without the feature, the helper still answers the protocol and honestly reports
//! `telegram=not-connected`.
//!
//! It reads the DPAPI credential store itself; api_id/api_hash and the session never cross
//! the pipe. The phone/code/2FA password do, once, from the panel that collected them.

#[cfg(feature = "telegram")]
mod telegram;

use std::io::{BufRead, Write};
use rs_cloud::ipc;
#[cfg(not(feature = "telegram"))]
use rs_cloud::{creds, settings};

#[cfg(not(feature = "telegram"))]
fn status() -> ipc::Response {
    let enabled = settings::load().enabled;
    let stored = creds::exists();
    let session = match creds::load() {
        Ok(Some(c)) if c.has_session() => "stored",
        Ok(_) => "none",
        Err(_) => "unreadable",
    };
    ipc::Response::Ok(vec![
        format!("protocol={}", ipc::PROTOCOL),
        format!("enabled={}", u8::from(enabled)),
        format!("credentials={}", if stored { "stored" } else { "none" }),
        format!("session={session}"),
        // Honest build marker: this binary was built without the Telegram feature.
        "telegram=not-connected".into(),
        "auth=signed-out".into(),
    ])
}

#[cfg(not(feature = "telegram"))]
fn handle(req: &ipc::Request) -> ipc::Response {
    match req {
        ipc::Request::Hello { .. } => ipc::Response::Ok(vec![format!("protocol={}", ipc::PROTOCOL), "helper=rs-cloud".into()]),
        ipc::Request::Status => status(),
        ipc::Request::Jobs => ipc::Response::Ok(vec![]),
        ipc::Request::AuthCancel => ipc::Response::Ok(vec!["auth=signed-out".into()]),
        ipc::Request::Quit => ipc::Response::Ok(vec!["bye".into()]),
        _ => ipc::err("not-connected", "this rs-cloud build has no Telegram connection (feature `telegram` is off)"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        eprintln!("rs-cloud: no arguments; the helper speaks the line protocol on stdin/stdout");
        std::process::exit(2);
    }
    #[cfg(feature = "telegram")]
    run_telegram();
    #[cfg(not(feature = "telegram"))]
    run_plain();
}

#[cfg(not(feature = "telegram"))]
fn run_plain() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let (resp, quit) = match ipc::decode_request(&line) {
            Ok(req) => {
                let quit = req == ipc::Request::Quit;
                (handle(&req), quit)
            }
            Err(resp) => (resp, false),
        };
        if writeln!(stdout, "{}", ipc::encode_response(&resp)).is_err() || stdout.flush().is_err() {
            break; // explorer went away
        }
        if quit {
            break;
        }
    }
}

/// With Telegram: requests are handled on a tokio runtime so transfers run as jobs while the
/// pipe stays responsive for pause/resume/cancel and job queries. stdin is read on its own
/// thread; responses are written in request order by the main task.
#[cfg(feature = "telegram")]
fn run_telegram() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    runtime.block_on(async {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let helper = telegram::Helper::new();
        let mut stdout = std::io::stdout().lock();
        while let Some(line) = rx.recv().await {
            if line.trim().is_empty() {
                continue;
            }
            let (resp, quit) = match ipc::decode_request(&line) {
                Ok(req) => {
                    let quit = req == ipc::Request::Quit;
                    (helper.handle(req).await, quit)
                }
                Err(resp) => (resp, false),
            };
            if writeln!(stdout, "{}", ipc::encode_response(&resp)).is_err() || stdout.flush().is_err() {
                break; // explorer went away; jobs die with the process, chunks resume later
            }
            if quit {
                break;
            }
        }
    });
}
