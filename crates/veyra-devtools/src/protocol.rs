//! CDP (Chrome DevTools Protocol) wire types for the Veyra
//! DevTools server (M21).
//!
//! All types are hand-written `serde` structs. `browser_protocol.json`
//! is a REFERENCE only (ENGINE_DECISIONS §7) — these structs encode
//! exactly what Veyra implements, nothing more. Fields Veyra cannot
//! fill honestly are OMITTED, never fabricated: there is no
//! `V8-Version` / `WebKit-Version` anywhere here, no `objectId` and
//! no `preview` on `RemoteObject` (see `js_value_to_remote_object`).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use veyra_engine_api::{JsError, JsValue};

/// JSON-RPC error codes (JSON-RPC 2.0 + CDP conventions).
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

/// The CDP protocol version this server speaks. A plain string, not
/// a browser version: it only claims the shape of the messages.
pub const PROTOCOL_VERSION: &str = "1.3";

/// One inbound CDP message. `id` is kept as a raw `Value` so the
/// response echoes the client's id verbatim (number or string).
/// `method` is `Option` so a missing method can be answered with
/// -32600 instead of dropping the connection.
#[derive(Debug, Deserialize)]
pub struct CdpRequest {
    pub id: Option<Value>,
    pub method: Option<String>,
    #[serde(default)]
    pub params: Value,
    #[serde(rename = "sessionId", default)]
    pub session_id: Option<String>,
}

/// One outbound CDP response (result or error). The `id` echoes the
/// request's id; a parse error (no usable id) uses JSON `null`.
#[derive(Debug, Serialize)]
pub struct CdpResponse {
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<CdpError>,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

impl CdpResponse {
    pub fn result(id: Value, result: Value) -> Self {
        CdpResponse {
            id,
            result: Some(result),
            error: None,
            session_id: None,
        }
    }

    pub fn result_for_session(id: Value, session_id: &str, result: Value) -> Self {
        CdpResponse {
            id,
            result: Some(result),
            error: None,
            session_id: Some(session_id.to_string()),
        }
    }

    pub fn error(id: Value, code: i64, message: impl Into<String>) -> Self {
        CdpResponse {
            id,
            result: None,
            error: Some(CdpError {
                code,
                message: message.into(),
            }),
            session_id: None,
        }
    }

    pub fn error_for_session(id: Value, session_id: &str, code: i64, message: impl Into<String>) -> Self {
        CdpResponse {
            id,
            result: None,
            error: Some(CdpError {
                code,
                message: message.into(),
            }),
            session_id: Some(session_id.to_string()),
        }
    }

    /// Render the response as one JSON text frame.
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("CdpResponse is always serializable")
    }
}

#[derive(Debug, Serialize)]
pub struct CdpError {
    pub code: i64,
    pub message: String,
}

/// One outbound CDP event (a method notification, no `id`).
#[derive(Debug, Serialize)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

impl CdpEvent {
    pub fn new(method: &str, params: Value) -> Self {
        CdpEvent {
            method: method.to_string(),
            params,
            session_id: None,
        }
    }

    pub fn for_session(method: &str, session_id: &str, params: Value) -> Self {
        CdpEvent {
            method: method.to_string(),
            params,
            session_id: Some(session_id.to_string()),
        }
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("CdpEvent is always serializable")
    }
}

