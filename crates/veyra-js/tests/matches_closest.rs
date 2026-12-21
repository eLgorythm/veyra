// `Element.matches` + `Element.closest` tests (M36).
//
// Each test builds a runtime from a small parsed HTML fixture and
// evaluates JS through it (the M24/M28 pattern: observations are
// read back as plain JS values through `eval`).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\" class=\"wrap\" role=\"main\"><form id=\"form\"><label id=\"lbl\">Name <input id=\"name\" type=\"text\"></label><button id=\"btn\" type=\"button\">Go</button><div id=\"target\" class=\"foo\" data-x=\"1\">hi</div><div id=\"plain\">x</div></form><div id=\"rolediv\" role=\"button\">rb</div><div id=\"rolelink\" role=\"link\">rl</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "matches_closest_test").expect("eval succeeds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "matches_closest_test")
        .unwrap_err()
        .to_string()
}

// §2.1 — `matches`: tag, case-insensitive tag, class, id.
#[test]
fn matches_tag_class_id() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.getElementById('target').matches('div')"));
    assert!(!eval_bool(&mut rt, "document.getElementById('target').matches('span')"));
    assert!(eval_bool(&mut rt, "document.getElementById('target').matches('DIV')"));
    assert!(eval_bool(&mut rt, "document.getElementById('target').matches('.foo')"));
    assert!(!eval_bool(&mut rt, "document.getElementById('target').matches('.bar')"));
    assert!(eval_bool(&mut rt, "document.getElementById('target').matches('#target')"));
    assert!(!eval_bool(&mut rt, "document.getElementById('target').matches('#plain')"));
}

// §2.1 — `matches`: comma lists.
#[test]
fn matches_comma_list() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').matches('input, textarea, select')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('target').matches('input, textarea, select')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('btn').matches('button, [role=button]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolediv').matches('button, [role=button]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain').matches('button, [role=button]')"
    ));
}

// §2.1 — `matches`: `[attr]` presence and `[attr=value]`.
#[test]
fn matches_attr() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').matches('[data-x]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('target').matches('[data-y]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolediv').matches('[role=button]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('rolediv').matches('[role=link]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolelink').matches('[role=link]')"
    ));
}

// §2.1 — `matches`: an invalid selector is a SyntaxError,
// never a silent `false`; a non-string argument is a TypeError.
#[test]
fn matches_invalid_selector_is_syntax_error() {
    let mut rt = new_rt();
    for src in [
        "document.getElementById('target').matches('div >>');",
        "document.getElementById('target').matches('[');",
        "document.getElementById('target').matches();",
    ] {
        let err = eval_err(&mut rt, src);
        assert!(
            err.contains("SyntaxError"),
            "expected SyntaxError, got: {err} (for {src})"
        );
    }
    // Parent correction (M36 §7): non-string is stringified
    // like Chrome — "123" is an invalid selector -> SyntaxError.
    let err = eval_err(
        &mut rt,
        "document.getElementById('target').matches(123);",
    );
    assert!(err.contains("SyntaxError"), "expected SyntaxError, got: {err}");
}

// §2.1 — `matches` on a DETACHED element still works
// (a selector does not care about document connection).
#[test]
fn matches_detached_element() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__d = document.createElement('div'); window.__d.setAttribute('class', 'foo');",
    );
    assert!(eval_bool(&mut rt, "window.__d.matches('div')"));
    assert!(eval_bool(&mut rt, "window.__d.matches('.foo')"));
    assert!(!eval_bool(&mut rt, "window.__d.matches('span')"));
    assert!(eval_bool(
        &mut rt,
        "window.__d.closest('div') === window.__d"
    ));
    assert!(eval_bool(&mut rt, "window.__d.closest('body') === null"));
}

// §2.2 — `closest`: self, nearest (not farthest) ancestor, null.
#[test]
fn closest_self_nearest_null() {
    let mut rt = new_rt();
    // Self when it matches.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').closest('div') === document.getElementById('target')"
    ));
    // Nearest ancestor, not the farthest: #target is inside
    // #form (a form) inside #app (a div) inside body — the
    // nearest div ancestor is #target itself (self), and for
    // 'form' it is #form.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').closest('form') === document.getElementById('form')"
    ));
    // Nearest of several: #name is inside <label> inside <form>;
    // closest('div') from #name is #app (label/form are not divs).
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').closest('div') === document.getElementById('app')"
    ));
    // No match at all.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').closest('span') === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').closest('article') === null"
    ));
}

// §2.2 — `closest`: comma list; invalid selector is the same
// SyntaxError as `matches`.
#[test]
fn closest_comma_list_and_invalid() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').closest('button, [role=button]') === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolediv').closest('button, [role=button]') === document.getElementById('rolediv')"
    ));
    // #btn is a <button> itself — closest finds self first.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('btn').closest('button, [role=button]') === document.getElementById('btn')"
    ));
    for src in [
        "document.getElementById('target').closest('div >>');",
        "document.getElementById('target').closest('[');",
    ] {
        let err = eval_err(&mut rt, src);
        assert!(
            err.contains("SyntaxError"),
            "expected SyntaxError, got: {err} (for {src})"
        );
    }
    // Parent correction (M36 §7): same stringify as `matches`.
    let err = eval_err(
        &mut rt,
        "document.getElementById('target').closest(123);",
    );
    assert!(err.contains("SyntaxError"), "expected SyntaxError, got: {err}");
}

// §1 — the EXACT selector strings Playwright's `retarget`
// uses, true/false on the right elements.
#[test]
fn retarget_selectors_verbatim() {
    let mut rt = new_rt();
    // "input, textarea, select"
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').matches('input, textarea, select')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('btn').matches('input, textarea, select')"
    ));
    // "button, [role=button], [role=checkbox], [role=radio]"
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('btn').matches('button, [role=button], [role=checkbox], [role=radio]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolediv').matches('button, [role=button], [role=checkbox], [role=radio]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain').matches('button, [role=button], [role=checkbox], [role=radio]')"
    ));
    // "button, [role=button], a, [role=link]"
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('btn').matches('button, [role=button], a, [role=link]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('rolelink').matches('button, [role=button], a, [role=link]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain').matches('button, [role=button], a, [role=link]')"
    ));
    // "a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]"
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').matches('a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('btn').matches('a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain').matches('a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]')"
    ));
    // "label"
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('lbl').matches('label')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').closest('label') === document.getElementById('lbl')"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('target').matches('label')"
    ));
}
