//! Gate 0 (M57): JS history API + deferred traversal drain.
//!
//! `history.state` (null initially / after plain navigations),
//! `back()` / `forward()` / `go(delta)` (deferred via the
//! `after_js_for` drain, never inline), `pushState` /
//! `replaceState` (synchronous clone + same-origin validation,
//! deferred mutation), `scrollRestoration` (stored attribute),
//! `popstate` on `window` (`addEventListener` + `onpopstate`),
//! and the state lifecycle across traversals. No live internet:
//! `data:` pages cover the opaque-origin cases, the local test
//! server covers the same-origin URL cases.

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

fn page_html(marker: &str) -> String {
    // No `#` / `&` / `?`: the page is navigated to via a
    // `data:text/html,` URL. The `popstate` listener records
    // the event state (as JSON) into `window.__pop`; the fresh
    // `TabJs` rebuild on traversal resets it, so each load's
    // log holds exactly that load's `popstate` (if any).
    format!(
        "<title>Page {marker}</title><div id=\"m\">{marker}</div>\
        <script>window.__pop = [];\
        window.addEventListener('popstate', function(e) {{\
          window.__pop.push(JSON.stringify(e.state));\
        }});</script>"
    )
}

fn page_html_onpop(marker: &str) -> String {
    // Like `page_html`, but the script ALSO assigns
    // `window.onpopstate` — so the handler re-registers on every
    // load (a one-off assignment would NOT survive the fresh-
    // `TabJs` rebuild on traversal, same as Chrome: a new
    // document's scripts must re-assign it).
    format!(
        "<title>Page {marker}</title><div id=\"m\">{marker}</div>\
        <script>window.__pop = [];\
        window.addEventListener('popstate', function(e) {{\
          window.__pop.push(JSON.stringify(e.state));\
        }});\
        window.onpopstate = function(e) {{\
          window.__pop.push('on:' + JSON.stringify(e.state));\
        }};</script>"
    )
}

fn goto_data(engine: &mut Engine, marker: &str) {
    engine
        .navigate(&format!("data:text/html,{}", page_html(marker)))
        .unwrap();
}

fn goto_data_onpop(engine: &mut Engine, marker: &str) {
    engine
        .navigate(&format!("data:text/html,{}", page_html_onpop(marker)))
        .unwrap();
}

fn tab_id(engine: &Engine) -> u64 {
    engine.browser().active_tab().id
}

#[test]
#[cfg(feature = "js")]
fn methods_exist_and_state_is_null_initially() {
    let mut engine = Engine::new(Config::default());
    for method in ["back", "forward", "go", "pushState", "replaceState"] {
        assert_eq!(
            eval_str(&mut engine, &format!("typeof history.{method}")),
            "function"
        );
    }
    assert!(eval_bool(&mut engine, "history.state === null"));
    assert_eq!(eval_str(&mut engine, "history.scrollRestoration"), "auto");
    assert_eq!(eval_num(&mut engine, "history.length"), 1.0);
}

#[test]
#[cfg(feature = "js")]
fn push_state_round_trips_object_and_survives_back() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    engine
        .evaluate_js("history.pushState({n: 1, s: 'x', a: [1, 2], b: true})")
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "history.state.n === 1 && history.state.s === 'x' \
         && history.state.a[1] === 2 && history.state.b === true"
    ));
    goto_data(&mut engine, "B");
    assert!(eval_bool(&mut engine, "history.state === null"));
    engine.evaluate_js("history.back()").unwrap();
    // Back on A: the pushed state is restored, and the popstate
    // the traversal fired carried it.
    assert!(eval_bool(
        &mut engine,
        "history.state.n === 1 && history.state.a[0] === 1"
    ));
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 1.0);
    assert!(eval_bool(
        &mut engine,
        "JSON.parse(window.__pop[0]).s === 'x'"
    ));
}

