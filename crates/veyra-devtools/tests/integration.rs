// Fase 3 integration tests (M21): the server against real
// clients — a Rust WebSocket client (tokio-tungstenite) for the
// protocol surface, and the real playwright-core Node test for
// the full client flow.
//
// Puppeteer is NOT a test target (El's decision 2026-11-08
// 03:33 WIB — Playwright is dominant): the puppeteer test file
// and the puppeteer-core dependency were removed; screenshot
// content is verified by the Rust test
// `screenshot_content_via_raw_cdp` below (direct
// `Page.captureScreenshot` over a raw WebSocket), and the Fase 0
// puppeteer handshake log is retained as evidence in
// docs/DEVTOOLS_EVALUATION.md.
//
// Every test starts its own server on an ephemeral port
// (`DevToolsServer::start(0)`); ports never collide and tests
// run in parallel. The server is shut down at the end of each
// test (`shutdown()` is idempotent; `Drop` also shuts down).

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use veyra_devtools::DevToolsServer;

type Ws = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

fn start_server() -> DevToolsServer {
    DevToolsServer::start(0).expect("devtools server starts on an ephemeral port")
}

/// Minimal HTTP/1.1 GET over a raw TCP stream (the server always
/// answers `Connection: close`, so read-to-EOF is the body).
fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to server");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf);
    let body = text.split("\r\n\r\n").nth(1).expect("HTTP response has a body");
    body.to_string()
}

fn http_json(port: u16, path: &str) -> Value {
    serde_json::from_str(&http_get(port, path)).expect("response body is JSON")
}

async fn ws_connect(url: &str) -> Ws {
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("WebSocket connect");
    ws
}

/// Send one CDP request and read messages until the response
/// with the same `id` arrives (events may interleave). Panics
/// on timeout (10s) — a test must never hang silently.
async fn send_recv(ws: &mut Ws, id: u64, method: &str, params: Value) -> Value {
    let text = json!({ "id": id, "method": method, "params": params }).to_string();
    send_recv_text(ws, id, text).await
}

/// Like `send_recv`, but the caller supplies the raw message
/// text (for requests without a `params` key at all).
async fn send_recv_text(ws: &mut Ws, id: u64, text: String) -> Value {
    ws.send(Message::Text(text.into())).await.unwrap();
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("response within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).expect("server sends JSON");
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return value;
            }
            // Anything else is an event: ignore it here.
        }
    }
}

/// Read the next event (a message with no `id`), skipping
/// responses. Used where the test asserts on events.
async fn next_event(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("event within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).expect("server sends JSON");
            if value.get("id").is_none() {
                return value;
            }
        }
    }
}

async fn page_session(server: &DevToolsServer) -> (Ws, String) {
    // One page target exists at startup (`about:blank`, tab 1).
    let list = http_json(server.port(), "/json/list");
    let page = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("page"))
        .expect("a page target exists");
    let url = page
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .expect("page entry has a ws URL")
        .to_string();
    let ws = ws_connect(&url).await;
    // A page connection sends `Runtime.executionContextCreated`
    // immediately; consume it so later reads see responses.
    let mut ws = ws;
    let first = next_event(&mut ws).await;
    assert_eq!(
        first.get("method").and_then(Value::as_str),
        Some("Runtime.executionContextCreated"),
        "page connection opens with executionContextCreated, got {first}"
    );
    (ws, url)
}

#[tokio::test]
async fn json_version_shape() {
    let mut server = start_server();
    let version = http_json(server.port(), "/json/version");
    let browser = version
        .get("Browser")
        .and_then(Value::as_str)
        .expect("Browser field");
    assert!(
        browser.starts_with("Veyra/"),
        "Browser is the real version string, got {browser}"
    );
    assert_eq!(
        version.get("Protocol-Version").and_then(Value::as_str),
        Some("1.3")
    );
    assert!(
        version
            .get("User-Agent")
            .and_then(Value::as_str)
            .is_some_and(|ua| ua.starts_with("Veyra/")),
        "User-Agent is the real Config user agent: {version}"
    );
    assert!(
        version
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .is_some_and(|u| u.starts_with("ws://127.0.0.1:")),
        "webSocketDebuggerUrl is a real loopback ws URL: {version}"
    );
    // Veyra has no V8/WebKit: those keys must be ABSENT, never
    // fabricated.
    for key in ["V8-Version", "WebKit-Version", "jsVersion", "revision"] {
        assert!(
            version.get(key).is_none(),
            "no fabricated {key} in /json/version: {version}"
        );
    }
    server.shutdown();
}

#[tokio::test]
async fn json_list_shape() {
    let mut server = start_server();
    let list = http_json(server.port(), "/json/list");
    let entries = list.as_array().expect("/json/list is an array");
    assert!(
        entries
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) == Some("browser")),
        "list has the browser target: {list}"
    );
    let page = entries
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("page"))
        .expect("list has the blank page target");
    assert_eq!(
        page.get("url").and_then(Value::as_str),
        Some("about:blank"),
        "startup page target is the real blank page: {page}"
    );
    assert!(
        page.get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .is_some_and(|u| u.contains("/devtools/page/")),
        "page entry has a real per-target ws URL: {page}"
    );
    server.shutdown();
}

#[tokio::test]
async fn unknown_method_is_method_not_found() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let reply = send_recv(&mut ws, 1, "Nope.nope", json!({})).await;
    assert_eq!(
        reply.get("error").and_then(|e| e.get("code")).and_then(Value::as_i64),
        Some(-32601),
        "unknown method -> -32601 Method not found: {reply}"
    );
    assert_eq!(
        reply.get("error").and_then(|e| e.get("message")).and_then(Value::as_str),
        Some("Method not found")
    );
    server.shutdown();
}

#[tokio::test]
async fn unknown_session_id_is_an_error() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    // A message carrying a sessionId that was never attached.
    let text = json!({
        "id": 1,
        "sessionId": "veyra-deadbeef",
        "method": "Page.enable",
        "params": {},
    })
    .to_string();
    ws.send(Message::Text(text.into())).await.unwrap();
    let reply = loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("response within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).unwrap();
            if value.get("id").and_then(Value::as_u64) == Some(1) {
                break value;
            }
        }
    };
    assert!(
        reply.get("error").is_some(),
        "unknown sessionId -> an error, got {reply}"
    );
    assert_eq!(
        reply.get("sessionId").and_then(Value::as_str),
        Some("veyra-deadbeef"),
        "the error echoes the sessionId: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn malformed_message_is_a_parse_error_and_the_connection_stays_up() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    ws.send(Message::Text("this is not json{{{".into()))
        .await
        .unwrap();
    let reply = loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("response within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).unwrap();
            if value.get("error").is_some() {
                break value;
            }
        }
    };
    assert_eq!(
        reply.get("error").and_then(|e| e.get("code")).and_then(Value::as_i64),
        Some(-32700),
        "malformed JSON -> -32700 Parse error: {reply}"
    );
    assert!(
        reply.get("id").is_some_and(Value::is_null),
        "parse error has id null: {reply}"
    );
    // The connection STAYS UP: a valid command still answers.
    let ok = send_recv(&mut ws, 7, "Browser.getVersion", json!({})).await;
    assert!(
        ok.get("result").is_some(),
        "connection stays up after a parse error: {ok}"
    );
    server.shutdown();
}

#[tokio::test]
async fn server_binds_loopback_only() {
    let mut server = start_server();
    // The plan's check: the listener's bound address is loopback.
    assert!(
        server.local_addr().ip().is_loopback(),
        "listener binds loopback only: {}",
        server.local_addr()
    );
    // And loopback connects work.
    assert!(
        TcpStream::connect(("127.0.0.1", server.port())).is_ok(),
        "loopback connect works"
    );
    // NOTE: connecting to the machine's outward IP is NOT a
    // valid proof in this sandbox: the sandbox's network layer
    // accepts the TCP handshake to the outward IP but never
    // delivers the traffic (curl to it returns empty), so a
    // "connect succeeds" there says nothing about the listener.
    // The bound address above is the proof.
    server.shutdown();
}

#[tokio::test]
async fn immediate_shutdown_after_start_never_hangs() {
    // Regression test for the lost-signal race: `watch::Sender::send`
    // DROPS its value when no receiver exists yet, and `serve_async`
    // subscribes on the server thread — a `shutdown()` issued right
    // after `start()` could lose the signal and leave the server
    // running forever (the whole test binary would hang). Shutdown
    // now uses `send_replace`, which stores unconditionally.
    // Twenty immediate start/stop cycles: without the fix the
    // first cycle already hangs.
    for _ in 0..20 {
        let mut server = start_server();
        server.shutdown();
    }
}

#[tokio::test]
async fn browser_close_shuts_the_server_down() {
    let mut server = start_server();
    let port = server.port();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let reply = send_recv(&mut ws, 1, "Browser.close", json!({})).await;
    assert_eq!(
        reply.get("result"),
        Some(&json!({})),
        "Browser.close answers {{}} before shutting down: {reply}"
    );
    // The listener stops: connecting must fail (retry briefly —
    // shutdown is async).
    let mut refused = false;
    for _ in 0..20 {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            refused = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(refused, "listener is gone after Browser.close");
    server.shutdown();
}

#[tokio::test]
async fn runtime_evaluate_mapping() {
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let eval = async |ws: &mut Ws, id: u64, expression: &str| -> Value {
        send_recv(
            ws,
            id,
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
        )
        .await
    };
    // Primitive: type + value. (serde_json parses the server's
    // `2.0` as a float — compare against a float literal.)
    let r = eval(&mut ws, 1, "1+1").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 2.0 })),
        "1+1 -> number 2: {r}"
    );
    // undefined: type only.
    let r = eval(&mut ws, 2, "undefined").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "undefined" })),
        "undefined -> type only: {r}"
    );
    // null: type object + subtype null + JSON null value.
    let r = eval(&mut ws, 3, "null").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "object", "subtype": "null", "value": Value::Null })),
        "null -> object/null: {r}"
    );
    // Object with `returnByValue: true`: type object +
    // description + a REAL objectId AND a serialized `value`
    // (M30 — the old "no value" assertion below was the M29
    // hang: Playwright reads `remoteObject.value` and polls
    // forever when it is absent for an object result).
    let r = eval(&mut ws, 4, "({v: 7})").await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("object result");
    assert_eq!(object.get("type").and_then(Value::as_str), Some("object"));
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "object result carries a real objectId: {r}"
    );
    assert_eq!(
        object.get("value"),
        Some(&json!({ "v": 7.0 })),
        "object result carries a serialized value with returnByValue: {r}"
    );
    // NaN: unserializableValue (JSON cannot hold NaN).
    let r = eval(&mut ws, 5, "0/0").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "unserializableValue": "NaN" })),
        "NaN -> unserializableValue: {r}"
    );
    // A throwing expression: exceptionDetails, NOT a transport error.
    let r = eval(&mut ws, 6, "throw new Error('boom')").await;
    let result = r.get("result").expect("evaluate answers with a result");
    assert!(
        result.get("exceptionDetails").is_some(),
        "throw -> exceptionDetails: {r}"
    );
    assert_eq!(
        result
            .get("exceptionDetails")
            .and_then(|d| d.get("text"))
            .and_then(Value::as_str),
        Some("Uncaught"),
        "exceptionDetails text: {r}"
    );
    assert!(
        result.get("error").is_none(),
        "throw is not a transport error: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn runtime_call_function_on() {
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    // A plain function call with arguments.
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function(x){ return x * 2; })",
            "arguments": [{ "value": 21 }],
            "returnByValue": true,
        }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 42.0 })),
        "callFunctionOn (x) => x*2 with 21 -> 42: {r}"
    );
    // Object-handle round trip: evaluate an object (get its id),
    // then call a function with it as `this`.
    let r = send_recv(
        &mut ws,
        2,
        "Runtime.evaluate",
        json!({ "expression": "({v: 7})", "returnByValue": false }),
    )
    .await;
    let object_id = r
        .get("result")
        .and_then(|o| o.get("result"))
        .and_then(|o| o.get("objectId"))
        .and_then(Value::as_str)
        .expect("evaluate returns an objectId")
        .to_string();
    let r = send_recv(
        &mut ws,
        3,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function(){ return this.v; })",
            "objectId": object_id,
            "returnByValue": true,
        }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 7.0 })),
        "callFunctionOn with this=object -> this.v is 7: {r}"
    );
    // A stale object id is a transport error, not a throw.
    let r = send_recv(
        &mut ws,
        4,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function(){ return 1; })",
            "objectId": "999999999",
            "returnByValue": true,
        }),
    )
    .await;
    assert!(
        r.get("error").is_some(),
        "stale objectId -> transport error: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_object_value() {
    // M30: `returnByValue: true` on an object result carries a
    // serialized JSON `value` (and the objectId stays).
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "({v: 7, s: \"x\"})", "returnByValue": true }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert_eq!(object.get("type").and_then(Value::as_str), Some("object"));
    assert_eq!(object.get("value"), Some(&json!({ "v": 7.0, "s": "x" })));
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "objectId stays when value is added: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_nested_array() {
    // M30: nested structures serialize whole; a top-level array
    // also gains `subtype: "array"`.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "({a: [1, 2, {b: 3}]})", "returnByValue": true }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert_eq!(object.get("value"), Some(&json!({ "a": [1.0, 2.0, { "b": 3.0 }] })));
    let r = send_recv(
        &mut ws,
        2,
        "Runtime.evaluate",
        json!({ "expression": "([1, 2])", "returnByValue": true }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert_eq!(object.get("value"), Some(&json!([1.0, 2.0])));
    assert_eq!(
        object.get("subtype").and_then(Value::as_str),
        Some("array"),
        "array result gains subtype array: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_no_value_when_false() {
    // M30: `returnByValue: false` keeps the M21 handle-only form,
    // byte-identical to the old behaviour.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "({v: 7})", "returnByValue": false }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert!(object.get("value").is_none(), "no value when false: {r}");
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "objectId still present: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_function_no_value() {
    // M30: a function is not JSON-shaped — handle-only, no value,
    // no error, no fabricated value.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "(function(){})", "returnByValue": true }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert!(object.get("value").is_none(), "function has no value: {r}");
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "function keeps its handle: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_node_no_value() {
    // M30: a DOM node never serializes to JSON — handle-only +
    // `subtype: "node"`, exactly as before.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let r = send_recv(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": "document.body", "returnByValue": true }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert!(object.get("value").is_none(), "node has no value: {r}");
    assert_eq!(
        object.get("subtype").and_then(Value::as_str),
        Some("node"),
        "node keeps subtype node: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_circular_no_value() {
    // M30: a circular object exceeds the serializer's caps and
    // falls back to handle-only — no hang, no error, no value.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "(() => { const o = {}; o.self = o; return o; })()", "returnByValue": true }),
    )
    .await;
    assert!(r.get("error").is_none(), "circular is not an error: {r}");
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("evaluate answers");
    assert!(object.get("value").is_none(), "circular has no value: {r}");
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "circular keeps its handle: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_call_function_on_object_value() {
    // M30: the exact result shape Playwright's `callOnSelector`
    // reads for `textContent` — `{log, success, value}` — must
    // arrive as a serialized `value`.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function(){ return {log: \"hi\", success: true, value: 42}; })",
            "returnByValue": true,
        }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("callFunctionOn answers");
    assert_eq!(
        object.get("value"),
        Some(&json!({ "log": "hi", "success": true, "value": 42.0 })),
        "callFunctionOn object value: {r}"
    );
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "objectId stays: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_call_function_on_no_value_when_false() {
    // M30: same function, `returnByValue: false` — handle-only.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function(){ return {log: \"hi\", success: true, value: 42}; })",
            "returnByValue": false,
        }),
    )
    .await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("callFunctionOn answers");
    assert!(object.get("value").is_none(), "no value when false: {r}");
    assert!(
        object
            .get("objectId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "objectId still present: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn return_by_value_evaluate_primitive_unchanged() {
    // M30 regression guard: primitives behave exactly as before.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let r = send_recv(
        &mut ws,
        1,
        "Runtime.evaluate",
        json!({ "expression": "1+1", "returnByValue": true }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 2.0 })),
        "1+1 -> 2: {r}"
    );
    let r = send_recv(
        &mut ws,
        2,
        "Runtime.evaluate",
        json!({ "expression": "\"abc\"", "returnByValue": true }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "string", "value": "abc" })),
        "\"abc\" -> string value: {r}"
    );
    let r = send_recv(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": "0/0", "returnByValue": true }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "unserializableValue": "NaN" })),
        "NaN -> unserializableValue: {r}"
    );
    server.shutdown();
}

// ---- Real-client Node tests (Fase 3) ----

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("workspace root resolves")
}

fn veyra_bin() -> PathBuf {
    let root = workspace_root();
    let bin = root.join("target").join("debug").join("veyra");
    if !bin.exists() {
        // The Node tests spawn the CLI binary; build it first
        // (incremental no-op when already built).
        let status = Command::new("cargo")
            .args(["build", "--offline", "-p", "veyra-cli"])
            .current_dir(&root)
            .status()
            .expect("cargo build runs");
        assert!(status.success(), "cargo build -p veyra-cli succeeds");
    }
    assert!(bin.exists(), "veyra CLI binary exists at {}", bin.display());
    bin
}

fn node_modules_present() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("client")
        .join("node_modules");
    assert!(
        dir.join("playwright-core").exists(),
        "node_modules with playwright-core must be installed \
         (crates/veyra-devtools/tests/client; run `npm install` there)"
    );
}

fn run_node(script: &str, args: &[&str]) -> std::process::Output {
    node_modules_present();
    let _ = veyra_bin();
    let script_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("client")
        .join(script);
    Command::new("node")
        .arg(&script_path)
        .args(args)
        .output()
        .expect("node runs the test script")
}

/// Tiny fixture HTTP server on an ephemeral loopback port: serves
/// the CDP fixture HTML to every request, then exits after 5
/// requests or 10 s, whichever comes first. Returns the port.
/// The thread is detached; the test process exiting ends it if
/// it is still waiting (it never blocks a test from finishing).
fn fixture_server() -> u16 {
    fixture_server_body("<!doctype html><title>Veyra CDP Fixture</title><body style=\"margin:0\"><div style=\"width:800px;height:600px;background:#5B8CFF\"><div style=\"width:100px;height:100px;background:#FF4136\"></div></div></body>")
}

