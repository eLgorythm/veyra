//! Gate 0 (M109): inline-handler scope chain Tier 2 —
//! `element → form owner → document → global` (WHATWG HTML
//! §8.1.8.1 step 9), captured at COMPILE time (the spec's
//! static model).
//!
//! The element layer resolves the element's own properties
//! (`id`); the form layer resolves the form owner's own
//! properties (`method`) for listed elements only; the
//! document layer resolves document-only properties
//! (`readyState`); precedence is element > form > document >
//! global; a non-listed element inside a form gets NO form
//! layer; an element outside any form gets NO form layer; a
//! throwing handler through the new compile path is recorded
//! exactly once and does not stop later handlers.
//!
//! Two probe choices differ from the plan text, both for a
//! reason recorded in the eval: the form layer is proven via
//! `method` (not `action` — `form.action` is the RESOLVED URL
//! and resolves to `""` against a `data:` document URL), and
//! the document layer via `readyState` (not `title` — the
//! element's own `title` IDL shadows the document layer,
//! exactly as in a real browser).

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn seen_is_undefined(engine: &mut Engine) -> bool {
    matches!(
        engine.evaluate_js("window.__seen"),
        Ok(JsValue::Undefined)
    )
}

fn dispatch_click(engine: &mut Engine, id: &str) {
    engine
        .evaluate_js(&format!(
            "document.getElementById('{id}').dispatchEvent(new Event('click'));"
        ))
        .unwrap();
}

#[test]
#[cfg(feature = "js")]
fn element_layer_resolves_own_id() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b1\" onclick=\"window.__seen = id\">x</button>",
        )
        .unwrap();
    dispatch_click(&mut engine, "b1");
    // `id` is the button's own property; without the chain it
    // would resolve to the global (`undefined`).
    assert_eq!(eval_str(&mut engine, "window.__seen"), "b1");
}

#[test]
#[cfg(feature = "js")]
fn form_layer_resolves_form_method_for_listed_element() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<form method=\"post\"><input id=\"b\" onclick=\"window.__seen = method\"></form>",
        )
        .unwrap();
    dispatch_click(&mut engine, "b");
    // The input has no `method` property and neither does the
    // document or the global — the value can only come from
    // the form-owner layer.
    assert_eq!(eval_str(&mut engine, "window.__seen"), "post");
}

#[test]
#[cfg(feature = "js")]
fn document_layer_resolves_ready_state() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<div id=\"b\" onclick=\"window.__seen = readyState\">x</div>",
        )
        .unwrap();
    dispatch_click(&mut engine, "b");
    // No element has `readyState` and no global does — the
    // value can only come from the document layer.
    assert_eq!(eval_str(&mut engine, "window.__seen"), "complete");
}

#[test]
#[cfg(feature = "js")]
fn precedence_element_beats_document_beats_global() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<html><head><title>Doc Title</title></head><body><button id=\"b\" title=\"btn-title\" onclick=\"window.__seen = title\">x</button></body></html>",
        )
        .unwrap();
    engine
        .evaluate_js("var title = 'global-title';")
        .unwrap();
    dispatch_click(&mut engine, "b");
    // Element (`btn-title`) beats document (`Doc Title`)
    // beats global (`global-title`).
    assert_eq!(eval_str(&mut engine, "window.__seen"), "btn-title");
}

#[test]
#[cfg(feature = "js")]
fn no_form_layer_for_non_listed_element_in_form() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<form method=\"post\"><div id=\"b\" onclick=\"window.__seen = method\">x</div></form>",
        )
        .unwrap();
    dispatch_click(&mut engine, "b");
    // A `<div>` inside a form has NO form owner per the spec —
    // `method` resolves to nothing.
    assert!(seen_is_undefined(&mut engine));
}

#[test]
#[cfg(feature = "js")]
fn no_form_layer_outside_any_form() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<input id=\"b\" onclick=\"window.__seen = method\">",
        )
        .unwrap();
    dispatch_click(&mut engine, "b");
    assert!(seen_is_undefined(&mut engine));
}

#[test]
#[cfg(feature = "js")]
fn throwing_handler_through_new_compile_path_recorded_once() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b1\" onclick=\"throw new Error('scope-boom')\">x</button><button id=\"b2\" onclick=\"window.__log.push('after')\">y</button>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    dispatch_click(&mut engine, "b1");
    dispatch_click(&mut engine, "b2");
    // The throw is recorded exactly once, and the later
    // handler still runs.
    assert_eq!(
        eval_str(&mut engine, "window.__log.join(',')"),
        "after"
    );
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "expected 1 script error, got {errors:?}");
    assert!(
        errors[0].message.contains("scope-boom"),
        "unexpected error: {}",
        errors[0].message
    );
}
