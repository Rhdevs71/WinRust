//! The explorer <-> helper protocol: one tab-separated request per line on the helper's stdin,
//! one response line per request on its stdout. Deliberately boring — it can be driven by hand
//! in a terminal, and a stuck helper is visible as a missing line, not a hung pipe.
//!
//! Credentials never appear here: the helper reads the DPAPI store itself (see `creds`), so
//! nothing secret crosses the pipe or lands in a log of it.
//!
//! Requests:  `hello\t<protocol>` | `status` | `list` | `quit`
//! Responses: `ok\t<field>...`    | `err\t<code>\t<message>`

use crate::{escape, unescape};

pub const PROTOCOL: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Hello { protocol: u32 },
    Status,
    /// List drive entries (metadata only; empty until Telegram sign-in exists).
    List,
    Quit,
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
        Request::List => "list".into(),
        Request::Quit => "quit".into(),
    }
}

pub fn decode_request(line: &str) -> Result<Request, Response> {
    let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
    match f.as_slice() {
        ["hello", v] => match v.parse::<u32>() {
            Ok(protocol) if protocol == PROTOCOL => Ok(Request::Hello { protocol }),
            _ => Err(err("protocol", "unsupported protocol version")),
        },
        ["status"] => Ok(Request::Status),
        ["list"] => Ok(Request::List),
        ["quit"] => Ok(Request::Quit),
        _ => Err(err("bad-request", "unknown request")),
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
        for req in [Request::Hello { protocol: PROTOCOL }, Request::Status, Request::List, Request::Quit] {
            assert_eq!(decode_request(&encode_request(&req)).unwrap(), req);
        }
        assert_eq!(decode_request("status\r\n").unwrap(), Request::Status);
    }

    #[test]
    fn bad_requests_are_errors_not_panics() {
        for line in ["", "hello", "hello\t99", "hello\tx", "status\textra", "rm -rf", "\t"] {
            assert!(matches!(decode_request(line), Err(Response::Err { .. })), "{line:?}");
        }
    }

    #[test]
    fn responses_roundtrip_with_escapes() {
        let ok = Response::Ok(vec!["enabled=1".into(), "name=a\tb\nc".into()]);
        assert_eq!(decode_response(&encode_response(&ok)), Some(ok));
        let e = err("not-connected", "Telegram sign-in is not available yet");
        assert_eq!(decode_response(&encode_response(&e)), Some(e));
        assert_eq!(decode_response("what"), None);
        assert_eq!(decode_response("err\tonly-code"), None);
    }

    #[test]
    fn status_fields_parse() {
        let resp = Response::Ok(vec!["enabled=0".into(), "telegram=not-connected".into(), "junk".into()]);
        assert_eq!(fields(&resp), vec![("enabled", "0"), ("telegram", "not-connected")]);
        assert!(fields(&err("x", "y")).is_empty());
    }
}
