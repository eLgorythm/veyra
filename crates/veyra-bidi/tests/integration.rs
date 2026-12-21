// Fase 3 integration tests (M22): the BiDi server against real
// clients — a Rust WebSocket client (tokio-tungstenite) for the
// protocol surface, the real puppeteer-core Node test for the
// full client flow, and a hand-written raw-WS BiDi client (Node,
// no client library) as the second gate.
//
// Playwright is NOT a test target (Fase 0 gap, recorded in
// docs/BIDI_EVALUATION.md §2.2): playwright-core 1.65.0 cannot
// attach to an arbitrary BiDi endpoint (no `connectOverBiDi`;
// `browserType.connect` speaks the Playwright server protocol,
// not BiDi — proven empirically in the Fase 0 probe). The raw-WS
// client runs the same basic flow a real client would; it is NOT
// presented as a Playwright test.
//
// Puppeteer IS the primary gate (El's decision 2026-11-08
// 04:11 WIB): it speaks raw BiDi via
// `connect({ browserWSEndpoint, protocol: 'webDriverBiDi' })`.
//
// Every test starts its own server on an ephemeral port
// (`BidiServer::start(0)`); ports never collide and tests run
// in parallel. The server is shut down at the end of each test
// (`shutdown()` is idempotent; `Drop` also shuts down).

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use veyra_bidi::BidiServer;

type Ws = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

fn start_server() -> BidiServer {
    BidiServer::start(0).expect("bidi server starts on an ephemeral port")
}

async fn ws_connect(url: &str) -> Ws {
    let (ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("WebSocket connect");
    ws
}

/// Send one BiDi request and read messages until the response
/// with the same `id` arrives (events may interleave — they have
/// no `id`, so they are skipped here). Panics on timeout (10s) —
/// a test must never hang silently.
async fn send_recv(ws: &mut Ws, id: u64, method: &str, params: Value) -> Value {
    let text = json!({ "id": id, "method": method, "params": params }).to_string();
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

/// Read the next event (a message with `"type": "event"`),
/// skipping responses. Used where the test asserts on events.
async fn next_event(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("event within 10s")
            .expect("stream stays open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).expect("server sends JSON");
            if value.get("type").and_then(Value::as_str) == Some("event") {
                return value;
            }
        }
    }
}

/// Open a session on a fresh connection; returns the live
/// session id. M202 H12: the blank page's context id is
/// random — fetch it via `blank_ctx`, never assume "1".
async fn new_session(ws: &mut Ws) -> String {
    let reply = send_recv(ws, 1, "session.new", json!({"capabilities": {}})).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "session.new succeeds: {reply}"
    );
    reply
        .get("result")
        .and_then(|r| r.get("sessionId"))
        .and_then(Value::as_str)
        .expect("session.new returns a sessionId")
        .to_string()
}

/// The blank page's context id (M202: random, from getTree).
async fn blank_ctx(ws: &mut Ws) -> String {
    let reply = send_recv(ws, 9001, "browsingContext.getTree", json!({})).await;
    reply["result"]["contexts"][0]["context"]
        .as_str()
        .expect("getTree context id")
        .to_string()
}

#[tokio::test]
async fn unknown_method_is_unknown_method_error() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let reply = send_recv(&mut ws, 2, "Nope.nope", json!({})).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("error"),
        "unknown method -> type error: {reply}"
    );
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("unknown method"),
        "unknown method -> error code 'unknown method': {reply}"
    );
    // The connection stays up: a valid command still answers.
    let ok = send_recv(&mut ws, 3, "session.status", json!({})).await;
    assert_eq!(
        ok.get("type").and_then(Value::as_str),
        Some("success"),
        "connection stays up after an unknown method: {ok}"
    );
    server.shutdown();
}

