// window EventTarget tests (M24).
//
// Each test builds a runtime from a small parsed HTML fixture and
// exercises `window.addEventListener` / `removeEventListener` /
// `dispatchEvent` and the `Event` / `CustomEvent` constructors,
// plus the window phases of the unified dispatch walk
// (`rt.dispatch_event` on an element). Listener observations are
// written to `window.__*` globals by the callbacks themselves, so
// the assertions read plain JS values back through `eval`.
//
// Pattern: `BoaRuntime::new(&parse_document(HTML).document)` —
// the same shape as the MutationObserver tests
// (`mutation_observer.rs`).

#![cfg(feature = "js")]

use veyra_dom::{get_element_by_id, NodeRef};
use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"a\">hello</div><p id=\"b\">world</p></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

/// Runtime + the `#a` element, for the dispatch-walk tests.
fn rt_with_a() -> (BoaRuntime, NodeRef) {
    let parsed = parse_document(HTML);
    let a = get_element_by_id(&parsed.document.root, "a").expect("element #a exists");
    let rt = BoaRuntime::new(&parsed.document).expect("runtime builds");
    (rt, a)
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "window_events_test").expect("eval succeeds")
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
    rt.eval(src, "window_events_test")
        .unwrap_err()
        .to_string()
}

// §4 — the window methods and the constructors exist.
#[test]
fn window_methods_and_constructors_exist() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "typeof window.addEventListener"),
        "function"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof window.removeEventListener"),
        "function"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof window.dispatchEvent"),
        "function"
    );
    assert_eq!(eval_str(&mut rt, "typeof Event"), "function");
    assert_eq!(eval_str(&mut rt, "typeof CustomEvent"), "function");
}

// §4 — `new Event()` without a type throws TypeError.
#[test]
fn event_constructor_requires_type() {
    let mut rt = new_rt();
    assert!(eval_err(&mut rt, "new Event();").contains("TypeError"));
    assert!(eval_err(&mut rt, "new CustomEvent();").contains("TypeError"));
}

// §4 — `Event` defaults: bubbles/cancelable false; init respected.
#[test]
fn event_defaults_and_init() {
    let mut rt = new_rt();
    assert!(!eval_bool(&mut rt, "(new Event('x')).bubbles"));
    assert!(!eval_bool(&mut rt, "(new Event('x')).cancelable"));
    assert!(eval_bool(
        &mut rt,
        "(new Event('x', {bubbles: true, cancelable: true})).bubbles"
    ));
    assert!(eval_bool(
        &mut rt,
        "(new Event('x', {bubbles: true, cancelable: true})).cancelable"
    ));
    assert_eq!(eval_str(&mut rt, "(new Event('my-type')).type"), "my-type");
}

// §4 — `CustomEvent` detail: given value, default null, identity.
#[test]
fn custom_event_detail() {
    let mut rt = new_rt();
    assert_eq!(
        eval_num(&mut rt, "(new CustomEvent('x', {detail: 42})).detail"),
        42.0
    );
    assert!(eval_bool(
        &mut rt,
        "(new CustomEvent('x')).detail === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "const d = {n: 1}; (new CustomEvent('x', {detail: d})).detail === d"
    ));
    // A plain `Event` has no `detail` accessor.
    assert!(eval_bool(
        &mut rt,
        "(new Event('x')).detail === undefined"
    ));
}

// §4 — prototype chain: `instanceof` holds both ways it should.
#[test]
fn instanceof_chain() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(new Event('x')) instanceof Event"));
    assert!(eval_bool(
        &mut rt,
        "(new CustomEvent('x')) instanceof CustomEvent"
    ));
    assert!(eval_bool(
        &mut rt,
        "(new CustomEvent('x')) instanceof Event"
    ));
    assert!(!eval_bool(
        &mut rt,
        "(new Event('x')) instanceof CustomEvent"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(CustomEvent.prototype) === Event.prototype"
    ));
}

// §4 — constructors called without `new` throw TypeError.
#[test]
fn constructors_require_new() {
    let mut rt = new_rt();
    assert!(eval_err(&mut rt, "Event('x');").contains("TypeError"));
    assert!(eval_err(&mut rt, "CustomEvent('x');").contains("TypeError"));
}

