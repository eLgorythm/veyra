//! `HyperClient` integration tests against the local test server.
//! No live internet is used here (see `live.rs` for the gated one).

#![cfg(feature = "network")]

use std::time::Duration;
use veyra_net::{HttpClient, HyperClient, NetConfig, NetError};

#[path = "common.rs"]
mod common;
use common::TestServer;

fn client() -> HyperClient {
    HyperClient::new(NetConfig::default()).unwrap()
}

#[test]
fn fetch_200_html() {
    let server = TestServer::start();
    let mut client = client();
    let resp = client.fetch("default", &server.url("/ok")).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.content_type().as_deref(), Some("text/html"));
    assert!(resp.text_lossy().contains("Local OK"));
    assert!(!resp.from_cache);
    assert_eq!(resp.final_url, server.url("/ok"));
}

#[test]
fn fetch_404_is_http_status_error() {
    let server = TestServer::start();
    let mut client = client();
    assert_eq!(
        client.fetch("default", &server.url("/not-found")).unwrap_err(),
        NetError::HttpStatus(404)
    );
}

#[test]
fn redirect_chain_reaches_final_url() {
    let server = TestServer::start();
    let mut client = client();
    let resp = client.fetch("default", &server.url("/redirect/3")).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.final_url, server.url("/ok"));
    assert!(resp.text_lossy().contains("Local OK"));
    // M39: the followed hops are recorded, in order — the engine
    // turns them into the `redirectResponse` chain.
    // /redirect/3 -> /2 -> /1 -> /0 -> /ok: four 302 hops.
    assert_eq!(resp.redirects.len(), 4);
    assert_eq!(resp.redirects[0].url, server.url("/redirect/3"));
    assert_eq!(resp.redirects[0].status, 302);
    assert_eq!(resp.redirects[1].url, server.url("/redirect/2"));
    assert_eq!(resp.redirects[2].url, server.url("/redirect/1"));
    assert_eq!(resp.redirects[3].url, server.url("/redirect/0"));
    assert!(resp.redirects[0].location.is_some());
    // Hop headers are kept (the Location that was followed).
    assert!(resp.redirects[0]
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("location")));
}

#[test]
fn redirect_chain_raw_reports_same_hops() {
    let server = TestServer::start();
    let mut client = client();
    let resp = client.fetch_raw("default", &server.url("/redirect/3")).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.redirects.len(), 4);
}

#[test]
fn net_error_text_maps_to_chrome_names() {
    use veyra_net::net_error_text;
    assert_eq!(
        net_error_text(&NetError::Dns("x".to_string())),
        "net::ERR_NAME_NOT_RESOLVED"
    );
    assert_eq!(
        net_error_text(&NetError::Tls("x".to_string())),
        "net::ERR_CERT_AUTHORITY_INVALID"
    );
    assert_eq!(
        net_error_text(&NetError::Connect("Connection refused".to_string())),
        "net::ERR_CONNECTION_REFUSED"
    );
    assert_eq!(
        net_error_text(&NetError::Connect("boom".to_string())),
        "net::ERR_FAILED"
    );
    assert_eq!(net_error_text(&NetError::Timeout), "net::ERR_TIMED_OUT");
    assert_eq!(
        net_error_text(&NetError::TooManyRedirects),
        "net::ERR_TOO_MANY_REDIRECTS"
    );
    assert_eq!(
        net_error_text(&NetError::Io("networking disabled".to_string())),
        "net::ERR_FAILED"
    );
}

#[test]
fn redirect_loop_hits_the_cap() {
    let server = TestServer::start();
    let mut client = client();
    assert_eq!(
        client.fetch("default", &server.url("/redirect-loop")).unwrap_err(),
        NetError::TooManyRedirects
    );
}

#[test]
fn slow_server_times_out() {
    let server = TestServer::start();
    let mut config = NetConfig::default();
    config.total_timeout = Duration::from_millis(100);
    let mut client = HyperClient::new(config).unwrap();
    assert_eq!(
        client.fetch("default", &server.url("/slow")).unwrap_err(),
        NetError::Timeout
    );
}

#[test]
fn body_over_the_cap_is_refused() {
    let server = TestServer::start();
    let mut client = client();
    assert_eq!(
        client.fetch("default", &server.url("/big")).unwrap_err(),
        NetError::BodyTooLarge {
            limit: NetConfig::default().max_body_bytes
        }
    );
}

#[test]
fn cookies_are_set_then_sent_back() {
    let server = TestServer::start();
    let mut client = client();
    client.fetch("default", &server.url("/set-cookie")).unwrap();
    assert!(client.cookie_count() >= 2);
    let echoed = client.fetch("default", &server.url("/echo-cookie")).unwrap();
    let body = echoed.text_lossy();
    assert!(body.contains("sess=abc"), "echoed cookies: {body}");
    assert!(body.contains("pref=dark"), "echoed cookies: {body}");
}

#[test]
fn cache_hit_serves_without_a_second_request() {
    let server = TestServer::start();
    let mut client = client();
    let first = client.fetch("default", &server.url("/ok")).unwrap();
    assert!(!first.from_cache);
    let second = client.fetch("default", &server.url("/ok")).unwrap();
    assert!(second.from_cache);
    assert_eq!(second.body, first.body);
    assert_eq!(server.hits("/ok"), 1);
    assert_eq!(client.cache_stats().0, 1);
}

#[test]
fn etag_revalidation_serves_the_cached_body() {
    let server = TestServer::start();
    let mut client = client();
    let first = client.fetch("default", &server.url("/etag")).unwrap();
    assert!(!first.from_cache);
    assert_eq!(first.body, b"<title>ETag page</title>");
    let second = client.fetch("default", &server.url("/etag")).unwrap();
    assert!(second.from_cache);
    assert_eq!(second.body, first.body);
    assert_eq!(server.hits("/etag"), 2); // 200 then 304
}

#[test]
fn no_store_is_never_cached() {
    let server = TestServer::start();
    let mut client = client();
    let first = client.fetch("default", &server.url("/nocache")).unwrap();
    assert!(!first.from_cache);
    let second = client.fetch("default", &server.url("/nocache")).unwrap();
    assert!(!second.from_cache);
    assert_eq!(server.hits("/nocache"), 2);
    assert_eq!(client.cache_stats().0, 0);
}

#[test]
fn connection_refused_is_a_connect_error() {
    let mut client = client();
    // Port 1 on loopback has no listener: refused, deterministically.
    let err = client.fetch("default", "http://127.0.0.1:1/").unwrap_err();
    assert!(
        matches!(err, NetError::Connect(_)),
        "expected Connect, got {err}"
    );
}

#[test]
fn unresolvable_host_is_a_dns_error() {
    let mut client = client();
    // `.invalid` is reserved (RFC 2606): the resolver answers NXDOMAIN.
    let err = client.fetch("default", "http://nonexistent.invalid/").unwrap_err();
    assert!(
        matches!(err, NetError::Dns(_) | NetError::Connect(_)),
        "expected Dns (or Connect), got {err}"
    );
}