/// A CDP target, as returned by `Target.getTargets`. `targetId` is
/// the tab's numeric id rendered as a decimal string (pages) or the
/// server-generated browser id (the browser target) — opaque to
/// clients, unique per server, echoed back verbatim by
/// `attachToTarget`. No `webSocketDebuggerUrl` here: CDP's
/// `TargetInfo` does not carry one (that field lives on the
/// `/json/list` entries, see `ListEntry`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetInfo {
    #[serde(rename = "targetId")]
    pub target_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub url: String,
    pub attached: bool,
    /// The browser context the target lives in. Veyra has exactly
    /// one context — the default — so every page target reports
    /// `"default"` (the same id `Target.getBrowserContexts`
    /// returns). Playwright's `_onAttachedToTarget` DETACHES a
    /// target whose info lacks this field, so omitting it would
    /// make Playwright unusable; the browser target has none
    /// (it is not a page and has no context).
    #[serde(rename = "browserContextId", skip_serializing_if = "Option::is_none")]
    pub browser_context_id: Option<String>,
    /// M214: opener target id for popup pages (Playwright
    /// resolves `openerId` against its page map to fire the
    /// `popup` event); absent for non-popup targets.
    #[serde(rename = "openerId", skip_serializing_if = "Option::is_none")]
    pub opener_id: Option<String>,
    /// M214: opener browsing-context id for BiDi
    /// `originalOpener` (frame id when opened from an
    /// iframe, else the opener tab id). Never serialized to
    /// CDP clients.
    #[serde(skip)]
    pub opener_context_id: Option<String>,
}

impl TargetInfo {
    pub fn page(target_id: u64, title: String, url: String, attached: bool) -> Self {
        Self::page_in_context(target_id, title, url, attached, "default")
    }

    /// A page target in the given CDP browser context (M40).
    pub fn page_in_context(
        target_id: u64,
        title: String,
        url: String,
        attached: bool,
        browser_context_id: &str,
    ) -> Self {
        TargetInfo {
            target_id: target_id.to_string(),
            kind: "page".to_string(),
            title,
            url,
            attached,
            browser_context_id: Some(browser_context_id.to_string()),
            opener_id: None,
            opener_context_id: None,
        }
    }

    /// A dedicated-worker target (M120): `kind` is `"worker"`
    /// (the value Playwright's `attachedToTarget` handler
    /// looks for), `title` is the worker's script URL (Chrome
    /// reports the script URL as the title), `url` the script
    /// URL, and the browser context is the OWNING page's
    /// context (Playwright detaches a target whose info lacks
    /// it).
    pub fn worker(target_id: u64, url: String, attached: bool, browser_context_id: &str) -> Self {
        TargetInfo {
            target_id: target_id.to_string(),
            kind: "worker".to_string(),
            title: url.clone(),
            url,
            attached,
            browser_context_id: Some(browser_context_id.to_string()),
            opener_id: None,
            opener_context_id: None,
        }
    }

    pub fn browser(browser_id: &str, ws_url: &str) -> Self {
        // The browser target's URL is the debugger URL itself:
        // Chrome reports the browser target with an empty URL and
        // no title; we report the ws URL so a client listing
        // targets can see where the browser session lives.
        let _ = ws_url;
        TargetInfo {
            target_id: browser_id.to_string(),
            kind: "browser".to_string(),
            title: String::new(),
            url: String::new(),
            attached: false,
            browser_context_id: None,
            opener_id: None,
            opener_context_id: None,
        }
    }
}

/// One entry of `GET /json/list`. Unlike `TargetInfo` this DOES
/// carry `webSocketDebuggerUrl` (that is the endpoint's purpose).
/// `description` is empty and `devtoolsFrontendUrl` is omitted:
/// Veyra ships no DevTools frontend to link to.
#[derive(Debug, Clone, Serialize)]
pub struct ListEntry {
    pub description: String,
    #[serde(rename = "devtoolsFrontendUrl", skip_serializing_if = "Option::is_none")]
    pub devtools_frontend_url: Option<String>,
    pub id: String,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    pub ws_url: String,
}