/// Like `fixture_server`, but serves the given HTML body.
fn fixture_server_body(body: &str) -> u16 {
    let body = body.to_string();
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("fixture server binds");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut served = 0;
        while served < 5 && std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                    served += 1;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

/// Route-aware fixture server for the M39 network tests:
/// `/` is an HTML page with a stylesheet + a script (marker
/// text `NETWORK-FIXTURE-MARKER`), `/style.css` and `/app.js`
/// are the subresources, anything else is a 404. Same
/// single-thread, deadline-bound pattern as
/// `fixture_server_body`.
fn network_fixture_server() -> u16 {
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("fixture server binds");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut served = 0;
        while served < 10 && std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let path = request
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, content_type, body) = match path {
                        "/" => (
                            200,
                            "text/html; charset=utf-8",
                            "<!doctype html><html><head><title>Network fixture</title><link rel=\"stylesheet\" href=\"/style.css\"><script src=\"/app.js\"></script></head><body style=\"margin:0\"><div id=\"t\">NETWORK-FIXTURE-MARKER</div></body></html>".to_string(),
                        ),
                        "/style.css" => (
                            200,
                            "text/css",
                            "body { color: rgb(1, 2, 3); }".to_string(),
                        ),
                        "/app.js" => (
                            200,
                            "text/javascript",
                            "document.title = 'app-js-ran';".to_string(),
                        ),
                        _ => (404, "text/html", "unknown route".to_string()),
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        if status == 200 { "OK" } else { "Not Found" },
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                    served += 1;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

/// Send a CDP request and collect events until BOTH the
/// response and `Page.loadEventFired` have arrived. The
/// navigation's broadcast events precede `loadEventFired` in
/// the channel (actor order: network events, then
/// `InfoChanged`, `ContextsRecreated`, `LoadFired`), so this
/// catches every Network event of the navigation without a
/// sleep — and without `send_recv` discarding events that
/// arrive before the response.
async fn send_collect_navigation(
    ws: &mut Ws,
    id: u64,
    method: &str,
    params: Value,
) -> (Value, Vec<Value>) {
    let text = json!({ "id": id, "method": method, "params": params }).to_string();
    ws.send(Message::Text(text.into())).await.unwrap();
    let mut response = None;
    let mut load_fired = false;
    let mut events = vec![];
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("navigation response + loadEventFired within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).expect("server sends JSON");
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                response = Some(value);
            } else if value.get("id").is_none() {
                if value.get("method").and_then(Value::as_str) == Some("Page.loadEventFired") {
                    load_fired = true;
                }
                events.push(value);
            }
        }
        if response.is_some() && load_fired {
            return (response.unwrap(), events);
        }
    }
}

#[tokio::test]
async fn screenshot_content_via_raw_cdp() {
    // Screenshot CONTENT (not just byte length), verified with
    // no Node client at all: the blank tab is navigated to a
    // local fixture over raw CDP, then `Page.captureScreenshot`
    // is called directly over the page WebSocket — the same call
    // a real automation client makes, with no InjectedScript and
    // no MutationObserver involved. The PNG is decoded and its
    // pixels asserted.
    //
    // This replaces the removed puppeteer test (El's decision
    // 2026-11-08 03:33 WIB); the Playwright Node test covers
    // the full client flow, this one covers the pixels.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(
        nav.get("result").is_some(),
        "Page.navigate to the fixture succeeds: {nav}"
    );
    let shot = send_recv(
        &mut ws,
        3,
        "Page.captureScreenshot",
        json!({ "format": "png" }),
    )
    .await;
    let data = shot
        .get("result")
        .and_then(|r| r.get("data"))
        .and_then(Value::as_str)
        .expect("captureScreenshot returns base64 data");
    let png = veyra_engine_api::decode_base64(data)
        .expect("screenshot data is valid base64");
    assert!(!png.is_empty(), "screenshot is non-empty");
    let img = image::load_from_memory(&png).expect("screenshot decodes as an image");
    let rgb = img.to_rgb8();
    assert_eq!((rgb.width(), rgb.height()), (800, 600), "screenshot is 800x600");
    let mut colors: HashSet<[u8; 3]> = HashSet::new();
    for y in (0..600).step_by(10) {
        for x in (0..800).step_by(10) {
            colors.insert(rgb.get_pixel(x, y).0);
        }
    }
    assert!(
        colors.len() > 1,
        "screenshot has more than one distinct color: {colors:?}"
    );
    assert!(
        colors.contains(&[0xFF, 0x41, 0x36]),
        "red #FF4136 square present in the screenshot: {colors:?}"
    );
    assert!(
        colors.contains(&[0x5B, 0x8C, 0xFF]),
        "blue #5B8CFF background present in the screenshot: {colors:?}"
    );
    // The sampled points themselves (exact pixels, not a stride
    // that could miss the square's edge).
    assert_eq!(rgb.get_pixel(50, 50).0, [0xFF, 0x41, 0x36], "pixel (50,50) is red");
    assert_eq!(
        rgb.get_pixel(400, 300).0,
        [0x5B, 0x8C, 0xFF],
        "pixel (400,300) is blue"
    );
    server.shutdown();
}

/// `Page.getLayoutMetrics` (M25) — the `result` object of one
/// call, via the same raw-WebSocket path a client uses.
async fn get_layout_metrics(ws: &mut Ws, id: u64) -> Value {
    let reply = send_recv(ws, id, "Page.getLayoutMetrics", json!({})).await;
    reply
        .get("result")
        .cloned()
        .unwrap_or_else(|| panic!("getLayoutMetrics returns a result: {reply}"))
}

fn num<'a>(v: &'a Value, field: &str) -> f64 {
    v.get(field)
        .and_then(Value::as_f64)
        .unwrap_or_else(|| panic!("field {field} is a number: {v}"))
}

#[tokio::test]
async fn layout_metrics_basic_values() {
    // Fixture 800x600, body margin 0, default viewport 800x600:
    // layout viewport = viewport, content = the 800x600 div
    // (root overflow_size), scale/zoom 1, all offsets 0, and the
    // css* variants numerically identical to the deprecated ones
    // (deviceScaleFactor is always 1).
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let m = get_layout_metrics(&mut ws, 3).await;

    let lv = m.get("layoutViewport").expect("layoutViewport present");
    assert_eq!(num(lv, "pageX"), 0.0);
    assert_eq!(num(lv, "pageY"), 0.0);
    assert_eq!(num(lv, "clientWidth"), 800.0);
    assert_eq!(num(lv, "clientHeight"), 600.0);

    let vv = m.get("visualViewport").expect("visualViewport present");
    assert_eq!(num(vv, "offsetX"), 0.0);
    assert_eq!(num(vv, "offsetY"), 0.0);
    assert_eq!(num(vv, "pageX"), 0.0);
    assert_eq!(num(vv, "pageY"), 0.0);
    assert_eq!(num(vv, "clientWidth"), 800.0);
    assert_eq!(num(vv, "clientHeight"), 600.0);
    assert_eq!(num(vv, "scale"), 1.0);
    assert_eq!(num(vv, "zoom"), 1.0);

    let cs = m.get("contentSize").expect("contentSize present");
    assert_eq!(num(cs, "x"), 0.0);
    assert_eq!(num(cs, "y"), 0.0);
    assert_eq!(num(cs, "width"), 800.0);
    assert_eq!(num(cs, "height"), 600.0);

    // css* variants identical to the deprecated ones.
    assert_eq!(m.get("cssLayoutViewport"), Some(lv));
    assert_eq!(m.get("cssVisualViewport"), Some(vv));
    assert_eq!(m.get("cssContentSize"), Some(cs));
    server.shutdown();
}

#[tokio::test]
async fn layout_metrics_resize() {
    // The key definitional test (§3): after
    // `Emulation.setDeviceMetricsOverride` 1280x720 the same
    // fixture reports clientWidth 1280 and contentSize
    // {0, 0, 1280, 600} — width follows the viewport, height
    // follows the content.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let ovr = send_recv(
        &mut ws,
        3,
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": 1280, "height": 720, "deviceScaleFactor": 1 }),
    )
    .await;
    assert!(ovr.get("result").is_some(), "override succeeds: {ovr}");
    let m = get_layout_metrics(&mut ws, 4).await;
    assert_eq!(
        num(m.get("layoutViewport").unwrap(), "clientWidth"),
        1280.0
    );
    assert_eq!(
        num(m.get("layoutViewport").unwrap(), "clientHeight"),
        720.0
    );
    let cs = m.get("contentSize").expect("contentSize present");
    assert_eq!(num(cs, "width"), 1280.0);
    assert_eq!(num(cs, "height"), 600.0);
    server.shutdown();
}

#[tokio::test]
async fn layout_metrics_overflow() {
    // A 2000px-wide div in a 1280 viewport: the content width
    // is 2000 — overflowing descendants count (that is what
    // `overflow_size` is for). Height is the div's 100: the
    // root does NOT stretch to the viewport height.
    let fixture_port = fixture_server_body(
        "<!doctype html><title>Overflow</title><body style=\"margin:0\">\
         <div style=\"width:2000px;height:100px;background:#5B8CFF\"></div></body>",
    );
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let ovr = send_recv(
        &mut ws,
        3,
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": 1280, "height": 720, "deviceScaleFactor": 1 }),
    )
    .await;
    assert!(ovr.get("result").is_some(), "override succeeds: {ovr}");
    let m = get_layout_metrics(&mut ws, 4).await;
    let cs = m.get("contentSize").expect("contentSize present");
    assert_eq!(num(cs, "width"), 2000.0);
    assert_eq!(num(cs, "height"), 100.0);
    server.shutdown();
}

#[tokio::test]
async fn layout_metrics_empty_document() {
    // The startup blank tab (`about:blank`, empty document):
    // a layout tree EXISTS (the root html element), so the §3
    // fallback ("contentSize = viewport when no tree") does not
    // trigger — the observed value is the root's real
    // `overflow_size`: width 800 (the html block fills the
    // viewport width), height 0 (no content at all). This locks
    // the OBSERVED value in; it is not claimed to match Chrome
    // (no evidence either way).
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let m = get_layout_metrics(&mut ws, 1).await;
    let cs = m.get("contentSize").expect("contentSize present");
    assert_eq!(num(cs, "width"), 800.0);
    assert_eq!(num(cs, "height"), 0.0);
    assert_eq!(
        num(m.get("layoutViewport").unwrap(), "clientWidth"),
        800.0
    );
    assert_eq!(
        num(m.get("layoutViewport").unwrap(), "clientHeight"),
        600.0
    );
    server.shutdown();
}

#[tokio::test]
async fn layout_metrics_no_params() {
    // `getLayoutMetrics` takes no parameters: a request with no
    // `params` key at all succeeds (not INVALID_PARAMS).
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let reply = send_recv_text(&mut ws, 1, r#"{"id":1,"method":"Page.getLayoutMetrics"}"#.to_string()).await;
    assert!(
        reply.get("result").is_some(),
        "no-params call succeeds: {reply}"
    );
    assert!(reply.get("error").is_none(), "no error: {reply}");
    server.shutdown();
}

#[tokio::test]
async fn layout_metrics_missing_target_is_an_error() {
    // The startup tab cannot be closed (`close_tab` refuses the
    // last tab), so create a second tab, attach to it, close it,
    // then call `getLayoutMetrics` on its (still open) page
    // session: an error naming the missing target, not a panic
    // and not a stale success.
    let mut server = start_server();
    let mut browser_ws = ws_connect(&server.browser_ws_url()).await;
    let created = send_recv(
        &mut browser_ws,
        1,
        "Target.createTarget",
        json!({ "url": "about:blank" }),
    )
    .await;
    let target_id = created
        .get("result")
        .and_then(|r| r.get("targetId"))
        .and_then(Value::as_str)
        .expect("createTarget returns a targetId")
        .to_string();
    let list = http_json(server.port(), "/json/list");
    let ws_url = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(target_id.as_str()))
        .and_then(|e| e.get("webSocketDebuggerUrl"))
        .and_then(Value::as_str)
        .expect("new tab has a ws URL")
        .to_string();
    let mut ws = ws_connect(&ws_url).await;
    let first = next_event(&mut ws).await;
    assert_eq!(
        first.get("method").and_then(Value::as_str),
        Some("Runtime.executionContextCreated"),
        "page connection opens with executionContextCreated, got {first}"
    );
    let close = send_recv(
        &mut browser_ws,
        2,
        "Target.closeTarget",
        json!({ "targetId": target_id }),
    )
    .await;
    assert_eq!(
        close
            .get("result")
            .and_then(|r| r.get("success"))
            .and_then(Value::as_bool),
        Some(true),
        "closeTarget succeeds: {close}"
    );
    let reply = send_recv(&mut ws, 1, "Page.getLayoutMetrics", json!({})).await;
    let err = reply.get("error").expect("missing target is an error");
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        message.contains("no such target"),
        "error names the missing target: {reply}"
    );
    server.shutdown();
}

#[test]
fn playwright_flow() {
    let out = run_node("playwright-test.mjs", &[]);
    assert!(
        out.status.success(),
        "playwright-test.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("playwright test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)));
    assert_eq!(summary.get("evaluate"), Some(&json!(2)));
    assert_eq!(
        summary.get("title"),
        Some(&json!("Veyra CDP Fixture")),
        "playwright summary: {summary}"
    );
}

// ---------------------------------------------------------------------
// `Page.captureScreenshot` clip (M26). Fixture: the same as the
// gate — body margin 0, 800x600 div #5B8CFF with a 100x100 div
// #FF4136 in the top-left corner, default viewport 800x600.
// The PNG is decoded and its DIMENSIONS + PIXEL COLORS asserted:
// a crop must be real (pixels matching the clipped region), not
// an ignored clip.

/// Navigate the blank tab to the fixture (ids 1-2: enable,
/// navigate); screenshot calls use id 3 onwards.
async fn goto_fixture(ws: &mut Ws, port: u16) {
    let _ = send_recv(ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
}

/// `Page.captureScreenshot` with the given params, decoded to an
/// RGB8 image. Panics unless the call succeeds.
async fn screenshot_png(ws: &mut Ws, id: u64, params: Value) -> image::RgbImage {
    let shot = send_recv(ws, id, "Page.captureScreenshot", params).await;
    let data = shot
        .get("result")
        .and_then(|r| r.get("data"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("captureScreenshot returns base64 data: {shot}"));
    let png = veyra_engine_api::decode_base64(data).expect("screenshot data is valid base64");
    let img = image::load_from_memory(&png).expect("screenshot decodes as an image");
    img.to_rgb8()
}

/// The `message` of a CDP error reply (panics unless the reply is
/// an error).
fn error_message(reply: &Value) -> &str {
    reply
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("reply is a CDP error: {reply}"))
}

fn assert_all_pixels(rgb: &image::RgbImage, color: [u8; 3], what: &str) {
    for (x, y, p) in rgb.enumerate_pixels() {
        assert_eq!(p.0, color, "{what} pixel ({x},{y}) is {color:?}");
    }
}

#[tokio::test]
async fn screenshot_clip_full_viewport() {
    // Clip = the whole viewport: 800x600, red square top-left,
    // blue elsewhere. A second call without `scale` (the field
    // is optional, default 1) gives the same image.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 800, "height": 600, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (800, 600), "full-viewport clip is 800x600");
    assert_eq!(rgb.get_pixel(0, 0).0, [0xFF, 0x41, 0x36], "pixel (0,0) is red");
    assert_eq!(rgb.get_pixel(400, 300).0, [0x5B, 0x8C, 0xFF], "pixel (400,300) is blue");
    let rgb = screenshot_png(
        &mut ws,
        4,
        json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 800, "height": 600 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (800, 600), "clip without scale is 800x600");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_red_subrect() {
    // Clip exactly the red square: 100x100, EVERY pixel red.
    // (A clip that was ignored would return the 800x600 image
    // with blue pixels — this test catches that.)
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 100, "height": 100, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (100, 100), "red clip is 100x100");
    assert_all_pixels(&rgb, [0xFF, 0x41, 0x36], "red clip");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_blue_subrect() {
    // Clip a 100x100 region that is entirely blue: every pixel blue.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": 100, "y": 0, "width": 100, "height": 100, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (100, 100), "blue clip is 100x100");
    assert_all_pixels(&rgb, [0x5B, 0x8C, 0xFF], "blue clip");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_partial_outside() {
    // Clip straddling the right edge: {700, 0, 200, 600} in an
    // 800-wide viewport → the 100x600 intersection, all blue.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": 700, "y": 0, "width": 200, "height": 600, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (100, 600), "partial clip is the 100x600 intersection");
    assert_eq!(rgb.get_pixel(0, 0).0, [0x5B, 0x8C, 0xFF], "pixel (0,0) is blue");
    assert_eq!(rgb.get_pixel(99, 599).0, [0x5B, 0x8C, 0xFF], "pixel (99,599) is blue");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_negative_origin() {
    // Clip straddling the left edge: {x:-50, 0, 100, 100} →
    // the 50x100 intersection, all red (the red square covers
    // x 0..100). Exercises the negative-origin clamp in
    // `parse_clip`.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": -50, "y": 0, "width": 100, "height": 100, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (50, 100), "negative-origin clip is the 50x100 intersection");
    assert_all_pixels(&rgb, [0xFF, 0x41, 0x36], "negative-origin clip");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_fully_outside() {
    // Clip entirely outside the viewport: an error, never a
    // fabricated empty image.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let reply = send_recv(
        &mut ws,
        3,
        "Page.captureScreenshot",
        json!({ "format": "png", "clip": { "x": 900, "y": 0, "width": 100, "height": 100, "scale": 1 } }),
    )
    .await;
    assert!(reply.get("result").is_none(), "no result for an outside clip: {reply}");
    assert!(
        error_message(&reply).contains("outside the viewport"),
        "outside clip errors as outside the viewport: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_invalid() {
    // Invalid clips → INVALID_PARAMS errors: zero width,
    // negative width, missing height. (JSON cannot carry NaN
    // over the wire, so the finite checks are exercised only by
    // construction in `parse_clip`, not here.)
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let cases = [
        (3, json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 0, "height": 100 } })),
        (4, json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": -5, "height": 100 } })),
        (5, json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 100 } })),
    ];
    for (id, params) in cases {
        let reply = send_recv(&mut ws, id, "Page.captureScreenshot", params).await;
        assert!(reply.get("result").is_none(), "invalid clip has no result: {reply}");
        assert!(reply.get("error").is_some(), "invalid clip is an error: {reply}");
    }
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_scale_2() {
    // scale != 1: an error (documented deviation — Veyra
    // rasterizes at 1x and has no resampling).
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let reply = send_recv(
        &mut ws,
        3,
        "Page.captureScreenshot",
        json!({ "format": "png", "clip": { "x": 0, "y": 0, "width": 100, "height": 100, "scale": 2 } }),
    )
    .await;
    assert!(reply.get("result").is_none(), "scale 2 has no result: {reply}");
    assert!(
        error_message(&reply).contains("scale"),
        "scale 2 errors about scale: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn screenshot_no_clip_unchanged() {
    // No clip at all: the M21 behaviour is intact (whole
    // viewport, 800x600, same pixels).
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(&mut ws, 3, json!({ "format": "png" })).await;
    assert_eq!((rgb.width(), rgb.height()), (800, 600), "no-clip screenshot is 800x600");
    assert_eq!(rgb.get_pixel(50, 50).0, [0xFF, 0x41, 0x36], "pixel (50,50) is red");
    assert_eq!(rgb.get_pixel(400, 300).0, [0x5B, 0x8C, 0xFF], "pixel (400,300) is blue");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_beyond_viewport_and_jpeg_still_error() {
    // The two pre-existing refusals are untouched by M26.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let reply = send_recv(
        &mut ws,
        3,
        "Page.captureScreenshot",
        json!({ "format": "png", "captureBeyondViewport": true }),
    )
    .await;
    assert!(reply.get("error").is_some(), "captureBeyondViewport is still an error: {reply}");
    let reply = send_recv(&mut ws, 4, "Page.captureScreenshot", json!({ "format": "jpeg" })).await;
    assert!(reply.get("error").is_some(), "jpeg is still an error: {reply}");
    server.shutdown();
}

#[tokio::test]
async fn screenshot_clip_fractional() {
    // Fractional coordinates: the enclosing integer rect —
    // {0.5, 0.5, 99.2, 99.2} → {0, 0, 100, 100} (floor origin,
    // ceil far edge), all red.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    goto_fixture(&mut ws, fixture_port).await;
    let rgb = screenshot_png(
        &mut ws,
        3,
        json!({ "format": "png", "clip": { "x": 0.5, "y": 0.5, "width": 99.2, "height": 99.2, "scale": 1 } }),
    )
    .await;
    assert_eq!((rgb.width(), rgb.height()), (100, 100), "fractional clip encloses to 100x100");
    assert_all_pixels(&rgb, [0xFF, 0x41, 0x36], "fractional clip");
    server.shutdown();
}

// ============================================================
// DOM domain (M27)
// ============================================================
//
// Fixture geometry, hand-computed from the styles below (body
// margin 0, content-box sizing throughout):
//
// `#target` is the first child of `#app`: width 200, height 100,
// padding 10, border 5, margin 20 — so
//   margin box:  (0, 0, 270, 170)
//   border box:  (20, 20, 230, 130)
//   padding box: (25, 25, 220, 120)
//   content box: (35, 35, 200, 100)
// (margin-top does not move the border box whichever way margin
// collapsing goes: collapsed or not, the border box sits 20px
// below the viewport top.)
//
// The inline `<span class="inline">` is preceded by "Some "
// (5 chars × 8px = 40px at the 16px fallback measurer), so its
// first fragment starts at x = 40. Its text is 60 × "word "
// (2400px) — it certainly wraps, so it has ≥ 2 fragments, all
// the same height, in top-to-bottom order.

fn dom_fixture_html() -> String {
    let span_text = "word ".repeat(60);
    format!(
        "<!doctype html><title>Veyra DOM Fixture</title><body style=\"margin:0\"><div id=\"app\"><div id=\"target\" style=\"width:200px;height:100px;padding:10px;border:5px solid #000;margin:20px;background:#FF4136\">Target text</div><header id=\"hdr\">Veyra</header><ul id=\"list\"><li>one</li><li>two</li><li>three</li></ul><div id=\"hidden\" style=\"display:none\">Hidden</div><p>Some <span class=\"inline\">{span_text}</span> tail.</p><div id=\"scroller\" style=\"width:200px;height:200px;overflow:auto\"><div style=\"height:550px\"></div><div id=\"deep\" style=\"height:50px\">Deep</div></div></div></body>"
    )
}

/// A page session navigated to the DOM fixture. Returns the
/// server (for `shutdown()`) and the page WebSocket.
async fn dom_page() -> (DevToolsServer, Ws) {
    let fixture_port = fixture_server_body(&dom_fixture_html());
    let server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(
        nav.get("result").is_some(),
        "navigate to the DOM fixture succeeds: {nav}"
    );
    (server, ws)
}

/// Evaluate `expr` and return the result object's `objectId`
/// (panics when the result is not an object handle).
async fn eval_object_id(ws: &mut Ws, id: u64, expr: &str) -> String {
    let reply = send_recv(ws, id, "Runtime.evaluate", json!({ "expression": expr })).await;
    let result = reply
        .get("result")
        .and_then(|r| r.get("result"))
        .unwrap_or_else(|| panic!("evaluate {expr} returns a result: {reply}"));
    result
        .get("objectId")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("evaluate {expr} returns an objectId: {reply}"))
        .to_string()
}

/// The error message of a CDP error reply (panics when the reply
/// is not an error).
fn cdp_error(reply: &Value) -> &str {
    reply
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("reply is an error: {reply}"))
}

