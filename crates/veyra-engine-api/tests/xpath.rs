//! Gate 0 (M103): `document.evaluate` + `XPathResult` (XPath 1.0
//! Tier 1) and BiDi `locateNodes {type: "xpath"}`.
//!
//! The JS surface is exercised through `evaluate_js` (the same
//! `document.evaluate` the drivers call); the BiDi surface through
//! `bidi_locate_nodes` directly. No WebSocket, no driver.
//!
//! File-level `#![cfg(feature = "js")]`: every test here needs
//! the JS runtime (`evaluate_js` / `call_function_on`, and
//! `bidi_locate_nodes` itself mints node handles through the
//! runtime, so it errors in the stub build). Without the gate
//! the file would add 6 failures to the true-no-default run
//! and break the M103 Gate 2 requirement (TND failure-set diff
//! vs M102 EMPTY). The Boa-free core itself is covered by the
//! crate's own 279-test suite (vetting, eval §0).

#![cfg(feature = "js")]

use veyra_engine_api::{
    BidiLocator, BidiNodeError, Config, Engine, JsValue,
};

fn engine_with(html: &str) -> (Engine, u64) {
    let mut engine = Engine::new(Config::default());
    let tab = engine.browser().tab_ids()[0];
    engine
        .navigate(&format!("data:text/html,{html}"))
        .expect("fixture navigates");
    (engine, tab)
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Bool(b)) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_throws(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(v) => panic!("{expr} did not throw, returned {v:?}"),
        Err(e) => e.message,
    }
}

const FIXTURE: &str = "<title>XPath</title>\
    <div id=\"a\" class=\"box\">Alpha</div>\
    <div id=\"b\" class=\"box wide\">Beta <span>inner</span></div>\
    <ul id=\"list1\"><li class=\"item\">one</li><li class=\"item\">two</li></ul>\
    <ul id=\"list2\"><li class=\"item\">three</li></ul>\
    <button id=\"go\" type=\"button\">Go now</button>\
    <input id=\"name\" type=\"text\" value=\"El\">\
    <svg id=\"pic\" xmlns=\"http://www.w3.org/2000/svg\"><circle id=\"dot\" r=\"5\"/></svg>";

/// `//li[@class='item']` — the Tier 1 workhorse — finds all three
/// items, in document order, through every result type.
#[test]
fn tier1_patterns_match_in_document_order() {
    let (mut engine, _) = engine_with(FIXTURE);
    // Snapshot: length + items in order.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength"
        ),
        3.0
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotItem(1).textContent"
        ),
        "two"
    );
    // Iterator: walk + null at the end.
    assert_eq!(
        eval_str(
            &mut engine,
            "var r = document.evaluate(\"//li[@class='item']\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null); [r.iterateNext().textContent, r.iterateNext().textContent, r.iterateNext().textContent, r.iterateNext()].join('|')"
        ),
        "one|two|three|"
    );
    // Single node: the first in document order.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue.textContent"
        ),
        "one"
    );
    // ANY_TYPE on a node-set is the unordered iterator type.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.ANY_TYPE, null).resultType"
        ),
        4.0
    );
    // ANY_UNORDERED_NODE_TYPE: singleNodeValue is the first node
    // (unordered — Veyra returns document order).
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.ANY_UNORDERED_NODE_TYPE, null).singleNodeValue.textContent"
        ),
        "one"
    );
}

/// The Tier 1 expression patterns from the plan §0: attribute
/// equality, text() equality, contains() on text and on @class,
/// id lookup, axes, position()/last(), and/or, =/!=,
/// normalize-space(), starts-with().
#[test]
fn tier1_expression_patterns() {
    let (mut engine, _) = engine_with(FIXTURE);
    let count = |engine: &mut Engine, expr: &str| {
        eval_num(
            engine,
            &format!(
                "document.evaluate({expr}, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength"
            ),
        )
    };
    assert_eq!(count(&mut engine, "\"//div[@id='a']\""), 1.0);
    assert_eq!(count(&mut engine, "\"//*[@id='b']\""), 1.0);
    assert_eq!(count(&mut engine, "\"//*[text()='two']\""), 1.0);
    assert_eq!(count(&mut engine, "\"//button[contains(text(),'Go')]\""), 1.0);
    assert_eq!(count(&mut engine, "\"//div[contains(@class,'wide')]\""), 1.0);
    assert_eq!(count(&mut engine, "\"//div[contains(@class,'box')]\""), 2.0);
    assert_eq!(count(&mut engine, "\"//li/following-sibling::li\""), 1.0);
    assert_eq!(count(&mut engine, "\"//li/ancestor::ul\""), 2.0);
    assert_eq!(count(&mut engine, "\"//ul/child::li\""), 3.0);
    assert_eq!(count(&mut engine, "\"//div/descendant-or-self::*\""), 3.0);
    assert_eq!(count(&mut engine, "\"//li[position()=1]\""), 2.0);
    assert_eq!(count(&mut engine, "\"//li[position()=last()]\""), 2.0);
    assert_eq!(count(&mut engine, "\"//li[@class='item' and text()='one']\""), 1.0);
    assert_eq!(count(&mut engine, "\"//li[text()='one' or text()='three']\""), 2.0);
    assert_eq!(count(&mut engine, "\"//input[@type!='text']\""), 0.0);
    assert_eq!(count(&mut engine, "\"//div[normalize-space()='Beta inner']\""), 1.0);
    assert_eq!(count(&mut engine, "\"//button[starts-with(text(),'Go')]\""), 1.0);
    // A context node other than the document: evaluate from #list1.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"./li\", document.getElementById('list1'), null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength"
        ),
        2.0
    );
    // No match is an empty result, not an error.
    assert_eq!(count(&mut engine, "\"//table\""), 0.0);
    assert_eq!(
        eval_bool(
            &mut engine,
            "document.evaluate(\"//table\", document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue === null"
        ),
        true
    );
}

