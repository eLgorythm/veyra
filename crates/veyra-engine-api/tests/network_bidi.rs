//! M59 Gate 0: BiDi network events at the engine level —
//! `redirect_count`, `protocol` and `from_cache` on the raw
//! `NetworkEvent`s, the CDP wire shape unchanged, and the
//! `getResponseBody` round-trip (string + binary → base64).
//! The BiDi JSON shapes themselves are pinned in the
//! `veyra-bidi` lib tests (`dispatch.rs`); the end-to-end
//! `network.getData` round-trip is pinned by Gates 1 + 2.

#![cfg(feature = "network")]

use veyra_engine_api::{
    Config, Engine, HttpResponse, NetworkEvent, NetworkFetchRecord, NetworkKind, NetworkLog,
};

#[path = "server.rs"]
mod server;
use server::TestServer;

/// The raw (unserialized) network events of one navigation.
fn raw_events(engine: &mut Engine) -> Vec<NetworkEvent> {
    engine.take_network_events()
}

/// `redirect_count` of each event, in emission order.
fn counts(events: &[NetworkEvent]) -> Vec<u32> {
    events
        .iter()
        .map(|e| match e {
            NetworkEvent::RequestWillBeSent { redirect_count, .. }
            | NetworkEvent::ResponseReceived { redirect_count, .. }
            | NetworkEvent::LoadingFinished { redirect_count, .. }
            | NetworkEvent::LoadingFailed { redirect_count, .. } => *redirect_count,
        })
        .collect()
}

/// M59: a one-hop redirect counts 0 → 1 → 2 across the chain
/// (RWS, RR, RWS, RR, LF) — the engine is the only place that
/// knows the hop index, so it is computed once, at emission.
#[test]
fn redirect_chain_counts_zero_one_two() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/redir")).unwrap();
    assert_eq!(title, "Redirect target");
    let events = raw_events(&mut engine);
    assert_eq!(counts(&events), [0, 0, 1, 1, 1], "events: {events:?}");
    // The hop response is the 302; the final response is 200 —
    // both report the real negotiated version, never cached.
    for e in &events {
        if let NetworkEvent::ResponseReceived {
            response,
            protocol,
            from_cache,
            ..
        } = e
        {
            assert_eq!(protocol, "http/1.1", "response: {response:?}");
            assert!(!from_cache, "response: {response:?}");
        }
    }
    let statuses: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            NetworkEvent::ResponseReceived { response, .. } => {
                response["status"].as_u64()
            }
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [302, 200], "events: {events:?}");
    // CDP wire shape unchanged: no new fields leak into `to_json`.
    for e in &events {
        let params = e.to_json("1");
        let text = params.to_string();
        assert!(!text.contains("redirectCount"), "params: {params:?}");
        assert!(!text.contains("\"protocol\""), "params: {params:?}");
        assert!(!text.contains("fromCache"), "params: {params:?}");
    }
}

/// M59: a direct document counts 0 throughout, with the real
/// protocol and a retained string body.
#[test]
fn direct_document_counts_zero() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).unwrap();
    let loader_id = engine.current_loader_id().to_string();
    let events = raw_events(&mut engine);
    assert_eq!(counts(&events), [0, 0, 0], "events: {events:?}");
    assert!(matches!(
        &events[2],
        NetworkEvent::LoadingFinished {
            kind: NetworkKind::Document,
            ..
        }
    ));
    let (body, base64) = engine.get_response_body(&loader_id).unwrap();
    assert!(!base64);
    assert!(body.contains("Local OK"), "body: {body:?}");
}

/// M59: a 404 is `responseStarted` + `responseCompleted` with
/// status 404 — never `fetchError` (Chrome behaviour, M39).
#[test]
fn not_found_is_response_completed_not_fetch_error() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/not-found")).unwrap();
    let events = raw_events(&mut engine);
    assert_eq!(counts(&events), [0, 0, 0], "events: {events:?}");
    assert!(matches!(
        &events[1],
        NetworkEvent::ResponseReceived { response, .. }
            if response["status"] == 404
    ));
    assert!(matches!(
        &events[2],
        NetworkEvent::LoadingFinished { .. }
    ));
    assert!(!events
        .iter()
        .any(|e| matches!(e, NetworkEvent::LoadingFailed { .. })));
}

