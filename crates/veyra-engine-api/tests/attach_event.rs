//! Gate 0 (M100, Amendment 2): `attachEvent` / `detachEvent`
//! (IE legacy). React 19's input-value tracking falls back to
//! the IE path when `"oninput" in document` is false (Veyra
//! defines no `on*` IDL attributes yet): on every `focusin`
//! into an input it calls `target.attachEvent(
//! "onpropertychange", qn)`. The missing method threw an
//! uncaught TypeError on every focus — the mount gate's last
//! page error. These tests prove the registration is REAL:
//! an `attachEvent` listener fires when the event is
//! dispatched, and `detachEvent` removes it.

#![cfg(all(feature = "network", feature = "js"))]

use veyra_engine_api::{Config, Engine, JsValue};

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
    engine
        .evaluate_js(expr)
        .unwrap_or_else(|e| panic!("{expr}: {e:?}"));
}

fn load(engine: &mut Engine) {
    engine.load_html(
        "test",
        "<!DOCTYPE html><html><body>\
         <input id=\"a\" type=\"text\" value=\"orig\">\
         </body></html>",
    );
}

#[test]
fn attach_event_registers_and_fires() {
    let mut engine = Engine::new(Config::default());
    load(&mut engine);
    // Returns true; the listener fires on dispatch (genuine
    // registration in HostState::listeners, not a stub).
    assert!(eval_bool(
        &mut engine,
        "window.__n = 0; document.getElementById('a').attachEvent('onpropertychange', function () { window.__n++; })"
    ));
    eval_void(
        &mut engine,
        "document.getElementById('a').dispatchEvent(new Event('propertychange'))",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    eval_void(
        &mut engine,
        "document.getElementById('a').dispatchEvent(new Event('propertychange'))",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    // A `propertychange` listener does not fire for other types.
    eval_void(
        &mut engine,
        "document.getElementById('a').dispatchEvent(new Event('click'))",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    // The React call shape itself: focusin path must not throw.
    eval_void(
        &mut engine,
        "var i = document.getElementById('a'); i.attachEvent('onpropertychange', function () {});"
    );
}

#[test]
fn detach_event_removes_and_rejects_bad_args() {
    let mut engine = Engine::new(Config::default());
    load(&mut engine);
    eval_void(
        &mut engine,
        "window.__n = 0; window.__f = function () { window.__n++; }; \
         document.getElementById('a').attachEvent('onclick', window.__f);"
    );
    // detachEvent removes it: no more fires.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').detachEvent('onclick', window.__f)"
    ));
    eval_void(
        &mut engine,
        "document.getElementById('a').dispatchEvent(new Event('click'))",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 0.0);
    // Detaching again finds nothing: false.
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').detachEvent('onclick', window.__f)"
    ));
    // Missing "on" prefix: false, nothing registered.
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').attachEvent('click', window.__f)"
    ));
    // Non-function listener: false.
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').attachEvent('onclick', 42)"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').detachEvent('onclick', 42)"
    ));
    // The React `Qn()` shape: detach on a node that never
    // attached must not throw (focusout path).
    eval_void(
        &mut engine,
        "var i = document.getElementById('a'); i.detachEvent('onpropertychange', function () {});"
    );
    // `attachEvent` is a function on the element (the exact
    // thing React's `Kn` calls).
    assert_eq!(
        eval_str(&mut engine, "typeof document.getElementById('a').attachEvent"),
        "function"
    );
}