/// Find a node in a `DOM.Node` tree by nodeName and (optionally)
/// its `id` attribute.
fn find_in_tree<'a>(node: &'a Value, want_name: &str, want_id: Option<&str>) -> Option<&'a Value> {
    let name = node.get("nodeName").and_then(Value::as_str)?;
    let id_ok = match want_id {
        Some(id) => node
            .get("attributes")
            .and_then(Value::as_array)
            .is_some_and(|attrs| {
                attrs
                    .windows(2)
                    .any(|w| w[0].as_str() == Some("id") && w[1].as_str() == Some(id))
            }),
        None => true,
    };
    if name == want_name && id_ok {
        return Some(node);
    }
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for c in children {
            if let Some(found) = find_in_tree(c, want_name, want_id) {
                return Some(found);
            }
        }
    }
    None
}

/// A CDP quad as eight f64s.
fn quad(v: &Value) -> Vec<f64> {
    v.as_array()
        .expect("quad is an array")
        .iter()
        .map(|n| n.as_f64().expect("quad element is a number"))
        .collect()
}

fn assert_quad(actual: &Value, expected: &[f64]) {
    assert_eq!(
        quad(actual),
        expected.to_vec(),
        "quad matches the hand-computed geometry"
    );
}

/// `DOM.getDocument` (M27 helper): the `result.root` of one call.
async fn get_document(ws: &mut Ws, id: u64, params: Value) -> Value {
    let reply = send_recv(ws, id, "DOM.getDocument", params).await;
    reply
        .get("result")
        .and_then(|r| r.get("root"))
        .cloned()
        .unwrap_or_else(|| panic!("getDocument returns a root: {reply}"))
}