#[test]
#[cfg(feature = "js")]
fn replace_state_then_back_restores_replaced_state() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    engine
        .evaluate_js("history.pushState({v: 1})")
        .unwrap();
    engine
        .evaluate_js("history.replaceState({v: 2})")
        .unwrap();
    assert_eq!(eval_num(&mut engine, "history.length"), 3.0);
    goto_data(&mut engine, "B");
    engine.evaluate_js("history.back()").unwrap();
    assert!(eval_bool(&mut engine, "history.state.v === 2"));
    assert!(eval_bool(
        &mut engine,
        "JSON.parse(window.__pop[0]).v === 2"
    ));
}

#[test]
#[cfg(feature = "js")]
fn push_state_without_url_keeps_url_plain_nav_pushes_null() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    let href_before = eval_str(&mut engine, "location.href");
    engine
        .evaluate_js("history.pushState({v: 1})")
        .unwrap();
    assert_eq!(eval_str(&mut engine, "location.href"), href_before);
    goto_data(&mut engine, "B");
    assert!(eval_bool(&mut engine, "history.state === null"));
}

#[test]
#[cfg(feature = "js")]
fn cross_origin_push_state_throws_and_function_state_throws() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    // `data:` documents have an opaque origin: ANY URL argument
    // throws a `SecurityError` (like Chrome on about:blank).
    assert!(engine
        .evaluate_js("history.pushState({}, '', '/x')")
        .is_err());
    assert!(engine
        .evaluate_js("history.pushState({}, '', 'http://example.com/')")
        .is_err());
    // A function is not structured-cloneable: `DataCloneError`.
    assert!(engine
        .evaluate_js("history.pushState(function() {})")
        .is_err());
    // The failed calls queued nothing: length unchanged, state
    // still null, and the next call works.
    assert_eq!(eval_num(&mut engine, "history.length"), 2.0);
    assert!(eval_bool(&mut engine, "history.state === null"));
    engine
        .evaluate_js("history.pushState({ok: true})")
        .unwrap();
    assert!(eval_bool(&mut engine, "history.state.ok === true"));
}

#[test]
#[cfg(feature = "js")]
fn go_out_of_range_and_forward_at_end_are_noops() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    engine.evaluate_js("history.forward()").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page B'"));
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 0.0);
    engine.evaluate_js("history.go(99)").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page B'"));
    engine.evaluate_js("history.go(-99)").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page B'"));
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 0.0);
}

#[test]
#[cfg(feature = "js")]
fn go_zero_reloads_and_keeps_forward_stack() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    engine.evaluate_js("history.back()").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page A'"));
    // `go(0)` reloads the current entry: no popstate, and the
    // forward entry survives (current 0, length 2 after the
    // blank + A + B... the fresh tab's blank is entry 0).
    engine.evaluate_js("history.go(0)").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page A'"));
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 0.0);
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (1, 3));
    engine.evaluate_js("history.forward()").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Page B'"));
}

#[test]
#[cfg(feature = "js")]
fn scroll_restoration_is_a_stored_attribute() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "A");
    engine
        .evaluate_js("history.scrollRestoration = 'manual'")
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "history.scrollRestoration"),
        "manual"
    );
    // Invalid values are ignored (spec), not thrown.
    engine
        .evaluate_js("history.scrollRestoration = 'bogus'")
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "history.scrollRestoration"),
        "manual"
    );
    engine
        .evaluate_js("history.scrollRestoration = 'auto'")
        .unwrap();
    assert_eq!(eval_str(&mut engine, "history.scrollRestoration"), "auto");
}

