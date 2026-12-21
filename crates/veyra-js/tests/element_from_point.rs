// `document.elementFromPoint` / `elementsFromPoint` tests (M37).
//
// The JS binding is tested with a hand-rolled hit-test hook
// (the binding's job is argument handling + wrapping the
// hook's answer; the engine's real hit-test — `dom::hit_test`
// over the geometry map — is covered by the engine-api tests
// and the DevTools integration tests). The hook returns the
// inner element, then the outer, for a point inside both; the
// outer only for a point inside the outer alone; nothing
// outside.

#![cfg(feature = "js")]

use std::rc::Rc;

use veyra_dom::{descendants_inclusive, Document, NodeRef};
use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"outer\"><span id=\"inner\">hi</span></div></body></html>";

fn find_by_id(doc: &Document, id: &str) -> NodeRef {
    descendants_inclusive(&doc.root)
        .into_iter()
        .find(|n| n.borrow().get_attribute("id") == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    let outer = find_by_id(&doc, "outer");
    let inner = find_by_id(&doc, "inner");
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_hit_test_hook(Rc::new(move |x, y| {
        // Inner box (50, 50)–(150, 150); outer box
        // (0, 0)–(200, 200). Topmost first.
        if x >= 50.0 && x < 150.0 && y >= 50.0 && y < 150.0 {
            vec![inner.clone(), outer.clone()]
        } else if x >= 0.0 && x < 200.0 && y >= 0.0 && y < 200.0 {
            vec![outer.clone()]
        } else {
            Vec::new()
        }
    }));
    rt
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "element_from_point_test").expect("eval succeeds")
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
    rt.eval(src, "element_from_point_test")
        .unwrap_err()
        .to_string()
}

// §3 — the deepest element at the point wins.
#[test]
fn element_from_point_returns_deepest() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.elementFromPoint(60, 60) === document.getElementById('inner')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.elementFromPoint(5, 5) === document.getElementById('outer')"
    ));
}

// §3 — a point with no hit is `null`.
#[test]
fn element_from_point_outside_is_null() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.elementFromPoint(500, 500) === null"
    ));
}

// §3 — `elementsFromPoint` is topmost-first; empty outside.
#[test]
fn elements_from_point_topmost_first() {
    let mut rt = new_rt();
    assert_eq!(eval_num(&mut rt, "document.elementsFromPoint(60, 60).length"), 2.0);
    assert!(eval_bool(
        &mut rt,
        "document.elementsFromPoint(60, 60)[0] === document.getElementById('inner')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.elementsFromPoint(60, 60)[1] === document.getElementById('outer')"
    ));
    assert_eq!(eval_num(&mut rt, "document.elementsFromPoint(5, 5).length"), 1.0);
    assert_eq!(
        eval_num(&mut rt, "document.elementsFromPoint(500, 500).length"),
        0.0
    );
}

// §3 — non-finite coords are `null` / `[]`, not a throw
// (Chrome returns `null` for a point outside the viewport).
#[test]
fn element_from_point_non_finite_is_null() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.elementFromPoint(NaN, 0) === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.elementFromPoint(Infinity, 0) === null"
    ));
    assert_eq!(
        eval_num(&mut rt, "document.elementsFromPoint(NaN, 0).length"),
        0.0
    );
}

// §3 — without a hit-test hook the bare runtime throws a
// `TypeError` (never a guessed element).
#[test]
fn element_from_point_no_hook_throws() {
    let doc = parse_document(HTML).document;
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    let err = eval_err(&mut rt, "document.elementFromPoint(0, 0)");
    assert!(err.contains("layout engine"), "error: {err}");
    let err = eval_err(&mut rt, "document.elementsFromPoint(0, 0)");
    assert!(err.contains("layout engine"), "error: {err}");
}