#[tokio::test]
async fn dom_get_document_default_depth() {
    // Default depth 1: the document node, one level of children
    // (the doctype AND html — the doctype is a real child), and
    // no grandchildren.
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({})).await;
    assert_eq!(root.get("nodeType").and_then(Value::as_u64), Some(9));
    assert_eq!(root.get("nodeName").and_then(Value::as_str), Some("#document"));
    assert_eq!(root.get("childNodeCount").and_then(Value::as_u64), Some(2));
    assert!(root.get("frameId").is_none(), "no fabricated frameId: {root}");
    assert!(
        root.get("documentURL")
            .and_then(Value::as_str)
            .is_some_and(|u| u.starts_with("http://127.0.0.1:")),
        "documentURL is the fixture URL: {root}"
    );
    let children = root
        .get("children")
        .and_then(Value::as_array)
        .expect("depth 1 includes children");
    assert_eq!(children.len(), 2, "doctype + html: {root}");
    let doctype = &children[0];
    assert_eq!(doctype.get("nodeType").and_then(Value::as_u64), Some(10));
    assert_eq!(doctype.get("nodeName").and_then(Value::as_str), Some("html"));
    let html = &children[1];
    assert_eq!(html.get("nodeName").and_then(Value::as_str), Some("HTML"));
    assert_eq!(html.get("localName").and_then(Value::as_str), Some("html"));
    assert_eq!(html.get("nodeType").and_then(Value::as_u64), Some(1));
    assert!(
        html.get("children").is_none(),
        "depth 1 has no grandchildren: {html}"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_get_document_depth_minus_one() {
    // Depth -1: the whole subtree. `#target` is found with its
    // flat attributes and its text node; `#hidden` (display:none)
    // is in the DOM tree too (getDocument is DOM, not layout).
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let attrs = target
        .get("attributes")
        .and_then(Value::as_array)
        .expect("#target has attributes");
    assert!(
        attrs
            .windows(2)
            .any(|w| w[0].as_str() == Some("id") && w[1].as_str() == Some("target")),
        "attributes are the flat [name, value, ...] array: {attrs:?}"
    );
    assert!(
        attrs.windows(2).any(|w| w[0].as_str() == Some("style")
            && w[1]
                .as_str()
                .is_some_and(|s| s.contains("width:200px"))),
        "style attribute is the literal source text: {attrs:?}"
    );
    let text = find_in_tree(target, "#text", None).expect("Target text node in the tree");
    assert_eq!(text.get("nodeType").and_then(Value::as_u64), Some(3));
    assert_eq!(
        text.get("nodeValue").and_then(Value::as_str),
        Some("Target text")
    );
    assert!(
        find_in_tree(&root, "DIV", Some("hidden")).is_some(),
        "display:none #hidden is in the DOM tree"
    );
    assert!(
        find_in_tree(&root, "LI", None).is_some(),
        "list items are in the tree"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_get_document_depth_two() {
    // Depth 2: exactly two levels — html's children (head,
    // body) are present, body's children are not.
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": 2 })).await;
    let children = root
        .get("children")
        .and_then(Value::as_array)
        .expect("depth 2 includes doctype + html");
    let html = children
        .iter()
        .find(|c| c.get("nodeType").and_then(Value::as_u64) == Some(1))
        .expect("the html element (children[1] is the doctype)");
    let html_children = html
        .get("children")
        .and_then(Value::as_array)
        .expect("depth 2 includes head/body");
    assert_eq!(html_children.len(), 2, "head + body: {html:?}");
    let body = html_children
        .iter()
        .find(|c| c.get("nodeName").and_then(Value::as_str) == Some("BODY"))
        .expect("body present");
    assert!(
        body.get("children").is_none(),
        "depth 2 stops at body (no grandchildren): {body}"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_request_node_set_child_nodes() {
    // `requestNode` returns #target's nodeId — the SAME id
    // `getDocument` assigned it — and emits one
    // `DOM.setChildNodes` per ancestor (root → … → parent).
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target_in_doc = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let expected_id = target_in_doc
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let object_id = eval_object_id(&mut ws, 4, "document.getElementById('target')").await;
    let reply = send_recv(
        &mut ws,
        5,
        "DOM.requestNode",
        json!({ "objectId": object_id }),
    )
    .await;
    let node_id = reply
        .get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("requestNode returns a nodeId: {reply}"));
    assert_eq!(
        node_id, expected_id,
        "requestNode nodeId matches getDocument's"
    );
    // The ancestor path is #document → html → body → #app:
    // four events, in that order.
    let mut events = vec![];
    for _ in 0..4 {
        loop {
            let event = next_event(&mut ws).await;
            if event.get("method").and_then(Value::as_str) == Some("DOM.setChildNodes") {
                events.push(event);
                break;
            }
            // Any other event is stale broadcast noise (e.g. a
            // late load event) — skip it.
        }
    }
    let names: Vec<&str> = events
        .iter()
        .map(|e| {
            e.get("params")
                .and_then(|p| p.get("nodes"))
                .and_then(Value::as_array)
                .and_then(|n| n.first())
                .and_then(|n| n.get("nodeName"))
                .and_then(Value::as_str)
                .unwrap_or("?")
        })
        .collect();
    assert_eq!(
        names,
        vec!["html", "HEAD", "DIV", "DIV"],
        "setChildNodes first-node names along the ancestor path (the first is the doctype, nodeName 'html'): {events:?}"
    );
    // The last event is #app's children, and #target is among
    // them with the same nodeId as the response.
    let last_nodes = events[3]
        .get("params")
        .and_then(|p| p.get("nodes"))
        .and_then(Value::as_array)
        .expect("last event has nodes");
    let target_in_event = last_nodes
        .iter()
        .find(|n| n.get("nodeId").and_then(Value::as_u64) == Some(node_id))
        .expect("#target is among #app's children");
    assert_eq!(
        target_in_event.get("nodeName").and_then(Value::as_str),
        Some("DIV")
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_describe_node_all_three_ids() {
    // describeNode by nodeId, backendNodeId and objectId all
    // return the same backendNodeId; no frameId; unknown ids and
    // zero ids are errors.
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let node_id = target
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let backend = target
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .expect("#target has a backendNodeId");
    assert_eq!(node_id, backend, "nodeId == backendNodeId (M27 simplification)");
    let object_id = eval_object_id(&mut ws, 4, "document.getElementById('target')").await;
    for (label, params) in [
        ("nodeId", json!({ "nodeId": node_id })),
        ("backendNodeId", json!({ "backendNodeId": backend })),
        ("objectId", json!({ "objectId": object_id })),
    ] {
        let reply = send_recv(&mut ws, 5, "DOM.describeNode", params).await;
        let node = reply
            .get("result")
            .and_then(|r| r.get("node"))
            .unwrap_or_else(|| panic!("describeNode by {label} returns a node: {reply}"));
        assert_eq!(
            node.get("backendNodeId").and_then(Value::as_u64),
            Some(backend),
            "describeNode by {label} returns the same node"
        );
        // M214: describeNode carries the OWNER frameId
        // (Playwright _getOwnerFrame); main doc = tab id.
        assert!(
            node.get("frameId").and_then(Value::as_str).is_some(),
            "owner frameId present: {node}"
        );
        assert!(
            node.get("children").is_none(),
            "describeNode without depth has no children: {node}"
        );
    }
    let unknown = send_recv(&mut ws, 6, "DOM.describeNode", json!({ "nodeId": 99999 })).await;
    assert!(
        unknown.get("error").is_some(),
        "unknown nodeId is an error: {unknown}"
    );
    assert_eq!(cdp_error(&unknown), "no node with id 99999");
    let none = send_recv(&mut ws, 7, "DOM.describeNode", json!({})).await;
    assert!(none.get("error").is_some(), "zero ids is an error: {none}");
    server.shutdown();
}

#[tokio::test]
async fn dom_resolve_node_round_trip() {
    // resolveNode turns a backendNodeId back into a JS handle,
    // and that handle really is the node: `this.tagName` on it
    // reads "DIV".
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let backend = target
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .expect("#target has a backendNodeId");
    let reply = send_recv(
        &mut ws,
        4,
        "DOM.resolveNode",
        json!({ "backendNodeId": backend }),
    )
    .await;
    let object = reply
        .get("result")
        .and_then(|r| r.get("object"))
        .unwrap_or_else(|| panic!("resolveNode returns an object: {reply}"));
    assert_eq!(object.get("subtype").and_then(Value::as_str), Some("node"));
    let object_id = object
        .get("objectId")
        .and_then(Value::as_str)
        .expect("resolveNode object has an objectId")
        .to_string();
    let call = send_recv(
        &mut ws,
        5,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "function() { return this.tagName; }",
            "objectId": object_id,
        }),
    )
    .await;
    let value = call
        .get("result")
        .and_then(|r| r.get("result"))
        .and_then(|o| o.get("value"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("callFunctionOn on the resolved node returns a value: {call}"));
    assert_eq!(value, "DIV", "the resolved handle really is #target");
    server.shutdown();
}

#[tokio::test]
async fn dom_resolve_node_fresh_ids() {
    // Each `DOM.resolveNode` mints a FRESH objectId (M34, like
    // Chrome): resolving #target twice returns two DIFFERENT
    // ids, both usable; releasing one leaves the other alive.
    // Before M34 both resolves returned the same (stable) id,
    // so releasing the first killed the second — which is what
    // broke Playwright's `boundingBox()` (it releases a
    // temporary handle, then uses the target handle).
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let backend = target
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .expect("#target has a backendNodeId");
    let resolve = async |ws: &mut Ws, id: u64| -> String {
        let reply = send_recv(ws, id, "DOM.resolveNode", json!({ "backendNodeId": backend })).await;
        reply
            .get("result")
            .and_then(|r| r.get("object"))
            .and_then(|o| o.get("objectId"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("resolveNode returns an objectId: {reply}"))
            .to_string()
    };
    let box_width = async |ws: &mut Ws, id: u64, object_id: &str| -> Value {
        send_recv(
            ws,
            id,
            "DOM.getBoxModel",
            json!({ "objectId": object_id }),
        )
        .await
    };
    let id_a = resolve(&mut ws, 4).await;
    let id_b = resolve(&mut ws, 5).await;
    assert_ne!(id_a, id_b, "two resolves mint two DIFFERENT ids: {id_a} vs {id_b}");
    let model_a = box_width(&mut ws, 6, &id_a).await;
    assert_eq!(
        num(model_a.get("result").and_then(|r| r.get("model")).expect("model A"), "width"),
        230.0,
        "getBoxModel via first id: {model_a}"
    );
    let model_b = box_width(&mut ws, 7, &id_b).await;
    assert_eq!(
        num(model_b.get("result").and_then(|r| r.get("model")).expect("model B"), "width"),
        230.0,
        "getBoxModel via second id: {model_b}"
    );
    let released = send_recv(&mut ws, 8, "Runtime.releaseObject", json!({ "objectId": id_a })).await;
    assert!(
        released.get("result").is_some(),
        "releaseObject of the first id succeeds: {released}"
    );
    let still_ok = box_width(&mut ws, 9, &id_b).await;
    assert_eq!(
        num(still_ok.get("result").and_then(|r| r.get("model")).expect("model B after release"), "width"),
        230.0,
        "second id still usable after releasing the first: {still_ok}"
    );
    let gone_a = box_width(&mut ws, 10, &id_a).await;
    assert!(gone_a.get("error").is_some(), "released id is an error: {gone_a}");
    assert_eq!(
        cdp_error(&gone_a),
        "Could not find object with given id",
        "released id reports the stale-id error"
    );
    let released_b = send_recv(&mut ws, 11, "Runtime.releaseObject", json!({ "objectId": id_b })).await;
    assert!(
        released_b.get("result").is_some(),
        "releaseObject of the second id succeeds: {released_b}"
    );
    let gone_b = box_width(&mut ws, 12, &id_b).await;
    assert!(gone_b.get("error").is_some(), "second released id is an error: {gone_b}");
    assert_eq!(
        cdp_error(&gone_b),
        "Could not find object with given id",
        "second released id reports the stale-id error"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_get_content_quads_target_hidden_and_inline() {
    // #target: one quad, the content box (35,35,200,100).
    // #hidden: "Node does not have a layout object". The
    // multi-line span: one quad per line fragment, all the same
    // height, in top-to-bottom order, the first starting at x=40
    // (after "Some ").
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let target_id = target
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let reply = send_recv(
        &mut ws,
        4,
        "DOM.getContentQuads",
        json!({ "nodeId": target_id }),
    )
    .await;
    let quads = reply
        .get("result")
        .and_then(|r| r.get("quads"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("getContentQuads returns quads: {reply}"));
    assert_eq!(quads.len(), 1, "a block element has one quad: {quads:?}");
    assert_quad(
        &quads[0],
        &[35.0, 35.0, 235.0, 35.0, 235.0, 135.0, 35.0, 135.0],
    );
    let hidden = find_in_tree(&root, "DIV", Some("hidden")).expect("#hidden in the tree");
    let hidden_id = hidden
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#hidden has a nodeId");
    let hidden_reply = send_recv(
        &mut ws,
        5,
        "DOM.getContentQuads",
        json!({ "nodeId": hidden_id }),
    )
    .await;
    assert!(hidden_reply.get("error").is_some(), "hidden is an error: {hidden_reply}");
    assert_eq!(
        cdp_error(&hidden_reply),
        "Node does not have a layout object"
    );
    let span_id = eval_object_id(&mut ws, 6, "document.querySelector('.inline')").await;
    let span_reply = send_recv(
        &mut ws,
        7,
        "DOM.getContentQuads",
        json!({ "objectId": span_id }),
    )
    .await;
    let span_quads = span_reply
        .get("result")
        .and_then(|r| r.get("quads"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("span getContentQuads returns quads: {span_reply}"));
    // One quad per WORD fragment (60 "word" atoms), grouped by
    // line: 19 on line 0 (after "Some"), 20 on lines 1–2, 1 on
    // line 3 (followed by "tail.", which belongs to the <p>,
    // not the span). Line tops 262.8 + k×19.2 (f32, so compared
    // with tolerance — 262.8 is not exact in f32).
    assert_eq!(
        span_quads.len(),
        60,
        "one quad per word fragment: {span_quads:?}"
    );
    let mut per_line: Vec<(i64, usize)> = vec![];
    for q in span_quads {
        let qq = quad(q);
        assert!(
            (qq[5] - qq[1] - 19.2).abs() < 0.01,
            "every fragment is one line tall (19.2px): {qq:?}"
        );
        assert_eq!(qq[2] - qq[0], 32.0, "every fragment is one word wide (32px)");
        let y_key = (qq[1] * 100.0).round() as i64;
        match per_line.last_mut() {
            Some((y, n)) if *y == y_key => *n += 1,
            _ => per_line.push((y_key, 1)),
        }
    }
    assert_eq!(
        per_line,
        vec![(26280, 19), (28200, 20), (30120, 20), (32040, 1)],
        "fragment counts per line"
    );
    assert_eq!(
        quad(&span_quads[0])[0],
        40.0,
        "first fragment starts after 'Some ' (5 chars × 8px)"
    );
    let last = quad(&span_quads[59]);
    assert!(
        (last[0] - 0.0).abs() < 0.01
            && (last[1] - 320.4).abs() < 0.01
            && (last[2] - 32.0).abs() < 0.01,
        "last fragment is line 3's 'word' at x=0: {last:?}"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_get_box_model_target() {
    // #target: border box (20,20,230,130), content (35,35,200,100),
    // padding (25,25,220,120), margin (0,20,270,150) — all from
    // the hand-computed fixture geometry. NOTE the margin quad:
    // its top edge is y=20, not y=0 — Veyra's layout TRANSFERS
    // a first child's collapsed top margin to the parent
    // (`set_style_length(..., MarginTop, 0.0)` in
    // veyra-layout/src/layout.rs), so #target's stored margin.top
    // is 0 and the 20px lives on html/body/#app instead (their
    // stored margin.top is 20). Chrome reports the element's own
    // (pre-collapse) margin here; Veyra reports the post-collapse
    // stored margin — a documented deviation, see
    // docs/DOM_EVALUATION.md §4. The border/content/padding
    // quads are unaffected.
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let target_id = target
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let reply = send_recv(
        &mut ws,
        4,
        "DOM.getBoxModel",
        json!({ "nodeId": target_id }),
    )
    .await;
    let model = reply
        .get("result")
        .and_then(|r| r.get("model"))
        .unwrap_or_else(|| panic!("getBoxModel returns a model: {reply}"));
    assert_eq!(num(model, "width"), 230.0, "border-box width");
    assert_eq!(num(model, "height"), 130.0, "border-box height");
    assert_quad(
        model.get("content").expect("content quad"),
        &[35.0, 35.0, 235.0, 35.0, 235.0, 135.0, 35.0, 135.0],
    );
    assert_quad(
        model.get("padding").expect("padding quad"),
        &[25.0, 25.0, 245.0, 25.0, 245.0, 145.0, 25.0, 145.0],
    );
    assert_quad(
        model.get("border").expect("border quad"),
        &[20.0, 20.0, 250.0, 20.0, 250.0, 150.0, 20.0, 150.0],
    );
    assert_quad(
        model.get("margin").expect("margin quad"),
        &[0.0, 20.0, 270.0, 20.0, 270.0, 170.0, 0.0, 170.0],
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_scroll_into_view() {
    // #target: success (already in view — no scroll). #deep
    // (M88): success AND the scroll actually happens — the
    // 200px scroller scrolls to 400 so the 50px target at
    // content y 550..600 lands on the clip bottom. #hidden:
    // the layout-object error. A detached node (created,
    // never appended): the detached error — for both
    // scrollIntoViewIfNeeded and getContentQuads.
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let target_id = target
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let hidden = find_in_tree(&root, "DIV", Some("hidden")).expect("#hidden in the tree");
    let hidden_id = hidden
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#hidden has a nodeId");
    let ok = send_recv(
        &mut ws,
        4,
        "DOM.scrollIntoViewIfNeeded",
        json!({ "nodeId": target_id }),
    )
    .await;
    assert!(ok.get("result").is_some(), "scrollIntoViewIfNeeded succeeds: {ok}");
    // M88: #deep is below the fold of its 200px scroller —
    // scrollIntoViewIfNeeded must actually scroll it (nearest:
    // target bottom 600 onto clip bottom 200 → scrollTop 400).
    let deep = find_in_tree(&root, "DIV", Some("deep")).expect("#deep in the tree");
    let deep_id = deep
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#deep has a nodeId");
    let deep_ok = send_recv(
        &mut ws,
        5,
        "DOM.scrollIntoViewIfNeeded",
        json!({ "nodeId": deep_id }),
    )
    .await;
    assert!(
        deep_ok.get("result").is_some(),
        "scrollIntoViewIfNeeded on #deep succeeds: {deep_ok}"
    );
    let scrolled = eval_value(&mut ws, 6, "document.getElementById('scroller').scrollTop").await;
    assert_eq!(
        scrolled,
        Some(json!(400.0)),
        "#deep scrolled into view: scroller scrollTop is 400, got {scrolled:?}"
    );
    let hidden_reply = send_recv(
        &mut ws,
        7,
        "DOM.scrollIntoViewIfNeeded",
        json!({ "nodeId": hidden_id }),
    )
    .await;
    assert_eq!(
        cdp_error(&hidden_reply),
        "Node does not have a layout object"
    );
    let detached_id = eval_object_id(&mut ws, 8, "document.createElement('div')").await;
    let detached = send_recv(
        &mut ws,
        9,
        "DOM.scrollIntoViewIfNeeded",
        json!({ "objectId": detached_id }),
    )
    .await;
    assert_eq!(cdp_error(&detached), "Node is detached from document");
    let detached_quads = send_recv(
        &mut ws,
        10,
        "DOM.getContentQuads",
        json!({ "objectId": detached_id }),
    )
    .await;
    assert_eq!(
        cdp_error(&detached_quads),
        "Node is detached from document",
        "detached check runs before the layout lookup"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_enable_disable() {
    let (mut server, mut ws) = dom_page().await;
    let enable = send_recv(&mut ws, 3, "DOM.enable", json!({})).await;
    assert!(enable.get("result").is_some(), "DOM.enable succeeds: {enable}");
    let disable = send_recv(&mut ws, 4, "DOM.disable", json!({})).await;
    assert!(
        disable.get("result").is_some(),
        "DOM.disable succeeds: {disable}"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_out_of_scope_methods_unknown() {
    // Out-of-scope DOM methods are `unknown method`, never fake
    // success. (M184: DOM.getFrameOwner left this list — it is
    // implemented now, Playwright click translation needs it.
    // M195: DOM.setFileInputFiles left too — upload automation.)
    let (mut server, mut ws) = dom_page().await;
    for (id, method) in [
        (5, "DOM.setAttributeValue"),
        (6, "DOM.getFlattenedDocument"),
    ] {
        let reply = send_recv(&mut ws, id, method, json!({})).await;
        assert_eq!(
            reply
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64),
            Some(-32601),
            "{method} -> -32601 Method not found: {reply}"
        );
    }
    server.shutdown();
}

#[tokio::test]
async fn runtime_subtype_node_on_evaluate() {
    // M27 baseline: a node evaluate result carries
    // `subtype: "node"`; a primitive carries no subtype.
    let (mut server, mut ws) = dom_page().await;
    let node = send_recv(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": "document.getElementById('target')" }),
    )
    .await;
    let node_result = node
        .get("result")
        .and_then(|r| r.get("result"))
        .expect("evaluate returns a result");
    assert_eq!(
        node_result.get("subtype").and_then(Value::as_str),
        Some("node"),
        "node result has subtype node: {node_result}"
    );
    let detached = send_recv(
        &mut ws,
        4,
        "Runtime.evaluate",
        json!({ "expression": "document.createElement('div')" }),
    )
    .await;
    let detached_result = detached
        .get("result")
        .and_then(|r| r.get("result"))
        .expect("evaluate returns a result");
    assert_eq!(
        detached_result.get("subtype").and_then(Value::as_str),
        Some("node"),
        "a detached node is still a node: {detached_result}"
    );
    let prim = send_recv(
        &mut ws,
        5,
        "Runtime.evaluate",
        json!({ "expression": "1 + 1" }),
    )
    .await;
    let prim_result = prim
        .get("result")
        .and_then(|r| r.get("result"))
        .expect("evaluate returns a result");
    assert_eq!(prim_result.get("value").and_then(Value::as_f64), Some(2.0));
    assert!(
        prim_result.get("subtype").is_none(),
        "a primitive has no subtype: {prim_result}"
    );
    server.shutdown();
}

#[tokio::test]
async fn runtime_get_properties_nodelist() {
    // M27 baseline, corrected M158: `Runtime.getProperties` on
    // the `querySelectorAll` handle returns its indices as node
    // properties (what Playwright's `page.$$` reads). The handle
    // used to be a plain array; since M158 it is a static
    // `NodeList`, and a `NodeList` is a legacy platform object —
    // WebIDL §3.9.1 `LegacyPlatformObjectGetOwnProperty` falls
    // through to `OrdinaryGetOwnProperty`, and `length` lives on
    // `NodeList.prototype`, so `length` is NOT an own property
    // (and §3.9.6 `[[OwnPropertyKeys]]` never lists it). The old
    // `length` assertions below therefore asserted array
    // behavior, not `NodeList` behavior, and are replaced by an
    // absence pin.
    let (mut server, mut ws) = dom_page().await;
    let list_id = eval_object_id(&mut ws, 3, "document.querySelectorAll('li')").await;
    let reply = send_recv(
        &mut ws,
        4,
        "Runtime.getProperties",
        json!({ "objectId": list_id, "ownProperties": true }),
    )
    .await;
    let props = reply
        .get("result")
        .and_then(|r| r.get("result"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("getProperties returns a result array: {reply}"));
    let by_name = |name: &str| {
        props
            .iter()
            .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
    };
    for i in 0..3 {
        let prop = by_name(&i.to_string()).unwrap_or_else(|| panic!("property {i} present: {props:?}"));
        let value = prop.get("value").expect("property has a value");
        assert_eq!(
            value.get("subtype").and_then(Value::as_str),
            Some("node"),
            "index {i} is a node: {value}"
        );
        // M31: indices are enumerable — this is the flag
        // Playwright's `page.$$` needs (it drops every property
        // without `enumerable: true`).
        assert_eq!(
            prop.get("enumerable").and_then(Value::as_bool),
            Some(true),
            "index {i} is enumerable: {prop}"
        );
    }
    // M158: a `NodeList` has no own `length` (WebIDL §3.9.1 /
    // §3.9.6 — it lives on `NodeList.prototype`). The old test
    // asserted `length` value 3 + non-enumerable, which was
    // array behavior.
    assert!(
        by_name("length").is_none(),
        "NodeList has no own length: {props:?}"
    );
    let unknown = send_recv(
        &mut ws,
        5,
        "Runtime.getProperties",
        json!({ "objectId": "999999", "ownProperties": true }),
    )
    .await;
    assert!(
        unknown.get("error").is_some(),
        "stale objectId is an error: {unknown}"
    );
    server.shutdown();
}

/// `Runtime.getProperties` result as a property list (M31).
async fn get_properties_list(
    ws: &mut Ws,
    id: u64,
    object_id: &str,
    own: bool,
) -> Vec<Value> {
    let reply = send_recv(
        ws,
        id,
        "Runtime.getProperties",
        json!({ "objectId": object_id, "ownProperties": own }),
    )
    .await;
    reply
        .get("result")
        .and_then(|r| r.get("result"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("getProperties returns a result array: {reply}"))
        .to_vec()
}

/// Find a property by name in a `getProperties` result (M31).
fn prop_by_name<'a>(props: &'a [Value], name: &str) -> &'a Value {
    props
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("property {name} present: {props:?}"))
}

/// The `enumerable` flag of one property (M31).
fn enumerable_of(prop: &Value) -> bool {
    prop.get("enumerable")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| panic!("property carries enumerable: {prop}"))
}

#[tokio::test]
async fn get_properties_enumerable_plain_object() {
    // M31: plain object keys are enumerable.
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(&mut ws, 3, "({a: 1, b: 'x'})").await;
    let props = get_properties_list(&mut ws, 4, &object_id, true).await;
    assert!(enumerable_of(prop_by_name(&props, "a")), "a enumerable");
    assert!(enumerable_of(prop_by_name(&props, "b")), "b enumerable");
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_non_enumerable_define_property() {
    // M31: a `defineProperty` non-enumerable property reports
    // `false` — the proof this is not blanket-`true`.
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(
        &mut ws,
        3,
        "(() => { const o = {visible: 1}; Object.defineProperty(o, 'hidden', {value: 2, enumerable: false}); return o; })()",
    )
    .await;
    let props = get_properties_list(&mut ws, 4, &object_id, true).await;
    assert!(
        enumerable_of(prop_by_name(&props, "visible")),
        "visible enumerable"
    );
    assert!(
        !enumerable_of(prop_by_name(&props, "hidden")),
        "hidden NOT enumerable"
    );
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_array() {
    // M31: array indices enumerable, `length` not.
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(&mut ws, 3, "([10, 20])").await;
    let props = get_properties_list(&mut ws, 4, &object_id, true).await;
    assert!(enumerable_of(prop_by_name(&props, "0")), "index 0 enumerable");
    assert!(enumerable_of(prop_by_name(&props, "1")), "index 1 enumerable");
    assert!(
        !enumerable_of(prop_by_name(&props, "length")),
        "length NOT enumerable"
    );
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_inherited_enumerable() {
    // M31: with `ownProperties: false` an enumerable property
    // on the prototype reports `true`; with `true` it is absent.
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(
        &mut ws,
        3,
        "(() => { function F(){} F.prototype.inherited = 1; const o = new F(); o.own = 2; return o; })()",
    )
    .await;
    let props = get_properties_list(&mut ws, 4, &object_id, false).await;
    assert!(enumerable_of(prop_by_name(&props, "own")), "own enumerable");
    assert!(
        enumerable_of(prop_by_name(&props, "inherited")),
        "inherited enumerable (from prototype)"
    );
    let own_only = get_properties_list(&mut ws, 5, &object_id, true).await;
    assert!(
        own_only
            .iter()
            .all(|p| p.get("name").and_then(Value::as_str) != Some("inherited")),
        "inherited absent with ownProperties:true: {own_only:?}"
    );
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_inherited_non_enumerable() {
    // M31: enumerability is decided PER LINK — a
    // non-enumerable property on the prototype reports `false`,
    // not "all inherited are true".
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(
        &mut ws,
        3,
        "(() => { const p = {}; Object.defineProperty(p, 'secret', {value: 1, enumerable: false}); const o = Object.create(p); o.x = 1; return o; })()",
    )
    .await;
    let props = get_properties_list(&mut ws, 4, &object_id, false).await;
    assert!(enumerable_of(prop_by_name(&props, "x")), "x enumerable");
    assert!(
        !enumerable_of(prop_by_name(&props, "secret")),
        "secret NOT enumerable (non-enumerable on prototype)"
    );
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_getter() {
    // M31: an enumerable accessor property reports `true`.
    // The VALUE read (pre-existing M27 behaviour) DOES invoke
    // the getter — that is why `called` is asserted TRUE below
    // after the call. Only the ENUMERABLE step must not invoke
    // it; that separation is proven at the Rust level by
    // `enumerable_keys_does_not_invoke_getters` in
    // `crates/veyra-js/src/runtime.rs`, which calls the helper
    // directly (a CDP-level `called == false` assertion could
    // never separate the two steps).
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(
        &mut ws,
        3,
        "(() => { const o = {}; globalThis.__m31_called = false; Object.defineProperty(o, 'g', {get() { globalThis.__m31_called = true; return 1; }, enumerable: true}); return o; })()",
    )
    .await;
    let props = get_properties_list(&mut ws, 4, &object_id, true).await;
    let g = prop_by_name(&props, "g");
    assert!(enumerable_of(g), "accessor g enumerable");
    assert_eq!(
        g.get("value").and_then(|v| v.get("value")).and_then(Value::as_f64),
        Some(1.0),
        "accessor g value read: {g}"
    );
    let called = send_recv(
        &mut ws,
        5,
        "Runtime.evaluate",
        json!({ "expression": "globalThis.__m31_called", "returnByValue": true }),
    )
    .await;
    assert_eq!(
        called
            .get("result")
            .and_then(|r| r.get("result"))
            .and_then(|r| r.get("value"))
            .and_then(Value::as_bool),
        Some(true),
        "value read (M27) invokes the getter — enumerable step proof is the Rust unit test"
    );
    server.shutdown();
}

#[tokio::test]
async fn get_properties_enumerable_node_properties() {
    // M31 regression guard (M27), corrected M158:
    // node-valued properties keep `subtype: "node"` AND carry
    // `enumerable`. `document.body` has no own properties (DOM
    // wrappers carry none), so the node check runs on the
    // `querySelectorAll` result with `ownProperties: false`.
    // The handle used to be a plain array; since M158 it is a
    // static `NodeList`, so the old `length` (array own
    // property) and `map` (`Array.prototype`) assertions
    // asserted array behavior. The inherited-member intent is
    // now covered by `hasOwnProperty` (`Object.prototype`,
    // non-enumerable). Note `length` is NOT asserted here at
    // all: in Chrome it lives on `NodeList.prototype` and would
    // appear via the chain walk, but Veyra installs `length` /
    // `item` on the per-collection target, not the proto (Boa
    // 0.22.0 exposes no proxy-target accessor), so the walk
    // (proxy → empty proto → `Object.prototype`) does not
    // surface them — recorded as an M158 follow-up, not pinned
    // as if it were correct.
    let (mut server, mut ws) = dom_page().await;
    let body_id = eval_object_id(&mut ws, 3, "document.body").await;
    let body_props = get_properties_list(&mut ws, 4, &body_id, true).await;
    assert!(
        body_props
            .iter()
            .all(|p| p.get("enumerable").and_then(Value::as_bool).is_some()),
        "every body property carries enumerable: {body_props:?}"
    );
    let list_id = eval_object_id(&mut ws, 5, "document.querySelectorAll('li')").await;
    let props = get_properties_list(&mut ws, 6, &list_id, false).await;
    let first = prop_by_name(&props, "0");
    assert_eq!(
        first
            .get("value")
            .and_then(|v| v.get("subtype"))
            .and_then(Value::as_str),
        Some("node"),
        "index 0 is still a node: {first}"
    );
    assert!(enumerable_of(first), "index 0 enumerable");
    assert!(
        !enumerable_of(prop_by_name(&props, "hasOwnProperty")),
        "inherited Object.prototype.hasOwnProperty NOT enumerable"
    );
    server.shutdown();
}

#[tokio::test]
async fn runtime_release_object() {
    // M27 baseline: releasing a handle drops it from
    // `__veyra_refs` (a later getProperties fails); releasing
    // an unknown id is a no-op success.
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(&mut ws, 3, "document.getElementById('target')").await;
    let release = send_recv(
        &mut ws,
        4,
        "Runtime.releaseObject",
        json!({ "objectId": object_id }),
    )
    .await;
    assert!(
        release.get("result").is_some(),
        "releaseObject succeeds: {release}"
    );
    let stale = send_recv(
        &mut ws,
        5,
        "Runtime.getProperties",
        json!({ "objectId": object_id, "ownProperties": true }),
    )
    .await;
    assert!(
        stale.get("error").is_some(),
        "a released handle is stale: {stale}"
    );
    let unknown = send_recv(
        &mut ws,
        6,
        "Runtime.releaseObject",
        json!({ "objectId": "999999" }),
    )
    .await;
    assert!(
        unknown.get("result").is_some(),
        "releasing an unknown id is a no-op success: {unknown}"
    );
    server.shutdown();
}

#[tokio::test]
async fn dom_stack_regression_deep_literal() {
    // M27 prerequisite fix (engine thread stack 2 MiB → 64 MiB):
    // a deeply nested object literal must evaluate, and a
    // `callFunctionOn` carrying a deeply nested params object
    // must not overflow the engine thread's stack (this is the
    // exact shape of Playwright's `page.$` call that crashed
    // the M27 Gate 1 baseline).
    let (mut server, mut ws) = dom_page().await;
    let mut expr = "1".to_string();
    for _ in 0..100 {
        expr = format!("({{a:{expr}}})");
    }
    let deep = send_recv(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": expr }),
    )
    .await;
    assert!(
        deep.get("result").is_some(),
        "depth-100 object literal evaluates: {deep}"
    );
    let mut nested = json!(1);
    for _ in 0..100 {
        nested = json!({ "a": nested });
    }
    let call = send_recv(
        &mut ws,
        4,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "function(p) { return 1; }",
            "arguments": [{ "value": nested }],
        }),
    )
    .await;
    let value = call
        .get("result")
        .and_then(|r| r.get("result"))
        .and_then(|o| o.get("value"))
        .and_then(Value::as_f64)
        .unwrap_or_else(|| panic!("callFunctionOn with a depth-100 argument returns 1: {call}"));
    assert_eq!(value, 1.0);
    server.shutdown();
}

// --- M32: the engine thread ticks JS timers while a client waits ---

/// Evaluate `expr` with `returnByValue` and return the JSON value,
/// if the evaluation produced one. (M32 timer-test helper.)
async fn eval_value(ws: &mut Ws, id: u64, expr: &str) -> Option<Value> {
    let r = send_recv(
        ws,
        id,
        "Runtime.evaluate",
        json!({ "expression": expr, "returnByValue": true }),
    )
    .await;
    r.get("result")
        .and_then(|o| o.get("result"))
        .and_then(|o| o.get("value"))
        .cloned()
}

/// Navigate the blank tab to a local fixture. (M32 timer-test
/// helper; mirrors `screenshot_content_via_raw_cdp`.)
async fn navigate_timer_fixture(ws: &mut Ws, body: &str) {
    let fixture_port = fixture_server_body(body);
    let _ = send_recv(ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(
        nav.get("result").is_some(),
        "Page.navigate to the timer fixture succeeds: {nav}"
    );
}

#[tokio::test]
async fn timer_tick_set_timeout_fires() {
    // The M31 Gate 1 failure, as a Rust test: `#late` is added by
    // a setTimeout(300). Without the M32 ticker this poll NEVER
    // turns true — that is the proof. No "not before 250 ms"
    // assertion: that would be a timing flake.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    navigate_timer_fixture(
        &mut ws,
        "<!doctype html><title>Timer Fixture</title><body><script>setTimeout(function(){ var d = document.createElement(\"div\"); d.id = \"late\"; d.textContent = \"Late text\"; document.body.appendChild(d); }, 300);</script></body>",
    )
    .await;
    let mut id = 10u64;
    let mut late = false;
    for _ in 0..20 {
        id += 1;
        if eval_value(&mut ws, id, "!!document.getElementById('late')").await
            == Some(Value::Bool(true))
        {
            late = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(late, "#late appears within 2 s of wall-clock waiting");
    server.shutdown();
}

#[tokio::test]
async fn timer_tick_set_interval_repeats() {
    // A 100 ms interval must keep firing between evaluates — the
    // counter read twice ~300 ms apart must RISE. (This is also
    // the interval-reschedule proof, so no separate engine-level
    // test is added for plan §3 item 5.)
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    navigate_timer_fixture(
        &mut ws,
        "<!doctype html><title>Interval Fixture</title><body><script>window.__n = 0; setInterval(function(){ window.__n++; }, 100);</script></body>",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let n1 = eval_value(&mut ws, 10, "window.__n")
        .await
        .and_then(|v| v.as_f64())
        .expect("first counter read");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let n2 = eval_value(&mut ws, 11, "window.__n")
        .await
        .and_then(|v| v.as_f64())
        .expect("second counter read");
    assert!(n1 >= 1.0, "interval fired at least once in ~350 ms (n1={n1})");
    assert!(n2 > n1, "interval keeps firing between polls (n1={n1}, n2={n2})");
    server.shutdown();
}

#[tokio::test]
async fn timer_tick_clear_timeout_prevents() {
    // A timeout cleared before it falls due must never fire, even
    // though the ticker runs the whole time.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    navigate_timer_fixture(
        &mut ws,
        "<!doctype html><title>Clear Fixture</title><body><script>window.__fired = false; var t = setTimeout(function(){ window.__fired = true; }, 100); clearTimeout(t);</script></body>",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let fired = eval_value(&mut ws, 10, "window.__fired").await;
    assert_eq!(
        fired,
        Some(Value::Bool(false)),
        "cleared timeout never fires: {fired:?}"
    );
    server.shutdown();
}

#[tokio::test]
async fn timer_tick_throwing_callback_survives() {
    // A throwing timer callback must not kill the engine: a later
    // evaluate still runs, and an interval scheduled next to it
    // keeps firing. There is no CDP surface for a timer script
    // error (no Runtime.exceptionThrown event), so survival + the
    // other timer is the observable proof.
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    navigate_timer_fixture(
        &mut ws,
        "<!doctype html><title>Throw Fixture</title><body><script>window.__n = 0; setTimeout(function(){ throw new Error(\"boom\"); }, 100); setInterval(function(){ window.__n++; }, 100);</script></body>",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let sum = eval_value(&mut ws, 10, "1+1")
        .await
        .and_then(|v| v.as_f64())
        .expect("evaluate still works after a throwing timer");
    assert_eq!(sum, 2.0, "engine survives a throwing timer callback");
    let n = eval_value(&mut ws, 11, "window.__n")
        .await
        .and_then(|v| v.as_f64())
        .expect("interval counter read");
    assert!(
        n >= 2.0,
        "the interval next to a throwing timer keeps firing (n={n})"
    );
    server.shutdown();
}

/// Resolve `expr` (an element) to its objectId, then call
/// `this.getBoundingClientRect()` on it with `returnByValue` and
/// return the serialized rect object. (M35 helper.)
async fn rect_of(ws: &mut Ws, id: u64, expr: &str) -> Value {
    let object_id = eval_object_id(ws, id, expr).await;
    let r = send_recv(
        ws,
        id + 1,
        "Runtime.callFunctionOn",
        json!({
            "functionDeclaration": "(function() { return this.getBoundingClientRect(); })",
            "objectId": object_id,
            "returnByValue": true,
        }),
    )
    .await;
    r.get("result")
        .and_then(|o| o.get("result"))
        .and_then(|o| o.get("value"))
        .cloned()
        .unwrap_or_else(|| panic!("callFunctionOn rect returns a value: {r}"))
}

#[tokio::test]
async fn rect_target_border_box() {
    // M35: `#target` in the DOM fixture is 200x100 content +
    // 10px padding + 5px border + 20px margin, body margin 0 —
    // so the BORDER box is (20, 20, 230, 130): the margin puts
    // the origin at 20,20 (M27's content quad was 35,35: 20
    // margin + 5 border + 10 padding), and the size is
    // 200+2*10+2*5 = 230 by 100+2*10+2*5 = 130.
    let (mut server, mut ws) = dom_page().await;
    let rect = rect_of(&mut ws, 10, "document.getElementById('target')").await;
    assert_eq!(
        rect,
        json!({ "x": 20.0, "y": 20.0, "width": 230.0, "height": 130.0, "top": 20.0, "left": 20.0, "right": 250.0, "bottom": 150.0 }),
        "target border box: {rect}"
    );
    server.shutdown();
}

#[tokio::test]
async fn rect_hidden_is_all_zeros() {
    // M35: `display:none` has no layout box — all zeros, which
    // is Chrome's behaviour (not a lie about the position).
    let (mut server, mut ws) = dom_page().await;
    let rect = rect_of(&mut ws, 10, "document.getElementById('hidden')").await;
    assert_eq!(
        rect,
        json!({ "x": 0.0, "y": 0.0, "width": 0.0, "height": 0.0, "top": 0.0, "left": 0.0, "right": 0.0, "bottom": 0.0 }),
        "hidden rect: {rect}"
    );
    server.shutdown();
}

#[tokio::test]
async fn rect_inline_span_is_union_of_fragments() {
    // M35: an inline element's rect is the UNION of all its
    // line fragments (Chrome's behaviour), not the first
    // fragment (M27's `DOM.getBoxModel` approximation). The
    // union is computed here from `DOM.getContentQuads` itself
    // (60 word fragments over 4 lines), so no magic numbers:
    // the rect must equal the quads' bounding box.
    let (mut server, mut ws) = dom_page().await;
    let span_id = eval_object_id(&mut ws, 10, "document.querySelector('.inline')").await;
    let reply = send_recv(
        &mut ws,
        11,
        "DOM.getContentQuads",
        json!({ "objectId": span_id }),
    )
    .await;
    let quads = reply
        .get("result")
        .and_then(|r| r.get("quads"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("span getContentQuads returns quads: {reply}"));
    assert!(!quads.is_empty(), "the span has fragments: {reply}");
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for q in quads {
        let qq = quad(q);
        // Quad order: TL, TR, BR, BL.
        min_x = min_x.min(qq[0]);
        min_y = min_y.min(qq[1]);
        max_x = max_x.max(qq[2]);
        max_y = max_y.max(qq[5]);
    }
    let rect = rect_of(&mut ws, 12, "document.querySelector('.inline')").await;
    let num = |k: &str| rect.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
    // f32 layout values, so compare with tolerance.
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(
        close(num("x"), min_x)
            && close(num("y"), min_y)
            && close(num("width"), max_x - min_x)
            && close(num("height"), max_y - min_y)
            && close(num("right"), max_x)
            && close(num("bottom"), max_y),
        "span rect is the union of its fragments: rect={rect}, union=({min_x},{min_y},{max_x},{max_y})"
    );
    server.shutdown();
}

// --- M37: `Input.dispatchMouseEvent` ------------------------------------
// `#target` in the DOM fixture is a 200×100 div (border box
// (20, 20, 230, 130), body margin 0), so its centre is
// (135, 85) — the point every test below clicks.

/// Install click / dblclick / mousemove counters on `#target`
/// and return the centre point (135, 85).
async fn click_counters(ws: &mut Ws, id: u64) {
    let _ = eval_value(
        ws,
        id,
        "window.__clicks = 0; window.__dbl = 0; window.__moves = 0; window.__last = null; \
         document.getElementById('target').addEventListener('click', (e) => { window.__clicks += 1; window.__last = { x: e.clientX, y: e.clientY, button: e.button, detail: e.detail }; }); \
         document.getElementById('target').addEventListener('dblclick', () => { window.__dbl += 1; }); \
         document.getElementById('target').addEventListener('mousemove', () => { window.__moves += 1; });",
    )
    .await;
}

async fn dispatch_mouse(ws: &mut Ws, id: u64, params: Value) -> Value {
    send_recv(ws, id, "Input.dispatchMouseEvent", params).await
}

#[tokio::test]
async fn input_dispatch_mouse_event_click() {
    // move → press → release on the centre of `#target` runs
    // the `click` listener once, with the point, the left
    // button and `detail` 1 — the full CDP path the driver
    // uses for `page.mouse.click`.
    let (mut server, mut ws) = dom_page().await;
    click_counters(&mut ws, 10).await;
    let moved = dispatch_mouse(
        &mut ws,
        11,
        json!({ "type": "mouseMoved", "x": 135.0, "y": 85.0 }),
    )
    .await;
    assert!(moved.get("result").is_some(), "mouseMoved succeeds: {moved}");
    let pressed = dispatch_mouse(
        &mut ws,
        12,
        json!({ "type": "mousePressed", "x": 135.0, "y": 85.0, "button": "left", "buttons": 1, "clickCount": 1 }),
    )
    .await;
    assert!(pressed.get("result").is_some(), "mousePressed succeeds: {pressed}");
    let released = dispatch_mouse(
        &mut ws,
        13,
        json!({ "type": "mouseReleased", "x": 135.0, "y": 85.0, "button": "left", "buttons": 0, "clickCount": 1 }),
    )
    .await;
    assert!(released.get("result").is_some(), "mouseReleased succeeds: {released}");
    let clicks = eval_value(&mut ws, 14, "window.__clicks")
        .await
        .and_then(|v| v.as_f64())
        .expect("counter reads back");
    assert_eq!(clicks, 1.0, "one click dispatched");
    let moves = eval_value(&mut ws, 15, "window.__moves")
        .await
        .and_then(|v| v.as_f64())
        .expect("moves counter reads back");
    assert_eq!(moves, 1.0, "one mousemove dispatched");
    let last = eval_value(&mut ws, 16, "window.__last")
        .await
        .expect("last event reads back");
    assert_eq!(
        last,
        json!({ "x": 135.0, "y": 85.0, "button": 0.0, "detail": 1.0 }),
        "the listener saw the point, the left button and detail 1: {last}"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_mouse_event_dblclick() {
    // `clickCount: 2` on the release dispatches `click` AND
    // `dblclick` (Chrome's behaviour for the second
    // press/release).
    let (mut server, mut ws) = dom_page().await;
    click_counters(&mut ws, 10).await;
    let pressed = dispatch_mouse(
        &mut ws,
        11,
        json!({ "type": "mousePressed", "x": 135.0, "y": 85.0, "button": "left", "buttons": 1, "clickCount": 2 }),
    )
    .await;
    assert!(pressed.get("result").is_some(), "mousePressed succeeds: {pressed}");
    let released = dispatch_mouse(
        &mut ws,
        12,
        json!({ "type": "mouseReleased", "x": 135.0, "y": 85.0, "button": "left", "buttons": 0, "clickCount": 2 }),
    )
    .await;
    assert!(released.get("result").is_some(), "mouseReleased succeeds: {released}");
    let clicks = eval_value(&mut ws, 13, "window.__clicks")
        .await
        .and_then(|v| v.as_f64())
        .expect("counter reads back");
    assert_eq!(clicks, 1.0, "one click dispatched");
    let dbl = eval_value(&mut ws, 14, "window.__dbl")
        .await
        .and_then(|v| v.as_f64())
        .expect("dbl counter reads back");
    assert_eq!(dbl, 1.0, "one dblclick dispatched for clickCount 2");
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_mouse_event_empty_point_is_noop() {
    // A point with no hit target (outside the 800×600
    // viewport) dispatches nothing and still succeeds.
    let (mut server, mut ws) = dom_page().await;
    click_counters(&mut ws, 10).await;
    let released = dispatch_mouse(
        &mut ws,
        11,
        json!({ "type": "mouseReleased", "x": 900.0, "y": 85.0, "button": "left", "buttons": 0, "clickCount": 1 }),
    )
    .await;
    assert!(released.get("result").is_some(), "empty point succeeds: {released}");
    let clicks = eval_value(&mut ws, 12, "window.__clicks")
        .await
        .and_then(|v| v.as_f64())
        .expect("counter reads back");
    assert_eq!(clicks, 0.0, "no click dispatched for an empty point");
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_mouse_event_wheel_succeeds() {
    // `mouseWheel` is real since M88: it succeeds, and the
    // point (135, 85) is over #target (not scrollable), so the
    // walk reaches the document — which IS scrollable on this
    // ~700px fixture in a 600px viewport — and scrolls it by
    // exactly the delta. The container-wheel scroll is proven
    // by Gate 1 `cdp-scroll.mjs` group 6.
    let (mut server, mut ws) = dom_page().await;
    let reply = dispatch_mouse(
        &mut ws,
        10,
        json!({ "type": "mouseWheel", "x": 135.0, "y": 85.0, "deltaY": 120.0 }),
    )
    .await;
    assert!(reply.get("result").is_some(), "mouseWheel succeeds: {reply}");
    let y = eval_value(&mut ws, 11, "window.scrollY").await;
    assert_eq!(y, Some(json!(120.0)), "the document scrolled by the delta: {y:?}");
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_mouse_event_unknown_type_is_error() {
    let (mut server, mut ws) = dom_page().await;
    let reply = dispatch_mouse(
        &mut ws,
        10,
        json!({ "type": "mouseTeleport", "x": 135.0, "y": 85.0 }),
    )
    .await;
    assert!(
        cdp_error(&reply).contains("unknown mouse event type"),
        "unknown type errors: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_mouse_event_back_button_is_error() {
    // `back` / `forward` buttons are an honest error (no
    // navigation history in Veyra).
    let (mut server, mut ws) = dom_page().await;
    let reply = dispatch_mouse(
        &mut ws,
        10,
        json!({ "type": "mousePressed", "x": 135.0, "y": 85.0, "button": "back" }),
    )
    .await;
    assert_eq!(cdp_error(&reply), "unsupported operation", "{reply}");
    server.shutdown();
}

#[tokio::test]
async fn dom_scroll_into_view_if_needed_ok() {
    // M88: on a node WITH a layout box it succeeds — and the
    // scroll actually happens: #deep below the fold of its
    // 200px scroller lands on the clip bottom (scrollTop 400).
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("deep")).expect("#deep in the tree");
    let backend = target
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .expect("#deep has a backendNodeId");
    let reply = send_recv(
        &mut ws,
        10,
        "DOM.scrollIntoViewIfNeeded",
        json!({ "backendNodeId": backend }),
    )
    .await;
    assert!(reply.get("result").is_some(), "scrollIntoViewIfNeeded succeeds: {reply}");
    let scrolled = eval_value(&mut ws, 11, "document.getElementById('scroller').scrollTop").await;
    assert_eq!(
        scrolled,
        Some(json!(400.0)),
        "#deep scrolled into view: scroller scrollTop is 400, got {scrolled:?}"
    );
    server.shutdown();
}

// --- M38: `Input.dispatchKeyEvent` / `Input.insertText` + resolveNode fix ---

fn keyboard_fixture_html() -> String {
    "<!doctype html><title>Veyra Keyboard Fixture</title><body style=\"margin:0\">\
     <input id=\"name\" value=\"Elfan\"><textarea id=\"bio\">hello</textarea><input id=\"num\" type=\"number\" value=\"25\">\
     <button id=\"btn\" style=\"width:200px;height:100px\">Go</button>\
     <script>\
     window.__events = [];\
     function log(e) { window.__events.push(e.type + ':' + (e.data === null || e.data === undefined ? '' : e.data) + ':' + (e.inputType || '')); }\
     const name = document.getElementById('name');\
     name.addEventListener('keydown', e => window.__events.push('keydown:' + e.key + ':' + e.keyCode));\
     name.addEventListener('keypress', e => window.__events.push('keypress:' + e.key + ':' + e.charCode));\
     name.addEventListener('beforeinput', log);\
     name.addEventListener('input', log);\
     name.addEventListener('keyup', e => window.__events.push('keyup:' + e.key + ':' + e.keyCode));\
     </script></body>"
        .to_string()
}

/// A page session navigated to the keyboard fixture (same shape
/// as `dom_page()`).
async fn keyboard_page() -> (DevToolsServer, Ws) {
    let fixture_port = fixture_server_body(&keyboard_fixture_html());
    let server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let nav = send_recv(
        &mut ws,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(
        nav.get("result").is_some(),
        "navigate to the keyboard fixture succeeds: {nav}"
    );
    (server, ws)
}

async fn dispatch_key(ws: &mut Ws, id: u64, params: Value) -> Value {
    send_recv(ws, id, "Input.dispatchKeyEvent", params).await
}

async fn insert_text(ws: &mut Ws, id: u64, text: &str) -> Value {
    send_recv(ws, id, "Input.insertText", json!({ "text": text })).await
}

async fn keyboard_events(ws: &mut Ws, id: u64) -> String {
    eval_value(ws, id, "window.__events.join('|')")
        .await
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("event log reads back")
}

#[tokio::test]
async fn input_dispatch_key_event_types_char() {
    // The full CDP path the driver uses for `locator.type`:
    // focus (via evaluate, as the driver does through
    // `focusNode`), caret to 0, keyDown '!' (Shift+1:
    // modifiers 8, vk 49) → '!Elfan', then keyUp.
    let (mut server, mut ws) = keyboard_page().await;
    let _ = eval_value(&mut ws, 10, "document.getElementById('name').focus();").await;
    let _ = eval_value(
        &mut ws,
        11,
        "document.getElementById('name').setSelectionRange(0, 0);",
    )
    .await;
    let down = dispatch_key(
        &mut ws,
        12,
        json!({ "type": "keyDown", "key": "!", "code": "Digit1", "text": "!", "windowsVirtualKeyCode": 49, "modifiers": 8 }),
    )
    .await;
    assert!(down.get("result").is_some(), "keyDown succeeds: {down}");
    let up = dispatch_key(
        &mut ws,
        13,
        json!({ "type": "keyUp", "key": "!", "code": "Digit1", "windowsVirtualKeyCode": 49, "modifiers": 8 }),
    )
    .await;
    assert!(up.get("result").is_some(), "keyUp succeeds: {up}");
    let value = eval_value(&mut ws, 14, "document.getElementById('name').value")
        .await
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("value reads back");
    assert_eq!(value, "!Elfan", "the char is inserted at the caret (0)");
    assert_eq!(
        keyboard_events(&mut ws, 15).await,
        "keydown:!:49|keypress:!:33|beforeinput:!:insertText|input:!:insertText|keyup:!:49"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_insert_text_replaces_selection() {
    // `Input.insertText` replaces the selection through
    // `beforeinput` + `input` — the path the driver uses for
    // `locator.fill` after `selectText`.
    let (mut server, mut ws) = keyboard_page().await;
    let _ = eval_value(&mut ws, 10, "document.getElementById('name').focus();").await;
    let _ = eval_value(&mut ws, 11, "document.getElementById('name').select();").await;
    let reply = insert_text(&mut ws, 12, "X").await;
    assert!(reply.get("result").is_some(), "insertText succeeds: {reply}");
    let value = eval_value(&mut ws, 13, "document.getElementById('name').value")
        .await
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("value reads back");
    assert_eq!(value, "X");
    assert_eq!(
        keyboard_events(&mut ws, 14).await,
        "beforeinput:X:insertText|input:X:insertText"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_key_event_backspace_deletes() {
    let (mut server, mut ws) = keyboard_page().await;
    let _ = eval_value(&mut ws, 10, "document.getElementById('name').focus();").await;
    let _ = eval_value(
        &mut ws,
        11,
        "document.getElementById('name').setSelectionRange(3, 3);",
    )
    .await;
    let down = dispatch_key(
        &mut ws,
        12,
        json!({ "type": "keyDown", "key": "Backspace", "code": "Backspace", "windowsVirtualKeyCode": 8 }),
    )
    .await;
    assert!(down.get("result").is_some(), "keyDown succeeds: {down}");
    let value = eval_value(&mut ws, 13, "document.getElementById('name').value")
        .await
        .and_then(|v| v.as_str().map(str::to_string))
        .expect("value reads back");
    assert_eq!(value, "Elan", "Backspace deletes the char before the caret");
    assert_eq!(
        keyboard_events(&mut ws, 14).await,
        "keydown:Backspace:8|beforeinput::deleteContentBackward|input::deleteContentBackward"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_key_event_unknown_type_errors() {
    let (mut server, mut ws) = keyboard_page().await;
    let reply = dispatch_key(&mut ws, 10, json!({ "type": "keyHold", "key": "a" })).await;
    assert!(
        cdp_error(&reply).contains("unknown key event type"),
        "unknown type is an error, never a silent no-op: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_insert_text_requires_text() {
    let (mut server, mut ws) = keyboard_page().await;
    let reply = send_recv(&mut ws, 10, "Input.insertText", json!({})).await;
    assert!(
        cdp_error(&reply).contains("text must be a string"),
        "missing text is an error: {reply}"
    );
    server.shutdown();
}

// --- M38: `DOM.resolveNode` by objectId (the M37 §7 bug) ---

#[tokio::test]
async fn dom_resolve_node_by_object_id() {
    // Before the fix the server arm discarded the objectId, so
    // resolving by objectId alone errored with "no nodeId,
    // backendNodeId or objectId given" — even though the engine
    // already supported it (`dom_resolve_target`).
    let (mut server, mut ws) = dom_page().await;
    let object_id = eval_object_id(&mut ws, 3, "document.getElementById('target')").await;
    let reply = send_recv(
        &mut ws,
        4,
        "DOM.resolveNode",
        json!({ "objectId": object_id }),
    )
    .await;
    let object = reply
        .get("result")
        .and_then(|r| r.get("object"))
        .unwrap_or_else(|| panic!("resolveNode by objectId returns an object: {reply}"));
    assert_eq!(object.get("subtype").and_then(Value::as_str), Some("node"));
    let resolved_id = object
        .get("objectId")
        .and_then(Value::as_str)
        .expect("resolved object has an objectId")
        .to_string();
    // The resolved handle really is #target: its box model is
    // the 230×130 border box (M34's fixture numbers).
    let model = send_recv(
        &mut ws,
        5,
        "DOM.getBoxModel",
        json!({ "objectId": resolved_id }),
    )
    .await;
    let width = model
        .get("result")
        .and_then(|r| r.get("model"))
        .and_then(|m| m.get("width"))
        .and_then(Value::as_f64)
        .unwrap_or_else(|| panic!("getBoxModel on the resolved handle returns a model: {model}"));
    assert_eq!(width, 230.0, "the resolved handle is #target: {model}");
    server.shutdown();
}

// --- M38: UA sheet `button { display: inline-block; }` ---

#[tokio::test]
async fn ua_sheet_bare_button_has_size() {
    // A bare `<button style="width:200px;height:100px">` (no
    // author `display` rule) gets the 200×100 box from the UA
    // sheet — the M37 §7 bug, where it laid out as
    // `display: inline` and ignored its size.
    let (mut server, mut ws) = keyboard_page().await;
    let rect = eval_value(
        &mut ws,
        10,
        "document.getElementById('btn').getBoundingClientRect()",
    )
    .await
    .expect("rect reads back");
    let width = rect
        .get("width")
        .and_then(Value::as_f64)
        .expect("rect has a width");
    let height = rect
        .get("height")
        .and_then(Value::as_f64)
        .expect("rect has a height");
    assert_eq!(width, 200.0, "bare button width applies: {rect}");
    assert_eq!(height, 100.0, "bare button height applies: {rect}");
    server.shutdown();
}

// --- M39: CDP Network domain ---

#[tokio::test]
async fn network_events_triplet_and_get_response_body() {
    // `Network.enable` → navigate → the document + subresource
    // triplets arrive (document first, requestId == loaderId),
    // and `Network.getResponseBody` returns the retained bodies.
    let fixture_port = network_fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let enable = send_recv(&mut ws, 2, "Network.enable", json!({})).await;
    assert!(enable.get("result").is_some(), "Network.enable replies {{}}: {enable}");
    let (nav, events) = send_collect_navigation(
        &mut ws,
        3,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let loader_id = nav["result"]["loaderId"]
        .as_str()
        .expect("navigate returns a loaderId")
        .to_string();
    let network: Vec<&Value> = events
        .iter()
        .filter(|e| {
            e.get("method")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("Network."))
        })
        .collect();
    // Document triplet + stylesheet triplet + script triplet.
    assert_eq!(network.len(), 9, "network events: {network:?}");
    let methods: Vec<&str> = network
        .iter()
        .map(|e| e["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "Network.requestWillBeSent",
            "Network.responseReceived",
            "Network.loadingFinished",
            "Network.requestWillBeSent",
            "Network.responseReceived",
            "Network.loadingFinished",
            "Network.requestWillBeSent",
            "Network.responseReceived",
            "Network.loadingFinished",
        ],
        "triplets in order: {methods:?}"
    );
    let doc_rws = &network[0]["params"];
    assert_eq!(doc_rws["requestId"], loader_id);
    assert_eq!(doc_rws["loaderId"], loader_id);
    assert_eq!(doc_rws["type"], "Document");
    assert_eq!(doc_rws["request"]["url"], format!("http://127.0.0.1:{fixture_port}/"));
    assert_eq!(network[1]["params"]["response"]["status"], 200);
    // Subresource types, in load order.
    assert_eq!(network[3]["params"]["type"], "Stylesheet");
    assert_eq!(network[6]["params"]["type"], "Script");
    // Real headers on the document response, not `{}`.
    assert!(network[1]["params"]["response"]["headers"]["content-type"]
        .as_str()
        .unwrap()
        .contains("text/html"));
    // getResponseBody: document contains the marker.
    let body = send_recv(
        &mut ws,
        4,
        "Network.getResponseBody",
        json!({ "requestId": loader_id }),
    )
    .await;
    let body_text = body["result"]["body"].as_str().expect("body is a string");
    assert!(body_text.contains("NETWORK-FIXTURE-MARKER"), "body: {body_text}");
    assert_eq!(body["result"]["base64Encoded"], false);
    // getResponseBody: the stylesheet.
    let css_id = network[3]["params"]["requestId"]
        .as_str()
        .expect("stylesheet has a requestId");
    let css = send_recv(
        &mut ws,
        5,
        "Network.getResponseBody",
        json!({ "requestId": css_id }),
    )
    .await;
    assert!(
        css["result"]["body"]
            .as_str()
            .unwrap()
            .contains("rgb(1, 2, 3)"),
        "css body: {css}"
    );
    server.shutdown();
}

#[tokio::test]
async fn network_disable_stops_events() {
    // Events flow while Network is enabled, and stop the moment
    // it is disabled — a session that never enabled Network sees
    // none of them. (`Page.loadEventFired` still arrives: the
    // navigation itself is unaffected.)
    let fixture_port = network_fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let _ = send_recv(&mut ws, 2, "Network.enable", json!({})).await;
    let (nav, events) = send_collect_navigation(
        &mut ws,
        3,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "first navigate succeeds: {nav}");
    assert!(
        events.iter().any(|e| e
            .get("method")
            .and_then(Value::as_str)
            .is_some_and(|m| m.starts_with("Network."))),
        "network events arrive while enabled: {events:?}"
    );
    let disable = send_recv(&mut ws, 4, "Network.disable", json!({})).await;
    assert!(disable.get("result").is_some(), "Network.disable replies {{}}: {disable}");
    let (nav2, events2) = send_collect_navigation(
        &mut ws,
        5,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav2.get("result").is_some(), "second navigate succeeds: {nav2}");
    assert!(
        events2.iter().all(|e| !e
            .get("method")
            .and_then(Value::as_str)
            .is_some_and(|m| m.starts_with("Network."))),
        "no network events after disable: {events2:?}"
    );
    server.shutdown();
}

#[tokio::test]
async fn network_get_response_body_unknown_id_errors() {
    // An unknown request id is an honest error, not an empty body.
    let fixture_port = network_fixture_server();
    let mut server = start_server();
    let (mut ws, _) = page_session(&server).await;
    let _ = send_recv(&mut ws, 1, "Page.enable", json!({})).await;
    let _ = send_recv(&mut ws, 2, "Network.enable", json!({})).await;
    let (nav, _) = send_collect_navigation(
        &mut ws,
        3,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    let r = send_recv(
        &mut ws,
        4,
        "Network.getResponseBody",
        json!({ "requestId": "req-999999" }),
    )
    .await;
    let message = r["error"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("unknown request id"),
        "unknown id errors honestly: {r}"
    );
    server.shutdown();
}

// ---------------------------------------------------------------------------
// Touch (M40)
// ---------------------------------------------------------------------------

/// Install touch + click counters on `#target` (centre (135,85)
/// in the DOM fixture): `__ts` / `__te` / `__tc` / `__clicks`,
/// plus `__last` with the first `touches[0]` seen.
async fn touch_counters(ws: &mut Ws, id: u64) {
    let _ = eval_value(
        ws,
        id,
        "window.__ts = 0; window.__te = 0; window.__tc = 0; window.__clicks = 0; window.__last = null; \
         document.getElementById('target').addEventListener('touchstart', (e) => { window.__ts += 1; window.__last = { x: e.touches[0].clientX, y: e.touches[0].clientY, id: e.touches[0].identifier }; }); \
         document.getElementById('target').addEventListener('touchend', () => { window.__te += 1; }); \
         document.getElementById('target').addEventListener('touchcancel', () => { window.__tc += 1; }); \
         document.getElementById('target').addEventListener('click', () => { window.__clicks += 1; });",
    )
    .await;
}

async fn dispatch_touch(ws: &mut Ws, id: u64, params: Value) -> Value {
    send_recv(ws, id, "Input.dispatchTouchEvent", params).await
}

#[tokio::test]
async fn input_dispatch_touch_event_tap() {
    // The exact shape the driver sends: `touchStart` with
    // touchPoints of ONLY `{x, y}`, then `touchEnd` with an
    // EMPTY `touchPoints`. Both must succeed; the tap fires
    // `touchstart` + `touchend` on `#target` and exactly one
    // compatibility `click` (mouse compat, M40 §3.2).
    let (mut server, mut ws) = dom_page().await;
    touch_counters(&mut ws, 10).await;
    let start = dispatch_touch(
        &mut ws,
        11,
        json!({ "type": "touchStart", "touchPoints": [{ "x": 135.0, "y": 85.0 }] }),
    )
    .await;
    assert!(start.get("result").is_some(), "touchStart succeeds: {start}");
    let end = dispatch_touch(&mut ws, 12, json!({ "type": "touchEnd", "touchPoints": [] })).await;
    assert!(end.get("result").is_some(), "touchEnd succeeds: {end}");
    assert_eq!(
        eval_value(&mut ws, 13, "window.__ts").await,
        Some(json!(1.0)),
        "one touchstart"
    );
    assert_eq!(
        eval_value(&mut ws, 14, "window.__te").await,
        Some(json!(1.0)),
        "one touchend"
    );
    assert_eq!(
        eval_value(&mut ws, 15, "window.__clicks").await,
        Some(json!(1.0)),
        "one compatibility click"
    );
    assert_eq!(
        eval_value(&mut ws, 16, "window.__last.x").await,
        Some(json!(135.0)),
        "touches[0].clientX is the tapped point"
    );
    assert_eq!(
        eval_value(&mut ws, 17, "window.__last.y").await,
        Some(json!(85.0)),
        "touches[0].clientY is the tapped point"
    );
    assert_eq!(
        eval_value(&mut ws, 18, "window.__last.id").await,
        Some(json!(0.0)),
        "the driver-sent point defaults to id 0"
    );
    server.shutdown();
}

#[tokio::test]
async fn input_dispatch_touch_event_unknown_type_errors() {
    // An unknown `type` is an honest error (the engine takes a
    // typed enum, so this is the only place the check can live
    // — the plan §4 engine-test line for it belongs here).
    let (mut server, mut ws) = dom_page().await;
    let r = dispatch_touch(
        &mut ws,
        10,
        json!({ "type": "touchHover", "touchPoints": [{ "x": 135.0, "y": 85.0 }] }),
    )
    .await;
    let message = cdp_error(&r);
    assert!(
        message.contains("unknown touch event type"),
        "unknown type errors honestly: {r}"
    );
    server.shutdown();
}

#[tokio::test]
async fn emulation_set_touch_emulation_enabled() {
    // `enabled: true` now SUCCEEDS (before M40 it errored) and
    // drives `navigator.maxTouchPoints`: 1 by default, N when
    // given, back to 0 when disabled.
    let (mut server, mut ws) = dom_page().await;
    assert_eq!(
        eval_value(&mut ws, 10, "navigator.maxTouchPoints").await,
        Some(json!(0.0)),
        "touch emulation off by default"
    );
    let on = send_recv(
        &mut ws,
        11,
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true }),
    )
    .await;
    assert!(on.get("result").is_some(), "enabled:true succeeds: {on}");
    assert_eq!(
        eval_value(&mut ws, 12, "navigator.maxTouchPoints").await,
        Some(json!(1.0)),
        "enabled without a value means 1"
    );
    let five = send_recv(
        &mut ws,
        13,
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true, "maxTouchPoints": 5 }),
    )
    .await;
    assert!(five.get("result").is_some(), "explicit 5 succeeds: {five}");
    assert_eq!(
        eval_value(&mut ws, 14, "navigator.maxTouchPoints").await,
        Some(json!(5.0)),
        "explicit maxTouchPoints is stored"
    );
    let off = send_recv(
        &mut ws,
        15,
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": false }),
    )
    .await;
    assert!(off.get("result").is_some(), "enabled:false succeeds: {off}");
    assert_eq!(
        eval_value(&mut ws, 16, "navigator.maxTouchPoints").await,
        Some(json!(0.0)),
        "disabled means 0"
    );
    server.shutdown();
}

// ---------------------------------------------------------------------------
// Browser contexts (M40 — the `hasTouch` prerequisite)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn target_create_browser_context_and_dispose() {
    // `Target.createBrowserContext` mints a real id; the new
    // context lists in `getBrowserContexts`; a target created
    // under it reports that id in `getTargetInfo`; disposing
    // closes its targets and forgets the id; disposing again
    // is an honest error.
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let created = send_recv(&mut ws, 1, "Target.createBrowserContext", json!({})).await;
    let context_id = created
        .get("result")
        .and_then(|r| r.get("browserContextId"))
        .and_then(Value::as_str)
        .expect("createBrowserContext returns a browserContextId")
        .to_string();
    assert!(
        context_id.starts_with("ctx-"),
        "context id is a minted ctx-N id: {context_id}"
    );
    let listed = send_recv(&mut ws, 2, "Target.getBrowserContexts", json!({})).await;
    let ids = listed
        .get("result")
        .and_then(|r| r.get("browserContextIds"))
        .and_then(Value::as_array)
        .expect("getBrowserContexts returns ids");
    assert!(
        ids.iter().any(|v| v.as_str() == Some("default"))
            && ids.iter().any(|v| v.as_str() == Some(context_id.as_str())),
        "both contexts list: {listed}"
    );
    let target = send_recv(
        &mut ws,
        3,
        "Target.createTarget",
        json!({ "url": "about:blank", "browserContextId": context_id }),
    )
    .await;
    let target_id = target
        .get("result")
        .and_then(|r| r.get("targetId"))
        .and_then(Value::as_str)
        .expect("createTarget in the context returns a targetId")
        .to_string();
    let info = send_recv(
        &mut ws,
        4,
        "Target.getTargetInfo",
        json!({ "targetId": target_id }),
    )
    .await;
    assert_eq!(
        info.get("result")
            .and_then(|r| r.get("targetInfo"))
            .and_then(|t| t.get("browserContextId"))
            .and_then(Value::as_str),
        Some(context_id.as_str()),
        "the new target reports the created context: {info}"
    );
    let disposed = send_recv(
        &mut ws,
        5,
        "Target.disposeBrowserContext",
        json!({ "browserContextId": context_id }),
    )
    .await;
    assert!(
        disposed.get("result").is_some(),
        "dispose succeeds: {disposed}"
    );
    let listed = send_recv(&mut ws, 6, "Target.getBrowserContexts", json!({})).await;
    let ids = listed
        .get("result")
        .and_then(|r| r.get("browserContextIds"))
        .and_then(Value::as_array)
        .expect("getBrowserContexts returns ids after dispose");
    assert!(
        !ids.iter().any(|v| v.as_str() == Some(context_id.as_str())),
        "the disposed context no longer lists: {listed}"
    );
    let again = send_recv(
        &mut ws,
        7,
        "Target.disposeBrowserContext",
        json!({ "browserContextId": context_id }),
    )
    .await;
    assert!(
        cdp_error(&again).contains("no such browser context"),
        "disposing twice errors honestly: {again}"
    );
    server.shutdown();
}

#[tokio::test]
async fn target_create_target_unknown_context_errors() {
    // A target in a context that was never created is an
    // honest error, not a silent default-context tab.
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let r = send_recv(
        &mut ws,
        1,
        "Target.createTarget",
        json!({ "url": "about:blank", "browserContextId": "ctx-999" }),
    )
    .await;
    assert!(
        cdp_error(&r).contains("no such browser context"),
        "unknown context errors honestly: {r}"
    );
    server.shutdown();
}

// ---------------------------------------------------------------------------
// Storage domain: per-context cookies (M42)
// ---------------------------------------------------------------------------

/// Create a browser context and return its id.
async fn create_context(ws: &mut Ws, id: u64) -> String {
    let created = send_recv(ws, id, "Target.createBrowserContext", json!({})).await;
    created
        .get("result")
        .and_then(|r| r.get("browserContextId"))
        .and_then(Value::as_str)
        .expect("createBrowserContext returns a browserContextId")
        .to_string()
}

fn get_cookies<'a>(reply: &'a Value) -> &'a Vec<Value> {
    reply
        .get("result")
        .and_then(|r| r.get("cookies"))
        .and_then(Value::as_array)
        .expect("getCookies returns a cookies array")
}

#[tokio::test]
async fn storage_get_set_clear_cookies_per_context() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let ctx_a = create_context(&mut ws, 1).await;
    let ctx_b = create_context(&mut ws, 2).await;
    // Absent browserContextId = the default context (empty).
    let r = send_recv(&mut ws, 3, "Storage.getCookies", json!({})).await;
    assert_eq!(get_cookies(&r).len(), 0, "default starts empty: {r}");
    // A domain cookie in A: `success: true`, and the CDP shape
    // (leading dot on a domain cookie, expires -1, session true,
    // sameSite defaults to Lax, size = name + value bytes).
    let r = send_recv(
        &mut ws,
        4,
        "Storage.setCookies",
        json!({ "browserContextId": ctx_a, "cookies": [
            { "name": "a", "value": "1", "domain": "127.0.0.1", "path": "/" },
        ]}),
    )
    .await;
    assert_eq!(r.get("result").and_then(|x| x.get("success")), Some(&json!(true)), "setCookies replies success: {r}");
    let r = send_recv(&mut ws, 5, "Storage.getCookies", json!({ "browserContextId": ctx_a })).await;
    let cookies = get_cookies(&r);
    assert_eq!(cookies.len(), 1, "A has one cookie: {r}");
    assert_eq!(cookies[0]["name"], "a");
    assert_eq!(cookies[0]["value"], "1");
    assert_eq!(cookies[0]["domain"], ".127.0.0.1", "domain cookies carry a leading dot: {r}");
    assert_eq!(cookies[0]["path"], "/");
    assert_eq!(cookies[0]["expires"], -1);
    assert_eq!(cookies[0]["session"], true);
    assert_eq!(cookies[0]["httpOnly"], false);
    assert_eq!(cookies[0]["secure"], false);
    assert_eq!(cookies[0]["sameSite"], "Lax");
    assert_eq!(cookies[0]["size"], 2);
    // B and default never see A's cookie.
    let r = send_recv(&mut ws, 6, "Storage.getCookies", json!({ "browserContextId": ctx_b })).await;
    assert_eq!(get_cookies(&r).len(), 0, "B is empty: {r}");
    let r = send_recv(&mut ws, 7, "Storage.getCookies", json!({})).await;
    assert_eq!(get_cookies(&r).len(), 0, "default is empty: {r}");
    // A cookie by `url`: host-only (no leading dot), default
    // path, secure iff https.
    let r = send_recv(
        &mut ws,
        8,
        "Storage.setCookies",
        json!({ "browserContextId": ctx_a, "cookies": [
            { "name": "u", "value": "v", "url": "http://127.0.0.1:9/x/y" },
            { "name": "s", "value": "w", "url": "https://127.0.0.1:9/x" },
        ]}),
    )
    .await;
    assert_eq!(r.get("result").and_then(|x| x.get("success")), Some(&json!(true)), "url cookies set: {r}");
    let r = send_recv(&mut ws, 9, "Storage.getCookies", json!({ "browserContextId": ctx_a })).await;
    let cookies = get_cookies(&r);
    assert_eq!(cookies.len(), 3, "A has three cookies: {r}");
    let u = cookies.iter().find(|c| c["name"] == "u").expect("url cookie u");
    assert_eq!(u["domain"], "127.0.0.1", "host-only: no leading dot: {u}");
    assert_eq!(u["path"], "/x/");
    assert_eq!(u["secure"], false);
    let s = cookies.iter().find(|c| c["name"] == "s").expect("url cookie s");
    assert_eq!(s["secure"], true, "https url is secure: {s}");
    assert_eq!(s["path"], "/");
    // Seed B, then clear A: B is untouched.
    let r = send_recv(
        &mut ws,
        10,
        "Storage.setCookies",
        json!({ "browserContextId": ctx_b, "cookies": [
            { "name": "b", "value": "2", "domain": "127.0.0.1", "path": "/" },
        ]}),
    )
    .await;
    assert!(r.get("result").is_some(), "seed B: {r}");
    let r = send_recv(&mut ws, 11, "Storage.clearCookies", json!({ "browserContextId": ctx_a })).await;
    assert!(r.get("result").is_some(), "clearCookies replies: {r}");
    let r = send_recv(&mut ws, 12, "Storage.getCookies", json!({ "browserContextId": ctx_a })).await;
    assert_eq!(get_cookies(&r).len(), 0, "A cleared: {r}");
    let r = send_recv(&mut ws, 13, "Storage.getCookies", json!({ "browserContextId": ctx_b })).await;
    assert_eq!(get_cookies(&r).len(), 1, "B intact: {r}");
    // `expires: 0` deletes (the filtered-clear mechanism).
    let r = send_recv(
        &mut ws,
        14,
        "Storage.setCookies",
        json!({ "browserContextId": ctx_b, "cookies": [
            { "name": "b", "value": "", "domain": "127.0.0.1", "path": "/", "expires": 0 },
        ]}),
    )
    .await;
    assert!(r.get("result").is_some(), "expires: 0 set: {r}");
    let r = send_recv(&mut ws, 15, "Storage.getCookies", json!({ "browserContextId": ctx_b })).await;
    assert_eq!(get_cookies(&r).len(), 0, "expires: 0 deleted the cookie: {r}");
    server.shutdown();
}

#[tokio::test]
async fn storage_set_cookies_validation_is_atomic() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let ctx = create_context(&mut ws, 1).await;
    // url AND domain → the url WINS (a `domain`/`path` sent
    // alongside a url is ignored, not an error: that is the
    // shape Playwright itself sends on the wire — its
    // `rewriteCookies` derives domain/path from the url and
    // `toChromiumCookie` forwards all three together).
    let r = send_recv(
        &mut ws,
        2,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "x", "value": "1", "url": "http://127.0.0.1:9/x/y", "domain": "example.com", "path": "/zzz" },
        ]}),
    )
    .await;
    assert!(r.get("result").is_some(), "url+domain accepted (url wins): {r}");
    let r = send_recv(&mut ws, 3, "Storage.getCookies", json!({ "browserContextId": ctx })).await;
    let cookies = get_cookies(&r);
    assert_eq!(cookies.len(), 1, "one cookie stored: {r}");
    assert_eq!(cookies[0]["domain"], "127.0.0.1", "domain derived from url: {r}");
    assert_eq!(cookies[0]["path"], "/x/", "path derived from url: {r}");
    // Clear it again for the atomicity check below.
    let r = send_recv(&mut ws, 4, "Storage.clearCookies", json!({ "browserContextId": ctx })).await;
    assert!(r.get("result").is_some(), "clearCookies: {r}");
    // Neither url nor domain → error.
    let r = send_recv(
        &mut ws,
        5,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "x", "value": "1" },
        ]}),
    )
    .await;
    assert!(cdp_error(&r).contains("either url or domain"), "neither: {r}");
    // Empty name → error.
    let r = send_recv(
        &mut ws,
        6,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "", "value": "1", "domain": "127.0.0.1" },
        ]}),
    )
    .await;
    assert!(cdp_error(&r).contains("must not be empty"), "empty name: {r}");
    // Bad sameSite → error.
    let r = send_recv(
        &mut ws,
        7,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "x", "value": "1", "domain": "127.0.0.1", "sameSite": "Maybe" },
        ]}),
    )
    .await;
    assert!(cdp_error(&r).contains("sameSite"), "bad sameSite: {r}");
    // partitionKey → error.
    let r = send_recv(
        &mut ws,
        8,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "x", "value": "1", "domain": "127.0.0.1", "partitionKey": "x" },
        ]}),
    )
    .await;
    assert!(cdp_error(&r).contains("partitionKey"), "partitionKey: {r}");
    // Unknown context → error.
    let r = send_recv(
        &mut ws,
        9,
        "Storage.setCookies",
        json!({ "browserContextId": "ctx-999", "cookies": [
            { "name": "x", "value": "1", "domain": "127.0.0.1" },
        ]}),
    )
    .await;
    assert!(cdp_error(&r).contains("no such browser context"), "unknown context: {r}");
    // ATOMICITY: one valid + one invalid → error, and the valid
    // cookie is NOT set.
    let r = send_recv(
        &mut ws,
        10,
        "Storage.setCookies",
        json!({ "browserContextId": ctx, "cookies": [
            { "name": "good", "value": "1", "domain": "127.0.0.1" },
            { "name": "", "value": "2", "domain": "127.0.0.1" },
        ]}),
    )
    .await;
    assert!(r.get("error").is_some(), "mixed batch errors: {r}");
    let r = send_recv(&mut ws, 11, "Storage.getCookies", json!({ "browserContextId": ctx })).await;
    assert_eq!(get_cookies(&r).len(), 0, "atomic: nothing was set: {r}");
    server.shutdown();
}

#[tokio::test]
async fn storage_get_cookies_unknown_context_errors() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let r = send_recv(&mut ws, 1, "Storage.getCookies", json!({ "browserContextId": "ctx-999" })).await;
    assert!(cdp_error(&r).contains("no such browser context"), "getCookies unknown: {r}");
    let r = send_recv(&mut ws, 2, "Storage.clearCookies", json!({ "browserContextId": "ctx-999" })).await;
    assert!(cdp_error(&r).contains("no such browser context"), "clearCookies unknown: {r}");
    server.shutdown();
}

#[tokio::test]
async fn target_create_browser_context_proxy_errors() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    // A real proxy server is an honest error (no proxy support).
    let r = send_recv(
        &mut ws,
        1,
        "Target.createBrowserContext",
        json!({ "proxyServer": "http://127.0.0.1:1" }),
    )
    .await;
    assert!(cdp_error(&r).contains("proxyServer is not supported"), "proxy: {r}");
    // An empty proxyServer string means "no proxy" — accepted.
    let r = send_recv(
        &mut ws,
        2,
        "Target.createBrowserContext",
        json!({ "proxyServer": "" }),
    )
    .await;
    assert!(r.get("result").is_some(), "empty proxyServer is fine: {r}");
    server.shutdown();
}

#[tokio::test]
async fn target_dispose_default_context_errors() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.browser_ws_url()).await;
    let r = send_recv(
        &mut ws,
        1,
        "Target.disposeBrowserContext",
        json!({ "browserContextId": "default" }),
    )
    .await;
    assert!(cdp_error(&r).contains("default"), "dispose default: {r}");
    server.shutdown();
}

// ---------------------------------------------------------------------------
// Runtime JS per tab (M41)
// ---------------------------------------------------------------------------

/// A page that marks its runtime and counts clicks on its
/// 200x100 button at (0,0) — the multi-tab fixture.
fn marker_fixture_html(marker: &str) -> String {
    format!(
        "<!doctype html><title>Marker {marker}</title><body style=\"margin:0\"><button id=\"btn\" style=\"display:block;width:200px;height:100px\">{marker}</button><script>window.__marker = '{marker}'; window.__clicks = 0; document.getElementById('btn').addEventListener('click', () => window.__clicks++);</script></body>"
    )
}

/// Create a second page target via the browser session and
/// return its target id.
async fn create_second_target(server: &DevToolsServer) -> String {
    let mut browser_ws = ws_connect(&server.browser_ws_url()).await;
    let created = send_recv(&mut browser_ws, 1, "Target.createTarget", json!({ "url": "about:blank" })).await;
    created
        .get("result")
        .and_then(|r| r.get("targetId"))
        .and_then(Value::as_str)
        .expect("createTarget returns a targetId")
        .to_string()
}

/// Connect a page session for the target with the given id
/// (looked up in `/json/list` by its `id`).
async fn page_session_for(server: &DevToolsServer, target_id: &str) -> Ws {
    let list = http_json(server.port(), "/json/list");
    let page = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(target_id))
        .unwrap_or_else(|| panic!("target {target_id} lists in /json/list: {list}"));
    let url = page
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .expect("page entry has a ws URL")
        .to_string();
    ws_connect(&url).await
}

/// Two page sessions on two tabs, each navigated to its own
/// marker fixture. Returns `(server, ws_a, ws_b)`.
async fn two_marker_pages() -> (DevToolsServer, Ws, Ws) {
    let port_a = fixture_server_body(&marker_fixture_html("tab-A"));
    let port_b = fixture_server_body(&marker_fixture_html("tab-B"));
    let server = start_server();
    let (mut ws_a, _) = page_session(&server).await;
    let target_b = create_second_target(&server).await;
    let mut ws_b = page_session_for(&server, &target_b).await;
    let nav_a = send_recv(
        &mut ws_a,
        1,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port_a}/") }),
    )
    .await;
    assert!(nav_a.get("result").is_some(), "navigate A succeeds: {nav_a}");
    let nav_b = send_recv(
        &mut ws_b,
        2,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port_b}/") }),
    )
    .await;
    assert!(nav_b.get("result").is_some(), "navigate B succeeds: {nav_b}");
    (server, ws_a, ws_b)
}

#[tokio::test]
async fn multitab_evaluate_isolated() {
    // The M40 finding, as a CDP test: evaluating on A after
    // B navigated reads A's globals, not B's — and a marker
    // set on B never appears on A.
    let (mut server, mut ws_a, mut ws_b) = two_marker_pages().await;
    assert_eq!(
        eval_value(&mut ws_a, 10, "window.__marker").await,
        Some(json!("tab-A")),
        "A reads its own marker"
    );
    assert_eq!(
        eval_value(&mut ws_b, 11, "window.__marker").await,
        Some(json!("tab-B")),
        "B reads its own marker"
    );
    // Navigate B somewhere else; A must be untouched.
    let port_c = fixture_server_body(&marker_fixture_html("tab-C"));
    let nav_c = send_recv(
        &mut ws_b,
        12,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port_c}/") }),
    )
    .await;
    assert!(nav_c.get("result").is_some(), "navigate B to C succeeds: {nav_c}");
    assert_eq!(
        eval_value(&mut ws_a, 13, "window.__marker").await,
        Some(json!("tab-A")),
        "A still reads tab-A after B navigated"
    );
    assert_eq!(
        eval_value(&mut ws_b, 14, "window.__marker").await,
        Some(json!("tab-C")),
        "B now reads tab-C"
    );
    server.shutdown();
}

