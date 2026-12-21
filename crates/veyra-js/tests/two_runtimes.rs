// Two independent `BoaRuntime`s (M41): the engine-level proof
// that a runtime is a self-contained unit — two runtimes built
// from two documents share nothing: no globals, no listeners,
// no timers, no wrapper ids.
//
// This is the veyra-js half of the M41 §4 tests; the engine
// half (`crates/veyra-engine-api/tests/multitab.rs`) proves the
// same isolation through the `Engine` tab map.
//
// Note: a bare `BoaRuntime` does NOT run the document's
// `<script>` tags (the engine's `run_scripts` does that), so
// state is set with `eval` here, like the other veyra-js
// tests.

#![cfg(feature = "js")]

use std::time::{Duration, Instant};
use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML_A: &str = "<!doctype html><html><body>\
<button id=\"btn\">A</button>\
</body></html>";

const HTML_B: &str = "<!doctype html><html><body>\
<button id=\"btn\">B</button>\
</body></html>";

fn new_rt(html: &str) -> BoaRuntime {
    let doc = parse_document(html).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "two_runtimes_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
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

#[test]
fn two_runtimes_do_not_share_globals() {
    let mut rt_a = new_rt(HTML_A);
    let mut rt_b = new_rt(HTML_B);
    eval(&mut rt_a, "window.__marker = 'runtime-A';");
    eval(&mut rt_b, "window.__marker = 'runtime-B';");
    assert_eq!(eval_str(&mut rt_a, "window.__marker"), "runtime-A");
    assert_eq!(eval_str(&mut rt_b, "window.__marker"), "runtime-B");
    // A global defined later on A never appears on B.
    eval(&mut rt_a, "window.__onlyA = 42;");
    assert_eq!(eval_str(&mut rt_b, "typeof window.__onlyA"), "undefined");
    assert_eq!(eval_num(&mut rt_a, "window.__onlyA"), 42.0);
    eval(&mut rt_b, "window.__onlyB = 7;");
    assert_eq!(eval_str(&mut rt_a, "typeof window.__onlyB"), "undefined");
}

#[test]
fn two_runtimes_do_not_share_listeners() {
    // A listener registered on A fires only when A dispatches;
    // B's dispatch cannot see it (the M40 cross-tab dispatch
    // bug at the runtime level).
    let mut rt_a = new_rt(HTML_A);
    let mut rt_b = new_rt(HTML_B);
    eval(&mut rt_a, "window.__clicks = 0;");
    eval(&mut rt_b, "window.__clicks = 0;");
    eval(
        &mut rt_a,
        "document.getElementById('btn').addEventListener('click', () => window.__clicks++);",
    );
    eval(
        &mut rt_b,
        "document.getElementById('btn').addEventListener('click', () => window.__clicks++);",
    );
    // Dispatch a click on A's button through A's runtime.
    eval(
        &mut rt_a,
        "document.getElementById('btn').dispatchEvent(new Event('click', { bubbles: true }));",
    );
    assert_eq!(eval_num(&mut rt_a, "window.__clicks"), 1.0);
    assert_eq!(eval_num(&mut rt_b, "window.__clicks"), 0.0);
    eval(
        &mut rt_b,
        "document.getElementById('btn').dispatchEvent(new Event('click', { bubbles: true }));",
    );
    assert_eq!(eval_num(&mut rt_b, "window.__clicks"), 1.0);
    assert_eq!(eval_num(&mut rt_a, "window.__clicks"), 1.0);
}

#[test]
fn two_runtimes_do_not_share_timers() {
    // A timer set on A fires only when A ticks; ticking B
    // leaves A's timer pending, and vice versa.
    let mut rt_a = new_rt(HTML_A);
    let mut rt_b = new_rt(HTML_B);
    eval(
        &mut rt_a,
        "window.__fired = false; setTimeout(() => { window.__fired = true; }, 50);",
    );
    eval(
        &mut rt_b,
        "window.__fired = false; setTimeout(() => { window.__fired = true; }, 50);",
    );
    let start = Instant::now();
    // Tick B only: A's timer must NOT fire.
    rt_b.tick(start + Duration::from_millis(100));
    assert_eq!(eval_bool(&mut rt_b, "window.__fired"), true);
    assert_eq!(eval_bool(&mut rt_a, "window.__fired"), false);
    // Tick A: now A's fires, B stays fired (already fired).
    rt_a.tick(start + Duration::from_millis(100));
    assert_eq!(eval_bool(&mut rt_a, "window.__fired"), true);
    assert_eq!(eval_bool(&mut rt_b, "window.__fired"), true);
}
