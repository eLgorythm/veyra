//! M42: cookie jar + HTTP cache partitioning per browser
//! context, through the real `HyperClient` (no engine).
//! A cookie set in context A is never sent in context B, and a
//! body cached under A's cookies is never served to B.

#![cfg(feature = "network")]

mod common;

use common::TestServer;
use veyra_net::{CookieInput, CookieJar, HyperClient, HttpClient, NetConfig};

const A: &str = "ctx-a";
const B: &str = "ctx-b";

fn client() -> HyperClient {
    HyperClient::new(NetConfig::default()).unwrap()
}

fn seed_input() -> CookieInput {
    CookieInput {
        name: "seed".to_string(),
        value: "x".to_string(),
        domain: Some("127.0.0.1".to_string()),
        host_only: true,
        path: "/".to_string(),
        expires: None,
        secure: false,
        http_only: false,
        same_site: None,
    }
}

fn body(resp: &veyra_net::HttpResponse) -> String {
    String::from_utf8_lossy(&resp.body).into_owned()
}

#[test]
fn cookies_are_not_sent_across_contexts() {
    let server = TestServer::start();
    let mut client = client();
    // A sets cookies; B never sees them.
    client.fetch(A, &server.url("/set-cookie")).unwrap();
    assert_eq!(client.cookie_count(), 2);
    let echoed_a = client.fetch(A, &server.url("/echo-cookie")).unwrap();
    assert!(body(&echoed_a).contains("sess=abc"), "A echo: {}", body(&echoed_a));
    assert!(body(&echoed_a).contains("pref=dark"));
    let echoed_b = client.fetch(B, &server.url("/echo-cookie")).unwrap();
    assert_eq!(body(&echoed_b), "(none)");
    // The jar counts are per context: A has 2, B has 0.
    assert_eq!(client.cookies_for_context(A).len(), 2);
    assert_eq!(client.cookies_for_context(B).len(), 0);
}

#[test]
fn cache_is_partitioned_by_context() {
    let server = TestServer::start();
    let mut client = client();
    // A sets a cookie, then fetches /personal (cached under A).
    client.fetch(A, &server.url("/set-cookie")).unwrap();
    let first = client.fetch(A, &server.url("/personal")).unwrap();
    assert!(body(&first).contains("sess=abc"), "A body: {}", body(&first));
    assert!(!first.from_cache);
    // B has no cookies: a cache hit from A would serve A's body.
    let b_first = client.fetch(B, &server.url("/personal")).unwrap();
    assert_eq!(body(&b_first), "personal for (none)");
    assert!(!b_first.from_cache);
    // A again: its own cached body (a real cache hit).
    let second = client.fetch(A, &server.url("/personal")).unwrap();
    assert!(second.from_cache);
    assert!(body(&second).contains("sess=abc"));
    // B sets its own cookie: a no-cache fetch shows it is sent.
    // (A plain fetch would still hit B's OWN cached "(none)"
    // entry — correct HTTP behaviour without `Vary: Cookie`:
    // a fresh cache entry is served regardless of cookies.)
    client.fetch(B, &server.url("/set-cookie")).unwrap();
    let b_second = client.fetch_no_cache(B, &server.url("/personal")).unwrap();
    assert!(body(&b_second).contains("sess=abc"));
    assert!(!b_second.from_cache);
    // And B's cached entry is still its own, not A's.
    let b_cached = client.fetch(B, &server.url("/personal")).unwrap();
    assert!(b_cached.from_cache);
    assert_eq!(body(&b_cached), "personal for (none)");
}

#[test]
fn cookie_access_methods_are_per_context() {
    let server = TestServer::start();
    let mut client = client();
    // An untouched context starts empty (the client is not the
    // registry — the engine validates existence, the client
    // just has no jar for it yet).
    assert!(client.cookies_for_context("ctx-9").is_empty());
    // Explicit insert + list.
    client.set_cookies_for_context(A, vec![seed_input()]);
    let listed = client.cookies_for_context(A);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "seed");
    assert!(listed[0].host_only);
    assert_eq!(listed[0].domain.as_deref(), Some("127.0.0.1"));
    // The seed is sent on a fetch in A only.
    let echoed_a = client.fetch(A, &server.url("/echo-cookie")).unwrap();
    assert_eq!(body(&echoed_a), "seed=x");
    let echoed_b = client.fetch(B, &server.url("/echo-cookie")).unwrap();
    assert_eq!(body(&echoed_b), "(none)");
    // Filtered delete (name only) removes it from A.
    client.delete_cookies_for_context(A, Some("seed"), None, None);
    assert!(client.cookies_for_context(A).is_empty());
    // Re-seed, then clear, then drop the whole context.
    client.set_cookies_for_context(A, vec![seed_input()]);
    client.clear_cookies_for_context(A);
    assert!(client.cookies_for_context(A).is_empty());
    client.set_cookies_for_context(A, vec![seed_input()]);
    client.fetch(A, &server.url("/personal")).unwrap();
    assert_eq!(client.cookie_count(), 1);
    client.drop_context(A);
    assert!(client.cookies_for_context(A).is_empty());
    assert_eq!(client.cookie_count(), 0);
    // The cache went with the context: a fresh fetch, not a hit.
    let again = client.fetch(A, &server.url("/personal")).unwrap();
    assert!(!again.from_cache);
    assert_eq!(body(&again), "personal for (none)");
}

#[test]
fn m201_samesite_enforced() {
    use veyra_core::parse_url;
    let mut jar = CookieJar::new();
    let set = parse_url("https://example.com/").unwrap();
    jar.store("strict=1; Path=/; SameSite=Strict", &set);
    jar.store("lax=1; Path=/; SameSite=Lax", &set);
    jar.store("def=1; Path=/", &set);
    jar.store("none=1; Path=/; SameSite=None; Secure", &set);
    jar.store("badnone=1; Path=/; SameSite=None", &set);
    let target = parse_url("https://example.com/x").unwrap();
    // Same-site: all but badnone (rejected at store).
    let h = jar.header_for_ctx(&target, Some("example.com"), false, "GET").unwrap();
    assert!(h.contains("strict=1") && h.contains("lax=1") && h.contains("none=1"), "{h}");
    assert!(!h.contains("badnone"), "{h}");
    // Cross-site subresource: only None.
    let h = jar.header_for_ctx(&target, Some("other.test"), false, "GET").unwrap();
    assert_eq!(h, "none=1");
    // Cross-site top navigation GET: Lax+default+None, no Strict.
    let h = jar.header_for_ctx(&target, Some("other.test"), true, "GET").unwrap();
    assert!(h.contains("lax=1") && h.contains("def=1") && !h.contains("strict=1"), "{h}");
    // Cross-site top navigation POST: only None.
    let h = jar.header_for_ctx(&target, Some("other.test"), true, "POST").unwrap();
    assert_eq!(h, "none=1");
    // Subdomain is same-site.
    let h = jar.header_for_ctx(&target, Some("sub.example.com"), false, "GET").unwrap();
    assert!(h.contains("strict=1"), "{h}");
}