#[tokio::test]
async fn multitab_dispatch_mouse_event_isolated() {
    // The M40 raw-CDP probe, as a CDP test: dispatching a
    // click on A after B navigated increments ONLY A's
    // counter (pre-M41 it silently no-op'd — the dispatch
    // hit-tested A's DOM but ran in B's runtime).
    let (mut server, mut ws_a, mut ws_b) = two_marker_pages().await;
    let press = dispatch_mouse(
        &mut ws_a,
        10,
        json!({ "type": "mousePressed", "x": 100.0, "y": 50.0, "button": "left", "buttons": 1, "clickCount": 1 }),
    )
    .await;
    assert!(press.get("result").is_some(), "mousePressed on A succeeds: {press}");
    let release = dispatch_mouse(
        &mut ws_a,
        11,
        json!({ "type": "mouseReleased", "x": 100.0, "y": 50.0, "button": "left", "buttons": 0, "clickCount": 1 }),
    )
    .await;
    assert!(release.get("result").is_some(), "mouseReleased on A succeeds: {release}");
    assert_eq!(
        eval_value(&mut ws_a, 12, "window.__clicks").await,
        Some(json!(1.0)),
        "one click on A"
    );
    assert_eq!(
        eval_value(&mut ws_b, 13, "window.__clicks").await,
        Some(json!(0.0)),
        "B untouched by A's dispatch"
    );
    // The same click on B increments only B.
    let press_b = dispatch_mouse(
        &mut ws_b,
        14,
        json!({ "type": "mousePressed", "x": 100.0, "y": 50.0, "button": "left", "buttons": 1, "clickCount": 1 }),
    )
    .await;
    assert!(press_b.get("result").is_some(), "mousePressed on B succeeds: {press_b}");
    let release_b = dispatch_mouse(
        &mut ws_b,
        15,
        json!({ "type": "mouseReleased", "x": 100.0, "y": 50.0, "button": "left", "buttons": 0, "clickCount": 1 }),
    )
    .await;
    assert!(release_b.get("result").is_some(), "mouseReleased on B succeeds: {release_b}");
    assert_eq!(
        eval_value(&mut ws_b, 16, "window.__clicks").await,
        Some(json!(1.0)),
        "one click on B"
    );
    assert_eq!(
        eval_value(&mut ws_a, 17, "window.__clicks").await,
        Some(json!(1.0)),
        "A still at one click"
    );
    server.shutdown();
}

