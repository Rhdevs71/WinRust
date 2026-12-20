//! rs-cloud: the Cloud helper process.
//!
//! rust-explorer starts it only while the Cloud node is open and enabled, talks to it over
//! stdin/stdout (see `rs_cloud::ipc`), and it exits on `quit` or when the pipe closes. It never
//! runs in the background on its own and, in this stage, never touches the network: the Telegram
//! MTProto client will live here — isolated from the file manager, so its weight and any crash
//! stay out of the shell — once it has been proven light and safe enough to ship.
//!
//! It reads the DPAPI credential store itself; credentials never cross the pipe.

use std::io::{BufRead, Write};
use rs_cloud::{creds, ipc, settings};

fn status() -> ipc::Response {
    let enabled = settings::load().enabled;
    let stored = creds::exists();
    ipc::Response::Ok(vec![
        format!("protocol={}", ipc::PROTOCOL),
        format!("enabled={}", u8::from(enabled)),
        format!("credentials={}", if stored { "stored" } else { "none" }),
        // Honest stage marker: no MTProto connection exists yet, whatever the toggle says.
        "telegram=not-connected".into(),
    ])
}

fn handle(req: &ipc::Request) -> ipc::Response {
    match req {
        ipc::Request::Hello { .. } => ipc::Response::Ok(vec![format!("protocol={}", ipc::PROTOCOL), "helper=rs-cloud".into()]),
        ipc::Request::Status => status(),
        // The drive index lives on Telegram; without a connection there is nothing to list,
        // and saying so beats inventing an empty drive.
        ipc::Request::List => ipc::err("not-connected", "Telegram sign-in is not available yet"),
        ipc::Request::Quit => ipc::Response::Ok(vec!["bye".into()]),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        eprintln!("rs-cloud: no arguments; the helper speaks the line protocol on stdin/stdout");
        std::process::exit(2);
    }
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