/// The values of `GET /json/version` and `Browser.getVersion`,
/// built ENTIRELY from real values (M21 honesty rule). There is no
/// `V8-Version` and no `WebKit-Version`: Veyra has neither, and
/// fabricating them would be a lie. `revision` is likewise omitted
/// from `Browser.getVersion` (no VCS hash is embedded in the
/// binary) and `jsVersion` is omitted (Boa is not V8).
#[derive(Debug, Clone)]
pub struct VersionInfo {
    /// `Veyra/{version}`, from `Engine::version()`.
    pub browser: String,
    /// The `Config` user agent — the ONE shared identity
    /// (`VEYRA_USER_AGENT`, M134), e.g. `Veyra/0.1 (Veyra Core;
    /// +https://0xfndlabs.my.id)`.
    pub user_agent: String,
    /// Real `ws://127.0.0.1:{port}/devtools/browser/{browser_id}`.
    pub ws_url: String,
}

impl VersionInfo {
    /// `GET /json/version` body.
    pub fn to_json_list(&self) -> Value {
        json!({
            "Browser": self.browser,
            "Protocol-Version": PROTOCOL_VERSION,
            "User-Agent": self.user_agent,
            "webSocketDebuggerUrl": self.ws_url,
        })
    }

    /// `Browser.getVersion` result. `product` is the same
    /// `Veyra/{version}` string clients use to identify the
    /// browser; `jsVersion` and `revision` are omitted (see the
    /// struct doc).
    pub fn to_get_version_result(&self) -> Value {
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "product": self.browser,
            "userAgent": self.user_agent,
        })
    }
}

/// Map a host `JsValue` to a CDP `RemoteObject`, honestly:
/// primitives carry `type` + `value`; `undefined` carries only
/// `type`; `null` carries `type: "object"`, `subtype: "null"` and
/// a JSON null `value`. Objects carry `type: "object"` and a
/// generic `description` of `"Object"` — there is no object
/// introspection API in veyra-js, so no `subtype` is claimed
/// beyond what is known, and NO `value` HERE: a serialized
/// `value` is added by the caller (M30
/// `maybe_add_return_value`) only when the client asked for
/// `returnByValue: true` and the object is JSON-shaped.
/// NO fabricated `objectId`, NO `preview`. Those are
/// follow-ups (see DEVTOOLS_EVALUATION.md).
///
/// Numbers that JSON cannot represent (`NaN`, `±Infinity`, `-0`)
/// use CDP's `unserializableValue` instead of a `value`.
pub fn js_value_to_remote_object(value: &JsValue) -> Value {
    match value {
        JsValue::Undefined => json!({ "type": "undefined" }),
        JsValue::Null => json!({ "type": "object", "subtype": "null", "value": Value::Null }),
        JsValue::Bool(b) => json!({ "type": "boolean", "value": b }),
        JsValue::Number(n) => {
            if n.is_nan() {
                json!({ "type": "number", "unserializableValue": "NaN" })
            } else if *n == f64::INFINITY {
                json!({ "type": "number", "unserializableValue": "Infinity" })
            } else if *n == f64::NEG_INFINITY {
                json!({ "type": "number", "unserializableValue": "-Infinity" })
            } else if *n == 0.0 && n.is_sign_negative() {
                json!({ "type": "number", "unserializableValue": "-0" })
            } else {
                json!({ "type": "number", "value": n })
            }
        }
        JsValue::String(s) => json!({ "type": "string", "value": s }),
        // M214: CDP BigInt RemoteObject shape.
        JsValue::BigInt(s) => json!({
            "type": "bigint",
            "unserializableValue": format!("{s}n"),
            "description": format!("{s}n"),
        }),
        // Objects carry a REAL `objectId`: `boa_to_host` stores
        // the object in the runtime's `__veyra_refs` under
        // `__obj_{id}` (M7), so the id resolves back to the live
        // object via `Runtime.callFunctionOn`. No `value` here
        // (added by the caller only for `returnByValue: true`,
        // M30) and no fabricated `preview`.
        JsValue::Object(id) => json!({
            "type": "object",
            "description": "Object",
            "objectId": id.to_string(),
        }),
    }
}