#[tokio::test]
async fn multitab_emulation_per_target() {
    // `Emulation.setTouchEmulationEnabled` is per target:
    // toggling it on A's session leaves B at 0, and B can
    // hold a different value (pre-M41 the arm had no target
    // and wrote the engine-global count).
    let (mut server, mut ws_a, mut ws_b) = two_marker_pages().await;
    assert_eq!(
        eval_value(&mut ws_a, 10, "navigator.maxTouchPoints").await,
        Some(json!(0.0)),
        "A starts at 0"
    );
    assert_eq!(
        eval_value(&mut ws_b, 11, "navigator.maxTouchPoints").await,
        Some(json!(0.0)),
        "B starts at 0"
    );
    let on_a = send_recv(
        &mut ws_a,
        12,
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true, "maxTouchPoints": 3 }),
    )
    .await;
    assert!(on_a.get("result").is_some(), "enable on A succeeds: {on_a}");
    assert_eq!(
        eval_value(&mut ws_a, 13, "navigator.maxTouchPoints").await,
        Some(json!(3.0)),
        "A is 3"
    );
    assert_eq!(
        eval_value(&mut ws_b, 14, "navigator.maxTouchPoints").await,
        Some(json!(0.0)),
        "B still 0 after A's toggle"
    );
    let on_b = send_recv(
        &mut ws_b,
        15,
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true }),
    )
    .await;
    assert!(on_b.get("result").is_some(), "enable on B succeeds: {on_b}");
    assert_eq!(
        eval_value(&mut ws_b, 16, "navigator.maxTouchPoints").await,
        Some(json!(1.0)),
        "B is 1 (default)"
    );
    assert_eq!(
        eval_value(&mut ws_a, 17, "navigator.maxTouchPoints").await,
        Some(json!(3.0)),
        "A still 3 after B's toggle"
    );
    server.shutdown();
}

