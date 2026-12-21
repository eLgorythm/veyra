// `MouseEvent` tests (M37).
//
// The constructor, its properties, `instanceof Event`, and
// dispatch through `Node.dispatchEvent` (the same unified walk
// `dispatch_js_event` uses). Listener observations are written
// to `window.__*` globals by the callbacks themselves, so the
// assertions read plain JS values back through `eval` — the M24
// / M28 pattern.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\"><div id=\"target\">hi</div><div id=\"sibling\">sib</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "mouse_event_test").expect("eval succeeds")
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "mouse_event_test").unwrap_err().to_string()
}

// §3 — constructor exposes coordinates, button, buttons and
// the click count (`detail`).
#[test]
fn mouse_event_constructor_exposes_coordinates() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new MouseEvent('click', { clientX: 10, clientY: 20, button: 2, buttons: 4, detail: 3 });",
    );
    assert_eq!(eval_str(&mut rt, "__e.type"), "click");
    assert_eq!(eval_num(&mut rt, "__e.clientX"), 10.0);
    assert_eq!(eval_num(&mut rt, "__e.clientY"), 20.0);
    assert_eq!(eval_num(&mut rt, "__e.button"), 2.0);
    assert_eq!(eval_num(&mut rt, "__e.buttons"), 4.0);
    assert_eq!(eval_num(&mut rt, "__e.detail"), 3.0);
    assert!(eval_bool(&mut rt, "__e.relatedTarget === null"));
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

// §3 — `screenX` / `screenY` default to the client coords;
// explicit values are honoured.
#[test]
fn mouse_event_screen_defaults_to_client() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new MouseEvent('mousemove', { clientX: 7, clientY: 8 });",
    );
    assert_eq!(eval_num(&mut rt, "__e.screenX"), 7.0);
    assert_eq!(eval_num(&mut rt, "__e.screenY"), 8.0);
    eval(
        &mut rt,
        "window.__f = new MouseEvent('mousemove', { clientX: 7, clientY: 8, screenX: 100, screenY: 200 });",
    );
    assert_eq!(eval_num(&mut rt, "__f.screenX"), 100.0);
    assert_eq!(eval_num(&mut rt, "__f.screenY"), 200.0);
}

// §3 — no init: all numeric fields are 0, `bubbles` is false
// (the constructor default — Chrome only bubbles when init
// says so), `relatedTarget` is null.
#[test]
fn mouse_event_defaults() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__e = new MouseEvent('mousemove');");
    assert_eq!(eval_num(&mut rt, "__e.clientX"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.clientY"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.button"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.buttons"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.detail"), 0.0);
    assert!(!eval_bool(&mut rt, "__e.bubbles"));
    assert!(!eval_bool(&mut rt, "__e.cancelable"));
    assert!(eval_bool(&mut rt, "__e.relatedTarget === null"));
}

// §3 — `MouseEvent` chains to `Event.prototype` (not
// `CustomEvent.prototype`).
#[test]
fn mouse_event_is_instanceof_event() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__e = new MouseEvent('click');");
    assert!(eval_bool(&mut rt, "__e instanceof Event"));
    assert!(eval_bool(&mut rt, "__e instanceof MouseEvent"));
    assert!(!eval_bool(&mut rt, "__e instanceof CustomEvent"));
}

// §3 — `relatedTarget` from init.
#[test]
fn mouse_event_related_target() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new MouseEvent('mouseover', { relatedTarget: document.getElementById('sibling') });",
    );
    assert!(eval_bool(
        &mut rt,
        "__e.relatedTarget === document.getElementById('sibling')"
    ));
}

// §3 — calling without `new` is a TypeError (Chrome: "Failed
// to construct 'MouseEvent': Please use the 'new' operator").
#[test]
fn mouse_event_constructor_requires_new() {
    let mut rt = new_rt();
    let err = eval_err(&mut rt, "MouseEvent('click')");
    assert!(err.contains("new"), "error: {err}");
}

// §3 — a missing type argument is a TypeError (the base
// `Event` constructor's rule).
#[test]
fn mouse_event_type_required() {
    let mut rt = new_rt();
    let err = eval_err(&mut rt, "new MouseEvent()");
    assert!(err.contains("type"), "error: {err}");
}

// §3 — a plain `Event` has no mouse fields (they stay
// `undefined`, as in Chrome — the mouse prototype is not in
// a plain event's chain).
#[test]
fn plain_event_has_no_mouse_props() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__e = new Event('click');");
    assert!(eval_bool(&mut rt, "__e.clientX === undefined"));
    assert!(eval_bool(&mut rt, "__e.button === undefined"));
    assert!(eval_bool(&mut rt, "__e.detail === undefined"));
}

// §4 — dispatch through `Node.dispatchEvent`: the listener
// sees the mouse fields, `target` is the dispatch target,
// and with `bubbles: true` the event reaches the parent.
#[test]
fn mouse_event_dispatch_bubbles_with_target() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__child = null;
window.__parent = 0;
const t = document.getElementById('target');
const app = document.getElementById('app');
t.addEventListener('click', (e) => {
  window.__child = { x: e.clientX, y: e.clientY, button: e.button, detail: e.detail, targetIsT: e.target === t };
});
app.addEventListener('click', () => { window.__parent += 1; });
t.dispatchEvent(new MouseEvent('click', { clientX: 5, clientY: 6, button: 0, detail: 1, bubbles: true }));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__child.x"), 5.0);
    assert_eq!(eval_num(&mut rt, "__child.y"), 6.0);
    assert_eq!(eval_num(&mut rt, "__child.button"), 0.0);
    assert_eq!(eval_num(&mut rt, "__child.detail"), 1.0);
    assert!(eval_bool(&mut rt, "__child.targetIsT"));
    assert_eq!(eval_num(&mut rt, "__parent"), 1.0);
}

// §4 — without `bubbles: true` the parent does not see the
// event.
#[test]
fn mouse_event_dispatch_no_bubble_without_init() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__parent = 0;
const t = document.getElementById('target');
const app = document.getElementById('app');
app.addEventListener('click', () => { window.__parent += 1; });
t.dispatchEvent(new MouseEvent('click', { clientX: 1, clientY: 1 }));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__parent"), 0.0);
}