/// Scalar results: `string()` / `count()` / `boolean()` and the
/// node-set → scalar conversions when a scalar type is requested.
#[test]
fn scalar_results_and_conversions() {
    let (mut engine, _) = engine_with(FIXTURE);
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"string(//div[@id='a'])\", document, null, XPathResult.STRING_TYPE, null).stringValue"
        ),
        "Alpha"
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"count(//li)\", document, null, XPathResult.NUMBER_TYPE, null).numberValue"
        ),
        3.0
    );
    assert_eq!(
        eval_bool(
            &mut engine,
            "document.evaluate(\"boolean(//div)\", document, null, XPathResult.BOOLEAN_TYPE, null).booleanValue"
        ),
        true
    );
    assert_eq!(
        eval_bool(
            &mut engine,
            "document.evaluate(\"boolean(//table)\", document, null, XPathResult.BOOLEAN_TYPE, null).booleanValue"
        ),
        false
    );
    // ANY_TYPE on a scalar result reports the scalar type.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"count(//li)\", document, null, XPathResult.ANY_TYPE, null).resultType"
        ),
        1.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"string(//div[@id='a'])\", document, null, XPathResult.ANY_TYPE, null).resultType"
        ),
        2.0
    );
    // Node-set + scalar type requested converts via the first node
    // in document order.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.STRING_TYPE, null).stringValue"
        ),
        "one"
    );
    assert!(
        eval_num(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.NUMBER_TYPE, null).numberValue"
        )
        .is_nan()
    );
    assert_eq!(
        eval_bool(
            &mut engine,
            "document.evaluate(\"//li[@class='item']\", document, null, XPathResult.BOOLEAN_TYPE, null).booleanValue"
        ),
        true
    );
    // XPath number→string: integer-valued numbers have no decimal
    // point; NaN and Infinity spell out.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"count(//li)\", document, null, XPathResult.STRING_TYPE, null).stringValue"
        ),
        "3"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"1 div 0\", document, null, XPathResult.STRING_TYPE, null).stringValue"
        ),
        "Infinity"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.evaluate(\"0 div 0\", document, null, XPathResult.STRING_TYPE, null).stringValue"
        ),
        "NaN"
    );
}

/// The `XPathResult` surface: all 10 constants, `new` throws,
/// `invalidIteratorState` is false, the 5th argument reuses a
/// result of the same type and creates a new one otherwise, and
/// the wrong-type accessors throw `TypeError`.
#[test]
fn xpath_result_surface() {
    let (mut engine, _) = engine_with(FIXTURE);
    assert_eq!(
        eval_str(
            &mut engine,
            "[XPathResult.ANY_TYPE, XPathResult.NUMBER_TYPE, XPathResult.STRING_TYPE, XPathResult.BOOLEAN_TYPE, XPathResult.UNORDERED_NODE_ITERATOR_TYPE, XPathResult.ORDERED_NODE_ITERATOR_TYPE, XPathResult.UNORDERED_NODE_SNAPSHOT_TYPE, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, XPathResult.ANY_UNORDERED_NODE_TYPE, XPathResult.FIRST_ORDERED_NODE_TYPE].join(',')"
        ),
        "0,1,2,3,4,5,6,7,8,9"
    );
    let msg = eval_throws(&mut engine, "new XPathResult()");
    assert!(msg.contains("Illegal constructor"), "{msg}");
    assert_eq!(
        eval_bool(
            &mut engine,
            "document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null).invalidIteratorState === false"
        ),
        true
    );
    // 5th argument reuse: same type → the same object back, with
    // the iterator reset; different type → a new object.
    assert_eq!(
        eval_bool(
            &mut engine,
            "var r = document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null); r.iterateNext(); var r2 = document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, r); r2 === r && r2.iterateNext().textContent === 'one'"
        ),
        true
    );
    assert_eq!(
        eval_bool(
            &mut engine,
            "var r = document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null); var r2 = document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, r); r2 !== r && r2.snapshotLength === 3"
        ),
        true
    );
    // Wrong-type accessors throw TypeError.
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"count(//li)\", document, null, XPathResult.NUMBER_TYPE, null).stringValue",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).iterateNext()",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null).snapshotLength",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//li\", document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE, null).singleNodeValue",
    );
    assert!(msg.contains("TypeError"), "{msg}");
}

