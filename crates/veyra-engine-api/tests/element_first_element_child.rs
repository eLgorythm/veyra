//! Engine-level `ParentNode.firstElementChild` tests (M133):
//! presence / the first element child skipping text nodes,
//! text-only and empty → `null`, identity with `children[0]`,
//! `document.firstElementChild` → `<html>`, and liveness
//! (append/remove). No live internet is used.

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

const PAGE: &str = "<!DOCTYPE html><html><body>\
    <div id=\"a\">text<span id=\"s1\"></span><span id=\"s2\"></span></div>\
    <div id=\"b\"><span id=\"s3\"></span>tail</div>\
    <p id=\"c\">only text</p><div id=\"d\"></div></body></html>";

#[test]
fn element_first_child_is_the_element() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('b').firstElementChild.id"
        ),
        "s3"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "typeof document.getElementById('b').firstElementChild"
        ),
        "object"
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').firstElementChild !== null"
    ));
}

#[test]
fn text_nodes_are_skipped() {
    let mut engine = engine_with(PAGE);
    // #a starts with a text node; the first ELEMENT child is #s1.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').firstElementChild.id"
        ),
        "s1"
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').firstElementChild !== document.getElementById('a').firstChild"
    ));
}

#[test]
fn text_only_and_empty_are_null() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').firstElementChild === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('d').firstElementChild === null"
    ));
}

#[test]
fn identity_with_children_zero() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').firstElementChild === document.getElementById('a').children[0]"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').firstElementChild === document.getElementById('b').children[0]"
    ));
}

#[test]
fn document_first_element_child_is_html() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(&mut engine, "document.firstElementChild.tagName"),
        "HTML"
    );
    assert!(eval_bool(
        &mut engine,
        "document.firstElementChild === document.documentElement"
    ));
}

#[test]
fn text_node_reads_null() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').firstChild.firstElementChild === null"
    ));
}

#[test]
fn liveness_append_and_remove() {
    let mut engine = engine_with(PAGE);
    // #d is empty; appending an element makes it the first.
    // (`var`, not `const`: each step is a separate evaluate in
    // the same realm, and Boa rejects a duplicate lexical
    // declaration across evaluates.)
    assert!(eval_bool(
        &mut engine,
        "var d = document.getElementById('d'); \
         var n = document.createElement('em'); n.id = 'new'; \
         d.appendChild(n); d.firstElementChild === n"
    ));
    // Prepending another element moves firstElementChild to it.
    assert!(eval_bool(
        &mut engine,
        "var m = document.createElement('strong'); m.id = 'pre'; \
         d.insertBefore(m, d.firstChild); d.firstElementChild === m"
    ));
    // Removing the first element child falls through to the next.
    assert!(eval_bool(
        &mut engine,
        "d.removeChild(d.firstElementChild); d.firstElementChild.id === 'new'"
    ));
    // Removing the last element child leaves null.
    assert!(eval_bool(
        &mut engine,
        "d.removeChild(d.firstElementChild); d.firstElementChild === null"
    ));
}
