//! Gate 0 (M110): JS `DOMContentLoaded` / `load` events to the
//! page — the M80 protocol side finally reaches page scripts.
//!
//! Order on a normal load (spec §1): `readystatechange`
//! (interactive) → `DOMContentLoaded` → `readystatechange`
//! (complete) → `load`. The JS `DOMContentLoaded` dispatch is
//! DEFERRED until after `run_scripts()` (the ordering trap —
//! a step-3 dispatch would fire into an empty room, since page
//! scripts register their listeners at step 5); the protocol
//! DCL at step 3 does not move. `load` dispatches at the
//! window (does not bubble); `<body onload>` fires through the
//! M119 shared window slot — the M110 §2.3 bridge (which ran
//! the body's entry separately, with `this` = the body) is
//! gone: the body's `onload` IS `window.onload`, one slot, and
//! the handler runs with `this` = the window (WHATWG HTML
//! §8.1.8.1 example: `<body onload="alert(this)">` → "[object
//! Window]"). A body's `addEventListener("load")` still does
//! NOT fire on window load.
//!
//! Two sequence sites are covered: `navigate` (data: URLs,
//! local-scheme path) and `load_html` (the shared
//! `load_html_impl` tail — network navigation, traversal).

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    matches!(engine.evaluate_js(expr), Ok(JsValue::Bool(true)))
}

/// Full fixture: head script registers DCL (document + window),
/// load (document + window), `window.onload`, and
/// `document.onreadystatechange`; body script registers the
/// body's `addEventListener("load")` (which must NOT fire) and
/// sets `__scriptRan`; `<body onload>` sets `__bodyOnload`.
/// Single-line on purpose: a newline inside a `data:` URL makes
/// `parse_url` reject it (control character) and `resolve_input`
/// misclassify it as a search query — a live DuckDuckGo
/// navigation that overflows the test stack (pre-existing,
/// out of scope for M110; see the eval §5).
const FIXTURE: &str = "<!DOCTYPE html><html><head><script>window.__dcl = null; window.__dclBubbles = null; window.__dclTargetIsDoc = null; window.__dclScriptRan = null; window.__dclWin = false; window.__load = null; window.__loadBubbles = null; window.__onload = false; window.__docLoad = false; window.__bodyListenerLoad = false; window.__rs = []; document.addEventListener(\"DOMContentLoaded\", (e) => { window.__dcl = document.readyState; window.__dclBubbles = e.bubbles; window.__dclTargetIsDoc = (e.target === document); window.__dclScriptRan = !!window.__scriptRan; }); window.addEventListener(\"DOMContentLoaded\", () => { window.__dclWin = true; }); document.addEventListener(\"load\", () => { window.__docLoad = true; }); window.addEventListener(\"load\", (e) => { window.__load = document.readyState; window.__loadBubbles = e.bubbles; }); window.onload = () => { window.__onload = true; }; document.onreadystatechange = () => { window.__rs.push(document.readyState); };</script></head><body onload=\"window.__bodyOnload = true; window.__bodyThisIsWindow = (this === window)\"><script>document.body.addEventListener(\"load\", () => { window.__bodyListenerLoad = true; }); window.__scriptRan = true;</script></body></html>";

fn navigate_fixture(engine: &mut Engine) {
    engine
        .navigate(&format!("data:text/html,{FIXTURE}"))
        .unwrap();
}

#[test]
#[cfg(feature = "js")]
fn dcl_fires_after_scripts_with_interactive_ready_state() {
    let mut engine = Engine::new(Config::default());
    navigate_fixture(&mut engine);
    // The ordering-trap proof: the DCL handler ran AFTER the
    // body script (`__scriptRan` was already true), and
    // readyState was still "interactive" while it ran.
    assert_eq!(eval_str(&mut engine, "window.__dcl"), "interactive");
    assert!(eval_bool(&mut engine, "window.__dclScriptRan"));
    assert!(eval_bool(&mut engine, "window.__dclBubbles"));
    assert!(eval_bool(&mut engine, "window.__dclTargetIsDoc"));
    // DCL bubbles: the window listener ran too.
    assert!(eval_bool(&mut engine, "window.__dclWin"));
}

