// `Node.prototype.dispatchEvent` tests (M28).
//
// Each test builds a runtime from a small parsed HTML fixture and
// dispatches already-constructed `Event` / `CustomEvent` objects
// from JS (`element.dispatchEvent`, `document.dispatchEvent`),
// through the same unified walk `dispatch_js_event` uses
// (`window.dispatchEvent` in M24 only ran the window target
// phase). Listener observations are written to `window.__*`
// globals by the callbacks themselves, so the assertions read
// plain JS values back through `eval` — the M24 pattern
// (`window_events.rs`).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\"><div id=\"target\">hi</div><div id=\"sibling\">sib</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "node_dispatch_test").expect("eval succeeds")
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

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_json(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(rt, &format!("JSON.stringify({expr})"))
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "node_dispatch_test")
        .unwrap_err()
        .to_string()
}

// §4.2.1 — basic element dispatch: listener runs, target /
// currentTarget are the element, return value is true.
#[test]
fn dispatch_element_basic() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__seen = null;
window.__ret = null;
const t = document.getElementById('target');
t.addEventListener('x', (e) => {
  window.__seen = [e.type, e.target === t, e.currentTarget === t];
});
window.__ret = t.dispatchEvent(new CustomEvent('x', {bubbles: true}));
"#,
    );
    assert_eq!(eval_json(&mut rt, "__seen"), r#"["x",true,true]"#);
    assert!(eval_bool(&mut rt, "__ret === true"));
}

// §4.2.2 — full bubble order: window-capture → document-capture
// → #app-capture → target → #app-bubble → document-bubble →
// window-bubble.
#[test]
fn dispatch_bubbles_order() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('x', () => __order.push('window-capture'), true);
window.addEventListener('x', () => __order.push('window-bubble'), false);
document.addEventListener('x', () => __order.push('doc-capture'), true);
document.addEventListener('x', () => __order.push('doc-bubble'), false);
document.getElementById('app').addEventListener('x', () => __order.push('app-capture'), true);
document.getElementById('app').addEventListener('x', () => __order.push('app-bubble'), false);
document.getElementById('target').addEventListener('x', () => __order.push('target'));
window.__ret = document.getElementById('target').dispatchEvent(new CustomEvent('x', {bubbles: true}));
"#,
    );
    assert!(eval_bool(&mut rt, "__ret === true"));
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","doc-capture","app-capture","target","app-bubble","doc-bubble","window-bubble"]"#
    );
}

// §4.2.3 — `bubbles:false`: capture + target only, no bubble
// phases at all (window bubble does not run either).
#[test]
fn dispatch_no_bubble() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('x', () => __order.push('window-capture'), true);
window.addEventListener('x', () => __order.push('window-bubble'), false);
document.addEventListener('x', () => __order.push('doc-capture'), true);
document.addEventListener('x', () => __order.push('doc-bubble'), false);
document.getElementById('app').addEventListener('x', () => __order.push('app-capture'), true);
document.getElementById('app').addEventListener('x', () => __order.push('app-bubble'), false);
document.getElementById('target').addEventListener('x', () => __order.push('target'));
document.getElementById('target').dispatchEvent(new Event('x'));
"#,
    );
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","doc-capture","app-capture","target"]"#
    );
}

// §4.2.4 — cancelable + preventDefault: dispatchEvent returns
// false, defaultPrevented is true inside the listener.
#[test]
fn dispatch_cancelable_prevented() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__prevented = null;
window.__ret = null;
const t = document.getElementById('target');
t.addEventListener('x', (e) => {
  e.preventDefault();
  window.__prevented = e.defaultPrevented;
});
window.__ret = t.dispatchEvent(new CustomEvent('x', {bubbles: true, cancelable: true}));
"#,
    );
    assert!(eval_bool(&mut rt, "__prevented === true"));
    assert!(eval_bool(&mut rt, "__ret === false"));
}

// §4.2.5 — non-cancelable + preventDefault: return stays true,
// defaultPrevented stays false.
#[test]
fn dispatch_non_cancelable() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__prevented = null;
window.__ret = null;
const t = document.getElementById('target');
t.addEventListener('x', (e) => {
  e.preventDefault();
  window.__prevented = e.defaultPrevented;
});
window.__ret = t.dispatchEvent(new CustomEvent('x', {bubbles: true, cancelable: false}));
"#,
    );
    assert!(eval_bool(&mut rt, "__prevented === false"));
    assert!(eval_bool(&mut rt, "__ret === true"));
}

// §4.2.6 — `document.dispatchEvent` (inherited from the node
// proto): document is the target; window capture runs before it,
// window bubble after it.
#[test]
fn dispatch_document() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.__targetIsDoc = null;
window.addEventListener('d', () => __order.push('window-capture'), true);
window.addEventListener('d', () => __order.push('window-bubble'), false);
document.addEventListener('d', (e) => {
  __order.push('doc-target');
  window.__targetIsDoc = (e.target === document);
});
window.__ret = document.dispatchEvent(new CustomEvent('d', {bubbles: true}));
"#,
    );
    assert!(eval_bool(&mut rt, "__targetIsDoc === true"));
    assert!(eval_bool(&mut rt, "__ret === true"));
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","doc-target","window-bubble"]"#
    );
}

