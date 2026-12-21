// M204 area A (ANTRE-2 batch B, CDP): targeted tests for
// H13 (real isolated worlds), H15 (console timer delivery),
// M13 (Log/Performance real, Audits/WebMCP honest errors),
// M14 (stub values refused honestly / defaults accepted).
// H16 (broadcast cap + Lagged disconnect) is covered by code
// inspection — a deterministic lag needs a >1024-event burst
// against a stalled receiver, which is timing-fragile here.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use veyra_devtools::DevToolsServer;

type Ws = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

fn http_get(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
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
    text.split("\r\n\r\n").nth(1).expect("body").to_string()
}

/// Send a request, collect interleaved events, return
/// (response, events).
async fn send_collect(
    ws: &mut Ws,
    id: u64,
    method: &str,
    params: Value,
) -> (Value, Vec<Value>) {
    let text = json!({ "id": id, "method": method, "params": params }).to_string();
    ws.send(Message::Text(text.into())).await.unwrap();
    let mut events = vec![];
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("response within 10s")
            .expect("stream open")
            .expect("message reads");
        if let Message::Text(t) = msg {
            let value: Value = serde_json::from_str(&t).expect("JSON");
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return (value, events);
            }
            events.push(value);
        }
    }
}

async fn page_ws(server: &DevToolsServer) -> Ws {
    let list: Value = serde_json::from_str(&http_get(server.port(), "/json/list")).unwrap();
    let url = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("page"))
        .and_then(|e| e.get("webSocketDebuggerUrl"))
        .and_then(Value::as_str)
        .expect("page ws url")
        .to_string();
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.expect("ws");
    // Consume the opening executionContextCreated.
    let _ = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
    ws
}

fn result_value(resp: &Value) -> Value {
    resp.get("result")
        .and_then(|r| r.get("result"))
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null)
}

async fn evaluate(ws: &mut Ws, id: u64, expr: &str, context: Option<u64>) -> Value {
    let mut params = json!({ "expression": expr, "returnByValue": true });
    if let Some(ctx) = context {
        params["contextId"] = json!(ctx);
    }
    let (resp, _) = send_collect(ws, id, "Runtime.evaluate", params).await;
    assert!(resp.get("error").is_none(), "evaluate {expr}: {resp}");
    result_value(&resp)
}

#[tokio::test]
async fn h13_isolated_world_main_frame() {
    let mut server = DevToolsServer::start(0).expect("server");
    let mut ws = page_ws(&server).await;
    let html = "data:text/html,<html><body><div id=x>hi</div><script>window.mainVar=41</script></body></html>";
    let (resp, _) = send_collect(&mut ws, 1, "Page.navigate", json!({ "url": html })).await;
    assert!(resp.get("error").is_none(), "{resp}");
    let frame_id = resp["result"]["frameId"].as_str().unwrap().to_string();

    let (resp, _) = send_collect(
        &mut ws,
        2,
        "Page.createIsolatedWorld",
        json!({ "frameId": frame_id, "worldName": "__utility__", "grantUniveralAccess": true }),
    )
    .await;
    assert!(resp.get("error").is_none(), "{resp}");
    let world_ctx = resp["result"]["executionContextId"].as_u64().unwrap();

    // Utility global invisible to main; main global invisible
    // to utility; DOM shared both ways.
    assert_eq!(
        evaluate(&mut ws, 3, "window.utilVar = 7; window.utilVar", Some(world_ctx)).await,
        json!(7.0)
    );
    assert_eq!(
        evaluate(&mut ws, 4, "typeof window.utilVar", None).await,
        json!("undefined")
    );
    assert_eq!(
        evaluate(&mut ws, 5, "typeof window.mainVar", Some(world_ctx)).await,
        json!("undefined")
    );
    assert_eq!(
        evaluate(
            &mut ws,
            6,
            "document.getElementById('x').textContent = 'from-util'; 'ok'",
            Some(world_ctx)
        )
        .await,
        json!("ok")
    );
    assert_eq!(
        evaluate(&mut ws, 7, "document.getElementById('x').textContent", None).await,
        json!("from-util")
    );

    // Object handle minted in the utility world works via
    // callFunctionOn without a contextId (world-tagged id).
    let (resp, _) = send_collect(
        &mut ws,
        8,
        "Runtime.evaluate",
        json!({ "expression": "({n: 5})", "contextId": world_ctx }),
    )
    .await;
    let object_id = resp["result"]["result"]["objectId"]
        .as_str()
        .expect("objectId")
        .to_string();
    let (resp, _) = send_collect(
        &mut ws,
        9,
        "Runtime.callFunctionOn",
        json!({
            "objectId": object_id,
            "functionDeclaration": "function() { return this.n + 1; }",
            "returnByValue": true,
        }),
    )
    .await;
    assert!(resp.get("error").is_none(), "{resp}");
    assert_eq!(result_value(&resp), json!(6.0));
    server.shutdown();
}

#[tokio::test]
async fn h13_isolated_world_child_frame() {
    let mut server = DevToolsServer::start(0).expect("server");
    let mut ws = page_ws(&server).await;
    let html = "data:text/html,<html><body><iframe srcdoc=\"<div id=y>frame</div><script>window.frameVar=3</script>\"></iframe></body></html>";
    let (resp, _) = send_collect(&mut ws, 1, "Page.navigate", json!({ "url": html })).await;
    assert!(resp.get("error").is_none(), "{resp}");
    let (resp, _) = send_collect(&mut ws, 2, "Page.getFrameTree", json!({})).await;
    let child_id = resp["result"]["frameTree"]["childFrames"][0]["frame"]["id"]
        .as_str()
        .expect("child frame id")
        .to_string();
    let (resp, _) = send_collect(
        &mut ws,
        3,
        "Page.createIsolatedWorld",
        json!({ "frameId": child_id, "worldName": "__utility__" }),
    )
    .await;
    assert!(resp.get("error").is_none(), "{resp}");
    let world_ctx = resp["result"]["executionContextId"].as_u64().unwrap();
    assert_eq!(
        evaluate(&mut ws, 4, "typeof window.frameVar", Some(world_ctx)).await,
        json!("undefined")
    );
    assert_eq!(
        evaluate(
            &mut ws,
            5,
            "document.getElementById('y').textContent",
            Some(world_ctx)
        )
        .await,
        json!("frame")
    );
    server.shutdown();
}