/// Malformed expressions, bad result types, scalar-vs-node
/// mismatches, and namespace errors all throw with the right
/// name.
#[test]
fn evaluate_throws() {
    let (mut engine, _) = engine_with(FIXTURE);
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//div[\", document, null, XPathResult.ANY_TYPE, null)",
    );
    assert!(msg.contains("SyntaxError"), "{msg}");
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//div\", document, null, 10, null)",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//div\", document, null, -1, null)",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    // A scalar result with a node type requested is a TypeError.
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"count(//li)\", document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null)",
    );
    assert!(msg.contains("TypeError"), "{msg}");
    // Unknown function: parse succeeds, evaluation fails.
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"nosuchfn(//div)\", document, null, XPathResult.ANY_TYPE, null)",
    );
    assert!(msg.contains("SyntaxError"), "{msg}");
    // Unbound prefix with a null resolver is a NamespaceError.
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//svg:svg\", document, null, XPathResult.ANY_TYPE, null)",
    );
    assert!(msg.contains("NamespaceError"), "{msg}");
    // A function resolver that binds the prefix works.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"//svg:svg\", document, function(p) { return p === 'svg' ? 'http://www.w3.org/2000/svg' : null; }, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength"
        ),
        1.0
    );
    // An object resolver with lookupNamespaceURI works too.
    assert_eq!(
        eval_num(
            &mut engine,
            "document.evaluate(\"//svg:circle\", document, { lookupNamespaceURI: function(p) { return p === 'svg' ? 'http://www.w3.org/2000/svg' : null; } }, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null).snapshotLength"
        ),
        1.0
    );
    // A resolver that answers null for the prefix: NamespaceError.
    let msg = eval_throws(
        &mut engine,
        "document.evaluate(\"//svg:svg\", document, function(p) { return null; }, XPathResult.ANY_TYPE, null)",
    );
    assert!(msg.contains("NamespaceError"), "{msg}");
}

/// BiDi `locateNodes {type: "xpath"}` over the same core: node
/// results in document order, `startNodes` scoping,
/// `maxNodeCount` capping, scalar/malformed expressions as
/// `invalid argument` — and `accessibility` locates now (M164).
#[test]
fn bidi_locate_nodes_xpath() {
    let (mut engine, tab) = engine_with(FIXTURE);
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Xpath("//li[@class='item']".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect("xpath locate succeeds");
    assert_eq!(nodes.len(), 3, "{nodes:?}");
    let texts: Vec<String> = nodes
        .iter()
        .map(|n| {
            let id = n["sharedId"].as_str().expect("node has a sharedId");
            match engine.call_function_on(
                "(function(el){ return el.textContent; })",
                None,
                &[veyra_engine_api::CallArgument::NodeSharedId(id.to_string())],
                false,
                None,
            ) {
                Ok(JsValue::String(s)) => s,
                other => panic!("textContent is a string, got {other:?}"),
            }
        })
        .collect();
    assert_eq!(texts, ["one", "two", "three"]);
    // maxNodeCount caps AFTER matching.
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Xpath("//li".to_string()),
            Some(2),
            0,
            Vec::new(),
        )
        .expect("capped xpath locate succeeds");
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    // startNodes: the expression runs with the start node as
    // context — `.//li` (relative) from #list2 finds only
    // 'three'. Note `//li` (absolute) would match document-wide
    // from any context node — that is correct XPath, so the
    // scoping check uses the relative form.
    let list2 = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Css("#list2".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect("css locate for the start node");
    let start = veyra_engine_api::BidiStartNode {
        shared_id: Some(list2[0]["sharedId"].as_str().unwrap().to_string()),
        handle: None,
    };
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Xpath(".//li".to_string()),
            None,
            0,
            vec![start],
        )
        .expect("xpath locate from a start node succeeds");
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    // A scalar result is invalid argument, not an empty list.
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Xpath("count(//li)".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect_err("scalar xpath is an error");
    assert!(
        matches!(err, BidiNodeError::InvalidArgument(_)),
        "scalar xpath: {err:?}"
    );
    // A malformed expression is invalid argument.
    let err = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Xpath("//div[".to_string()),
            None,
            0,
            Vec::new(),
        )
        .expect_err("malformed xpath is an error");
    assert!(
        matches!(err, BidiNodeError::InvalidArgument(_)),
        "malformed xpath: {err:?}"
    );
    // M164: `accessibility` is implemented now — the M53
    // rejection is gone. `{role: "button"}` locates the one
    // button in this fixture (`#go`, named "Go now" from its
    // content).
    let nodes = engine
        .bidi_locate_nodes(
            tab,
            BidiLocator::Accessibility {
                name: None,
                role: Some("button".to_string()),
            },
            None,
            0,
            Vec::new(),
        )
        .expect("accessibility locate succeeds");
    assert_eq!(nodes.len(), 1, "{nodes:?}");
    assert_eq!(nodes[0]["value"]["attributes"]["id"], "go");
}
