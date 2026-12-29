//! What the command line and the app say to each other over the control channel: JSON-RPC 2.0, one
//! message per line. A connection carries one request. Before its answer the app may send notes,
//! such as a batch of log lines. A client that hangs up cancels its request.
//!
//! Failures carry a code that picks the command line's exit code (docs/command-line.md lists them).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::engine::error::EngineError;

/// The most of one message either side reads.
pub const MAX_MESSAGE: usize = 1 << 20;
/// JSON-RPC's code for a method the server doesn't have, such as an older Quayside's.
pub const UNKNOWN_METHOD: i64 = -32601;
const INVALID_REQUEST: i64 = -32600;
const FAILED: i64 = -32000;
/// The method of a note sent ahead of an answer.
pub const NOTE: &str = "note";

/// Why something didn't work, as the command line shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// What kind of failure: `notRunning`, `noEngine`, `notFound`, `usage`, or an engine error's code.
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What to do about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Exit codes, as docs/command-line.md lists them.
pub mod exit {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const NOT_RUNNING: i32 = 3;
    pub const NO_ENGINE: i32 = 4;
    pub const NOT_FOUND: i32 = 5;
    pub const UNSUPPORTED: i32 = 6;
    pub const DECLINED: i32 = 7;
    pub const INTERRUPTED: i32 = 130;
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Failure { code: code.to_string(), message: message.into(), detail: None, hint: None }
    }

    /// The command or its options are wrong.
    pub fn usage(message: impl Into<String>) -> Self {
        Self::new("usage", message)
    }

    pub fn not_running(message: impl Into<String>) -> Self {
        Self::new("notRunning", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("notFound", message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new("unsupported", message)
    }

    /// The person said no, or an organization's policy did.
    pub fn declined(message: impl Into<String>) -> Self {
        Self::new("declined", message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", message)
    }

    pub fn interrupted() -> Self {
        Self::new("interrupted", "Stopped.")
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn exit_code(&self) -> i32 {
        match self.code.as_str() {
            "usage" | "invalidInput" => exit::USAGE,
            "notRunning" => exit::NOT_RUNNING,
            "noEngine" | "notReady" | "engineChanged" | "sessionStuck" | "otherEngine" => exit::NO_ENGINE,
            "notFound" => exit::NOT_FOUND,
            "unsupported" | "featureOff" => exit::UNSUPPORTED,
            "declined" | "managed" | "locked" | "blocked" => exit::DECLINED,
            "interrupted" | "cancelled" => exit::INTERRUPTED,
            _ => exit::FAILED,
        }
    }

    /// The failure as `--json` prints it.
    pub fn to_json(&self) -> Value {
        json!({ "error": self })
    }
}

impl From<EngineError> for Failure {
    fn from(e: EngineError) -> Self {
        let hint = match &e {
            EngineError::NoEngine => Some("Run quayside engines to see your engines, then quayside engine use <engine>."),
            EngineError::SessionStuck => Some("Restart the engine from Quayside's Settings > Engines."),
            _ => None,
        };
        Failure { code: e.code().to_string(), message: e.to_string(), detail: e.detail().map(str::to_string), hint: hint.map(str::to_string) }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// A request as the client writes it.
pub fn request(id: u64, method: &str, params: &Value) -> String {
    format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
}

/// A note as the server writes it.
pub fn note(params: &Value) -> String {
    format!("{}\n", json!({ "jsonrpc": "2.0", "method": NOTE, "params": params }))
}

/// The answer to a request.
pub fn answer(id: &Value, result: &Result<Value, Failure>, version: &str) -> String {
    let message = match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(failure) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": FAILED, "message": failure.message, "data": { "failure": failure, "version": version } },
        }),
    };
    format!("{message}\n")
}

/// The answer to a request the server can't take at all: unreadable, or for a method it doesn't have.
pub fn refusal(id: &Value, code: i64, message: &str, version: &str) -> String {
    format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message, "data": { "version": version } } }))
}

/// A request as the server reads it: its id, method and params.
pub fn read_request(line: &str) -> Result<(Value, String, Value), (Value, i64, String)> {
    let value: Value = serde_json::from_str(line.trim()).map_err(|_| (Value::Null, INVALID_REQUEST, "That isn't JSON-RPC.".to_string()))?;
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    let method = value.get("method").and_then(Value::as_str).filter(|m| m.len() <= 64 && !m.is_empty());
    let Some(method) = method else { return Err((id, INVALID_REQUEST, "The request names no method.".into())) };
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    Ok((id, method.to_string(), params))
}