/// M59: a refused host is `beforeRequestSent` + `fetchError`
/// with the engine's real `net::ERR_*` text, at hop 0.
#[test]
fn failed_navigation_is_fetch_error_with_engine_text() {
    let mut engine = Engine::new(Config::default());
    let err = engine.navigate("http://127.0.0.1:1/").unwrap_err();
    assert!(format!("{err:?}").contains("Network"), "err: {err:?}");
    let events = raw_events(&mut engine);
    assert_eq!(events.len(), 2, "events: {events:?}");
    assert_eq!(counts(&events), [0, 0], "events: {events:?}");
    assert!(matches!(
        &events[1],
        NetworkEvent::LoadingFailed { error_text, .. }
            if error_text.contains("net::ERR_CONNECTION_REFUSED")
    ));
}

/// M59: a cacheable subresource served from the in-memory cache
/// reports `from_cache: true` with the stored version — on the
/// FIRST navigation already, because the M46 preload thread
/// warms the shared cache before the loader re-reads it (see
/// `start_preload`: "the shared HTTP cache holds the bodies,
/// and the loader re-reads them from cache"). The document
/// itself is never preloaded, so it reports `false`; a
/// `fetch()` (never preloaded, no cache headers) also reports
/// `false`.
#[test]
fn cache_hit_reports_from_cache_true() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page-personal")).unwrap();
    let first = raw_events(&mut engine);
    let doc_first = first.iter().find_map(|e| match e {
        NetworkEvent::ResponseReceived { from_cache, .. } => Some(*from_cache),
        _ => None,
    });
    assert_eq!(doc_first, Some(false), "events: {first:?}");
    let css_first = first.iter().find_map(|e| match e {
        NetworkEvent::ResponseReceived { response, from_cache, .. }
            if response["url"]
                .as_str()
                .is_some_and(|u| u.ends_with("/personal.css")) =>
        {
            Some(*from_cache)
        }
        _ => None,
    });
    // True on the first load: preloaded into the cache by M46.
    assert_eq!(css_first, Some(true), "events: {first:?}");
    engine.navigate(&srv.url("/page-personal")).unwrap();
    let second = raw_events(&mut engine);
    let css_second = second.iter().find_map(|e| match e {
        NetworkEvent::ResponseReceived {
            response,
            protocol,
            from_cache,
            ..
        } if response["url"]
            .as_str()
            .is_some_and(|u| u.ends_with("/personal.css")) =>
        {
            Some((protocol.clone(), *from_cache))
        }
        _ => None,
    });
    assert_eq!(
        css_second,
        Some(("http/1.1".to_string(), true)),
        "events: {second:?}"
    );
    // A `fetch()` is never preloaded: its response reports the
    // real version with `from_cache: false`.
    engine.navigate(&srv.url("/page-fetch.html")).unwrap();
    // M208: fetch is async — poll ticks until its network
    // record lands (bounded), accumulating drained events.
    let mut fetch_events = Vec::new();
    for _ in 0..500 {
        let _ = engine.tick_js(std::time::Instant::now());
        fetch_events.extend(raw_events(&mut engine));
        if fetch_events.iter().any(|e| matches!(e, NetworkEvent::ResponseReceived { kind: NetworkKind::Fetch, .. })) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let fetch_rr = fetch_events
        .into_iter()
        .find_map(|e| match e {
            NetworkEvent::ResponseReceived {
                kind: NetworkKind::Fetch,
                protocol,
                from_cache,
                ..
            } => Some((protocol, from_cache)),
            _ => None,
        });
    assert_eq!(
        fetch_rr,
        Some(("http/1.1".to_string(), false)),
        "no Fetch responseReceived"
    );
}