#[test]
#[cfg(feature = "js")]
fn load_fires_at_window_with_complete_ready_state() {
    let mut engine = Engine::new(Config::default());
    navigate_fixture(&mut engine);
    assert_eq!(eval_str(&mut engine, "window.__load"), "complete");
    assert!(!eval_bool(&mut engine, "window.__loadBubbles"));
    assert!(eval_bool(&mut engine, "window.__onload"));
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
}

#[test]
#[cfg(feature = "js")]
fn document_and_body_listeners_do_not_see_window_load() {
    let mut engine = Engine::new(Config::default());
    navigate_fixture(&mut engine);
    // `load` targets the window and does not bubble: neither a
    // document `load` listener nor a body's
    // `addEventListener("load")` may fire.
    assert!(!eval_bool(&mut engine, "window.__docLoad"));
    assert!(!eval_bool(&mut engine, "window.__bodyListenerLoad"));
}

#[test]
#[cfg(feature = "js")]
fn body_onload_attribute_fires_with_window_as_this() {
    // M119: the attribute alone (no competing `window.onload`
    // write — the shared FIXTURE has one, and the head script
    // is the later writer there, so the attribute is shadowed
    // in that page). Its own page: fires once, `this` = window.
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head></head><body onload=\"window.__bodyOnload = true; window.__bodyThisIsWindow = (this === window)\"></body></html>",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.__bodyOnload"));
    assert!(eval_bool(&mut engine, "window.__bodyThisIsWindow"));
}

#[test]
#[cfg(feature = "js")]
fn readystatechange_fires_on_both_flips_in_order() {
    let mut engine = Engine::new(Config::default());
    navigate_fixture(&mut engine);
    assert_eq!(
        eval_str(&mut engine, "JSON.stringify(window.__rs)"),
        "[\"interactive\",\"complete\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn onreadystatechange_is_document_only() {
    let mut engine = Engine::new(Config::default());
    navigate_fixture(&mut engine);
    assert!(eval_bool(
        &mut engine,
        "\"onreadystatechange\" in document"
    ));
    assert_eq!(
        eval_str(&mut engine, "typeof document.onreadystatechange"),
        "function"
    );
    assert!(!eval_bool(
        &mut engine,
        "\"onreadystatechange\" in document.createElement(\"div\")"
    ));
    assert!(!eval_bool(
        &mut engine,
        "\"onreadystatechange\" in window"
    ));
}

#[test]
#[cfg(feature = "js")]
fn body_onload_idl_fires_with_window_as_this() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head></head><body><script>document.body.onload = function() { window.__bodyIdl = true; window.__bodyIdlThis = (this === window); };</script></body></html>",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.__bodyIdl"));
    assert!(eval_bool(&mut engine, "window.__bodyIdlThis"));
}

#[test]
#[cfg(feature = "js")]
fn scriptless_page_with_body_onload_still_fires_load() {
    // The deferred dispatch sits OUTSIDE the `run_scripts`
    // guard: a page with no scripts at all still fires `load`
    // (and the body-onload bridge still runs).
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head></head><body onload=\"window.__bodyOnload = true\"></body></html>",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.__bodyOnload"));
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
}

#[test]
#[cfg(feature = "js")]
fn load_html_path_fires_both_events() {
    // The shared `load_html_impl` tail (network navigation,
    // traversal, `load_html`) — the second sequence site.
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-dcl-load", FIXTURE);
    assert_eq!(eval_str(&mut engine, "window.__dcl"), "interactive");
    assert!(eval_bool(&mut engine, "window.__dclScriptRan"));
    assert_eq!(eval_str(&mut engine, "window.__load"), "complete");
    // M119: the fixture's body attribute is SHADOWED here —
    // the head script's `window.onload` is the later writer to
    // the one shared slot, so the attribute does not fire. (The
    // attribute-alone case is covered by
    // `body_onload_attribute_fires_with_window_as_this`.)
    assert!(!eval_bool(&mut engine, "window.__bodyOnload"));
    assert_eq!(
        eval_str(&mut engine, "JSON.stringify(window.__rs)"),
        "[\"interactive\",\"complete\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn throwing_dcl_listener_is_staged_once_and_load_still_fires() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head><script>document.addEventListener(\"DOMContentLoaded\", () => { throw new Error(\"dcl-boom\"); }); window.addEventListener(\"load\", () => { window.__loadFired = true; });</script></head><body></body></html>",
        )
        .unwrap();
    // M96: the throw is recorded exactly once, and the later
    // `load` dispatch still ran (a throwing DCL listener must
    // not stop the load).
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("dcl-boom"), "{}", errors[0].message);
    assert!(eval_bool(&mut engine, "window.__loadFired"));
}

