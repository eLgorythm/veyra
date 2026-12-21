// `Node.isConnected` tests (M33).
//
// Each test builds a runtime from a small parsed HTML fixture and
// evaluates JS through it (the M24/M28/M29 pattern: observations
// are read back as plain JS values through `eval`).
//
// `isConnected` is a parent-chain walk to the Document node: true
// for anything inside the document, false for detached nodes.
// Blanket-true would be a lie (the same class of lie M31 refused
// for `enumerable`), so the `false` cases below are load-bearing.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\"><div id=\"target\">hi</div><div id=\"sibling\">sib</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "node_isconnected_test").expect("eval succeeds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

// §3 — the document itself is connected (0-step walk).
#[test]
fn document_is_connected() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.isConnected"));
}

// §3 — the root element is connected.
#[test]
fn document_element_is_connected() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.documentElement.isConnected"));
}

// §3 — an element inside the document is connected.
#[test]
fn element_in_document_is_connected() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').isConnected"
    ));
}

// §3 — a text node inside the document is connected.
#[test]
fn text_node_in_document_is_connected() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').firstChild.isConnected"
    ));
}

// §3 — an element created but never appended is NOT connected.
// This is the anti-blanket-true case.
#[test]
fn detached_created_element_is_not_connected() {
    let mut rt = new_rt();
    assert!(!eval_bool(
        &mut rt,
        "document.createElement('div').isConnected"
    ));
}

// §3 — a detached subtree: neither the detached parent nor a
// child appended to it is connected.
#[test]
fn detached_subtree_is_not_connected() {
    let mut rt = new_rt();
    assert!(!eval_bool(
        &mut rt,
        "var d = document.createElement('div'); \
         var c = document.createElement('span'); \
         d.appendChild(c); d.isConnected"
    ));
    assert!(!eval_bool(&mut rt, "c.isConnected"));
}

// §3 — `removeChild` is a public detach API (bindings.rs), so
// append-then-detach is testable without building a new API:
// connected while attached, not connected after removal.
#[test]
fn append_then_remove_child_is_not_connected() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "var d = document.createElement('div'); \
         document.getElementById('app').appendChild(d); d.isConnected"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('app').removeChild(d); d.isConnected"
    ));
}

// §3 — wrapper identity is unchanged: nodes still pass
// `instanceof Node`, attached and detached alike.
#[test]
fn instanceof_node_still_holds() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target') instanceof Node"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('div') instanceof Node"
    ));
}
