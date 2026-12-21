//! The explorer <-> helper protocol: one tab-separated request per line on the helper's stdin,
//! one response line per request on its stdout. Deliberately boring — it can be driven by hand
//! in a terminal, and a stuck helper is visible as a missing line, not a hung pipe.
//!
//! Credentials never appear here: the helper reads the DPAPI store itself (see `creds`), so
//! api_id/api_hash and the session never cross the pipe or land in a log of it. The one
//! exception is the sign-in itself: the phone number, the login code and the 2FA password are
//! typed in the explorer panel and must reach the helper, so they travel this local pipe once,
//! are never echoed in a response, never logged, and `Debug` for [`Request`] redacts them.
//! The pipe is the helper's own stdin, created by the explorer for the same Windows user;
//! nothing here is a network surface.
//!
//! Requests:  `hello\t<protocol>` | `status` | `auth-begin\t<phone>` | `auth-code\t<code>` |
//!            `auth-password\t<password>` | `auth-cancel` | `sign-out` | `list\t<0|1 trash>\t<0|1 refresh>` |
//!            `upload\t<path>[\t<name>]` | `download\t<entry>\t<dest-dir>` | `trash|restore|purge\t<entry>` |
//!            `jobs` | `job-pause|job-resume|job-cancel\t<job>` | `quit`
//! Responses: `ok\t<field>...`    | `err\t<code>\t<message>`
//! List/jobs replies carry one field per row: `entry\t<id>\t<name>\t<size>\t<modified>\t<trash>\t<chunks>`
//! and `job\t<id>\t<kind>\t<state>\t<done>\t<total>\t<name>\t<error>` (fields are escaped as a
//! whole, so tabs inside names survive).

use crate::{escape, unescape};

pub const PROTOCOL: u32 = 2;