#[test]
#[cfg(feature = "js")]
fn onpopstate_assignment_fires_after_add_event_listener() {
    let mut engine = Engine::new(Config::default());
    // Part 1 — same document, synthetic dispatch: the page's
    // `addEventListener` handler is registered at load; the
    // `onpopstate` handler is assigned here. A dispatched
    // `popstate` runs both, in registration order.
    goto_data(&mut engine, "A");
    engine
        .evaluate_js(
            "window.onpopstate = function(e) { \
             window.__pop.push('on:' + JSON.stringify(e.state)); };",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onpopstate !== null"));
    engine
        .evaluate_js("window.dispatchEvent(new Event('popstate'))")
        .unwrap();
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 2.0);
    assert!(eval_bool(
        &mut engine,
        "window.__pop[1] === 'on:undefined'"
    ));
    // Assigning `null` clears the handler (the getter reads
    // `null`); the next dispatch fires only `addEventListener`.
    engine
        .evaluate_js("window.onpopstate = null;")
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onpopstate === null"));
    engine
        .evaluate_js("window.dispatchEvent(new Event('popstate'))")
        .unwrap();
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 3.0);

    // Part 2 — real traversal: the page assigns `onpopstate`
    // in its own script, so it re-registers after the rebuild,
    // and the traversal's `popstate` runs both handlers in order.
    goto_data_onpop(&mut engine, "A");
    engine
        .evaluate_js("history.pushState({v: 1})")
        .unwrap();
    goto_data(&mut engine, "B");
    engine.evaluate_js("history.back()").unwrap();
    assert_eq!(eval_num(&mut engine, "window.__pop.length"), 2.0);
    assert!(eval_bool(
        &mut engine,
        "JSON.parse(window.__pop[0]).v === 1"
    ));
    assert!(eval_bool(
        &mut engine,
        "window.__pop[1] === 'on:{\"v\":1}'"
    ));
}

#[test]
#[cfg(feature = "js")]
fn push_state_with_relative_url_changes_location_and_entry() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    engine
        .navigate_network(&srv.url("/hist-a"))
        .unwrap();
    engine
        .evaluate_js("history.pushState({p: 'A1'}, '', '/hist-b')")
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        srv.url("/hist-b")
    );
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (2, 3));
    assert_eq!(entries[2].url, srv.url("/hist-b"));
    // Traversing forward to the pushed entry loads the document
    // as it was when pushed (A's HTML) at the pushed URL.
    engine.evaluate_js("history.back()").unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    engine.evaluate_js("history.forward()").unwrap();
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        srv.url("/hist-b")
    );
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert!(eval_bool(&mut engine, "history.state.p === 'A1'"));
}

#[test]
#[cfg(feature = "js")]
fn push_state_with_absolute_cross_origin_url_throws() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine
        .navigate_network(&srv.url("/hist-a"))
        .unwrap();
    assert!(engine
        .evaluate_js("history.pushState({}, '', 'http://example.com/x')")
        .is_err());
    assert!(engine
        .evaluate_js("history.pushState({}, '', 'https://127.0.0.1:9/x')")
        .is_err());
    assert_eq!(eval_num(&mut engine, "history.length"), 2.0);
}

#[test]
#[cfg(feature = "js")]
fn fragment_only_push_state_creates_entry_with_fragment() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    engine
        .navigate_network(&srv.url("/hist-a"))
        .unwrap();
    engine
        .evaluate_js("history.pushState({p: 'f'}, '', '#sec')")
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{}/hist-a#sec", srv.url("").trim_end_matches('/'))
    );
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (2, 3));
    assert!(entries[2].url.ends_with("/hist-a#sec"));
}

#[test]
#[cfg(feature = "js")]
fn two_back_calls_in_one_evaluate_fire_two_popstates_in_order() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine
        .navigate_network(&srv.url("/hist-a"))
        .unwrap();
    engine
        .evaluate_js("history.pushState({p: 'A1'})")
        .unwrap();
    engine
        .navigate_network(&srv.url("/hist-b"))
        .unwrap();
    engine
        .evaluate_js("history.pushState({p: 'B1'})")
        .unwrap();
    // Two `back()` calls in ONE script task: the drain applies
    // them in order (B1 -> B, then B -> A1), each firing its own
    // `popstate` on the freshly loaded document. The fixture
    // appends every event state to `localStorage['pop-log']`,
    // which survives the rebuilds — order is observable there.
    engine
        .evaluate_js("history.back(); history.back();")
        .unwrap();
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert!(eval_bool(&mut engine, "history.state.p === 'A1'"));
    assert_eq!(
        eval_str(&mut engine, "localStorage.getItem('pop-log')"),
        "null;{\"p\":\"A1\"};"
    );
}
