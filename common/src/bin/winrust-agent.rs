//! winrust-agent: coding-agent activity host. CLI writes activity/ask/
//! permission files the island polls; --mcp serves JSON-RPC on stdio;
//! --run reports started/done/failed around a command. Model and safety
//! rules live in winrust_common::agent_activity; this is only the host.
use std::io::{BufRead, Write};
use winrust_common::agent_activity as aa;

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn dir() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    base.join("WinRust").join("agent")
}

fn write_file(name: &str, text: &str) -> std::io::Result<std::path::PathBuf> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let path = d.join(name);
    std::fs::write(&path, text)?;
    Ok(path)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match aa::parse_cli(&args, now_ms(), now_ms() % 1_000_000) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", aa::cli_usage());
            std::process::exit(2);
        }
    };
    let code = match cmd {
        aa::CliCommand::Help => {
            println!("{}", aa::cli_usage());
            0
        }
        aa::CliCommand::Event(ev) => {
            let name = aa::activity_file_name(ev.agent, &ev.session);
            match write_file(&name, &aa::event_to_text(&ev)) {
                Ok(p) => { println!("{}", p.display()); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        aa::CliCommand::Ask(ask) => {
            match write_file(&aa::ask_file_name(&ask.id), &aa::ask_to_text(&ask)) {
                Ok(p) => { println!("{}", p.display()); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        aa::CliCommand::Permission(req) => {
            // risky commands stay locked in the model; the host only files it
            match write_file(&aa::permission_file_name(&req.id), &aa::permission_to_text(&req)) {
                Ok(p) => { println!("{}", p.display()); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        aa::CliCommand::Item { agent, session, label, state } => {
            let mut ev = aa::AgentEvent::new(agent, aa::ActivityKind::Working, &label, now_ms());
            ev.session = session.clone();
            ev.plan = aa::Plan { steps: vec![aa::PlanStep { label, state }] };
            let name = aa::activity_file_name(agent, &session);
            match write_file(&name, &aa::event_to_text(&ev)) {
                Ok(p) => { println!("{}", p.display()); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        aa::CliCommand::Quota(q) => {
            let mut ev = aa::AgentEvent::new(q.agent, aa::ActivityKind::Working, "Quota", now_ms());
            ev.quota = Some(q);
            let name = aa::activity_file_name(ev.agent, &ev.session);
            match write_file(&name, &aa::event_to_text(&ev)) {
                Ok(p) => { println!("{}", p.display()); 0 }
                Err(e) => { eprintln!("{e}"); 1 }
            }
        }
        aa::CliCommand::Run { agent, session, argv } => {
            if argv.is_empty() {
                eprintln!("--run needs a command");
                2
            } else {
                let title = argv.join(" ");
                let mut ev = aa::AgentEvent::new(agent, aa::ActivityKind::Working, &title, now_ms());
                ev.session = session.clone();
                let _ = write_file(&aa::activity_file_name(agent, &session), &aa::event_to_text(&ev));
                let status = std::process::Command::new(&argv[0]).args(&argv[1..]).status();
                let (kind, code) = match &status {
                    Ok(s) if s.success() => (aa::ActivityKind::Done, 0),
                    Ok(s) => (aa::ActivityKind::Failed, s.code().unwrap_or(1)),
                    Err(_) => (aa::ActivityKind::Failed, 1),
                };
                let mut ev = aa::AgentEvent::new(agent, kind, &title, now_ms());
                ev.session = session.clone();
                let _ = write_file(&aa::activity_file_name(agent, &session), &aa::event_to_text(&ev));
                code
            }
        }
        aa::CliCommand::Mcp { agent } => {
            let mut server = aa::McpServer::new(agent);
            let stdin = std::io::stdin();
            let mut out = std::io::stdout().lock();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() { continue; }
                if let Some(reply) = server.handle_line(&line, now_ms()) {
                    let _ = writeln!(out, "{reply}");
                    let _ = out.flush();
                }
            }
            0
        }
    };
    std::process::exit(code);
}
