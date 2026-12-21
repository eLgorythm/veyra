//! Touch and TouchEvent constructors, touch dispatch, and the
//! minimal `navigator` (M40). Run with the `js` feature (the
//! default); the `js`-off stub build only checks that the
//! dispatch shape still compiles.
#![cfg(feature = "js")]

use veyra_dom::{get_element_by_id, NodeKind, NodeRef};
use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue, TouchEventInit, TouchPoint};

const HTML: &str = "<html><body><button id=\"btn\">tap</button></body></html>";

fn new_runtime() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

/// One parse shared by the runtime and the tests: the runtime
/// keeps its own `Rc` handles to the same tree, so a `NodeRef`
/// taken from `parsed` is the node the JS listeners registered
/// on. Parsing twice (a fresh tree per helper) would dispatch
/// on a foreign node and the listeners would never run.
fn fixture() -> (BoaRuntime, NodeRef) {
    let parsed = parse_document(HTML);
    let btn = get_element_by_id(&parsed.document.root, "btn").expect("fixture button");
    let rt = BoaRuntime::new(&parsed.document).expect("runtime builds");
    (rt, btn)
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "touch_event_test")
        .unwrap_or_else(|e| panic!("eval {src:?} failed: {e:?}"))
}

fn eval_str(rt: &mut BoaRuntime, src: &str) -> String {
    match eval(rt, src) {
        JsValue::String(s) => s,
        other => panic!("eval {src:?} returned non-string: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, src: &str) -> bool {
    match eval(rt, src) {
        JsValue::Bool(b) => b,
        other => panic!("eval {src:?} returned non-bool: {other:?}"),
    }
}

fn eval_num(rt: &mut BoaRuntime, src: &str) -> f64 {
    match eval(rt, src) {
        JsValue::Number(n) => n,
        other => panic!("eval {src:?} returned non-number: {other:?}"),
    }
}

fn expect_error(rt: &mut BoaRuntime, src: &str, needle: &str) {
    match rt.eval(src, "touch_event_test") {
        Ok(v) => panic!("eval {src:?} should have thrown, returned {v:?}"),
        Err(e) => {
            let msg = format!("{e:?}");
            assert!(
                msg.contains(needle),
                "eval {src:?} error {msg:?} does not contain {needle:?}"
            );
        }
    }
}

#[test]
fn touch_constructor_requires_identifier_and_target() {
    let mut rt = new_runtime();
    // Missing identifier.
    expect_error(
        &mut rt,
        "new Touch({ target: document.getElementById('btn') })",
        "identifier",
    );
    // Missing target.
    expect_error(&mut rt, "new Touch({ identifier: 3 })", "target");
    // No argument at all.
    expect_error(&mut rt, "new Touch()", "init argument");
}

#[test]
fn touch_constructor_defaults_and_getters() {
    let mut rt = new_runtime();
    eval(
        &mut rt,
        "window.__t = new Touch({ identifier: 7, target: document.getElementById('btn'), clientX: 10, clientY: 20 })",
    );
    assert_eq!(eval_num(&mut rt, "window.__t.identifier"), 7.0);
    assert_eq!(eval_str(&mut rt, "window.__t.target.tagName"), "BUTTON");
    assert_eq!(eval_num(&mut rt, "window.__t.clientX"), 10.0);
    assert_eq!(eval_num(&mut rt, "window.__t.clientY"), 20.0);
    // Untouched members take the plan defaults.
    assert_eq!(eval_num(&mut rt, "window.__t.pageX"), 0.0);
    assert_eq!(eval_num(&mut rt, "window.__t.radiusX"), 1.0);
    assert_eq!(eval_num(&mut rt, "window.__t.radiusY"), 1.0);
    assert_eq!(eval_num(&mut rt, "window.__t.rotationAngle"), 0.0);
    assert_eq!(eval_num(&mut rt, "window.__t.force"), 1.0);
    assert!(eval_bool(&mut rt, "window.__t instanceof Touch"));
    assert!(!eval_bool(&mut rt, "window.__t instanceof Event"));
}

#[test]
fn touch_event_defaults_and_lists() {
    let mut rt = new_runtime();
    eval(
        &mut rt,
        "window.__te = new TouchEvent('touchstart', { touches: [new Touch({ identifier: 1, target: document.getElementById('btn'), clientX: 5, clientY: 6 })] })",
    );
    assert!(eval_bool(&mut rt, "window.__te instanceof TouchEvent"));
    assert!(eval_bool(&mut rt, "window.__te instanceof Event"));
    // Spec defaults for touch events: all three true.
    assert!(eval_bool(&mut rt, "window.__te.bubbles"));
    assert!(eval_bool(&mut rt, "window.__te.cancelable"));
    // `composed` is stored but has no getter on
    // `Event.prototype` (M24) — it is not observable from JS.
    assert_eq!(eval_str(&mut rt, "window.__te.type"), "touchstart");
    assert_eq!(eval_num(&mut rt, "window.__te.touches.length"), 1.0);
    assert_eq!(
        eval_num(&mut rt, "window.__te.touches[0].clientX"),
        5.0
    );
    assert_eq!(
        eval_num(&mut rt, "window.__te.changedTouches.length"),
        0.0
    );
    assert_eq!(
        eval_num(&mut rt, "window.__te.targetTouches.length"),
        0.0
    );
    // A plain dict in a touch list is accepted (looser than
    // Chrome, recorded in the eval).
    eval(
        &mut rt,
        "window.__te2 = new TouchEvent('touchend', { touches: [{ identifier: 2, target: document.getElementById('btn'), clientX: 9, clientY: 8 }] })",
    );
    assert_eq!(eval_num(&mut rt, "window.__te2.touches[0].clientX"), 9.0);
    // No init at all: empty lists.
    eval(&mut rt, "window.__te3 = new TouchEvent('touchend')");
    assert_eq!(eval_num(&mut rt, "window.__te3.touches.length"), 0.0);
    assert!(eval_bool(&mut rt, "window.__te3.bubbles"));
    assert!(eval_bool(&mut rt, "window.__te3.cancelable"));
}

#[test]
fn dispatch_touch_event_reaches_listener() {
    let (mut rt, btn) = fixture();
    eval(
        &mut rt,
        "window.__seen = ''; document.getElementById('btn').addEventListener('touchstart', function(e) { window.__seen = e.type + ':' + e.touches[0].clientX + ',' + e.touches[0].clientY + ':' + e.touches[0].identifier; })",
    );
    let point = TouchPoint {
        identifier: 0,
        target: Some(btn.clone()),
        client_x: 100.0,
        client_y: 50.0,
        page_x: 100.0,
        page_y: 50.0,
        screen_x: 100.0,
        screen_y: 50.0,
        radius_x: 1.0,
        radius_y: 1.0,
        rotation_angle: 0.0,
        force: 1.0,
    };
    // `dispatch_touch_event` returns `false` when the event was
    // cancelable and prevented (the `dispatch_mouse_event`
    // contract), `true` otherwise.
    let not_prevented = rt.dispatch_touch_event(
        &btn,
        "touchstart",
        TouchEventInit {
            touches: vec![point.clone()],
            target_touches: vec![point.clone()],
            changed_touches: vec![point],
            bubbles: true,
            cancelable: true,
            composed: true,
            ..Default::default()
        },
    );
    assert!(not_prevented, "uncancelled dispatch reports not prevented");
    assert_eq!(eval_str(&mut rt, "window.__seen"), "touchstart:100,50:0");
}

#[test]
fn dispatch_touch_event_cancelled_reports_prevented() {
    let (mut rt, btn) = fixture();
    eval(
        &mut rt,
        "document.getElementById('btn').addEventListener('touchstart', function(e) { e.preventDefault(); })",
    );
    let not_prevented = rt.dispatch_touch_event(
        &btn,
        "touchstart",
        TouchEventInit {
            touches: vec![TouchPoint {
                identifier: 0,
                target: Some(btn.clone()),
                ..Default::default()
            }],
            // `preventDefault` only sticks when the event is
            // cancelable — the plain `Default` is all-false.
            bubbles: true,
            cancelable: true,
            composed: true,
            ..Default::default()
        },
    );
    assert!(!not_prevented, "preventDefault must surface as cancelled");
}

#[test]
fn dispatch_touch_event_unknown_type_is_noop() {
    let (mut rt, btn) = fixture();
    // Unknown event types are a no-op in the DOM event walk
    // (M28): the runtime accepts the dispatch, no listener
    // runs, nothing panics, and it reports not prevented.
    let not_prevented = rt.dispatch_touch_event(&btn, "touchhover", TouchEventInit::default());
    assert!(not_prevented);
    // The NodeKind import is used to keep the fixture honest:
    // the button really is an element node.
    assert!(matches!(btn.borrow().kind, NodeKind::Element(_)));
}

#[test]
fn navigator_max_touch_points_default_zero() {
    let mut rt = new_runtime();
    assert_eq!(eval_num(&mut rt, "navigator.maxTouchPoints"), 0.0);
    assert!(eval_bool(&mut rt, "typeof navigator === 'object'"));
    // The navigator exposes maxTouchPoints (default 0) plus the
    // M134 userAgent/platform getters.
    assert!(eval_bool(&mut rt, "typeof navigator.userAgent === 'string'"));
    assert!(eval_bool(&mut rt, "typeof navigator.platform === 'string'"));
    // The setter mirrors the engine: toggling the value updates
    // the getter.
    rt.set_max_touch_points(5);
    assert_eq!(eval_num(&mut rt, "navigator.maxTouchPoints"), 5.0);
    rt.set_max_touch_points(0);
    assert_eq!(eval_num(&mut rt, "navigator.maxTouchPoints"), 0.0);
}