// §4 — `window.dispatchEvent` with a custom event: listener
// fires, type/detail/target/return value are right; a
// non-bubbling event still fires at the window (target phase).
#[test]
fn dispatch_custom_event_at_window() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__calls = 0;
window.__got = null;
window.addEventListener('pw-test', (e) => {
  __calls++;
  __got = {t: e.type, d: e.detail, tw: e.target === window, ctw: e.currentTarget === window};
});
window.__ret = window.dispatchEvent(new CustomEvent('pw-test', {detail: 7}));
window.__ret2 = window.dispatchEvent(new CustomEvent('nb', {bubbles: false}));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
    assert!(eval_bool(&mut rt, "__ret === true"));
    assert_eq!(
        eval_json(&mut rt, "__got"),
        r#"{"t":"pw-test","d":7,"tw":true,"ctw":true}"#
    );
    // A plain `Event` dispatches the same way (no detail).
    eval(
        &mut rt,
        r#"
window.__plain = null;
window.addEventListener('plain', (e) => { __plain = e.detail; });
window.dispatchEvent(new Event('plain'));
"#,
    );
    assert!(eval_bool(&mut rt, "__plain === undefined"));
}

// §4 — cancelable + preventDefault → `false`; non-cancelable →
// `true` (and `defaultPrevented` on the event object itself).
#[test]
fn cancelable_prevent_default() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.addEventListener('c', (e) => e.preventDefault());
window.__e1 = new CustomEvent('c', {cancelable: true});
window.__e2 = new CustomEvent('c', {cancelable: false});
window.__r1 = window.dispatchEvent(__e1);
window.__r2 = window.dispatchEvent(__e2);
"#,
    );
    assert!(!eval_bool(&mut rt, "__r1"));
    assert!(eval_bool(&mut rt, "__r2"));
    assert!(eval_bool(&mut rt, "__e1.defaultPrevented"));
    assert!(!eval_bool(&mut rt, "__e2.defaultPrevented"));
}

// §4 — `removeEventListener`: removed stops firing; removal with
// a different capture flag does NOT remove.
#[test]
fn remove_event_listener() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__calls = 0;
function h() { __calls++; }
window.addEventListener('r', h);
window.removeEventListener('r', h);
window.dispatchEvent(new CustomEvent('r'));
window.addEventListener('r2', h, true);
window.removeEventListener('r2', h);
window.dispatchEvent(new CustomEvent('r2'));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
}

// §4 — `once` fires exactly once.
#[test]
fn once_listener() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__calls = 0;
window.addEventListener('o', () => { __calls++; }, {once: true});
window.dispatchEvent(new CustomEvent('o'));
window.dispatchEvent(new CustomEvent('o'));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
}

// §4 — duplicate registration (same listener + type + capture)
// fires once; the same listener with a DIFFERENT capture flag is
// a distinct registration and fires in the target phase.
#[test]
fn duplicate_add_fires_once() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__calls = 0;
function h() { __calls++; }
window.addEventListener('d', h);
window.addEventListener('d', h);
window.addEventListener('d', h, false);
window.dispatchEvent(new CustomEvent('d'));
window.__calls2 = 0;
function h2() { __calls2++; }
window.addEventListener('d2', h2, true);
window.addEventListener('d2', h2, false);
window.dispatchEvent(new CustomEvent('d2'));
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
    assert_eq!(eval_num(&mut rt, "__calls2"), 2.0);
}

// §4 — non-callable listeners are ignored, never throw.
#[test]
fn non_callable_listener_ignored() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.addEventListener('n', 42);
window.addEventListener('n', null);
window.addEventListener('n', undefined);
window.addEventListener('n', {});
window.removeEventListener('n', 42);
window.dispatchEvent(new CustomEvent('n'));
"#,
    );
}

// §4 — `dispatchEvent` with a non-Event throws TypeError.
#[test]
fn dispatch_non_event_throws() {
    let mut rt = new_rt();
    assert!(eval_err(&mut rt, "window.dispatchEvent({});").contains("TypeError"));
    assert!(eval_err(&mut rt, "window.dispatchEvent('x');").contains("TypeError"));
    assert!(eval_err(&mut rt, "window.dispatchEvent();").contains("TypeError"));
}

// §4 — re-dispatching an event from inside its own listener
// throws InvalidStateError (caught by the listener here, so the
// outer dispatch still completes normally).
#[test]
fn redispatch_inside_listener_is_invalid_state() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__err = null;
window.__calls = 0;
const e = new CustomEvent('re', {cancelable: true});
window.addEventListener('re', (ev) => {
  __calls++;
  try { window.dispatchEvent(ev); } catch (err) { window.__err = (err instanceof DOMException) + ':' + err.name; }
});
window.__ret = window.dispatchEvent(e);
"#,
    );
    assert_eq!(eval_num(&mut rt, "__calls"), 1.0);
    assert!(eval_bool(&mut rt, "__ret === true"));
    // M175: the throw is a real DOMException now — the bare message no
    // longer carries the name, so pin instanceof + name instead.
    assert_eq!(
        eval_str(&mut rt, "__err"),
        "true:InvalidStateError",
    );
}