#[tokio::test]
async fn multitab_get_response_body_per_target() {
    // Each tab's network log is its own: `getResponseBody`
    // on A's session returns A's document, on B's session
    // B's — and A's session honestly errors for B's
    // requestId (it is not in A's log).
    let port_a = fixture_server_body("<!doctype html><title>Doc A</title><body>BODY-A-MARKER</body>");
    let port_b = fixture_server_body("<!doctype html><title>Doc B</title><body>BODY-B-MARKER</body>");
    let mut server = start_server();
    let (mut ws_a, _) = page_session(&server).await;
    let target_b = create_second_target(&server).await;
    let mut ws_b = page_session_for(&server, &target_b).await;
    // `Page.enable` first: `send_collect_navigation` waits for
    // `Page.loadEventFired`, which is only sent to sessions
    // that enabled the Page domain.
    let _ = send_recv(&mut ws_a, 1, "Page.enable", json!({})).await;
    let _ = send_recv(&mut ws_b, 2, "Page.enable", json!({})).await;
    let _ = send_recv(&mut ws_a, 1, "Network.enable", json!({})).await;
    let _ = send_recv(&mut ws_b, 2, "Network.enable", json!({})).await;
    let (nav_a, _) = send_collect_navigation(
        &mut ws_a,
        3,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port_a}/") }),
    )
    .await;
    let loader_a = nav_a["result"]["loaderId"]
        .as_str()
        .expect("navigate A returns a loaderId")
        .to_string();
    let (nav_b, _) = send_collect_navigation(
        &mut ws_b,
        4,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port_b}/") }),
    )
    .await;
    let loader_b = nav_b["result"]["loaderId"]
        .as_str()
        .expect("navigate B returns a loaderId")
        .to_string();
    let body_a = send_recv(
        &mut ws_a,
        5,
        "Network.getResponseBody",
        json!({ "requestId": loader_a }),
    )
    .await;
    assert!(
        body_a["result"]["body"]
            .as_str()
            .is_some_and(|b| b.contains("BODY-A-MARKER")),
        "A's session returns A's body: {body_a}"
    );
    let body_b = send_recv(
        &mut ws_b,
        6,
        "Network.getResponseBody",
        json!({ "requestId": loader_b }),
    )
    .await;
    assert!(
        body_b["result"]["body"]
            .as_str()
            .is_some_and(|b| b.contains("BODY-B-MARKER")),
        "B's session returns B's body: {body_b}"
    );
    let cross = send_recv(
        &mut ws_a,
        7,
        "Network.getResponseBody",
        json!({ "requestId": loader_b }),
    )
    .await;
    assert!(
        cross.get("error").is_some(),
        "A's session errors for B's requestId: {cross}"
    );
    server.shutdown();
}