// §4.2.7 — window listeners run for an event dispatched AT a
// node (not only for `window.dispatchEvent`).
#[test]
fn dispatch_window_listeners_run() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('x', () => __order.push('window-capture'), true);
window.addEventListener('x', () => __order.push('window-bubble'), false);
document.getElementById('target').addEventListener('x', () => __order.push('target'));
document.getElementById('target').dispatchEvent(new CustomEvent('x', {bubbles: true}));
"#,
    );
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","target","window-bubble"]"#
    );
}

// §4.2.8 — stopPropagation in a capture listener: the target
// listener never runs, the return value stays true.
#[test]
fn dispatch_stop_propagation() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.__targetRan = false;
window.__ret = null;
window.addEventListener('x', () => __order.push('window-capture'), true);
document.addEventListener('x', () => __order.push('doc-capture'), true);
document.getElementById('app').addEventListener('x', (e) => {
  __order.push('app-capture');
  e.stopPropagation();
}, true);
document.getElementById('target').addEventListener('x', () => { window.__targetRan = true; });
window.__ret = document.getElementById('target').dispatchEvent(new CustomEvent('x', {bubbles: true}));
"#,
    );
    assert!(eval_bool(&mut rt, "__targetRan === false"));
    assert!(eval_bool(&mut rt, "__ret === true"));
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","doc-capture","app-capture"]"#
    );
}

// §4.2.9 — re-dispatching the same event from inside its own
// listener throws InvalidStateError (caught by the listener, so
// the outer dispatch still completes and later listeners run).
#[test]
fn dispatch_redispatch_while_dispatching() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__inner = null;
window.__later = false;
window.__ret = null;
const t = document.getElementById('target');
const ev = new CustomEvent('x', {bubbles: true});
t.addEventListener('x', () => {
  try { t.dispatchEvent(ev); } catch (err) { window.__inner = (err instanceof DOMException) + ':' + err.name; }
});
t.addEventListener('x', () => { window.__later = true; });
window.__ret = t.dispatchEvent(ev);
"#,
    );
    assert!(eval_bool(&mut rt, "__later === true"));
    assert!(eval_bool(&mut rt, "__ret === true"));
    // M175: the throw is a real DOMException now — the bare message no
    // longer carries the name, so pin instanceof + name instead.
    assert_eq!(
        eval_str(&mut rt, "__inner"),
        "true:InvalidStateError",
    );
}

// §4.2.10 — the same event can be dispatched again after the
// first dispatch finished (`dispatching` was cleared).
#[test]
fn dispatch_reuse_after_finish() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__count = 0;
window.__ret1 = null;
window.__ret2 = null;
const t = document.getElementById('target');
const ev = new CustomEvent('x', {bubbles: true});
t.addEventListener('x', () => { window.__count++; });
window.__ret1 = t.dispatchEvent(ev);
window.__ret2 = t.dispatchEvent(ev);
"#,
    );
    assert_eq!(eval_num(&mut rt, "__count"), 2.0);
    assert!(eval_bool(&mut rt, "__ret1 === true"));
    assert!(eval_bool(&mut rt, "__ret2 === true"));
}

// §4.2.11 — `dispatchEvent` with a non-Event argument (or none)
// throws TypeError.
#[test]
fn dispatch_non_event_arg() {
    let mut rt = new_rt();
    assert!(eval_err(
        &mut rt,
        "document.getElementById('target').dispatchEvent({});"
    )
    .contains("TypeError"));
    assert!(eval_err(
        &mut rt,
        "document.getElementById('target').dispatchEvent('x');"
    )
    .contains("TypeError"));
    assert!(eval_err(
        &mut rt,
        "document.getElementById('target').dispatchEvent();"
    )
    .contains("TypeError"));
}

// §4.2.12 — `once` fires once across two dispatches; a throwing
// listener does not stop the next one (error is staged as a
// script error); CustomEvent `detail` still reads afterwards.
#[test]
fn dispatch_once_and_throw() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__count = 0;
window.__after = false;
window.__detail = null;
const t = document.getElementById('target');
const ev = new CustomEvent('x', {bubbles: false, detail: 7});
t.addEventListener('x', () => { window.__count++; }, {once: true});
t.addEventListener('x', () => { throw new Error('boom'); });
t.addEventListener('x', (e) => {
  window.__after = true;
  window.__detail = e.detail;
});
t.dispatchEvent(ev);
t.dispatchEvent(ev);
"#,
    );
    assert_eq!(eval_num(&mut rt, "__count"), 1.0);
    assert!(eval_bool(&mut rt, "__after === true"));
    assert_eq!(eval_num(&mut rt, "__detail"), 7.0);
    assert!(
        rt.script_errors()
            .iter()
            .any(|e| e.to_string().contains("boom")),
        "expected a 'boom' script error, got: {:?}",
        rt.script_errors()
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
    );
}