/// M59: the body store round-trips a string body as `string`
/// and a non-UTF-8 body as `base64` (what `network.getData`
/// returns). `NetworkLog::get_response_body` returns the RAW
/// bytes + the flag; the base64 encoding lives in
/// `Engine::get_response_body_for` — so the binary half is
/// proven at the Engine level, against the real `/img.png`
/// subresource of `/page.html`.
#[test]
fn get_response_body_round_trip_string_and_binary() {
    let mut log = NetworkLog::new();
    let text = HttpResponse::synthetic(
        "http://example.com/a",
        200,
        vec![("content-type".to_string(), "text/plain".to_string())],
        b"hello".to_vec(),
    );
    log.record_document_ok(&text, "loader-a", "http://example.com/a", "GET", None);
    let (body, base64) = log.get_response_body("loader-a").unwrap();
    assert!(!base64);
    assert_eq!(body, b"hello".to_vec());
    // The synthetic response reports the conventional version.
    let events = log.take_pending_events();
    assert!(matches!(
        &events[1],
        NetworkEvent::ResponseReceived { protocol, .. }
            if protocol == "http/1.1"
    ));

    let png_magic: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0xFF, 0x00, 0xFE];
    let binary = HttpResponse::synthetic(
        "http://example.com/b",
        200,
        vec![(
            "content-type".to_string(),
            "image/png".to_string(),
        )],
        png_magic.clone(),
    );
    log.record_document_ok(&binary, "loader-b", "http://example.com/b", "GET", None);
    let (stored, base64) = log.get_response_body("loader-b").unwrap();
    assert!(base64);
    assert_eq!(stored, png_magic);

    // Engine level: the PNG subresource's body comes back as a
    // base64 string that decodes to the fixture bytes.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    let events = raw_events(&mut engine);
    let img_id = events
        .iter()
        .find_map(|e| match e {
            NetworkEvent::RequestWillBeSent {
                request_id,
                kind: NetworkKind::Image,
                ..
            } => Some(request_id.clone()),
            _ => None,
        })
        .expect("Image requestWillBeSent");
    let (encoded, base64) = engine.get_response_body(&img_id).unwrap();
    assert!(base64, "PNG bytes are not valid UTF-8");
    let decoded =
        veyra_engine_api::decode_base64(&encoded).expect("base64 decodes");
    let expected = veyra_engine_api::decode_base64(server::PNG_100_B64)
        .expect("test PNG fixture decodes");
    assert_eq!(decoded, expected);
}

/// M65: the request-body half of the round-trip — a string
/// request body comes back as `string`, a non-UTF-8 one as
/// `base64`. No wire path can produce a non-UTF-8 request body
/// today (the JS binding lossy-converts every string body to
/// UTF-8), so the binary half is proven at the log level with
/// directly-constructed fetch records, the same shape as the
/// response-body test above.
#[test]
fn get_request_body_round_trip_string_and_binary() {
    fn record(id: &str, method: &str, body: Option<Vec<u8>>) -> NetworkFetchRecord {
        NetworkFetchRecord {
            request_id: id.to_string(),
            url: "http://example.com/echo".to_string(),
            final_url: "http://example.com/echo".to_string(),
            document_url: "http://example.com/doc".to_string(),
            kind: NetworkKind::Fetch,
            method: method.to_string(),
            request_body: body,
            status: Some(200),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            mime_type: "application/json".to_string(),
            body: Some(b"{}".to_vec()),
            redirects: vec![],
            error_text: None,
            version: "http/1.1".to_string(),
            from_cache: false,
            http_response: None,
        }
    }
    let mut log = NetworkLog::new();
    log.record_fetch(record("req-str", "POST", Some(b"hello=world".to_vec())), "loader-1");
    let (body, base64) = log.get_request_body("req-str").unwrap();
    assert!(!base64);
    assert_eq!(body, b"hello=world".to_vec());
    let binary: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0xFF, 0x00, 0xFE];
    log.record_fetch(record("req-bin", "POST", Some(binary.clone())), "loader-1");
    let (stored, base64) = log.get_request_body("req-bin").unwrap();
    assert!(base64);
    assert_eq!(stored, binary);
    // A GET fetch record carries no request body — empty bytes.
    log.record_fetch(record("req-get", "GET", None), "loader-1");
    let (empty, base64) = log.get_request_body("req-get").unwrap();
    assert!(!base64);
    assert!(empty.is_empty());
}