#[tokio::test]
async fn session_new_shape() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let reply = send_recv(
        &mut ws,
        1,
        "session.new",
        json!({"capabilities": {"alwaysMatch": {"acceptInsecureCerts": false}}}),
    )
    .await;
    let session_id = reply
        .get("result")
        .and_then(|r| r.get("sessionId"))
        .and_then(Value::as_str)
        .expect("session.new returns a sessionId");
    assert!(
        session_id.starts_with("session-"),
        "sessionId is a real tracked id, got {session_id}"
    );
    // M204 A200-M15: capabilities are negotiated, not echoed
    // — the returned set is flat, names the real browser, and
    // carries no alwaysMatch wrapper.
    let caps = reply
        .get("result")
        .and_then(|r| r.get("capabilities"))
        .expect("session.new returns capabilities");
    assert_eq!(caps.get("browserName"), Some(&json!("veyra")), "caps: {caps}");
    assert_eq!(
        caps.get("acceptInsecureCerts"),
        Some(&json!(false)),
        "caps: {caps}"
    );
    assert!(caps.get("alwaysMatch").is_none(), "caps: {caps}");
    // A second connection gets a DIFFERENT session id.
    let mut ws2 = ws_connect(&server.ws_url()).await;
    let reply2 = send_recv(&mut ws2, 1, "session.new", json!({"capabilities": {}})).await;
    let session_id2 = reply2
        .get("result")
        .and_then(|r| r.get("sessionId"))
        .and_then(Value::as_str)
        .expect("second session.new returns a sessionId");
    assert_ne!(session_id, session_id2, "session ids are unique");
    // Veyra has exactly one user context: "default".
    let reply = send_recv(&mut ws, 2, "browser.getUserContexts", json!({})).await;
    assert_eq!(
        reply.get("result"),
        Some(&json!({"userContexts": [{"userContext": "default"}]})),
        "one user context, default: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn command_without_a_session_is_invalid_session_id() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    // No session.new yet: every engine method is refused.
    let reply = send_recv(&mut ws, 1, "browsingContext.getTree", json!({})).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("error"),
        "no session -> type error: {reply}"
    );
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid session id"),
        "no session -> 'invalid session id': {reply}"
    );
    // session.status is the exception: it needs no session.
    let ok = send_recv(&mut ws, 2, "session.status", json!({})).await;
    assert_eq!(
        ok.get("type").and_then(Value::as_str),
        Some("success"),
        "session.status needs no session: {ok}"
    );
    // End the session: commands are refused again.
    let _ = new_session(&mut ws).await;
    let reply = send_recv(&mut ws, 3, "session.end", json!({})).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "session.end succeeds: {reply}"
    );
    let reply = send_recv(&mut ws, 4, "browsingContext.getTree", json!({})).await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid session id"),
        "after session.end -> 'invalid session id': {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn malformed_message_is_an_error_and_the_connection_stays_up() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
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
            if value.get("type").and_then(Value::as_str) == Some("error") {
                break value;
            }
        }
    };
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid argument"),
        "malformed JSON -> 'invalid argument': {reply}"
    );
    assert!(
        reply.get("id").is_some_and(Value::is_null),
        "malformed error has id null: {reply}"
    );
    // The connection STAYS UP: a valid command still answers.
    let ok = send_recv(&mut ws, 7, "session.new", json!({"capabilities": {}})).await;
    assert_eq!(
        ok.get("type").and_then(Value::as_str),
        Some("success"),
        "connection stays up after a malformed message: {ok}"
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
    // Regression test for the M21 lost-signal race, same shape
    // here: `watch::Sender::send` DROPS its value when no
    // receiver exists yet, and `serve_async` subscribes on the
    // server thread — a `shutdown()` issued right after `start()`
    // could lose the signal and leave the server running forever
    // (the whole test binary would hang). Shutdown uses
    // `send_replace`, which stores unconditionally. Twenty
    // immediate start/stop cycles: without the fix the first
    // cycle already hangs.
    for _ in 0..20 {
        let mut server = start_server();
        server.shutdown();
    }
}

