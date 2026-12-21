// Object serialization tests (M23): `BoaRuntime::serialize_object`
// walks a JS value into a JSON tree for BiDi `resultOwnership:
// "none"` results. Only JSON-shaped values serialize; anything
// else fails the whole walk (`None`) and the BiDi layer falls
// back to the handle-only RemoteValue.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"a\">hello</div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "object_serialization_test").expect("eval succeeds")
}

fn eval_object_id(rt: &mut BoaRuntime, src: &str) -> u64 {
    match eval(rt, src) {
        JsValue::Object(id) => id,
        other => panic!("{src} is not an object: {other:?}"),
    }
}

fn ser(rt: &mut BoaRuntime, src: &str, depth: u32) -> Option<serde_json::Value> {
    let id = eval_object_id(rt, src);
    // M214: typed tree; JSON form for these assertions.
    rt.serialize_object(id, depth).and_then(|v| v.to_json())
}

#[test]
fn nested_bigint_serializes_typed_not_json() {
    let mut rt = new_rt();
    let id = eval_object_id(&mut rt, "({n: 12345678901234567890n})");
    let tree = rt.serialize_object(id, u32::MAX).expect("serializes");
    assert_eq!(
        tree,
        veyra_js::SerializedValue::Object(vec![(
            "n".to_string(),
            veyra_js::SerializedValue::BigInt("12345678901234567890".to_string()),
        )])
    );
    assert!(tree.to_json().is_none());
}

#[test]
fn plain_object_and_array_round_trip() {
    let mut rt = new_rt();
    let json = ser(
        &mut rt,
        "({a: 1, b: [true, 'x', null], c: {d: 2.5}, e: 's'})",
        u32::MAX,
    )
    .expect("serializes");
    assert_eq!(
        json,
        // NOTE: numbers come back as f64 (`Number(1.0)`), which
        // `serde_json::Value` does NOT consider equal to the
        // integer `Number(1)` — hence the `1.0` literals here.
        serde_json::json!({"a": 1.0, "b": [true, "x", null], "c": {"d": 2.5}, "e": "s"})
    );
}

#[test]
fn undefined_and_non_finite_become_null() {
    let mut rt = new_rt();
    let json = ser(&mut rt, "([undefined, NaN, Infinity, -Infinity])", u32::MAX)
        .expect("serializes");
    assert_eq!(json, serde_json::json!([null, null, null, null]));
}

#[test]
fn numeric_keys_are_string_keys() {
    let mut rt = new_rt();
    let json = ser(&mut rt, "({0: 'zero', 1: 'one'})", u32::MAX).expect("serializes");
    assert_eq!(json, serde_json::json!({"0": "zero", "1": "one"}));
}

#[test]
fn function_value_fails_the_walk() {
    let mut rt = new_rt();
    assert!(ser(&mut rt, "({f: () => 1})", u32::MAX).is_none());
    assert!(ser(&mut rt, "(() => 1)", u32::MAX).is_none());
}

#[test]
fn dom_node_fails_the_walk() {
    let mut rt = new_rt();
    assert!(ser(&mut rt, "(document.body)", u32::MAX).is_none());
    assert!(ser(&mut rt, "({el: document.getElementById('a')})", u32::MAX).is_none());
}

#[test]
fn exotic_objects_fail_the_walk() {
    let mut rt = new_rt();
    assert!(ser(&mut rt, "(new Date(0))", u32::MAX).is_none());
    assert!(ser(&mut rt, "(/x/)", u32::MAX).is_none());
    assert!(ser(&mut rt, "(new Map())", u32::MAX).is_none());
    assert!(ser(&mut rt, "(new Set([1]))", u32::MAX).is_none());
}

#[test]
fn depth_zero_serializes_nothing() {
    let mut rt = new_rt();
    assert!(ser(&mut rt, "({a: 1})", 0).is_none());
    assert!(ser(&mut rt, "([1, 2])", 0).is_none());
}

#[test]
fn depth_limit_cuts_nested_values() {
    let mut rt = new_rt();
    // Depth 1: the root object serializes, its child object does not.
    assert!(ser(&mut rt, "({a: {b: 1}})", 1).is_none());
    // Depth 2: the child serializes, the grandchild does not.
    assert!(ser(&mut rt, "({a: {b: {c: 1}}})", 2).is_none());
    assert_eq!(
        ser(&mut rt, "({a: {b: 1}})", 2).expect("serializes"),
        serde_json::json!({"a": {"b": 1.0}})
    );
}

#[test]
fn cyclic_object_terminates() {
    let mut rt = new_rt();
    eval(&mut rt, "globalThis.__cyc = {}; __cyc.self = __cyc;");
    let id = eval_object_id(&mut rt, "__cyc");
    // Terminates (depth cap + node budget) instead of recursing
    // forever; the walk fails because the cycle exceeds the depth.
    assert!(rt.serialize_object(id, u32::MAX).is_none());
}

#[test]
fn throwing_getter_fails_the_walk() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "globalThis.__bad = {}; Object.defineProperty(__bad, 'x', { get() { throw new Error('nope'); } });",
    );
    let id = eval_object_id(&mut rt, "__bad");
    assert!(rt.serialize_object(id, u32::MAX).is_none());
}

#[test]
fn stale_id_returns_none() {
    let mut rt = new_rt();
    assert!(rt.serialize_object(999_999, u32::MAX).is_none());
}
