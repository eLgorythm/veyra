//! Engine-level networking tests: `Engine::navigate` over `http(s)`
//! against the local test server. No live internet is used.

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, NavigationError, SearchEngine};

#[path = "server.rs"]
mod server;
use server::TestServer;

/// Serialize drained network events to their CDP params (the
/// shape the wire sees), with a fixed frame id.
fn event_params(engine: &mut Engine) -> Vec<serde_json::Value> {
    engine
        .take_network_events()
        .iter()
        .map(|e| e.to_json("1"))
        .collect()
}

#[test]
fn navigate_fetches_and_loads_the_page() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/ok")).unwrap();
    assert_eq!(title, "Local OK");
    assert_eq!(engine.document_title(), "Local OK");
    // History recorded the final URL.
    assert!(engine
        .browser()
        .global_history
        .iter()
        .any(|e| e.url == srv.url("/ok")));
    // The dirty chain ran through: a composite produces a frame
    // (styles/layout/paint/compositor all clean afterwards).
    let frame = engine.composite_now();
    assert!(frame.pixmap.width > 0);
    assert!(frame.pixmap.height > 0);
}

#[test]
fn navigate_non_html_is_refused() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let err = engine.navigate(&srv.url("/plain")).unwrap_err();
    assert!(matches!(
        err,
        NavigationError::UnsupportedContentType(_)
    ));
}

/// M39: a 404 LOADS as the document (Chrome behaviour) — the
/// navigation succeeds with an empty title, `last_http_status`
/// is 404, and the network log shows `loadingFinished` with
/// status 404 (no `loadingFailed`).
#[test]
fn navigate_404_loads_as_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/not-found")).unwrap();
    assert_eq!(title, "");
    assert_eq!(engine.last_http_status(), Some(404));
    let events = event_params(&mut engine);
    assert_eq!(events.len(), 3, "events: {events:?}");
    assert_eq!(events[0]["requestId"], engine.current_loader_id());
    assert_eq!(events[0]["type"], "Document");
    assert_eq!(events[1]["response"]["status"], 404);
    assert_eq!(events[1]["response"]["statusText"], "Not Found");
    assert_eq!(events[2]["encodedDataLength"], 4); // "nope"
    // The body is retained for getResponseBody.
    let (body, base64) = engine
        .get_response_body(engine.current_loader_id())
        .unwrap();
    assert!(!base64);
    assert_eq!(body, "nope");
}

#[test]
fn search_query_goes_through_the_local_search_engine() {
    let srv = TestServer::start();
    let mut config = Config::default();
    config.default_search_engine = SearchEngine {
        name: "Local".to_string(),
        template: format!("http://127.0.0.1:{}/search?q={{q}}", srv.port),
    };
    let mut engine = Engine::new(config);
    let title = engine.navigate("rust browser").unwrap();
    assert!(title.contains("q=rust+browser"), "title: {title}");
}

#[test]
fn navigate_network_direct_and_http_client_access() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate_network(&srv.url("/ok")).unwrap();
    assert_eq!(title, "Local OK");
    // The client is reachable and usable directly.
    let resp = engine
        .http_client()
        .fetch("default", &srv.url("/ok"))
        .unwrap();
    assert_eq!(resp.status, 200);
    // Non-http(s) input to navigate_network is refused by scheme.
    let err = engine
        .navigate_network("data:text/html,<title>x</title>")
        .unwrap_err();
    assert!(matches!(err, NavigationError::UnsupportedScheme(_)));
}

// --- M39: network log ---

/// The document triplet comes first, with requestId == loaderId,
/// and carries the real response headers (never `{}`).
#[test]
fn network_log_records_document_triplet_first() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/ok")).unwrap();
    assert_eq!(title, "Local OK");
    let loader_id = engine.current_loader_id().to_string();
    let events = event_params(&mut engine);
    assert_eq!(events.len(), 3, "events: {events:?}");
    let (rws, rr, lf) = (&events[0], &events[1], &events[2]);
    assert_eq!(rws["requestId"], loader_id);
    assert_eq!(rws["loaderId"], loader_id);
    assert_eq!(rws["request"]["url"], srv.url("/ok"));
    assert_eq!(rws["request"]["method"], "GET");
    assert_eq!(rws["request"]["initialPriority"], "VeryHigh");
    assert_eq!(rws["type"], "Document");
    assert_eq!(rws["frameId"], "1");
    assert_eq!(rr["requestId"], loader_id);
    assert_eq!(rr["response"]["status"], 200);
    assert_eq!(rr["response"]["statusText"], "OK");
    assert_eq!(rr["response"]["mimeType"], "text/html");
    // Real headers, not an empty object.
    assert!(rr["response"]["headers"]["content-type"]
        .as_str()
        .unwrap()
        .contains("text/html"));
    assert_eq!(rr["response"]["fromDiskCache"], false);
    assert_eq!(lf["requestId"], loader_id);
    assert!(lf["encodedDataLength"].as_u64().unwrap() > 0);
    // Draining again yields nothing.
    assert!(engine.take_network_events().is_empty());
}