#[tokio::test]
async fn h15_console_timer_main_frame_delivered() {
    let mut server = DevToolsServer::start(0).expect("server");
    let mut ws = page_ws(&server).await;
    let html = "data:text/html,<html><body></body></html>";
    let _ = send_collect(&mut ws, 1, "Page.navigate", json!({ "url": html })).await;
    let _ = send_collect(
        &mut ws,
        2,
        "Runtime.evaluate",
        json!({ "expression": "setTimeout(() => console.log('timer-fired'), 30); 'armed'", "returnByValue": true }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The next command must carry the timer's console entry.
    let (_, events) = send_collect(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": "1", "returnByValue": true }),
    )
    .await;
    // Events after the response may still be in flight; read a
    // little more if needed via one more command.
    let mut all = events;
    if !all.iter().any(|e| {
        e.get("method").and_then(Value::as_str) == Some("Runtime.consoleAPICalled")
    }) {
        let (_, more) = send_collect(
            &mut ws,
            4,
            "Runtime.evaluate",
            json!({ "expression": "2", "returnByValue": true }),
        )
        .await;
        all.extend(more);
    }
    assert!(
        all.iter().any(|e| {
            e.get("method").and_then(Value::as_str) == Some("Runtime.consoleAPICalled")
                && e.to_string().contains("timer-fired")
        }),
        "timer console entry delivered: {all:?}"
    );
    server.shutdown();
}

#[tokio::test]
async fn m13_log_performance_real_audits_honest_error() {
    let mut server = DevToolsServer::start(0).expect("server");
    let mut ws = page_ws(&server).await;
    let (resp, _) = send_collect(&mut ws, 1, "Log.enable", json!({})).await;
    assert!(resp.get("error").is_none(), "{resp}");
    let (_, events) = send_collect(
        &mut ws,
        2,
        "Runtime.evaluate",
        json!({ "expression": "console.warn('log-me'); 1", "returnByValue": true }),
    )
    .await;
    let mut all = events;
    let (_, more) = send_collect(
        &mut ws,
        3,
        "Runtime.evaluate",
        json!({ "expression": "2", "returnByValue": true }),
    )
    .await;
    all.extend(more);
    assert!(
        all.iter().any(|e| {
            e.get("method").and_then(Value::as_str) == Some("Log.entryAdded")
                && e.to_string().contains("log-me")
        }),
        "Log.entryAdded delivered: {all:?}"
    );

    let (resp, _) = send_collect(&mut ws, 4, "Performance.getMetrics", json!({})).await;
    assert!(resp.get("error").is_none(), "{resp}");
    let names: Vec<&str> = resp["result"]["metrics"]
        .as_array()
        .expect("metrics array")
        .iter()
        .filter_map(|m| m.get("name").and_then(Value::as_str))
        .collect();
    assert!(names.contains(&"Documents"), "{names:?}");
    assert!(names.contains(&"Timestamp"), "{names:?}");
    assert!(
        !names.contains(&"JSHeapUsedSize"),
        "no fabricated heap metric: {names:?}"
    );

    // Audits.enable accepted (Puppeteer CDP enables it in
    // FrameManager.initialize; no issues detected = no events).
    let (resp, _) = send_collect(&mut ws, 5, "Audits.enable", json!({})).await;
    assert!(resp.get("error").is_none(), "Audits.enable accepted: {resp}");
    let (resp, _) = send_collect(&mut ws, 6, "WebMCP.enable", json!({})).await;
    assert!(resp.get("error").is_some(), "WebMCP.enable errors: {resp}");
    server.shutdown();
}

#[tokio::test]
async fn m14_stub_values_honest() {
    let mut server = DevToolsServer::start(0).expect("server");
    let mut ws = page_ws(&server).await;
    // Refused honestly.
    for (id, method, params) in [
        (1, "Target.createBrowserContext", json!({ "disposeOnDetach": false })),
        (2, "Target.setAutoAttach", json!({ "autoAttach": true, "flatten": false })),
        (3, "Browser.setDownloadBehavior", json!({ "behavior": "bogus" })),
        (4, "Network.setBypassServiceWorker", json!({ "bypass": "yes" })),
        (5, "Emulation.setFocusEmulationEnabled", json!({})),
    ] {
        let (resp, _) = send_collect(&mut ws, id, method, params).await;
        assert!(resp.get("error").is_some(), "{method} refused: {resp}");
    }
    // Defaults / vacuously-true values accepted.
    for (id, method, params) in [
        (6, "Target.createBrowserContext", json!({ "disposeOnDetach": true })),
        (7, "Browser.setDownloadBehavior", json!({ "behavior": "deny" })),
        (8, "Network.setBypassServiceWorker", json!({ "bypass": true })),
        (9, "Emulation.setFocusEmulationEnabled", json!({ "enabled": true })),
        (
            10,
            "Target.setAutoAttach",
            json!({ "autoAttach": false, "waitForDebuggerOnStart": true, "flatten": true }),
        ),
    ] {
        let (resp, _) = send_collect(&mut ws, id, method, params).await;
        assert!(resp.get("error").is_none(), "{method} accepted: {resp}");
    }
    server.shutdown();
}