#[tokio::test]
async fn browser_close_shuts_the_server_down() {
    let mut server = start_server();
    let port = server.port();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let reply = send_recv(&mut ws, 2, "browser.close", json!({})).await;
    assert_eq!(
        reply.get("result"),
        Some(&json!({})),
        "browser.close answers {{}} before shutting down: {reply}"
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
    assert!(refused, "listener is gone after browser.close");
    server.shutdown();
}

/// `script.evaluate` of one expression on the blank context.
async fn eval_expr(ws: &mut Ws, id: u64, expression: &str) -> Value {
    let ctx1 = blank_ctx(ws).await;
    send_recv(
        ws,
        id,
        "script.evaluate",
        json!({ "expression": expression, "target": {"context": ctx1} }),
    )
    .await
}

#[tokio::test]
async fn script_evaluate_mapping() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    // Primitive: type + value (integral floats serialize as JSON
    // integers — `2`, not `2.0`).
    let r = eval_expr(&mut ws, 2, "1+1").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 2 })),
        "1+1 -> number 2: {r}"
    );
    // undefined: type only.
    let r = eval_expr(&mut ws, 3, "undefined").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "undefined" })),
        "undefined -> type only: {r}"
    );
    // null: type null, no value.
    let r = eval_expr(&mut ws, 4, "null").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "null" })),
        "null -> type null: {r}"
    );
    // Object: type object + a REAL handle + the SERIALIZED value.
    // (M23 supersedes the M22 "no value" rule: with the default
    // `resultOwnership: "none"` a JSON-shaped object serializes
    // inline — the value is REAL (walked from the live object), not
    // fabricated; see BIDI_EVALUATION.md §8 + MUTATION_EVALUATION.md
    // §4. The number is `7.0`, not `7`: the serialize walk keeps
    // Boa's float, and serde_json Number(7) != Number(7.0).)
    let r = eval_expr(&mut ws, 5, "({v: 7})").await;
    let object = r
        .get("result")
        .and_then(|o| o.get("result"))
        .expect("object result");
    assert_eq!(object.get("type").and_then(Value::as_str), Some("object"));
    assert!(
        object
            .get("handle")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty()),
        "object result carries a real handle: {r}"
    );
    assert_eq!(
        object.get("value"),
        Some(&json!([["v", {"type": "number", "value": 7.0}]])),
        "object result carries its serialized value: {r}"
    );
    // NaN: a STRING value (BiDi has no unserializableValue).
    let r = eval_expr(&mut ws, 6, "0/0").await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": "NaN" })),
        "NaN -> string value: {r}"
    );
    // A throwing expression: type "exception" with
    // exceptionDetails — a RESULT, not a transport error.
    let r = eval_expr(&mut ws, 7, "throw new Error('boom')").await;
    let result = r.get("result").expect("evaluate answers with a result");
    assert_eq!(
        result.get("type").and_then(Value::as_str),
        Some("exception"),
        "throw -> type exception: {r}"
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
async fn script_call_function_round_trips_a_handle() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx1 = blank_ctx(&mut ws).await;
    // Evaluate an object (get its real handle), then call a
    // function with it as `this`.
    let r = send_recv(
        &mut ws,
        2,
        "script.evaluate",
        json!({ "expression": "({v: 7})", "target": {"context": ctx1.clone()} }),
    )
    .await;
    let handle = r
        .get("result")
        .and_then(|o| o.get("result"))
        .and_then(|o| o.get("handle"))
        .and_then(Value::as_str)
        .expect("evaluate returns a handle")
        .to_string();
    let r = send_recv(
        &mut ws,
        3,
        "script.callFunction",
        json!({
            "functionDeclaration": "(function(){ return this.v; })",
            "this": {"handle": handle},
            "target": {"context": ctx1.clone()},
        }),
    )
    .await;
    assert_eq!(
        r.get("result").and_then(|o| o.get("result")),
        Some(&json!({ "type": "number", "value": 7 })),
        "callFunction with this=object -> this.v is 7: {r}"
    );
    // A stale handle is a transport error, not a throw.
    let r = send_recv(
        &mut ws,
        4,
        "script.callFunction",
        json!({
            "functionDeclaration": "(function(){ return 1; })",
            "this": {"handle": "999999999"},
            "target": {"context": ctx1.clone()},
        }),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("error"),
        "stale handle -> transport error: {r}"
    );
    // (M23) A function returning a JSON-shaped object serializes
    // inline under the default resultOwnership "none" — same rule
    // as script.evaluate above.
    let r = send_recv(
        &mut ws,
        5,
        "script.callFunction",
        json!({
            "functionDeclaration": "(function(){ return {a: 1, b: [true, 'x']}; })",
            "target": {"context": ctx1.clone()},
        }),
    )
    .await;
    assert_eq!(
        r.get("result")
            .and_then(|o| o.get("result"))
            .and_then(|o| o.get("value")),
        Some(&json!([
            ["a", {"type": "number", "value": 1.0}],
            ["b", {"type": "array", "value": [
                {"type": "boolean", "value": true},
                {"type": "string", "value": "x"},
            ]}],
        ])),
        "callFunction returning an object -> serialized value: {r}"
    );
    server.shutdown();
}

/// Read the next message with a short timeout; `None` when
/// nothing arrives (used to assert an event was NOT sent).
async fn try_next_event(ws: &mut Ws, millis: u64) -> Option<Value> {
    let msg = match tokio::time::timeout(Duration::from_millis(millis), ws.next()).await {
        Ok(Some(Ok(msg))) => msg,
        _ => return None,
    };
    if let Message::Text(t) = msg {
        let value: Value = serde_json::from_str(&t).ok()?;
        if value.get("type").and_then(Value::as_str) == Some("event") {
            return Some(value);
        }
    }
    None
}

#[tokio::test]
async fn subscribe_gates_log_events() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx1 = blank_ctx(&mut ws).await;
    // No subscription yet: console output produces no event.
    let r = send_recv(
        &mut ws,
        2,
        "script.evaluate",
        json!({ "expression": "console.log('hi')", "target": {"context": ctx1.clone()} }),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("success"),
        "evaluate succeeds: {r}"
    );
    assert!(
        try_next_event(&mut ws, 300).await.is_none(),
        "no log event without a subscription"
    );
    // Subscribe to the log module: the same evaluation now emits one.
    let r = send_recv(
        &mut ws,
        3,
        "session.subscribe",
        json!({"events": ["log"]}),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("success"),
        "session.subscribe succeeds: {r}"
    );
    let r = send_recv(
        &mut ws,
        4,
        "script.evaluate",
        json!({ "expression": "console.log('hi')", "target": {"context": ctx1.clone()} }),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("success"),
        "evaluate succeeds: {r}"
    );
    let event = next_event(&mut ws).await;
    assert_eq!(
        event.get("method").and_then(Value::as_str),
        Some("log.entryAdded"),
        "subscribed log event arrives: {event}"
    );
    assert_eq!(
        event.get("params").and_then(|p| p.get("text")).and_then(Value::as_str),
        Some("hi"),
        "log event carries the message: {event}"
    );
    server.shutdown();
}

/// Read the next text frame as JSON (no id/event filtering).
async fn next_text(ws: &mut Ws) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
        .await
        .expect("message within 10s")
        .expect("stream stays open")
        .expect("message reads");
    if let Message::Text(t) = msg {
        serde_json::from_str(&t).expect("server sends JSON")
    } else {
        panic!("expected a text frame, got something else");
    }
}

