//! Gate 0 (M102): `hashchange` dispatch.
//!
//! Fragment-only anchor clicks and fragment-only traversals
//! dispatch `hashchange` at the window with `oldURL` / `newURL`
//! (full href forms); `pushState` / `replaceState` and
//! same-fragment clicks dispatch nothing. The `window.
//! onhashchange` handler (M101) fires through the same path as
//! `addEventListener`. Traversal tests use the `/hist-a` /
//! `/hist-b` pages (server.rs), whose script logs `hashchange`
//! to `localStorage['hash-log']` — traversals reload the
//! document, so only localStorage survives (the M57 popstate
//! pattern).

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

fn eval_void(engine: &mut Engine, expr: &str) {
    engine.evaluate_js(expr).unwrap();
}

/// The `hashchange` log: `''` when nothing fired (the key is
/// absent until the first event).
fn hash_log(engine: &mut Engine) -> String {
    eval_str(engine, "(localStorage.getItem('hash-log') || '')")
}

fn register_listeners(engine: &mut Engine) {
    // Both registration paths, `addEventListener` first so the
    // order in the log is deterministic (registration order).
    eval_void(
        engine,
        "window.__hc = []; \
         window.addEventListener('hashchange', function(e) { \
           window.__hc.push('ae:' + e.oldURL + '|' + e.newURL); \
           window.__flags = e.type + ',' + e.bubbles + ',' + e.cancelable; \
         }); \
         window.onhashchange = function(e) { \
           window.__hc.push('on:' + e.oldURL + '|' + e.newURL); \
         };",
    );
}

fn click_anchor(engine: &mut Engine, href: &str) {
    eval_void(
        engine,
        &format!(
            "var a = document.createElement('a'); a.href = '{href}'; \
             document.body.appendChild(a); a.click();"
        ),
    );
}

#[test]
#[cfg(feature = "js")]
fn fragment_only_click_dispatches_with_old_and_new_urls() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    click_anchor(&mut engine, "#sec");
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok|http://127.0.0.1:{port}/ok#sec;\
             on:http://127.0.0.1:{port}/ok|http://127.0.0.1:{port}/ok#sec"
        )
    );
    // Plain `Event`: not cancelable, does not bubble.
    assert_eq!(
        eval_str(&mut engine, "window.__flags"),
        "hashchange,false,false"
    );
}

#[test]
#[cfg(feature = "js")]
fn same_fragment_click_fires_nothing() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    click_anchor(&mut engine, "#sec");
    assert_eq!(eval_num(&mut engine, "window.__hc.length"), 2.0);
    // Two listeners fire per event (ae + on); the second click
    // to the SAME fragment must add no event at all.
    click_anchor(&mut engine, "#sec");
    assert_eq!(eval_num(&mut engine, "window.__hc.length"), 2.0);
}

#[test]
#[cfg(feature = "js")]
fn removing_the_fragment_fires() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate(&srv.url("/ok#sec"))
        .expect("navigate /ok#sec");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
    register_listeners(&mut engine);
    // Same document, fragment removed: `Some` -> `None` is a
    // fragment change, so `hashchange` fires.
    click_anchor(&mut engine, "/ok");
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok#sec|http://127.0.0.1:{port}/ok;\
             on:http://127.0.0.1:{port}/ok#sec|http://127.0.0.1:{port}/ok"
        )
    );
}

#[test]
#[cfg(feature = "js")]
fn push_state_and_replace_state_with_fragment_change_fire_nothing() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    eval_void(&mut engine, "history.pushState(null, '', '#pushed');");
    assert_eq!(
        eval_str(&mut engine, "location.hash"),
        "#pushed"
    );
    assert_eq!(eval_str(&mut engine, "window.__hc.join(';')"), "");
    eval_void(&mut engine, "history.replaceState(null, '', '#replaced');");
    assert_eq!(
        eval_str(&mut engine, "location.hash"),
        "#replaced"
    );
    assert_eq!(eval_str(&mut engine, "window.__hc.join(';')"), "");
}

#[test]
#[cfg(feature = "js")]
fn traversal_across_fragment_change_fires() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate_network(&srv.url("/hist-a"))
        .expect("navigate /hist-a");
    engine
        .navigate_network(&srv.url("/hist-a#sec"))
        .expect("navigate /hist-a#sec");
    assert_eq!(hash_log(&mut engine), "");
    // Back to the fragment-free entry: the fragment changes
    // `Some("sec")` -> `None`, so `hashchange` fires on the
    // landed document (and `popstate` fires too).
    eval_void(&mut engine, "history.back();");
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert_eq!(
        hash_log(&mut engine),
        format!("http://127.0.0.1:{port}/hist-a#sec->http://127.0.0.1:{port}/hist-a;")
    );
    assert!(eval_bool(
        &mut engine,
        "(localStorage.getItem('pop-log') || '').length > 0"
    ));
}

#[test]
#[cfg(feature = "js")]
fn traversal_same_fragment_fires_nothing_but_popstate_fires() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine
        .navigate_network(&srv.url("/hist-a#x"))
        .expect("navigate /hist-a#x");
    engine
        .navigate_network(&srv.url("/hist-b#x"))
        .expect("navigate /hist-b#x");
    assert_eq!(hash_log(&mut engine), "");
    // Back to a DIFFERENT document with the SAME fragment:
    // the fragment did not change, so no `hashchange` —
    // but `popstate` fires for every traversal.
    eval_void(&mut engine, "history.back();");
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert_eq!(hash_log(&mut engine), "");
    assert!(eval_bool(
        &mut engine,
        "(localStorage.getItem('pop-log') || '').length > 0"
    ));
}