#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Hello { protocol: u32 },
    Status,
    AuthBegin { phone: String },
    AuthCode { code: String },
    AuthPassword { password: String },
    AuthCancel,
    SignOut,
    /// List drive entries; `trashed` selects the trash instead of the live listing,
    /// `refresh` rescans the channel instead of answering from the helper's cache.
    List { trashed: bool, refresh: bool },
    /// Upload one local file. `name` is the name it gets in the drive (auto backup keeps
    /// the folder path in it); empty means the file's own name.
    Upload { path: String, name: String },
    Download { entry: u64, dest_dir: String },
    Trash { entry: u64 },
    Restore { entry: u64 },
    Purge { entry: u64 },
    Jobs,
    JobPause { job: u64 },
    JobResume { job: u64 },
    JobCancel { job: u64 },
    Quit,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Phone, code and password never print: a stray {:?} must not leak the sign-in.
        match self {
            Request::AuthBegin { .. } => write!(f, "AuthBegin {{ phone: <redacted> }}"),
            Request::AuthCode { .. } => write!(f, "AuthCode {{ code: <redacted> }}"),
            Request::AuthPassword { .. } => write!(f, "AuthPassword {{ password: <redacted> }}"),
            other => write!(f, "{}", encode_request(other)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Ok(Vec<String>),
    Err { code: String, message: String },
}

pub fn encode_request(req: &Request) -> String {
    match req {
        Request::Hello { protocol } => format!("hello\t{protocol}"),
        Request::Status => "status".into(),
        Request::AuthBegin { phone } => format!("auth-begin\t{}", escape(phone)),
        Request::AuthCode { code } => format!("auth-code\t{}", escape(code)),
        Request::AuthPassword { password } => format!("auth-password\t{}", escape(password)),
        Request::AuthCancel => "auth-cancel".into(),
        Request::SignOut => "sign-out".into(),
        Request::List { trashed, refresh } => format!("list\t{}\t{}", u8::from(*trashed), u8::from(*refresh)),
        Request::Upload { path, name } => format!("upload\t{}\t{}", escape(path), escape(name)),
        Request::Download { entry, dest_dir } => format!("download\t{entry}\t{}", escape(dest_dir)),
        Request::Trash { entry } => format!("trash\t{entry}"),
        Request::Restore { entry } => format!("restore\t{entry}"),
        Request::Purge { entry } => format!("purge\t{entry}"),
        Request::Jobs => "jobs".into(),
        Request::JobPause { job } => format!("job-pause\t{job}"),
        Request::JobResume { job } => format!("job-resume\t{job}"),
        Request::JobCancel { job } => format!("job-cancel\t{job}"),
        Request::Quit => "quit".into(),
    }
}

pub fn decode_request(line: &str) -> Result<Request, Response> {
    let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
    let bad = || err("bad-request", "unknown request");
    let text = |s: &str| unescape(s).ok_or_else(bad);
    let id = |s: &str| s.parse::<u64>().map_err(|_| bad());
    match f.as_slice() {
        ["hello", v] => match v.parse::<u32>() {
            Ok(protocol) if protocol == PROTOCOL => Ok(Request::Hello { protocol }),
            _ => Err(err("protocol", "unsupported protocol version")),
        },
        ["status"] => Ok(Request::Status),
        ["auth-begin", phone] => Ok(Request::AuthBegin { phone: text(phone)? }),
        ["auth-code", code] => Ok(Request::AuthCode { code: text(code)? }),
        ["auth-password", password] => Ok(Request::AuthPassword { password: text(password)? }),
        ["auth-cancel"] => Ok(Request::AuthCancel),
        ["sign-out"] => Ok(Request::SignOut),
        ["list", t, r] => match (*t, *r) {
            ("0" | "1", "0" | "1") => Ok(Request::List { trashed: *t == "1", refresh: *r == "1" }),
            _ => Err(bad()),
        },
        ["upload", path] => Ok(Request::Upload { path: text(path)?, name: String::new() }),
        ["upload", path, name] => Ok(Request::Upload { path: text(path)?, name: text(name)? }),
        ["download", entry, dest] => Ok(Request::Download { entry: id(entry)?, dest_dir: text(dest)? }),
        ["trash", entry] => Ok(Request::Trash { entry: id(entry)? }),
        ["restore", entry] => Ok(Request::Restore { entry: id(entry)? }),
        ["purge", entry] => Ok(Request::Purge { entry: id(entry)? }),
        ["jobs"] => Ok(Request::Jobs),
        ["job-pause", job] => Ok(Request::JobPause { job: id(job)? }),
        ["job-resume", job] => Ok(Request::JobResume { job: id(job)? }),
        ["job-cancel", job] => Ok(Request::JobCancel { job: id(job)? }),
        ["quit"] => Ok(Request::Quit),
        _ => Err(bad()),
    }
}

pub fn encode_response(resp: &Response) -> String {
    match resp {
        Response::Ok(fields) => {
            let mut out = String::from("ok");
            for field in fields {
                out.push('\t');
                out.push_str(&escape(field));
            }
            out
        }
        Response::Err { code, message } => format!("err\t{}\t{}", escape(code), escape(message)),
    }
}

pub fn decode_response(line: &str) -> Option<Response> {
    let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
    match f.as_slice() {
        ["ok", rest @ ..] => rest.iter().map(|s| unescape(s)).collect::<Option<Vec<_>>>().map(Response::Ok),
        ["err", code, message] => Some(Response::Err { code: unescape(code)?, message: unescape(message)? }),
        _ => None,
    }
}

pub fn err(code: &str, message: &str) -> Response {
    Response::Err { code: code.into(), message: message.into() }
}

/// `key=value` fields of an `ok` response, for the status reply.
pub fn fields(resp: &Response) -> Vec<(&str, &str)> {
    match resp {
        Response::Ok(fields) => fields.iter().filter_map(|f| f.split_once('=')).collect(),
        Response::Err { .. } => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_roundtrip() {
        let reqs = [
            Request::Hello { protocol: PROTOCOL },
            Request::Status,
            Request::AuthBegin { phone: "+62 812".into() },
            Request::AuthCode { code: "12345".into() },
            Request::AuthPassword { password: "p\tw\n\\".into() },
            Request::AuthCancel,
            Request::SignOut,
            Request::List { trashed: false, refresh: true },
            Request::List { trashed: true, refresh: false },
            Request::Upload { path: r"C:\Users\a b\файл.bin".into(), name: "Documents › файл.bin".into() },
            Request::Download { entry: 7, dest_dir: r"D:\out".into() },
            Request::Trash { entry: 7 },
            Request::Restore { entry: 7 },
            Request::Purge { entry: 7 },
            Request::Jobs,
            Request::JobPause { job: 3 },
            Request::JobResume { job: 3 },
            Request::JobCancel { job: 3 },
            Request::Quit,
        ];
        for req in reqs {
            assert_eq!(decode_request(&encode_request(&req)).unwrap(), req);
        }
        assert_eq!(decode_request("status\r\n").unwrap(), Request::Status);
        assert_eq!(decode_request("upload\tC:\\\\a.bin").unwrap(), Request::Upload { path: r"C:\a.bin".into(), name: String::new() });
    }

    #[test]
    fn bad_requests_are_errors_not_panics() {
        for line in ["", "hello", "hello\t1", "hello\tx", "status\textra", "rm -rf", "\t", "list\t2\t0", "list\t0", "trash\tx", "upload", "auth-code\tbad\\x"] {
            assert!(matches!(decode_request(line), Err(Response::Err { .. })), "{line:?}");
        }
    }

    #[test]
    fn debug_redacts_the_sign_in() {
        for req in [
            Request::AuthBegin { phone: "+6281234567890".into() },
            Request::AuthCode { code: "12345".into() },
            Request::AuthPassword { password: "hunter2".into() },
        ] {
            let shown = format!("{req:?}");
            assert!(!shown.contains("6281234567890") && !shown.contains("12345") && !shown.contains("hunter2"), "{shown}");
        }
    }

    #[test]
    fn responses_roundtrip_with_escapes() {
        let ok = Response::Ok(vec!["enabled=1".into(), "entry\t1\tname\twith\ttabs".into()]);
        assert_eq!(decode_response(&encode_response(&ok)), Some(ok));
        let e = err("not-connected", "Telegram sign-in is not available yet");
        assert_eq!(decode_response(&encode_response(&e)), Some(e));
        assert_eq!(decode_response("what"), None);
        assert_eq!(decode_response("err\tonly-code"), None);
    }

    #[test]
    fn status_fields_parse() {
        let resp = Response::Ok(vec!["enabled=0".into(), "telegram=ready".into(), "junk".into()]);
        assert_eq!(fields(&resp), vec![("enabled", "0"), ("telegram", "ready")]);
        assert!(fields(&err("x", "y")).is_empty());
    }
}