#[tokio::test]
async fn create_announces_before_its_response() {
    // Puppeteer's `newPage()` resolves the new context from the
    // map the `contextCreated` event populates — synchronously
    // after the create response arrives (`UserContext.ts`:
    // `createBrowsingContext` asserts the map already holds it).
    // The announcement events MUST precede the response on the
    // wire, or `newPage()` fails with "failing to create a
    // browsing context correctly". The completion events
    // (domContentLoaded/load) keep the opposite order — see
    // `navigate_emits_load_events_after_the_response`.
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let r = send_recv(
        &mut ws,
        2,
        "session.subscribe",
        json!({"events": ["browsingContext", "script"]}),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("success"),
        "session.subscribe succeeds: {r}"
    );
    ws.send(Message::Text(
        json!({ "id": 3, "method": "browsingContext.create", "params": {"type": "tab", "userContext": "default"} })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let first = next_text(&mut ws).await;
    assert_eq!(
        first.get("method").and_then(Value::as_str),
        Some("browsingContext.contextCreated"),
        "first frame after create is contextCreated, not the response: {first}"
    );
    let context = first
        .get("params")
        .and_then(|p| p.get("context"))
        .and_then(Value::as_str)
        .expect("contextCreated names a context")
        .to_string();
    let second = next_text(&mut ws).await;
    assert_eq!(
        second.get("method").and_then(Value::as_str),
        Some("script.realmCreated"),
        "second frame is realmCreated: {second}"
    );
    assert_eq!(
        second
            .get("params")
            .and_then(|p| p.get("realm"))
            .and_then(Value::as_str),
        Some(format!("realm-{context}").as_str()),
        "realmCreated names the new context's realm: {second}"
    );
    let third = next_text(&mut ws).await;
    assert_eq!(
        third.get("type").and_then(Value::as_str),
        Some("success"),
        "third frame is the create response: {third}"
    );
    assert_eq!(
        third.get("id").and_then(Value::as_u64),
        Some(3),
        "create response carries id 3: {third}"
    );
    assert_eq!(
        third
            .get("result")
            .and_then(|r| r.get("context"))
            .and_then(Value::as_str),
        Some(context.as_str()),
        "create response names the same context the event announced: {third}"
    );
    server.shutdown();
}

#[tokio::test]
async fn navigate_emits_load_events_after_the_response() {
    // Proves the broadcast drain: the `LoadFired` the engine
    // emits during a navigate must reach the client as
    // `domContentLoaded` + `load` — AFTER the navigate response,
    // never before it (the M21 ordering lesson). M98: the commit
    // signal sits between Started and DCL — the sequence is now
    // Started < Committed < DCL < load, Committed carrying the
    // same navigation id as Started.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx1 = blank_ctx(&mut ws).await;
    let r = send_recv(
        &mut ws,
        2,
        "session.subscribe",
        json!({"events": ["browsingContext"]}),
    )
    .await;
    assert_eq!(
        r.get("type").and_then(Value::as_str),
        Some("success"),
        "session.subscribe succeeds: {r}"
    );
    let nav = send_recv(
        &mut ws,
        3,
        "browsingContext.navigate",
        json!({ "context": ctx1.clone(), "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    let navigation_id = nav
        .get("result")
        .and_then(|r| r.get("navigation"))
        .expect("navigate returns a navigation id")
        .clone();
    assert!(
        nav.get("result").is_some(),
        "navigate to the fixture succeeds: {nav}"
    );
    let first = next_event(&mut ws).await;
    assert_eq!(
        first.get("method").and_then(Value::as_str),
        Some("browsingContext.navigationStarted"),
        "first event after navigate is navigationStarted: {first}"
    );
    assert_eq!(
        first.get("params").and_then(|p| p.get("navigation")),
        Some(&navigation_id),
        "navigationStarted carries the navigate result's navigation id: {first}"
    );
    let second = next_event(&mut ws).await;
    assert_eq!(
        second.get("method").and_then(Value::as_str),
        Some("browsingContext.navigationCommitted"),
        "second event after navigate is navigationCommitted: {second}"
    );
    assert_eq!(
        second.get("params").and_then(|p| p.get("navigation")),
        Some(&navigation_id),
        "navigationCommitted carries the navigate result's navigation id: {second}"
    );
    let third = next_event(&mut ws).await;
    assert_eq!(
        third.get("method").and_then(Value::as_str),
        Some("browsingContext.domContentLoaded"),
        "third event after navigate is domContentLoaded: {third}"
    );
    assert_eq!(
        third
            .get("params")
            .and_then(|p| p.get("context"))
            .and_then(Value::as_str),
        Some(ctx1.as_str()),
        "domContentLoaded names the blank context: {third}"
    );
    let fourth = next_event(&mut ws).await;
    assert_eq!(
        fourth.get("method").and_then(Value::as_str),
        Some("browsingContext.load"),
        "fourth event after navigate is load: {fourth}"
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
    // ALWAYS (re)build: the binary must match the current
    // sources. An earlier version of this helper built only
    // when the binary was missing — and the Node tests then ran
    // against a STALE debug binary (pre-Fase-3 event shapes and
    // ordering) while the Rust tests passed against fresh code.
    // `cargo build` is incremental, so this is a no-op when
    // nothing changed.
    let status = Command::new("cargo")
        .args(["build", "--offline", "-p", "veyra-cli"])
        .current_dir(&root)
        .status()
        .expect("cargo build runs");
    assert!(status.success(), "cargo build -p veyra-cli succeeds");
    let bin = root.join("target").join("debug").join("veyra");
    assert!(bin.exists(), "veyra CLI binary exists at {}", bin.display());
    bin
}

fn node_modules_present() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("client")
        .join("node_modules");
    assert!(
        dir.join("puppeteer-core").exists(),
        "node_modules with puppeteer-core must be installed \
         (crates/veyra-bidi/tests/client; run `npm install` there)"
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
/// the BiDi fixture HTML to every request, then exits after 5
/// requests or 10 s, whichever comes first. Returns the port.
/// The thread is detached; the test process exiting ends it if
/// it is still waiting (it never blocks a test from finishing).
fn fixture_server() -> u16 {
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("fixture server binds");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut served = 0;
        let body = "<!doctype html><title>Veyra BiDi Fixture</title><body style=\"margin:0\"><div style=\"width:800px;height:600px;background:#5B8CFF\"><div style=\"width:100px;height:100px;background:#FF4136\"></div></div></body>";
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

#[tokio::test]
async fn screenshot_content_via_raw_bidi() {
    // Screenshot CONTENT (not just byte length), verified with
    // no Node client at all: the blank tab is navigated to a
    // local fixture over raw BiDi, then
    // `browsingContext.captureScreenshot` is called directly over
    // the WebSocket — the same call a real automation client
    // makes. The PNG is decoded and its pixels asserted.
    let fixture_port = fixture_server();
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx1 = blank_ctx(&mut ws).await;
    let nav = send_recv(
        &mut ws,
        2,
        "browsingContext.navigate",
        json!({ "context": ctx1.clone(), "url": format!("http://127.0.0.1:{fixture_port}/") }),
    )
    .await;
    assert!(
        nav.get("result").is_some(),
        "browsingContext.navigate to the fixture succeeds: {nav}"
    );
    let shot = send_recv(
        &mut ws,
        3,
        "browsingContext.captureScreenshot",
        json!({ "context": ctx1.clone(), "format": {"type": "image/png"} }),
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

#[test]
fn puppeteer_flow() {
    let out = run_node("puppeteer-test-bidi.mjs", &[]);
    assert!(
        out.status.success(),
        "puppeteer-test-bidi.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("puppeteer test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)));
    assert_eq!(summary.get("evaluate"), Some(&json!(2)));
    assert_eq!(
        summary.get("title"),
        Some(&json!("Veyra BiDi Fixture")),
        "puppeteer summary: {summary}"
    );
}

#[test]
fn raw_bidi_flow() {
    // The second gate (Playwright cannot attach — §2.2 gap): a
    // hand-written raw-WS BiDi client running the same basic
    // flow. NOT a Playwright test.
    let out = run_node("raw-bidi-test.mjs", &[]);
    assert!(
        out.status.success(),
        "raw-bidi-test.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("raw-bidi test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)));
    assert_eq!(summary.get("evaluate"), Some(&json!(2)));
    assert_eq!(
        summary.get("title"),
        Some(&json!("Veyra BiDi Fixture")),
        "raw-bidi summary: {summary}"
    );
}

// ---------------------------------------------------------------------------
// User contexts + storage (M42)
// ---------------------------------------------------------------------------

/// `browser.createUserContext` and return the minted id.
async fn create_user_context(ws: &mut Ws, id: u64) -> String {
    let reply = send_recv(ws, id, "browser.createUserContext", json!({})).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "createUserContext succeeds: {reply}"
    );
    reply
        .get("result")
        .and_then(|r| r.get("userContext"))
        .and_then(Value::as_str)
        .expect("createUserContext returns a userContext")
        .to_string()
}

fn user_contexts(reply: &Value) -> Vec<String> {
    reply
        .get("result")
        .and_then(|r| r.get("userContexts"))
        .and_then(Value::as_array)
        .expect("getUserContexts returns userContexts")
        .iter()
        .map(|c| {
            c.get("userContext")
                .and_then(Value::as_str)
                .expect("userContext is a string")
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn browser_user_contexts_create_remove_get() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let reply = send_recv(&mut ws, 2, "browser.getUserContexts", json!({})).await;
    assert_eq!(
        user_contexts(&reply),
        vec!["default".to_string()],
        "fresh server has only default: {reply}"
    );
    let ctx = create_user_context(&mut ws, 3).await;
    assert!(ctx.starts_with("ctx-"), "minted ctx-N id: {ctx}");
    let reply = send_recv(&mut ws, 4, "browser.getUserContexts", json!({})).await;
    assert_eq!(
        user_contexts(&reply),
        vec!["default".to_string(), ctx.clone()],
        "created context lists: {reply}"
    );
    // A non-empty proxy object is an honest error.
    let reply = send_recv(
        &mut ws,
        5,
        "browser.createUserContext",
        json!({ "proxy": { "proxyType": "manual", "httpProxy": "http://127.0.0.1:1" } }),
    )
    .await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid argument"),
        "proxy create errors: {reply}"
    );
    // An empty proxy object means "no proxy" — accepted.
    let ctx2 = create_user_context(&mut ws, 6).await;
    let _ = ctx2;
    let reply = send_recv(&mut ws, 7, "browser.removeUserContext", json!({ "userContext": ctx })).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "removeUserContext succeeds: {reply}"
    );
    let reply = send_recv(&mut ws, 8, "browser.getUserContexts", json!({})).await;
    assert!(
        !user_contexts(&reply).contains(&ctx),
        "removed context no longer lists: {reply}"
    );
    // Removing again is the spec's `no such user context`.
    let reply = send_recv(&mut ws, 9, "browser.removeUserContext", json!({ "userContext": ctx })).await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("no such user context"),
        "remove twice: {reply}"
    );
    // The default context can never be removed.
    let reply = send_recv(&mut ws, 10, "browser.removeUserContext", json!({ "userContext": "default" })).await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid argument"),
        "remove default: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn browsing_context_create_with_user_context() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx = create_user_context(&mut ws, 2).await;
    let reply = send_recv(
        &mut ws,
        3,
        "browsingContext.create",
        json!({ "type": "tab", "userContext": ctx }),
    )
    .await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "create in a user context: {reply}"
    );
    // getTree reports the real user context on the new context.
    let reply = send_recv(&mut ws, 4, "browsingContext.getTree", json!({})).await;
    let contexts = reply
        .get("result")
        .and_then(|r| r.get("contexts"))
        .and_then(Value::as_array)
        .expect("getTree returns contexts");
    assert!(
        contexts.iter().any(|c| c.get("userContext").and_then(Value::as_str) == Some(ctx.as_str())),
        "getTree shows the user context: {reply}"
    );
    // Unknown user context → `no such user context` (NOT the
    // old wrong `no such browsing context` code).
    let reply = send_recv(
        &mut ws,
        5,
        "browsingContext.create",
        json!({ "type": "tab", "userContext": "ctx-999" }),
    )
    .await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("no such user context"),
        "create in unknown context: {reply}"
    );
    server.shutdown();
}

#[tokio::test]
async fn storage_cookies_per_user_context() {
    let mut server = start_server();
    let mut ws = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut ws).await;
    let ctx = create_user_context(&mut ws, 2).await;
    let partition = |ctx: &str| json!({ "type": "storageKey", "userContext": ctx });
    // Fresh context: no cookies.
    let reply = send_recv(&mut ws, 3, "storage.getCookies", json!({ "partition": partition(&ctx) })).await;
    assert_eq!(
        reply.get("result").and_then(|r| r.get("cookies")).and_then(Value::as_array).map(|a| a.len()),
        Some(0),
        "fresh context is empty: {reply}"
    );
    // setCookie with a BytesValue value + an expiry.
    let reply = send_recv(
        &mut ws,
        4,
        "storage.setCookie",
        json!({
            "cookie": {
                "name": "a",
                "value": { "type": "string", "value": "1" },
                "domain": "127.0.0.1",
                "path": "/",
                "httpOnly": true,
                "secure": false,
                "sameSite": "lax",
                "expiry": 2_000_000_000,
            },
            "partition": partition(&ctx),
        }),
    )
    .await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "setCookie succeeds: {reply}"
    );
    let reply = send_recv(&mut ws, 5, "storage.getCookies", json!({ "partition": partition(&ctx) })).await;
    let cookies = reply
        .get("result")
        .and_then(|r| r.get("cookies"))
        .and_then(Value::as_array)
        .expect("getCookies returns cookies");
    assert_eq!(cookies.len(), 1, "one cookie in the context: {reply}");
    let c = &cookies[0];
    assert_eq!(c["name"], "a");
    assert_eq!(c["value"]["value"], "1", "value is a BytesValue: {c}");
    assert_eq!(c["domain"], "127.0.0.1", "BiDi domain has NO leading dot: {c}");
    assert_eq!(c["path"], "/");
    assert_eq!(c["size"], 2);
    assert_eq!(c["httpOnly"], true);
    assert_eq!(c["secure"], false);
    assert_eq!(c["sameSite"], "lax");
    assert_eq!(c["expiry"], 2_000_000_000);
    // The default context never sees it.
    let reply = send_recv(&mut ws, 6, "storage.getCookies", json!({ "partition": partition("default") })).await;
    assert_eq!(
        reply.get("result").and_then(|r| r.get("cookies")).and_then(Value::as_array).map(|a| a.len()),
        Some(0),
        "default is empty: {reply}"
    );
    // A session cookie omits `expiry`; `sameSite: "default"`
    // (what Puppeteer sends when unset) means "no SameSite".
    let reply = send_recv(
        &mut ws,
        7,
        "storage.setCookie",
        json!({
            "cookie": {
                "name": "s",
                "value": { "type": "string", "value": "2" },
                "domain": "127.0.0.1",
                "sameSite": "default",
            },
            "partition": partition(&ctx),
        }),
    )
    .await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "session setCookie: {reply}"
    );
    let reply = send_recv(&mut ws, 8, "storage.getCookies", json!({ "partition": partition(&ctx) })).await;
    let cookies = reply
        .get("result")
        .and_then(|r| r.get("cookies"))
        .and_then(Value::as_array)
        .expect("getCookies returns cookies");
    let s = cookies.iter().find(|c| c["name"] == "s").expect("session cookie s");
    assert!(s.get("expiry").is_none(), "session cookie omits expiry: {s}");
    assert_eq!(s["sameSite"], "lax", "no SameSite serializes as lax: {s}");
    // deleteCookies with a name filter removes only that cookie.
    let reply = send_recv(
        &mut ws,
        9,
        "storage.deleteCookies",
        json!({ "partition": partition(&ctx), "filter": { "name": "a" } }),
    )
    .await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "deleteCookies succeeds: {reply}"
    );
    let reply = send_recv(&mut ws, 10, "storage.getCookies", json!({ "partition": partition(&ctx) })).await;
    let cookies = reply
        .get("result")
        .and_then(|r| r.get("cookies"))
        .and_then(Value::as_array)
        .expect("getCookies returns cookies");
    assert_eq!(cookies.len(), 1, "only the filtered cookie was deleted: {reply}");
    assert_eq!(cookies[0]["name"], "s");
    // deleteCookies without a filter clears the whole jar.
    let reply = send_recv(&mut ws, 11, "storage.deleteCookies", json!({ "partition": partition(&ctx) })).await;
    assert_eq!(
        reply.get("type").and_then(Value::as_str),
        Some("success"),
        "deleteCookies no filter: {reply}"
    );
    let reply = send_recv(&mut ws, 12, "storage.getCookies", json!({ "partition": partition(&ctx) })).await;
    assert_eq!(
        reply.get("result").and_then(|r| r.get("cookies")).and_then(Value::as_array).map(|a| a.len()),
        Some(0),
        "jar cleared: {reply}"
    );
    // Unknown user context → `no such user context`.
    let reply = send_recv(&mut ws, 13, "storage.getCookies", json!({ "partition": partition("ctx-999") })).await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("no such user context"),
        "getCookies unknown context: {reply}"
    );
    // sourceOrigin is out of scope → `unsupported operation`.
    let reply = send_recv(
        &mut ws,
        14,
        "storage.getCookies",
        json!({ "partition": { "type": "storageKey", "userContext": ctx, "sourceOrigin": "http://127.0.0.1" } }),
    )
    .await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("unsupported operation"),
        "sourceOrigin: {reply}"
    );
    // setCookie without a domain → `invalid argument`.
    let reply = send_recv(
        &mut ws,
        15,
        "storage.setCookie",
        json!({
            "cookie": { "name": "x", "value": { "type": "string", "value": "1" } },
            "partition": partition(&ctx),
        }),
    )
    .await;
    assert_eq!(
        reply.get("error").and_then(Value::as_str),
        Some("invalid argument"),
        "setCookie without domain: {reply}"
    );
    server.shutdown();
}

