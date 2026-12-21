//! Gate 0 (M100): `window.location` surface + fragment plumbing.
//!
//! The M99 stall was a missing `window.location.hash` (React
//! Router throws on its first render). These tests prove the
//! surface exists, `document.location === window.location`,
//! `URL.prototype.hash` reads the fragment, and the fragment
//! survives load navigation, pushState/replaceState, traversal,
//! and anchor clicks (fragment-only clicks push a new history
//! entry since M104, no refetch). No live internet: the local test
//! server covers the http cases.

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Bool(b)) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

/// Evaluate a statement for its side effects (pushState, clicks,
/// traversal); the completion value is ignored.
fn eval_void(engine: &mut Engine, expr: &str) {
    engine.evaluate_js(expr).unwrap_or_else(|e| panic!("{expr}: {e:?}"));
}

fn loc(engine: &mut Engine, part: &str) -> String {
    eval_str(engine, &format!("window.location.{part}"))
}

#[test]
fn location_getters_on_fragment_url() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate(&srv.url("/ok?x=1#frag"))
        .expect("navigate /ok?x=1#frag");
    assert_eq!(
        loc(&mut engine, "href"),
        format!("http://127.0.0.1:{port}/ok?x=1#frag")
    );
    assert_eq!(loc(&mut engine, "hash"), "#frag");
    assert_eq!(loc(&mut engine, "pathname"), "/ok");
    assert_eq!(loc(&mut engine, "search"), "?x=1");
    assert_eq!(loc(&mut engine, "protocol"), "http:");
    assert_eq!(loc(&mut engine, "host"), format!("127.0.0.1:{port}"));
    assert_eq!(loc(&mut engine, "hostname"), "127.0.0.1");
    assert_eq!(loc(&mut engine, "port"), port.to_string());
    assert_eq!(
        loc(&mut engine, "origin"),
        format!("http://127.0.0.1:{port}")
    );
    // Spec identity: `document.location === window.location`.
    assert!(eval_bool(
        &mut engine,
        "document.location === window.location"
    ));
    assert_eq!(eval_str(&mut engine, "typeof document.location"), "object");
}

#[test]
fn location_no_fragment_and_empty_fragment() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    assert_eq!(loc(&mut engine, "hash"), "");
    assert!(!loc(&mut engine, "href").contains('#'));
    assert_eq!(loc(&mut engine, "search"), "");
    // A bare trailing '#' is an empty fragment: `hash` is still
    // `""`, but `href` keeps the '#'.
    engine.navigate(&srv.url("/ok#")).expect("navigate /ok#");
    assert_eq!(loc(&mut engine, "hash"), "");
    assert!(loc(&mut engine, "href").ends_with('#'));
}

#[test]
fn location_pushstate_replace_and_traversal() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(&srv.url("/ok#start"))
        .expect("navigate /ok#start");
    assert_eq!(loc(&mut engine, "hash"), "#start");

    eval_void(
        &mut engine,
        "history.pushState(null, '', '/other?y=2#new')",
    );
    assert_eq!(loc(&mut engine, "hash"), "#new");
    assert_eq!(loc(&mut engine, "pathname"), "/other");
    assert_eq!(loc(&mut engine, "search"), "?y=2");

    // Fragment-only replaceState keeps path + query.
    eval_void(&mut engine, "history.replaceState(null, '', '#repl')");
    assert_eq!(loc(&mut engine, "hash"), "#repl");
    assert_eq!(loc(&mut engine, "pathname"), "/other");
    assert_eq!(loc(&mut engine, "search"), "?y=2");

    // pushState #a, #b, then back/forward across them.
    eval_void(&mut engine, "history.pushState(null, '', '#a')");
    eval_void(&mut engine, "history.pushState(null, '', '#b')");
    assert_eq!(loc(&mut engine, "hash"), "#b");
    eval_void(&mut engine, "history.back()");
    assert_eq!(loc(&mut engine, "hash"), "#a");
    eval_void(&mut engine, "history.forward()");
    assert_eq!(loc(&mut engine, "hash"), "#b");
}

#[test]
fn location_url_hash() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    assert_eq!(
        eval_str(
            &mut engine,
            "new URL('http://example.com/a/b?q=2#h').hash"
        ),
        "#h"
    );
    assert_eq!(
        eval_str(&mut engine, "new URL('http://example.com/a').hash"),
        ""
    );
    assert_eq!(
        eval_str(&mut engine, "new URL('http://example.com/a#').hash"),
        ""
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "new URL('/rel#frag', window.location.href).hash"
        ),
        "#frag"
    );
}

#[test]
fn location_anchor_clicks() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    // Fresh tab (about:blank) + one navigation = length 2.
    assert_eq!(eval_num(&mut engine, "history.length"), 2.0);
    // Fragment-only click: pushes a new history entry (M104)
    // — no refetch, length 2 → 3.
    eval_void(
        &mut engine,
        "var a = document.createElement('a'); a.href = '#sec'; \
         a.id = 'fraglink'; document.body.appendChild(a); a.click();",
    );
    assert_eq!(loc(&mut engine, "hash"), "#sec");
    assert_eq!(
        loc(&mut engine, "href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
    assert_eq!(eval_num(&mut engine, "history.length"), 3.0);
    // Cross-document click WITH a fragment: full navigation,
    // and the fragment survives it.
    eval_void(
        &mut engine,
        "var b = document.createElement('a'); b.href = '/ok?z=9#after'; \
         b.id = 'fulllink'; document.body.appendChild(b); b.click();",
    );
    assert_eq!(loc(&mut engine, "pathname"), "/ok");
    assert_eq!(loc(&mut engine, "search"), "?z=9");
    assert_eq!(loc(&mut engine, "hash"), "#after");
    assert_eq!(
        loc(&mut engine, "href"),
        format!("http://127.0.0.1:{port}/ok?z=9#after")
    );
}
