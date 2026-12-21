// Focus model tests (M38): `document.activeElement` /
// `hasFocus()` / `Node.getRootNode()` / `focus()` / `blur()`.
//
// Listener observations are written to `window.__*` globals by
// the callbacks themselves, so the assertions read plain JS
// values back through `eval` — the M24 / M28 pattern.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><input id=\"name\" value=\"Elfan\"><textarea id=\"bio\">hello</textarea><div id=\"box\">x</div><button id=\"btn\">b</button><a id=\"link\" href=\"/x\">l</a><input id=\"dis\" disabled value=\"d\"></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "focus_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

// §3.1 — nothing focused yet: `activeElement` is `<body>`.
#[test]
fn active_element_defaults_to_body() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.body"
    ));
}

// §3.1 — the single active document always has focus.
#[test]
fn has_focus_is_true() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.hasFocus() === true"));
}

// §3.1 — `getRootNode()` returns the document for in-document
// nodes, and the document's own root is itself. (The driver's
// `focusNode` path calls `node.getRootNode().activeElement`.)
#[test]
fn get_root_node_returns_document() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('name').getRootNode() === document"
    ));
    assert!(eval_bool(&mut rt, "document.getRootNode() === document"));
    eval(
        &mut rt,
        "window.__d = document.createElement('div');",
    );
    assert!(eval_bool(&mut rt, "__d.getRootNode() === __d"));
}

// §3.1 — `focus()` dispatches `focus` (no bubble) then
// `focusin` (bubbles): the body's `focus` listener must NOT
// fire, its `focusin` listener must.
#[test]
fn focus_dispatches_focus_then_focusin() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__order = []; const n = document.getElementById('name'); n.addEventListener('focus', () => window.__order.push('focus')); n.addEventListener('focusin', () => window.__order.push('focusin')); document.body.addEventListener('focus', () => window.__order.push('focus-body')); document.body.addEventListener('focusin', () => window.__order.push('focusin-body'));",
    );
    eval(&mut rt, "document.getElementById('name').focus();");
    assert_eq!(
        eval_str(&mut rt, "__order.join(',')"),
        "focus,focusin,focusin-body"
    );
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.getElementById('name')"
    ));
}

// §3.1 — focusing the already-focused element dispatches
// nothing (the driver calls `focus()` twice in `focusNode`).
#[test]
fn double_focus_is_noop() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__n = 0; const n = document.getElementById('name'); n.addEventListener('focus', () => window.__n += 1); n.focus(); n.focus();",
    );
    assert_eq!(eval_num(&mut rt, "__n"), 1.0);
}

// §3.1 — a non-focusable element and a disabled control are
// silent no-ops; the active element does not move.
#[test]
fn focus_non_focusable_is_noop() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__n = 0; document.body.addEventListener('focusin', () => window.__n += 1);",
    );
    eval(&mut rt, "document.getElementById('box').focus();");
    eval(&mut rt, "document.getElementById('dis').focus();");
    assert_eq!(eval_num(&mut rt, "__n"), 0.0);
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.body"
    ));
}

// §3.1 — a link with `href` is focusable.
#[test]
fn focus_link_with_href_works() {
    let mut rt = new_rt();
    eval(&mut rt, "document.getElementById('link').focus();");
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.getElementById('link')"
    ));
}

// §3.1 — moving focus blurs the old element: `change` (the
// value moved since focus), then `focusout`, then `blur`.
// The value change here is programmatic (no `input` event),
// which still counts for `change`-on-blur in Chrome.
#[test]
fn blur_dispatches_change_focusout_blur_in_order() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__order = []; const n = document.getElementById('name'); n.addEventListener('change', () => window.__order.push('change')); n.addEventListener('focusout', () => window.__order.push('focusout')); n.addEventListener('blur', () => window.__order.push('blur'));",
    );
    eval(&mut rt, "document.getElementById('name').focus();");
    eval(&mut rt, "document.getElementById('name').value = 'X';");
    eval(&mut rt, "document.getElementById('bio').focus();");
    assert_eq!(
        eval_str(&mut rt, "__order.join(',')"),
        "change,focusout,blur"
    );
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.getElementById('bio')"
    ));
}

// §3.1 — blurring without a value change fires no `change`
// (only `focusout` / `blur`).
#[test]
fn blur_without_change_fires_no_change() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__order = []; const n = document.getElementById('name'); n.addEventListener('change', () => window.__order.push('change')); n.addEventListener('focusout', () => window.__order.push('focusout')); n.addEventListener('blur', () => window.__order.push('blur'));",
    );
    eval(&mut rt, "document.getElementById('name').focus();");
    eval(&mut rt, "document.getElementById('bio').focus();");
    assert_eq!(eval_str(&mut rt, "__order.join(',')"), "focusout,blur");
}

// §3.1 — `blur()` on an element that is not focused is a
// no-op; `blur()` on the focused element clears the active
// element back to `<body>`.
#[test]
fn blur_unfocused_is_noop_and_blur_focused_clears() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__n = 0; const n = document.getElementById('name'); n.addEventListener('blur', () => window.__n += 1);",
    );
    eval(&mut rt, "document.getElementById('name').blur();");
    assert_eq!(eval_num(&mut rt, "__n"), 0.0);
    eval(&mut rt, "document.getElementById('name').focus();");
    eval(&mut rt, "document.getElementById('name').blur();");
    assert_eq!(eval_num(&mut rt, "__n"), 1.0);
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.body"
    ));
}

// §3.1 — a focused element removed from the document no
// longer counts as the active element (Chrome falls back to
// `<body>`).
#[test]
fn active_element_of_removed_node_falls_back_to_body() {
    let mut rt = new_rt();
    eval(&mut rt, "document.getElementById('name').focus();");
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.getElementById('name')"
    ));
    eval(
        &mut rt,
        "const n = document.getElementById('name'); n.parentNode.removeChild(n);",
    );
    assert!(eval_bool(
        &mut rt,
        "document.activeElement === document.body"
    ));
}
