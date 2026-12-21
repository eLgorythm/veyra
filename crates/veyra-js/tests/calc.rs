//! M87: `CSS.supports()` unit tests. Shape: the harness
//! helpers of `xhr.rs` / `fetch_companions.rs` / `crypto.rs`
//! (`BoaRuntime::new(&doc)`).
//!
//! PLAN DEVIATION (§2 of the eval): the plan's
//! "`crates/veyra-js/tests/calc.rs`: calc layout via
//! `getBoundingClientRect`" is NOT possible — the bare
//! `BoaRuntime` has NO layout hook, so `getBoundingClientRect`
//! AND `getComputedStyle` both throw `TypeError` here
//! (M35-established: `raf_rect.rs` / `element_global.rs`
//! `range_rects_no_hook_throw`; `getComputedStyle` throws
//! "requires a layout engine (no style hook installed)" at
//! `bindings.rs`). This file therefore covers ONLY the
//! `CSS.supports` API. Layout assertions (rect widths),
//! `getComputedStyle` serialization of calc, and the
//! invalid-calc fallback live ONLY in the two gates (plan §2
//! groups 3–5), over the real Engine. Rust-level coverage of
//! the same paths: `calc.rs` (evaluation), `value.rs`
//! (serialization), `properties.rs` (validation),
//! `lengths.rs` (resolution).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "calc_test").expect("eval succeeds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a boolean: {other:?}"),
    }
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

#[test]
fn css_global_present() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "typeof CSS"), "object");
    assert_eq!(eval_str(&mut rt, "typeof CSS.supports"), "function");
}

#[test]
fn supports_two_arg_form() {
    let mut rt = new_rt();
    // The M71 probe form.
    assert!(eval_bool(&mut rt, "CSS.supports('width','calc(1px + 1px)')"));
    assert!(eval_bool(&mut rt, "CSS.supports('width','calc(100% - 20px)')"));
    assert!(eval_bool(&mut rt, "CSS.supports('width','10px')"));
    assert!(eval_bool(&mut rt, "CSS.supports('width','50%')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','calc(1px +)')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','banana')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','calc(10px * 1px)')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','calc(1px / 0)')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('nosuchprop','1px')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','1fr')"));
    assert!(eval_bool(&mut rt, "CSS.supports('--x','10px')"));
}

#[test]
fn supports_one_arg_form() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "CSS.supports('(width: calc(1px + 1px))')"));
    assert!(eval_bool(&mut rt, "CSS.supports('(width: 10px)')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('(width: banana)')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('(width: calc(1px +))')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width: 10px')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('(nosuchprop: 1px)')"));
    // M147: `and` of two valid declarations is TRUE (the old
    // Tier-1 `css_supports_condition` returned false for any
    // multi-condition input, and this assertion encoded that
    // limitation — the gate's `css-supports-and` check and the
    // CSS Conditional spec both say true).
    assert!(eval_bool(
        &mut rt,
        "CSS.supports('(width: 10px) and (height: 20px)')"
    ));
}

#[test]
fn supports_missing_args_never_throw() {
    let mut rt = new_rt();
    assert!(!eval_bool(&mut rt, "CSS.supports()"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width')"));
    assert!(!eval_bool(&mut rt, "CSS.supports('width','')"));
}
