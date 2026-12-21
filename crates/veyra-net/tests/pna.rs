//! M202 H10/H5: Private Network Access enforcement through
//! the real `HyperClient` — DNS-resolved target validation
//! (rebinding shape via `localhost`), PNA preflight opt-in /
//! deny, pool-class separation, and SameSite
//! site-for-cookies from the top-level URL.
//!
//! The test server is on 127.0.0.1; a "public page" initiator
//! is `https://public.example/` (hostname initiator = public
//! by rule). No live internet: every target is loopback.

#![cfg(feature = "network")]

mod common;

use common::TestServer;
use veyra_net::{
    CookieInput, FetchRequest, HyperClient, HttpClient, NetConfig, NetError,
    RequestContext, RequestKind,
};

fn client() -> HyperClient {
    HyperClient::new(NetConfig::default()).unwrap()
}

fn fetch_from(
    client: &mut HyperClient,
    url: &str,
    initiator: Option<&str>,
    kind: RequestKind,
) -> Result<veyra_net::HttpResponse, NetError> {
    let mut fr = FetchRequest::new("ctx", url);
    fr.use_cache = false;
    fr.req_ctx = RequestContext::new(initiator.map(|s| s.to_string()), kind);
    client.fetch_request(&fr)
}

#[test]
fn pna_public_to_loopback_without_optin_blocked() {
    let server = TestServer::start();
    let mut client = client();
    // /pna-deny answers the preflight without
    // Access-Control-Allow-Private-Network: the main request
    // must never be sent.
    let err = fetch_from(
        &mut client,
        &server.url("/pna-deny"),
        Some("https://public.example/"),
        RequestKind::Fetch,
    )
    .unwrap_err();
    assert!(matches!(err, NetError::Blocked(_)), "{err:?}");
    assert_eq!(server.hits("OPTIONS /pna-deny"), 1);
    assert_eq!(server.hits("GET /pna-deny"), 0);
}

#[test]
fn pna_public_to_loopback_with_optin_allowed_and_cached() {
    let server = TestServer::start();
    let mut client = client();
    let resp = fetch_from(
        &mut client,
        &server.url("/pna-ok"),
        Some("https://public.example/"),
        RequestKind::Fetch,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna ok");
    assert_eq!(server.hits("OPTIONS /pna-ok"), 1);
    assert_eq!(server.hits("GET /pna-ok"), 1);
    // Second request: preflight cache hit (max-age=600), no
    // second OPTIONS.
    let resp = fetch_from(
        &mut client,
        &server.url("/pna-ok"),
        Some("https://public.example/"),
        RequestKind::Fetch,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna ok");
    assert_eq!(server.hits("OPTIONS /pna-ok"), 1);
    assert_eq!(server.hits("GET /pna-ok"), 2);
    // A DIFFERENT public origin does not inherit the opt-in.
    let resp = fetch_from(
        &mut client,
        &server.url("/pna-ok"),
        Some("https://other.example/"),
        RequestKind::Fetch,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna ok");
    assert_eq!(server.hits("OPTIONS /pna-ok"), 2);
}

#[test]
fn pna_hostname_resolving_to_loopback_is_rebinding_shape() {
    // `localhost` is a hostname whose DNS answer is
    // loopback — the rebinding shape (a public-looking name
    // answering private). It must go through the same
    // preflight gate as the literal.
    let server = TestServer::start();
    let mut client = client();
    let deny = format!("http://localhost:{}/pna-deny", server.port);
    let err = fetch_from(
        &mut client,
        &deny,
        Some("https://public.example/"),
        RequestKind::Subresource,
    )
    .unwrap_err();
    assert!(matches!(err, NetError::Blocked(_)), "{err:?}");
    assert_eq!(server.hits("GET /pna-deny"), 0);
    let ok = format!("http://localhost:{}/pna-ok", server.port);
    let resp = fetch_from(
        &mut client,
        &ok,
        Some("https://public.example/"),
        RequestKind::Subresource,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna ok");
}

#[test]
fn pna_loopback_and_no_initiator_unaffected() {
    let server = TestServer::start();
    let mut client = client();
    // Loopback initiator (local dev / tests): no preflight.
    let resp = fetch_from(
        &mut client,
        &server.url("/pna-deny"),
        Some("http://127.0.0.1:9000/"),
        RequestKind::Fetch,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna deny");
    assert_eq!(server.hits("OPTIONS /pna-deny"), 0);
    // No initiator (automation goto): no preflight.
    let resp = fetch_from(&mut client, &server.url("/pna-deny"), None, RequestKind::Fetch)
        .unwrap();
    assert_eq!(resp.text_lossy(), "pna deny");
    assert_eq!(server.hits("OPTIONS /pna-deny"), 0);
    // Top-level GET navigation initiated by a public page:
    // exempt (user-visible navigation).
    let resp = fetch_from(
        &mut client,
        &server.url("/pna-deny"),
        Some("https://public.example/"),
        RequestKind::TopNavigation,
    )
    .unwrap();
    assert_eq!(resp.text_lossy(), "pna deny");
    assert_eq!(server.hits("OPTIONS /pna-deny"), 0);
}

#[test]
fn pna_redirect_public_to_loopback_blocked() {
    // A public URL redirecting into loopback is the same
    // attack as linking it: each hop re-runs enforcement.
    // Here the first hop is loopback with a public
    // initiator... which itself needs opt-in; use the
    // redirect route on the loopback server with opt-in
    // absent: /redirect/0 -> /ok, preflight to /redirect/0
    // gets no opt-in (route has none) and blocks.
    let server = TestServer::start();
    let mut client = client();
    let err = fetch_from(
        &mut client,
        &server.url("/redirect/0"),
        Some("https://public.example/"),
        RequestKind::Fetch,
    )
    .unwrap_err();
    assert!(matches!(err, NetError::Blocked(_)), "{err:?}");
    assert_eq!(server.hits("GET /ok"), 0);
}

#[test]
fn samesite_site_for_cookies_is_top_level() {
    let server = TestServer::start();
    let mut client = client();
    client.set_cookies_for_context(
        "ctx",
        vec![CookieInput {
            name: "strict".to_string(),
            value: "1".to_string(),
            domain: Some("127.0.0.1".to_string()),
            host_only: true,
            path: "/".to_string(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: Some("Strict".to_string()),
        }],
    );
    let url = server.url("/echo-cookie");
    // Cross-site iframe (initiator other.example) inside a
    // top page SAME-site with the target: Strict cookie IS
    // sent — site-for-cookies is the top level, not the
    // frame. (M201 judged by initiator and withheld it.)
    let mut fr = FetchRequest::new("ctx", &url);
    fr.use_cache = false;
    fr.req_ctx = RequestContext::new(
        Some("https://frame.other.example/".to_string()),
        RequestKind::Fetch,
    )
    .with_top_level(Some(format!("http://127.0.0.1:{}/", server.port)));
    let resp = client.fetch_request(&fr).unwrap();
    assert_eq!(resp.text_lossy(), "strict=1");
    // Same-site iframe inside a cross-site top page: the
    // request is third-party, Strict is withheld even
    // though the frame itself is same-site with the target.
    let mut fr = FetchRequest::new("ctx", &url);
    fr.use_cache = false;
    fr.req_ctx = RequestContext::new(
        Some(format!("http://127.0.0.1:{}/frame", server.port)),
        RequestKind::Fetch,
    )
    .with_top_level(Some("https://top.other.example/".to_string()));
    let resp = client.fetch_request(&fr).unwrap();
    assert_eq!(resp.text_lossy(), "(none)");
}
