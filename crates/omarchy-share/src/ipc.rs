//! Daemon IPC protocol: newline-delimited JSON over a unix socket.
//!
//! Envelope:
//! ```json
//! {"id":1,"method":"status","params":{...}}
//! {"id":1,"ok":true,"result":{...}}
//! {"id":1,"ok":false,"error":"..."}
//! ```

use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::paths;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    pub params: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    pub result: Value,
    pub error: Option<String>,
}

impl Request {
    pub fn new(id: u64, method: &str, params: Value) -> Self {
        Request {
            id,
            method: method.to_string(),
            params,
        }
    }
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Response {
            id,
            ok: true,
            result,
            error: None,
        }
    }
    pub fn err(id: u64, error: impl Into<String>) -> Self {
        Response {
            id,
            ok: false,
            result: Value::Null,
            error: Some(error.into()),
        }
    }
    pub fn into_result(self) -> Result<Value> {
        if self.ok {
            Ok(self.result)
        } else {
            Err(Error::Ipc(self.error.unwrap_or_else(|| "unknown error".into())))
        }
    }
}

/// Serialize a request as one wire line.
pub fn encode_request(req: &Request) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(req)?;
    line.push(b'\n');
    Ok(line)
}

/// Parse one wire line into a response.
pub fn decode_response(line: &str) -> Result<Response> {
    Ok(serde_json::from_str(line)?)
}

/// Perform one request against the running daemon.
///
/// Returns an `Ipc` error (no daemon, timeout, protocol mismatch) that callers
/// can turn into friendly messages.
pub fn request(method: &str, params: Value, timeout: Duration) -> Result<Value> {
    use std::os::unix::net::UnixStream;

    let sock = paths::socket_path();
    let stream = UnixStream::connect(&sock)
        .map_err(|e| Error::Ipc(format!("cannot connect to daemon at {}: {e}", sock.display())))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let mut writer = stream.try_clone()?;
    let req = Request::new(1, method, params);
    writer.write_all(&encode_request(&req)?)?;
    writer.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| Error::Ipc(format!("daemon read error: {e}")))?;
    if n == 0 {
        return Err(Error::Ipc("daemon closed connection".into()));
    }
    let resp = decode_response(line.trim_end())?;
    resp.into_result()
}

/// Serialize a response as one wire line (daemon side).
pub fn encode_response(resp: &Response) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(resp)?;
    line.push(b'\n');
    Ok(line)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_response_roundtrip() {
        let req = Request::new(42, "status", json!({}));
        let wire = encode_request(&req).unwrap();
        let line = String::from_utf8(wire).unwrap();
        assert!(line.ends_with('\n'));
        assert!(line.contains("\"method\":\"status\""));

        let resp = Response::ok(42, json!({"role": "server"}));
        let wire = encode_response(&resp).unwrap();
        let parsed = decode_response(std::str::from_utf8(&wire).unwrap().trim_end()).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.result["role"], "server");

        let err = Response::err(42, "boom");
        let parsed = decode_response(std::str::from_utf8(&encode_response(&err).unwrap()).unwrap().trim_end())
            .unwrap();
        assert!(!parsed.ok);
        assert_eq!(parsed.error.as_deref(), Some("boom"));
        assert!(matches!(parsed.into_result(), Err(Error::Ipc(_))));
    }
}