/// A CDP `callFunctionOn` argument's JSON `value` back to a
/// host value — primitives only. Composite values (objects,
/// arrays) return `None`: the caller materializes them in the
/// page via `CallArgument::Json` instead, so the structure the
/// client serialized reaches the page exactly.
pub fn json_to_js_value(value: &Value) -> Option<JsValue> {
    match value {
        Value::Null => Some(JsValue::Null),
        Value::Bool(b) => Some(JsValue::Bool(*b)),
        Value::Number(n) => n.as_f64().map(JsValue::Number),
        Value::String(s) => Some(JsValue::String(s.clone())),
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// M96: the URL for an `exceptionThrown` event. A thrown
/// script's own URL when `JsError.filename` names a real one
/// (an external script or module — the bundle URL is what the
/// driver needs for the M89 shape); otherwise the document URL
/// the command ran against. `"<devtools>"` (driver evaluates)
/// and `"script:N"` (inline scripts) are not URLs — they fall
/// back and never leak into the event.
pub fn exception_url<'a>(err: &'a JsError, fallback: &'a str) -> &'a str {
    match err.filename.as_deref() {
        Some(f) if f.starts_with("data:") || f.contains("://") => f,
        _ => fallback,
    }
}

/// Map a thrown `JsError` to CDP `exceptionDetails` (a RESULT, not
/// a transport error — the evaluate command itself succeeded, the
/// expression threw). `exceptionId` comes from a process-wide
/// counter (each thrown expression gets a fresh id, as in Chrome).
/// `url` is the document URL when the server knows it.
/// M131: line/column come from `JsError.line`/`column` (1-based,
/// populated by `boa_error_to_js` from Boa's message via
/// `parse_boa_error_position`, M128), converted to 0-based here.
/// No position → (0, 0), honestly — never parsed out of the
/// message string (M96's `parse_boa_position` searched for
/// `" at:"`, a substring in NO observed Boa 0.22.0 message shape,
/// so every throw reported (0, 0); deleted in M131).
pub fn js_error_to_exception_details(err: &JsError, url: Option<&str>) -> Value {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_EXCEPTION_ID: AtomicU64 = AtomicU64::new(1);
    let line = err.line.map_or(0, |l| l.saturating_sub(1));
    let col = err.column.map_or(0, |c| c.saturating_sub(1));
    let mut details = json!({
        "exceptionId": NEXT_EXCEPTION_ID.fetch_add(1, Ordering::Relaxed),
        "text": "Uncaught",
        "lineNumber": line,
        "columnNumber": col,
        "exception": {
            "type": "object",
            "subtype": "error",
            "description": err.message,
        },
    });
    if let Some(url) = url {
        details["url"] = Value::String(url.to_string());
    }
    details
}

/// Map a `ConsoleEntry` level to the CDP `consoleAPICalled` `type`.
pub fn console_level_to_cdp(level: veyra_engine_api::ConsoleLevel) -> &'static str {
    use veyra_engine_api::ConsoleLevel;
    match level {
        ConsoleLevel::Log => "log",
        ConsoleLevel::Info => "info",
        ConsoleLevel::Warn => "warning",
        ConsoleLevel::Error => "error",
        // M161: `console.debug` — the real `"debug"` type:
        // Playwright's `setContent` tag only resolves on a
        // `"debug"` console message.
        ConsoleLevel::Debug => "debug",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_object_mapping_is_honest() {
        assert_eq!(
            js_value_to_remote_object(&JsValue::Undefined),
            json!({ "type": "undefined" })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Null),
            json!({ "type": "object", "subtype": "null", "value": Value::Null })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Bool(true)),
            json!({ "type": "boolean", "value": true })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Number(2.0)),
            json!({ "type": "number", "value": 2.0 })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Number(f64::NAN)),
            json!({ "type": "number", "unserializableValue": "NaN" })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Number(f64::INFINITY)),
            json!({ "type": "number", "unserializableValue": "Infinity" })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::Number(-0.0)),
            json!({ "type": "number", "unserializableValue": "-0" })
        );
        assert_eq!(
            js_value_to_remote_object(&JsValue::String("x".to_string())),
            json!({ "type": "string", "value": "x" })
        );
        // Objects: no `value`, no `preview` — but a REAL
        // `objectId` (the id `boa_to_host` issued; the runtime
        // resolves it back to the live object via
        // `Runtime.callFunctionOn`).
        let obj = js_value_to_remote_object(&JsValue::Object(7));
        assert_eq!(obj["type"], "object");
        assert_eq!(obj["description"], "Object");
        assert!(obj.get("value").is_none());
        assert_eq!(obj["objectId"], "7");
        assert!(obj.get("preview").is_none());
    }

    #[test]
    fn exception_details_uses_the_js_error_fields() {
        // M131: the fields are the source of truth — a JsError
        // with line 3 / column 5 (1-based) maps to 0-based 2 / 4,
        // and one with no fields maps honestly to (0, 0).
        let mut err = JsError::new("Error: boom");
        err.line = Some(3);
        err.column = Some(5);
        let details = js_error_to_exception_details(&err, None);
        assert_eq!(details["lineNumber"], 2);
        assert_eq!(details["columnNumber"], 4);
        let bare = js_error_to_exception_details(&JsError::new("Error: boom"), None);
        assert_eq!(bare["lineNumber"], 0);
        assert_eq!(bare["columnNumber"], 0);
    }

    #[test]
    fn exception_url_prefers_the_throwing_script() {
        let doc = "http://127.0.0.1/page";
        // External script / module: its own URL.
        let bundle = JsError::new("boom")
            .with_filename("http://127.0.0.1/base.js");
        assert_eq!(exception_url(&bundle, doc), "http://127.0.0.1/base.js");
        // Inline script: not a URL — the document URL.
        let inline = JsError::new("boom").with_filename("script:0");
        assert_eq!(exception_url(&inline, doc), doc);
        // Driver evaluate: not a URL — the document URL.
        let eval_err = JsError::new("boom").with_filename("<devtools>");
        assert_eq!(exception_url(&eval_err, doc), doc);
        // No filename at all: the document URL.
        assert_eq!(exception_url(&JsError::new("boom"), doc), doc);
    }

    #[test]
    fn exception_details_carries_the_real_message() {
        // M131: the position comes from the JsError fields, not
        // from parsing the message — the old version asserted the
        // message-parse behavior and would report (0, 0) now.
        let mut err = JsError::new("Error: boom");
        err.line = Some(3);
        err.column = Some(5);
        let details = js_error_to_exception_details(&err, Some("http://127.0.0.1/x"));
        assert_eq!(details["text"], "Uncaught");
        assert_eq!(details["lineNumber"], 2);
        assert_eq!(details["columnNumber"], 4);
        assert_eq!(details["exception"]["description"], "Error: boom");
        assert_eq!(details["url"], "http://127.0.0.1/x");
    }

    #[test]
    fn version_json_has_no_v8_or_webkit_keys() {
        let info = VersionInfo {
            browser: "Veyra/0.1.0".to_string(),
            // M134: the test value is the shared const, not a copied
            // literal — the only UA literal in the repo lives in
            // veyra-core's `VEYRA_USER_AGENT`.
            user_agent: veyra_core::VEYRA_USER_AGENT.to_string(),
            ws_url: "ws://127.0.0.1:9222/devtools/browser/x".to_string(),
        };
        let body = info.to_json_list();
        assert_eq!(body["Browser"], "Veyra/0.1.0");
        assert_eq!(body["Protocol-Version"], "1.3");
        assert!(body.get("V8-Version").is_none());
        assert!(body.get("WebKit-Version").is_none());
        let result = info.to_get_version_result();
        assert!(result.get("jsVersion").is_none());
        assert!(result.get("revision").is_none());
    }
}