/// Fixture server that counts `/ping` hits in `counter` and
/// serves a page whose `setInterval` fetches `/ping` every
/// 50 ms. The counting is the observable for "the closed
/// tab's timer stopped" — after `Target.closeTarget` the
/// count must freeze.
fn counting_fixture_server(counter: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("fixture server binds");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let path = request
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let body = if path == "/ping" {
                        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        "pong"
                    } else {
                        "<!doctype html><title>Ping</title><body><script>setInterval(() => fetch('/ping'), 50);</script></body>"
                    };
                    let content_type = if path == "/ping" { "text/plain" } else { "text/html" };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

#[tokio::test]
async fn multitab_close_target_stops_timer() {
    // `Target.closeTarget` drops the tab's runtime: the
    // `setInterval` that pings the fixture server every
    // 50 ms fires while the tab lives and never again after
    // the close (the ping count freezes).
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let counter = Arc::new(AtomicUsize::new(0));
    let port = counting_fixture_server(counter.clone());
    let mut server = start_server();
    let target_b = create_second_target(&server).await;
    let mut ws_b = page_session_for(&server, &target_b).await;
    let nav = send_recv(
        &mut ws_b,
        1,
        "Page.navigate",
        json!({ "url": format!("http://127.0.0.1:{port}/") }),
    )
    .await;
    assert!(nav.get("result").is_some(), "navigate succeeds: {nav}");
    // The interval needs a few tick cycles to fire.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let before = counter.load(Ordering::SeqCst);
    assert!(before >= 2, "the interval pinged while alive: {before}");
    let mut browser_ws = ws_connect(&server.browser_ws_url()).await;
    let closed = send_recv(
        &mut browser_ws,
        2,
        "Target.closeTarget",
        json!({ "targetId": target_b }),
    )
    .await;
    assert!(
        closed.get("result").is_some_and(|r| r.get("success").and_then(Value::as_bool) == Some(true)),
        "closeTarget succeeds: {closed}"
    );
    // The close and the `before` read are not atomic: one
    // ping can land in the window between them. The real
    // assertion is that the count FREEZES after the close —
    // read it twice, 400 ms apart, and require no growth.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let frozen = counter.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let after = counter.load(Ordering::SeqCst);
    assert_eq!(after, frozen, "no ping after the close: {frozen} -> {after}");
    // The server is still healthy: the default tab answers.
    let (mut ws_a, _) = page_session(&server).await;
    assert_eq!(
        eval_value(&mut ws_a, 10, "1 + 1").await,
        Some(json!(2.0)),
        "the default tab still evaluates after the close"
    );
    server.shutdown();
}

#[tokio::test]
async fn multitab_get_browser_contexts_consistent() {
    // Contexts and targets agree: a target created in a
    // context lists under that context in `getTargets`, the
    // context lists in `getBrowserContexts`, and disposing
    // the context removes both the context and its target.
    let mut server = start_server();
    let mut browser_ws = ws_connect(&server.browser_ws_url()).await;
    let created = send_recv(&mut browser_ws, 1, "Target.createBrowserContext", json!({})).await;
    let context_id = created["result"]["browserContextId"]
        .as_str()
        .expect("createBrowserContext returns an id")
        .to_string();
    let target = send_recv(
        &mut browser_ws,
        2,
        "Target.createTarget",
        json!({ "url": "about:blank", "browserContextId": context_id }),
    )
    .await;
    let target_id = target["result"]["targetId"]
        .as_str()
        .expect("createTarget returns a targetId")
        .to_string();
    let targets = send_recv(&mut browser_ws, 3, "Target.getTargets", json!({})).await;
    let infos = targets["result"]["targetInfos"]
        .as_array()
        .expect("getTargets returns targetInfos");
    let found = infos.iter().find(|t| t.get("targetId").and_then(Value::as_str) == Some(target_id.as_str()));
    assert_eq!(
        found.and_then(|t| t.get("browserContextId")).and_then(Value::as_str),
        Some(context_id.as_str()),
        "the new target lists under its context: {targets}"
    );
    let listed = send_recv(&mut browser_ws, 4, "Target.getBrowserContexts", json!({})).await;
    let ids = listed["result"]["browserContextIds"]
        .as_array()
        .expect("getBrowserContexts returns ids");
    assert!(
        ids.iter().any(|v| v.as_str() == Some("default"))
            && ids.iter().any(|v| v.as_str() == Some(context_id.as_str())),
        "both contexts list: {listed}"
    );
    let disposed = send_recv(
        &mut browser_ws,
        5,
        "Target.disposeBrowserContext",
        json!({ "browserContextId": context_id }),
    )
    .await;
    assert!(disposed.get("result").is_some(), "dispose succeeds: {disposed}");
    let listed = send_recv(&mut browser_ws, 6, "Target.getBrowserContexts", json!({})).await;
    let ids = listed["result"]["browserContextIds"]
        .as_array()
        .expect("getBrowserContexts returns ids after dispose");
    assert!(
        !ids.iter().any(|v| v.as_str() == Some(context_id.as_str())),
        "the disposed context no longer lists: {listed}"
    );
    let targets = send_recv(&mut browser_ws, 7, "Target.getTargets", json!({})).await;
    let infos = targets["result"]["targetInfos"]
        .as_array()
        .expect("getTargets returns targetInfos after dispose");
    assert!(
        !infos.iter().any(|t| t.get("targetId").and_then(Value::as_str) == Some(target_id.as_str())),
        "the disposed target no longer lists: {targets}"
    );
    server.shutdown();
}

#[tokio::test]
async fn ax_get_partial_tree_all_three_ids() {
    // getPartialAXTree by nodeId, backendNodeId and objectId all
    // return the same subtree (the #target div: a generic node
    // with a StaticText "Target text" child); the full tree's
    // root is RootWebArea named after <title>, the display:none
    // #hidden div is omitted, and getRootAXNode without enable()
    // is a -32602 error (live protocol text: the three
    // enable-gated methods require enable() first).
    let (mut server, mut ws) = dom_page().await;
    let root = get_document(&mut ws, 3, json!({ "depth": -1 })).await;
    let target = find_in_tree(&root, "DIV", Some("target")).expect("#target in the tree");
    let node_id = target
        .get("nodeId")
        .and_then(Value::as_u64)
        .expect("#target has a nodeId");
    let backend = target
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .expect("#target has a backendNodeId");
    assert_eq!(node_id, backend, "nodeId == backendNodeId (M27 simplification)");
    let object_id = eval_object_id(&mut ws, 4, "document.getElementById('target')").await;

    // Full tree (no enable needed): root + title name + no #hidden.
    let full = send_recv(&mut ws, 5, "Accessibility.getFullAXTree", json!({})).await;
    let nodes = full
        .get("result")
        .and_then(|r| r.get("nodes"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("getFullAXTree returns nodes: {full}"));
    let root_ax = &nodes[0];
    assert_eq!(
        root_ax.get("role").and_then(|r| r.get("value")).and_then(Value::as_str),
        Some("RootWebArea"),
        "root role: {root_ax}"
    );
    assert_eq!(
        root_ax.get("name").and_then(|n| n.get("value")).and_then(Value::as_str),
        Some("Veyra DOM Fixture"),
        "root name is the <title>: {root_ax}"
    );
    assert!(
        !nodes.iter().any(|n| {
            n.get("name").and_then(|nm| nm.get("value")).and_then(Value::as_str) == Some("Hidden")
        }),
        "display:none #hidden is omitted from the tree"
    );

    // Partial tree by all three id forms (fetchRelatives:false
    // so the reply is exactly the subtree, target first): same
    // first node.
    for (label, params) in [
        ("nodeId", json!({ "nodeId": node_id, "fetchRelatives": false })),
        ("backendNodeId", json!({ "backendNodeId": backend, "fetchRelatives": false })),
        ("objectId", json!({ "objectId": object_id, "fetchRelatives": false })),
    ] {
        let reply = send_recv(&mut ws, 6, "Accessibility.getPartialAXTree", params).await;
        let partial = reply
            .get("result")
            .and_then(|r| r.get("nodes"))
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("getPartialAXTree by {label} returns nodes: {reply}"));
        let first = &partial[0];
        assert_eq!(
            first.get("role").and_then(|r| r.get("value")).and_then(Value::as_str),
            Some("generic"),
            "partial by {label} roots at the #target div: {first}"
        );
        assert_eq!(
            first.get("backendDOMNodeId").and_then(Value::as_u64),
            Some(backend),
            "partial by {label} returns the same node"
        );
        assert!(
            partial.iter().any(|n| {
                n.get("role").and_then(|r| r.get("value")).and_then(Value::as_str)
                    == Some("StaticText")
                    && n.get("name").and_then(|nm| nm.get("value")).and_then(Value::as_str)
                        == Some("Target text")
            }),
            "partial by {label} includes the StaticText child"
        );
    }

    // getRootAXNode without enable() is -32602; after enable()
    // it returns the root node.
    let no_enable = send_recv(&mut ws, 7, "Accessibility.getRootAXNode", json!({})).await;
    assert!(
        no_enable.get("error").is_some(),
        "getRootAXNode without enable is an error: {no_enable}"
    );
    assert_eq!(
        no_enable
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_i64),
        Some(-32602),
        "getRootAXNode without enable is INVALID_PARAMS: {no_enable}"
    );
    let enabled = send_recv(&mut ws, 8, "Accessibility.enable", json!({})).await;
    assert!(
        enabled.get("result").is_some(),
        "Accessibility.enable succeeds: {enabled}"
    );
    let root_node = send_recv(&mut ws, 9, "Accessibility.getRootAXNode", json!({})).await;
    let node = root_node
        .get("result")
        .and_then(|r| r.get("node"))
        .unwrap_or_else(|| panic!("getRootAXNode after enable returns a node: {root_node}"));
    assert_eq!(
        node.get("role").and_then(|r| r.get("value")).and_then(Value::as_str),
        Some("RootWebArea"),
        "getRootAXNode returns the root: {node}"
    );
    server.shutdown();
}

#[tokio::test]
async fn m202_token_auth_and_unpredictable_target_id() {
    // M202 H12: /json/version announces the tokened browser
    // URL; bare/wrong-token WS upgrades are 403; the page
    // target id is not the guessable "1".
    let mut server = start_server();
    let version = http_json(server.port(), "/json/version");
    let ws_url = version["webSocketDebuggerUrl"].as_str().expect("ws url");
    assert!(ws_url.contains("/devtools/browser/browser-"), "tokened: {ws_url}");
    assert_eq!(ws_url, server.browser_ws_url());
    for bad in [
        format!("ws://127.0.0.1:{}/devtools/browser/", server.port()),
        format!(
            "ws://127.0.0.1:{}/devtools/browser/browser-00000000000000000000000000000000",
            server.port()
        ),
        format!("ws://127.0.0.1:{}/devtools/page/1", server.port()),
    ] {
        let err = tokio_tungstenite::connect_async(&bad).await;
        assert!(err.is_err(), "refused: {bad}");
        assert!(
            format!("{:?}", err.err()).contains("403"),
            "403 for {bad}"
        );
    }
    let list = http_json(server.port(), "/json/list");
    let page = list
        .as_array()
        .expect("list array")
        .iter()
        .find(|e| e["type"] == "page")
        .expect("page entry")
        .clone();
    let target_id = page["id"].as_str().expect("target id");
    assert_ne!(target_id, "1", "target id unpredictable");
    assert!(
        target_id.parse::<u64>().is_ok_and(|n| n >= (1 << 38)),
        "target {target_id}"
    );
    // The announced page URL (with token) connects.
    let page_ws = page["webSocketDebuggerUrl"].as_str().expect("page ws url");
    assert!(page_ws.contains("?token="), "page token: {page_ws}");
    let _ws = ws_connect(page_ws).await;
    server.shutdown();
}
