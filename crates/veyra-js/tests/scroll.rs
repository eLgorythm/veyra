//! M88: scrolling JS surface — bare-runtime behaviour.
//!
//! Shape: the harness helpers of `calc.rs` / `crypto.rs`
//! (`BoaRuntime::new(&doc)`). The bare `BoaRuntime` has NO
//! scroll hook (and no layout hook), so every scroll member
//! that needs scroll state throws a `TypeError` here (the
//! `getBoundingClientRect` precedent: `raf_rect.rs` /
//! `element_global.rs`). `window.scrollX/scrollY` read the
//! stored document offset (like `window.innerWidth` reads
//! the stored viewport) and `document.scrollingElement` is
//! pure DOM, so neither throws. Layout/scroll behaviour
//! itself is gates-only (plan §2), over the real Engine.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str =
    "<!doctype html><html><head><title>t</title></head><body><div id=\"c\"></div></body></html>";

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "scroll_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a boolean: {other:?}"),
    }
}

/// `expr` throws; returns the error's `name` + message.
fn eval_throws(rt: &mut BoaRuntime, expr: &str) -> String {
    match rt.eval(expr, "scroll_test") {
        Ok(v) => panic!("{expr} did not throw, returned {v:?}"),
        Err(e) => e.message.clone(),
    }
}

#[test]
fn scroll_surface_present() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "typeof window.scrollTo"), "function");
    assert_eq!(eval_str(&mut rt, "typeof window.scrollBy"), "function");
    assert_eq!(eval_str(&mut rt, "typeof window.scroll"), "function");
    assert_eq!(
        eval_str(&mut rt, "typeof Element.prototype.scrollIntoView"),
        "function"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof Element.prototype.scrollTo"),
        "function"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof document.scrollingElement"),
        "object"
    );
    assert!(eval_bool(
        &mut rt,
        "document.scrollingElement === document.documentElement"
    ));
}

#[test]
fn scroll_members_throw_without_hook() {
    let mut rt = new_rt();
    // Methods.
    assert!(eval_throws(&mut rt, "window.scrollTo(0, 100)").contains("TypeError"));
    assert!(eval_throws(&mut rt, "window.scrollBy(0, 100)").contains("TypeError"));
    assert!(eval_throws(
        &mut rt,
        "document.getElementById('c').scrollTo(0, 100)"
    )
    .contains("TypeError"));
    assert!(eval_throws(
        &mut rt,
        "document.getElementById('c').scrollIntoView()"
    )
    .contains("TypeError"));
    // Accessors.
    assert!(eval_throws(&mut rt, "document.getElementById('c').scrollTop").contains("TypeError"));
    assert!(eval_throws(&mut rt, "document.getElementById('c').scrollLeft").contains("TypeError"));
    assert!(eval_throws(
        &mut rt,
        "document.getElementById('c').scrollHeight"
    )
    .contains("TypeError"));
    assert!(eval_throws(
        &mut rt,
        "document.getElementById('c').scrollWidth"
    )
    .contains("TypeError"));
    assert!(eval_throws(
        &mut rt,
        "document.getElementById('c').scrollTop = 100"
    )
    .contains("TypeError"));
}

#[test]
fn window_scroll_offsets_read_zero_without_hook() {
    // Stored document offset, like `innerWidth`'s stored
    // viewport: a bare runtime reads 0, honestly.
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "String(window.scrollX)"), "0");
    assert_eq!(eval_str(&mut rt, "String(window.scrollY)"), "0");
    assert_eq!(eval_str(&mut rt, "String(window.pageXOffset)"), "0");
    assert_eq!(eval_str(&mut rt, "String(window.pageYOffset)"), "0");
}

#[test]
fn scroll_restoration_stored_attribute_still_works() {
    // M88 drive-by: the attribute stays stored-only; the
    // stale "no scrolling exists" comment is gone but the
    // behaviour is unchanged.
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "history.scrollRestoration"), "auto");
    eval(&mut rt, "history.scrollRestoration = 'manual'");
    assert_eq!(eval_str(&mut rt, "history.scrollRestoration"), "manual");
    eval(&mut rt, "history.scrollRestoration = 'bogus'");
    assert_eq!(eval_str(&mut rt, "history.scrollRestoration"), "manual");
    eval(&mut rt, "history.scrollRestoration = 'auto'");
    assert_eq!(eval_str(&mut rt, "history.scrollRestoration"), "auto");
}