/// Subresources are recorded with their CDP types, in load
/// order, document first. A 404 stylesheet is
/// `responseReceived`(404) + `loadingFinished` — NOT
/// `loadingFailed` — because a response WAS received.
#[test]
fn network_log_records_subresources_with_types() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/page.html")).unwrap();
    assert_eq!(title, "Resource page");
    let events = event_params(&mut engine);
    let rws: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e.get("request").is_some())
        .collect();
    let kinds: Vec<&str> = rws
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["Document", "Stylesheet", "Stylesheet", "Script", "Image"],
        "kinds: {kinds:?} (events: {events:?})"
    );
    // The first request is the document, with requestId == loaderId.
    assert_eq!(rws[0]["requestId"], engine.current_loader_id());
    // Every subresource has its own fresh request id.
    let sub_ids: Vec<&str> = rws[1..]
        .iter()
        .map(|e| e["requestId"].as_str().unwrap())
        .collect();
    assert!(sub_ids.iter().all(|id| id.starts_with("req-")));
    assert!(sub_ids.iter().all(|id| *id != engine.current_loader_id()));
    // The missing stylesheet: responseReceived 404, then
    // loadingFinished — no loadingFailed anywhere in the log.
    let missing_rr = events
        .iter()
        .find(|e| {
            e.get("response").is_some()
                && e["response"]["url"] == srv.url("/missing.css")
        })
        .expect("missing.css responseReceived");
    assert_eq!(missing_rr["response"]["status"], 404);
    assert!(events.iter().all(|e| e.get("errorText").is_none()));
    // The image body is retained (binary → base64Encoded).
    let img_id = rws
        .iter()
        .find(|e| e["type"] == "Image")
        .unwrap()["requestId"]
        .as_str()
        .unwrap();
    let (body, base64) = engine.get_response_body(img_id).unwrap();
    assert!(base64);
    assert!(!body.is_empty());
    // The missing stylesheet's body is retained too (a 404 body
    // is still a body).
    let css_id = rws
        .iter()
        .find(|e| {
            e["type"] == "Stylesheet" && e["request"]["url"] == srv.url("/missing.css")
        })
        .unwrap()["requestId"]
        .as_str()
        .unwrap();
    let (body, base64) = engine.get_response_body(css_id).unwrap();
    assert!(!base64);
    assert_eq!(body, "unknown route");
}

/// A redirect reuses ONE requestId: two `requestWillBeSent`
/// with the same id, the second carrying `redirectResponse`
/// (the 302), then the final 200.
#[test]
fn network_log_redirect_reuses_request_id() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/redir")).unwrap();
    assert_eq!(title, "Redirect target");
    let loader_id = engine.current_loader_id().to_string();
    let events = event_params(&mut engine);
    let rws: Vec<&serde_json::Value> = events
        .iter()
        .filter(|e| e.get("request").is_some())
        .collect();
    assert_eq!(rws.len(), 2, "events: {events:?}");
    assert_eq!(rws[0]["requestId"], loader_id);
    assert_eq!(rws[1]["requestId"], loader_id);
    assert_eq!(rws[0]["request"]["url"], srv.url("/redir"));
    assert_eq!(rws[1]["request"]["url"], srv.url("/final"));
    assert!(rws[0].get("redirectResponse").is_none());
    let redirect_response = &rws[1]["redirectResponse"];
    assert_eq!(redirect_response["url"], srv.url("/redir"));
    assert_eq!(redirect_response["status"], 302);
    assert_eq!(redirect_response["statusText"], "Found");
    assert!(redirect_response["headers"]["location"]
        .as_str()
        .unwrap()
        .contains("/final"));
    // Full method sequence: RWS, RR(302), RWS, RR(200), LF.
    assert_eq!(
        events
            .iter()
            .map(|e| if e.get("request").is_some() {
                "requestWillBeSent"
            } else if e.get("response").is_some() {
                "responseReceived"
            } else {
                "loadingFinished"
            })
            .collect::<Vec<_>>(),
        [
            "requestWillBeSent",
            "responseReceived",
            "requestWillBeSent",
            "responseReceived",
            "loadingFinished"
        ]
    );
}

/// An unreachable host fails the navigation AND records
/// `requestWillBeSent` + `loadingFailed` with the Chrome
/// `net::ERR_*` text — never a fake success.
#[test]
fn network_log_failed_navigation_reports_err() {
    let mut engine = Engine::new(Config::default());
    let err = engine.navigate("http://127.0.0.1:1/").unwrap_err();
    assert!(
        matches!(err, NavigationError::Network(_)),
        "err: {err:?}"
    );
    let events = event_params(&mut engine);
    assert_eq!(events.len(), 2, "events: {events:?}");
    assert_eq!(events[0]["requestId"], engine.current_loader_id());
    assert_eq!(events[0]["type"], "Document");
    assert_eq!(events[1]["requestId"], engine.current_loader_id());
    let error_text = events[1]["errorText"].as_str().unwrap();
    assert!(
        error_text.contains("net::ERR_CONNECTION_REFUSED"),
        "errorText: {error_text}"
    );
    // No body to return for a failed request.
    assert_eq!(
        engine.get_response_body(engine.current_loader_id()),
        Err("body not retained".to_string())
    );
}

