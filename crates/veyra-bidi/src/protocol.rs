//! WebDriver BiDi message envelope (W3C Working Draft).
//!
//! BiDi wire shapes — NOT CDP, do not mix them up:
//!
//! * request:  `{"id": <int|string>, "method": "session.new", "params": {...}}`
//! * success:  `{"type": "success", "id": <id>, "result": {...}}`
//! * error:    `{"type": "error", "id": <id>, "error": "<code>", "message": "<msg>"}`
//! * event:    `{"type": "event", "method": "log.entryAdded", "params": {...}}`
//!
//! One WebSocket connection = one session. The spec is REFERENCE
//! only — every type here is hand-written for the modules Veyra
//! implements, and anything unimplemented answers `unknown method`,
//! never a fake success.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A BiDi command as received on the wire. `id` is kept as a
/// `Value` (the spec allows integer or string ids) so the
/// response echoes it verbatim.
#[derive(Debug, Clone, Deserialize)]
pub struct BidiRequest {
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// A BiDi error code (spec § "Errors"). Only the codes Veyra can
/// honestly produce are listed; unknown methods use
/// `UNKNOWN_METHOD`, never a made-up success.
pub mod error_code {
    pub const INVALID_ARGUMENT: &str = "invalid argument";
    pub const INVALID_SELECTOR: &str = "invalid selector";
    pub const INVALID_SESSION_ID: &str = "invalid session id";
    pub const NO_SUCH_BROWSING_CONTEXT: &str = "no such browsing context";
    pub const NO_SUCH_ELEMENT: &str = "no such element";
    pub const NO_SUCH_FRAME: &str = "no such frame";
    pub const NO_SUCH_HANDLE: &str = "no such handle";
    pub const NO_SUCH_INTERCEPT: &str = "no such intercept";
    pub const NO_SUCH_REQUEST: &str = "no such request";
    pub const NO_SUCH_ALERT: &str = "no such alert";
    pub const NO_SUCH_NETWORK_DATA: &str = "no such network data";
    pub const NO_SUCH_SCRIPT: &str = "no such script";
    pub const NO_SUCH_USER_CONTEXT: &str = "no such user context";
    pub const SESSION_NOT_CREATED: &str = "session not created";
    pub const UNABLE_TO_CAPTURE_SCREEN: &str = "unable to capture screen";
    pub const UNABLE_TO_CLOSE_BROWSER: &str = "unable to close browser";
    pub const UNKNOWN_COMMAND: &str = "unknown command";
    pub const UNKNOWN_ERROR: &str = "unknown error";
    pub const UNKNOWN_METHOD: &str = "unknown method";
    pub const UNSUPPORTED_OPERATION: &str = "unsupported operation";
}

/// Build a BiDi success response: `{"type":"success","id","result"}`.
pub fn success_response(id: Value, result: Value) -> Value {
    json!({"type": "success", "id": id, "result": result})
}

/// Build a BiDi error response: `{"type":"error","id","error","message"}`.
pub fn error_response(id: Value, code: &str, message: impl Into<String>) -> Value {
    json!({"type": "error", "id": id, "error": code, "message": message.into()})
}

/// Build a BiDi event: `{"type":"event","method","params"}`.
/// Events carry NO `id` (they are not replies).
#[derive(Debug, Clone, Serialize)]
pub struct BidiEvent {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub method: String,
    pub params: Value,
}

impl BidiEvent {
    pub fn new(method: &str, params: Value) -> Self {
        BidiEvent {
            kind: "event",
            method: method.to_string(),
            params,
        }
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("a BidiEvent always serializes")
    }
}

/// The BiDi error a dispatch returns: the wire `error` code plus
/// a human message. The connection stays up after an error — an
/// error is a reply, not a transport failure.
#[derive(Debug, Clone)]
pub struct BidiError {
    pub code: &'static str,
    pub message: String,
}

impl BidiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        BidiError {
            code,
            message: message.into(),
        }
    }

    pub fn unknown_method(method: &str) -> Self {
        BidiError::new(
            error_code::UNKNOWN_METHOD,
            format!("unknown method: {method}"),
        )
    }

    pub fn invalid_session_id() -> Self {
        BidiError::new(
            error_code::INVALID_SESSION_ID,
            "no such session (send session.new first, on this connection)",
        )
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        BidiError::new(error_code::INVALID_ARGUMENT, message)
    }

    /// M164: the `accessibility` locator with neither `role`
    /// nor `name` — a distinct code from `invalid argument`.
    pub fn invalid_selector(message: impl Into<String>) -> Self {
        BidiError::new(error_code::INVALID_SELECTOR, message)
    }

    pub fn to_response(&self, id: Value) -> Value {
        error_response(id, self.code, self.message.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_shapes_are_bidi_not_cdp() {
        // Success has "type": "success" and a "result" — no
        // "result"/"error" CDP shape, no "sessionId" field.
        let ok = success_response(json!(7), json!({"sessionId": "session-1"}));
        assert_eq!(ok["type"], "success");
        assert_eq!(ok["id"], 7);
        assert_eq!(ok["result"]["sessionId"], "session-1");
        assert!(ok.get("error").is_none());
        // Error has "error" (code string) + "message".
        let err = error_response(json!("a"), error_code::UNKNOWN_METHOD, "unknown method: x.y");
        assert_eq!(err["type"], "error");
        assert_eq!(err["error"], "unknown method");
        assert_eq!(err["id"], "a");
        // Events have no id at all.
        let ev = BidiEvent::new("log.entryAdded", json!({"level": "info"}));
        let text = ev.to_text();
        assert!(text.contains("\"type\":\"event\""));
        assert!(!text.contains("\"id\""));
    }
}