// §4 — full capture/bubble order through the Rust dispatch walk:
// window-capture → document-capture → target → document-bubble →
// window-bubble.
#[test]
fn capture_bubble_order() {
    let (mut rt, a) = rt_with_a();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('click', () => __order.push('window-capture'), true);
window.addEventListener('click', () => __order.push('window-bubble'), false);
document.addEventListener('click', () => __order.push('document-capture'), true);
document.addEventListener('click', () => __order.push('document-bubble'), false);
document.getElementById('a').addEventListener('click', () => __order.push('target'));
"#,
    );
    assert!(rt.dispatch_event(&a, "click", true, true));
    assert_eq!(
        eval_json(&mut rt, "__order"),
        r#"["window-capture","document-capture","target","document-bubble","window-bubble"]"#
    );
}

// §4 — `currentTarget`/`target` track the walk: window at the
// window phases, document at the document phases, the element at
// the target — and `target` stays the element throughout.
#[test]
fn current_target_tracking() {
    let (mut rt, a) = rt_with_a();
    eval(
        &mut rt,
        r#"
window.__cts = [];
window.__tgts = [];
const rec = (e) => {
  __cts.push(e.currentTarget === window ? 'window' : (e.currentTarget === document ? 'document' : (e.currentTarget === document.getElementById('a') ? 'target' : 'other')));
  __tgts.push(e.target === document.getElementById('a'));
};
window.addEventListener('click', rec, true);
document.addEventListener('click', rec, true);
document.getElementById('a').addEventListener('click', rec);
document.addEventListener('click', rec, false);
window.addEventListener('click', rec, false);
"#,
    );
    assert!(rt.dispatch_event(&a, "click", true, true));
    assert_eq!(
        eval_json(&mut rt, "__cts"),
        r#"["window","document","target","document","window"]"#
    );
    assert_eq!(
        eval_json(&mut rt, "__tgts"),
        r#"[true,true,true,true,true]"#
    );
}

// §4 — `stopPropagation()` in a window capture listener stops
// everything after it (target + bubble never run).
#[test]
fn stop_propagation_window_capture() {
    let (mut rt, a) = rt_with_a();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('click', (e) => { __order.push('window-capture'); e.stopPropagation(); }, true);
window.addEventListener('click', () => __order.push('window-bubble'), false);
document.addEventListener('click', () => __order.push('document'), true);
document.getElementById('a').addEventListener('click', () => __order.push('target'));
"#,
    );
    assert!(rt.dispatch_event(&a, "click", true, true));
    assert_eq!(eval_json(&mut rt, "__order"), r#"["window-capture"]"#);
}

// §4 — a non-bubbling event still runs the window capture phase
// (capture ignores `bubbles`) but skips the window bubble phase.
#[test]
fn non_bubbling_event_skips_window_bubble() {
    let (mut rt, a) = rt_with_a();
    eval(
        &mut rt,
        r#"
window.__order = [];
window.addEventListener('click', () => __order.push('wc'), true);
window.addEventListener('click', () => __order.push('wb'), false);
"#,
    );
    assert!(rt.dispatch_event(&a, "click", false, true));
    assert_eq!(eval_json(&mut rt, "__order"), r#"["wc"]"#);
}

// §4 — a throwing window listener is recorded as a script error
// and does not stop the remaining listeners.
#[test]
fn throwing_window_listener() {
    let (mut rt, a) = rt_with_a();
    eval(
        &mut rt,
        r#"
window.__ran = [];
window.addEventListener('click', () => { throw new Error('boom'); }, true);
window.addEventListener('click', () => __ran.push('second'), true);
window.addEventListener('click', () => __ran.push('bubble'), false);
"#,
    );
    assert!(rt.dispatch_event(&a, "click", true, true));
    assert_eq!(eval_json(&mut rt, "__ran"), r#"["second","bubble"]"#);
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

// §4 — observing the Document itself does not throw, and a
// childList mutation ON the document is delivered (the DOM allows
// `document.appendChild` — only a Document as CHILD is rejected).
#[test]
fn observing_document_does_not_throw() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        r#"
window.__records = null;
const obs = new MutationObserver((recs) => { window.__records = recs.length; });
obs.observe(document, {childList: true});
document.appendChild(document.createElement('div'));
"#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "__records"), 1.0);
}