#[test]
#[cfg(feature = "js")]
fn window_onload_wins_over_body_onload_attribute() {
    // M119 §2.1: one shared slot — the head script writes
    // `window.onload` AFTER the body attribute was parsed, so
    // it is the most recent writer and the ONLY handler that
    // fires. Pre-fix both fired (the M110 bridge ran the
    // body's entry in addition to the window dispatch).
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head><script>window.__win = 0; window.__body = 0; window.onload = () => { window.__win = window.__win + 1; };</script></head><body onload=\"window.__body = window.__body + 1\"><script>document.body.addEventListener(\"load\", () => { window.__bodyListener = true; });</script></body></html>",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.__win === 1"));
    assert!(eval_bool(&mut engine, "window.__body === 0"));
    // Control (M110 contract, unchanged): the body's
    // addEventListener("load") still does not fire.
    assert!(!eval_bool(&mut engine, "window.__bodyListener"));
}

#[test]
#[cfg(feature = "js")]
fn body_onload_idl_wins_over_window_onload() {
    // M119 §2.2: the reverse order — the body script writes
    // `document.body.onload` AFTER the head script wrote
    // `window.onload`, so the body IDL handler is the most
    // recent writer and the ONLY one that fires, with `this`
    // = the window.
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head><script>window.__win = 0; window.__body = 0; window.__winThis = null; window.onload = () => { window.__win = window.__win + 1; };</script></head><body><script>document.body.onload = function() { window.__body = window.__body + 1; window.__bodyThis = (this === window); };</script></body></html>",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.__body === 1"));
    assert!(eval_bool(&mut engine, "window.__win === 0"));
    assert!(eval_bool(&mut engine, "window.__bodyThis"));
}

#[test]
#[cfg(feature = "js")]
fn body_and_window_onload_read_back_each_other() {
    // M119 §2.3: read-back both directions, and `null`
    // clears both — the two accessors are views of ONE slot.
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head></head><body><script>window.__f = function() {}; window.__g = function() {}; document.body.onload = window.__f;</script></body></html>",
        )
        .unwrap();
    // The body IDL write shows through the window accessor.
    assert!(eval_bool(&mut engine, "window.onload === window.__f"));
    assert!(eval_bool(
        &mut engine,
        "document.body.onload === window.__f"
    ));
    // A window write shows through the body accessor.
    assert!(eval_bool(
        &mut engine,
        "window.onload = window.__g, window.onload === window.__g"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.body.onload === window.__g"
    ));
    // `null` via the window clears the body read-back.
    assert!(eval_bool(
        &mut engine,
        "window.onload = null, document.body.onload === null"
    ));
    // And `null` via the body clears the window read-back.
    assert!(eval_bool(
        &mut engine,
        "document.body.onload = window.__f, document.body.onload = null, window.onload === null"
    ));
}

#[test]
#[cfg(feature = "js")]
fn deleting_body_onload_attribute_clears_window_slot() {
    // M119 §2.4: removing the body's `onload` content
    // attribute clears the shared slot — the window read-back
    // goes null and nothing fires on a synthetic load
    // dispatch at the window.
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<!DOCTYPE html><html><head></head><body onload=\"window.__body = (window.__body || 0) + 1\"><script>window.__body = 0;</script></body></html>",
        )
        .unwrap();
    // The attribute handler fired exactly once on the real load.
    assert!(eval_bool(&mut engine, "window.__body === 1"));
    assert!(eval_bool(
        &mut engine,
        "document.body.removeAttribute(\"onload\"), window.onload === null"
    ));
    // A synthetic window load now fires nothing.
    assert!(eval_bool(
        &mut engine,
        "window.dispatchEvent(new Event(\"load\")), window.__body === 1"
    ));
}