/// One message the client reads: a note, or the answer.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Note(Value),
    Answer(Result<Value, Failure>),
}

pub fn read_incoming(line: &str, what: &str) -> Result<Incoming, Failure> {
    let value: Value = serde_json::from_str(line.trim()).map_err(|e| Failure::failed(format!("Quayside sent something the command line can't read: {e}")))?;
    if value.get("method").and_then(Value::as_str) == Some(NOTE) {
        return Ok(Incoming::Note(value.get("params").cloned().unwrap_or(Value::Null)));
    }
    if let Some(result) = value.get("result") {
        return Ok(Incoming::Answer(Ok(result.clone())));
    }
    let Some(error) = value.get("error") else { return Err(Failure::failed("Quayside's answer had neither a result nor an error.")) };
    let data = error.get("data");
    if let Some(failure) = data.and_then(|d| d.get("failure")).and_then(|f| serde_json::from_value::<Failure>(f.clone()).ok()) {
        return Ok(Incoming::Answer(Err(failure)));
    }
    let version = data.and_then(|d| d.get("version")).and_then(Value::as_str).unwrap_or("an older version");
    if error.get("code").and_then(Value::as_i64) == Some(UNKNOWN_METHOD) {
        let failure = Failure::new("unknownMethod", format!("The Quayside that's running ({version}) doesn't have {what} yet."))
            .with_hint(format!("This command line is {}. Quit Quayside and start it again to use the same version.", env!("CARGO_PKG_VERSION")));
        return Ok(Incoming::Answer(Err(failure)));
    }
    let message = error.get("message").and_then(Value::as_str).unwrap_or("Quayside couldn't do that.");
    Ok(Incoming::Answer(Err(Failure::failed(message))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_has_its_exit_code() {
        for (code, exit) in [
            ("usage", 2),
            ("invalidInput", 2),
            ("notRunning", 3),
            ("noEngine", 4),
            ("notReady", 4),
            ("notFound", 5),
            ("unsupported", 6),
            ("declined", 7),
            ("interrupted", 130),
            ("cancelled", 130),
            ("command", 1),
            ("timeout", 1),
        ] {
            assert_eq!(Failure::new(code, "x").exit_code(), exit, "{code}");
        }
        assert_eq!(Failure::from(EngineError::NoEngine).exit_code(), 4);
        assert_eq!(Failure::from(EngineError::Unsupported("no".into())).exit_code(), 6);
        assert_eq!(Failure::from(EngineError::Command { message: "boom".into(), detail: Some("trace".into()) }).detail.as_deref(), Some("trace"));
    }

    #[test]
    fn answers_and_notes_read_back_as_they_were_sent() {
        let (id, method, params) = read_request(&request(7, "containers.list", &json!({ "all": true }))).unwrap();
        assert_eq!((id, method.as_str(), params), (json!(7), "containers.list", json!({ "all": true })));
        assert_eq!(read_incoming(&note(&json!({ "text": "Pulling" })), "x").unwrap(), Incoming::Note(json!({ "text": "Pulling" })));
        assert_eq!(read_incoming(&answer(&json!(7), &Ok(json!([1, 2])), "1.0.0"), "x").unwrap(), Incoming::Answer(Ok(json!([1, 2]))));
        let failure = Failure::not_found("There's no container named web.").with_hint("Run quayside ps --all.");
        assert_eq!(read_incoming(&answer(&json!(7), &Err(failure.clone()), "1.0.0"), "x").unwrap(), Incoming::Answer(Err(failure)));
    }

    #[test]
    fn an_older_quayside_says_which_version_it_is() {
        let line = refusal(&json!(1), UNKNOWN_METHOD, "No such method", "0.11.2");
        let Incoming::Answer(Err(failure)) = read_incoming(&line, "quayside ports").unwrap() else { panic!() };
        assert_eq!(failure.message, "The Quayside that's running (0.11.2) doesn't have quayside ports yet.");
        assert!(failure.hint.unwrap().contains("Quit Quayside and start it again"));
    }

    #[test]
    fn requests_that_arent_json_rpc_are_refused() {
        assert!(read_request("not json").is_err());
        assert!(read_request(r#"{"jsonrpc":"2.0","id":1}"#).is_err());
        assert!(read_request(&format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{}"}}"#, "x".repeat(65))).is_err());
    }
}