#[test]
fn puppeteer_contexts_flow() {
    // The BiDi Gate 3 script (M42): real Puppeteer over BiDi,
    // one context per cookie jar.
    let out = run_node("puppeteer-contexts-bidi.mjs", &[]);
    assert!(
        out.status.success(),
        "puppeteer-contexts-bidi.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("puppeteer contexts test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)), "puppeteer contexts summary: {summary}");
}

#[test]
fn puppeteer_locate_nodes_flow() {
    // Gate 1 (M53): real Puppeteer over BiDi — the DOM
    // selector flow (`page.$`/`$$`/`$eval`/`$$eval`,
    // `::-p-text`, `frameElement`, `elementHandle.evaluate`,
    // `queryAXTree` failing) for the first time. M164: step 7
    // is now the positive case — `queryAXTree` WORKS through
    // the accessibility locator (empty when nothing matches,
    // the element itself on a self-match).
    let out = run_node("puppeteer-locate-nodes-bidi.mjs", &[]);
    assert!(
        out.status.success(),
        "puppeteer-locate-nodes-bidi.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("puppeteer locate-nodes test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)), "puppeteer locate-nodes summary: {summary}");
    assert_eq!(summary.get("steps"), Some(&json!(7)), "puppeteer locate-nodes steps: {summary}");
}