/// `fetch()` from page JS is recorded as kind Fetch, with its
/// body retained — and the page really received it.
#[test]
fn network_log_records_fetch_api() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/page-fetch.html")).unwrap();
    assert_eq!(title, "Fetch page");
    // M208: fetch is async — poll ticks until it renders.
    for _ in 0..500 {
        let _ = engine.tick_js(std::time::Instant::now());
        let t = engine.evaluate_js("document.getElementById('t').textContent");
        if matches!(&t, Ok(veyra_engine_api::JsValue::String(v)) if v == "{\"msg\":\"fetched\"}") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let text = engine
        .evaluate_js("document.getElementById('t').textContent")
        .unwrap();
    assert!(
        matches!(&text, veyra_engine_api::JsValue::String(s) if s == "{\"msg\":\"fetched\"}"),
        "text: {text:?}"
    );
    let events = event_params(&mut engine);
    let fetch_rws = events
        .iter()
        .find(|e| e.get("request").is_some() && e["type"] == "Fetch")
        .expect("Fetch requestWillBeSent");
    assert_eq!(fetch_rws["request"]["url"], srv.url("/data.json"));
    assert_eq!(fetch_rws["request"]["initialPriority"], "High");
    let fetch_id = fetch_rws["requestId"].as_str().unwrap();
    let (body, base64) = engine.get_response_body(fetch_id).unwrap();
    assert!(!base64);
    assert_eq!(body, "{\"msg\":\"fetched\"}");
}

/// M65: a JS `fetch()` POST records its method + request body
/// in the network log — `get_request_body` returns the exact
/// bytes for the POST, empty bytes for the document GET, and
/// errors for an unknown id.
#[test]
fn network_log_records_fetch_post_method_and_body() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/page-post.html")).unwrap();
    assert_eq!(title, "Post page");
    // M208: fetch is async — poll ticks until the POST echo
    // lands in the DOM (bounded).
    for _ in 0..500 {
        let _ = engine.tick_js(std::time::Instant::now());
        let t = engine.evaluate_js("document.getElementById('t').textContent");
        if matches!(&t, Ok(veyra_engine_api::JsValue::String(v)) if v.contains("method")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let text = engine
        .evaluate_js("document.getElementById('t').textContent")
        .unwrap();
    let echo: serde_json::Value = match &text {
        veyra_engine_api::JsValue::String(s) => serde_json::from_str(s).unwrap(),
        other => panic!("echo text: {other:?}"),
    };
    assert_eq!(echo["method"], "POST");
    assert_eq!(echo["body"], "hello=world");
    assert_eq!(echo["contentType"], "text/plain;charset=UTF-8");
    let events = event_params(&mut engine);
    let fetch_rws = events
        .iter()
        .find(|e| e.get("request").is_some() && e["type"] == "Fetch")
        .expect("Fetch requestWillBeSent");
    assert_eq!(fetch_rws["request"]["url"], srv.url("/echo-post"));
    assert_eq!(fetch_rws["request"]["method"], "POST");
    let fetch_id = fetch_rws["requestId"].as_str().unwrap();
    let (body, base64) = engine.get_request_body(fetch_id).unwrap();
    assert!(!base64);
    assert_eq!(body, "hello=world");
    // The document GET carries no request body — empty bytes,
    // never an error.
    let (doc_body, _) = engine
        .get_request_body(engine.current_loader_id())
        .unwrap();
    assert_eq!(doc_body, "");
    // Unknown ids error the same way as the response accessor.
    assert_eq!(
        engine.get_request_body("req-999999"),
        Err("unknown request id".to_string())
    );
}

/// A second navigation empties the store: the old document's
/// request id is unknown afterwards, the new one works.
#[test]
fn network_store_emptied_after_second_navigation() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).unwrap();
    let first_loader = engine.current_loader_id().to_string();
    assert!(engine.get_response_body(&first_loader).is_ok());
    engine.navigate(&srv.url("/final")).unwrap();
    assert_eq!(
        engine.get_response_body(&first_loader),
        Err("unknown request id".to_string())
    );
    let second_loader = engine.current_loader_id().to_string();
    assert_ne!(first_loader, second_loader);
    let (body, _) = engine.get_response_body(&second_loader).unwrap();
    assert!(body.contains("final"));
    // Unknown ids error the same way.
    assert_eq!(
        engine.get_response_body("req-999999"),
        Err("unknown request id".to_string())
    );
}