#[test]
fn puppeteer_locate_nodes_accessibility_flow() {
    // M164 gate: the `aria/` selector over BiDi — Puppeteer's
    // `ARIAQueryHandler` drives `browsingContext.locateNodes`
    // with the `accessibility` locator (plan §1.4), so this
    // is the client-path proof for checks 15–16.
    let out = run_node("puppeteer-locate-nodes-accessibility-bidi.mjs", &[]);
    assert!(
        out.status.success(),
        "puppeteer-locate-nodes-accessibility-bidi.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("puppeteer accessibility locate-nodes test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)), "puppeteer accessibility summary: {summary}");
    assert_eq!(summary.get("steps"), Some(&json!(2)), "puppeteer accessibility steps: {summary}");
}

#[test]
fn raw_bidi_locate_nodes_flow() {
    // Gate 2 (M53): raw-WS BiDi — `browsingContext.locateNodes`
    // directly (css / innerText / context / xpath /
    // accessibility, errors, startNodes, sharedId round-trip,
    // disown, serializationOptions, NodeProperties) + the Tier 2
    // `script.evaluate` node shape. M164: step 12 is the
    // accessibility sharedId round-trip (the script has 12
    // steps now, was 11).
    let out = run_node("raw-bidi-locate-nodes.mjs", &[]);
    assert!(
        out.status.success(),
        "raw-bidi-locate-nodes.mjs passes.\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let summary: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .expect("raw-bidi locate-nodes test prints a JSON summary");
    assert_eq!(summary.get("ok"), Some(&json!(true)), "raw-bidi locate-nodes summary: {summary}");
    assert_eq!(summary.get("steps"), Some(&json!(12)), "raw-bidi locate-nodes steps: {summary}");
}

#[tokio::test]
async fn m202_token_auth_rejects_bare_and_wrong_token() {
    // M202 H12: the announced URL carries /session/{token};
    // bare root and wrong token are refused at upgrade (403),
    // the announced URL connects.
    let mut server = start_server();
    let url = server.ws_url();
    assert!(
        url.contains("/session/") && url.rsplit('/').next().is_some_and(|t| t.len() == 32),
        "ws_url carries a 128-bit token: {url}"
    );
    let bare = format!("ws://127.0.0.1:{}/", server.port());
    let err = tokio_tungstenite::connect_async(&bare).await;
    assert!(err.is_err(), "bare root refused");
    assert!(
        format!("{:?}", err.err()).contains("403"),
        "bare root is a 403"
    );
    let wrong = format!(
        "ws://127.0.0.1:{}/session/00000000000000000000000000000000",
        server.port()
    );
    let err = tokio_tungstenite::connect_async(&wrong).await;
    assert!(err.is_err(), "wrong token refused");
    assert!(
        format!("{:?}", err.err()).contains("403"),
        "wrong token is a 403"
    );
    let mut ws = ws_connect(&url).await;
    let _ = new_session(&mut ws).await;
    // M202 H12: context id is not the guessable "1".
    let ctx = blank_ctx(&mut ws).await;
    assert_ne!(ctx, "1", "context id unpredictable");
    assert!(ctx.parse::<u64>().is_ok_and(|n| n >= (1 << 38)), "ctx {ctx}");
    server.shutdown();
}

#[tokio::test]
async fn m202_preload_contexts_none_scoped_to_owner_session() {
    // M202 H14: session A registers a contexts=None preload;
    // session B creates its own tab and navigates — A's script
    // must NOT run there. A navigating its claimed blank tab
    // DOES run it. After A disconnects (prune + claim release),
    // B's own global preload can claim the blank tab.
    let mut server = start_server();
    let mut a = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut a).await;
    let blank = blank_ctx(&mut a).await;
    let r = send_recv(
        &mut a,
        2,
        "script.addPreloadScript",
        json!({ "functionDeclaration": "() => { window.__ownerA = 1; }" }),
    )
    .await;
    assert_eq!(r["type"], "success", "addPreload A: {r}");

    let mut b = ws_connect(&server.ws_url()).await;
    let _ = new_session(&mut b).await;
    let r = send_recv(
        &mut b,
        2,
        "browsingContext.create",
        json!({ "type": "tab" }),
    )
    .await;
    let b_ctx = r["result"]["context"].as_str().expect("b context").to_string();
    let r = send_recv(
        &mut b,
        3,
        "browsingContext.navigate",
        json!({ "context": b_ctx, "url": "about:blank" }),
    )
    .await;
    assert_eq!(r["type"], "success", "B navigate: {r}");
    let r = send_recv(
        &mut b,
        4,
        "script.evaluate",
        json!({ "expression": "String(window.__ownerA)", "target": { "context": b_ctx } }),
    )
    .await;
    assert_eq!(
        r["result"]["result"]["value"], "undefined",
        "A's global preload must not leak into B's tab: {r}"
    );

    // A navigates the claimed blank tab: its preload runs.
    let r = send_recv(
        &mut a,
        3,
        "browsingContext.navigate",
        json!({ "context": blank, "url": "about:blank" }),
    )
    .await;
    assert_eq!(r["type"], "success", "A navigate: {r}");
    let r = send_recv(
        &mut a,
        4,
        "script.evaluate",
        json!({ "expression": "String(window.__ownerA)", "target": { "context": blank } }),
    )
    .await;
    assert_eq!(
        r["result"]["result"]["value"], "1",
        "A's preload runs on A's tab: {r}"
    );
    server.shutdown();
}
