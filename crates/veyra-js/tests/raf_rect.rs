// `requestAnimationFrame` / `performance` /
// `Element.getBoundingClientRect` tests (M35).
//
// rAF and timers are driven manually with `rt.tick(...)` (the
// timer unit-test pattern in `runtime.rs`): the anchor tick
// FIRST (runtime creation can take >50 ms under parallel load,
// which would skew `performance.now()` deltas), then ticks at
// explicit `Instant`s. Rect VALUES are not testable here — the
// bare runtime has no layout hook — so the no-hook `TypeError`
// is asserted here and the values live in the DevTools
// integration tests (CDP + real Engine).

#![cfg(feature = "js")]

use std::time::{Duration, Instant};

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"target\">hi</div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "raf_rect_test").expect("eval succeeds")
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

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "raf_rect_test").unwrap_err().to_string()
}

// §3 — rAF fires on `tick`, not before; the callback receives
// a numeric timestamp.
#[test]
fn raf_fires_on_tick_with_numeric_timestamp() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    eval(&mut rt, "let ts = null; requestAnimationFrame((t) => { ts = t; });");
    assert!(eval_bool(&mut rt, "ts === null"));
    // rAF-only drain: `tick` still returns 0 (it counts TIMER
    // callbacks only).
    assert_eq!(rt.tick(t0 + Duration::from_millis(16)), 0);
    let ts = eval_num(&mut rt, "ts");
    assert!(ts >= 0.0, "timestamp: {ts}");
    assert!(eval_bool(&mut rt, "typeof ts === 'number'"));
}

// §3 — rAF ids are numeric, from 1, increasing.
#[test]
fn raf_ids_numeric_from_one() {
    let mut rt = new_rt();
    assert_eq!(eval_num(&mut rt, "requestAnimationFrame(() => {})"), 1.0);
    assert_eq!(eval_num(&mut rt, "requestAnimationFrame(() => {})"), 2.0);
}

// §3 — two sequential rAFs receive increasing timestamps.
#[test]
fn raf_timestamps_increase_across_ticks() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    eval(&mut rt, "let ts1 = null, ts2 = null;");
    eval(&mut rt, "requestAnimationFrame((t) => { ts1 = t; });");
    rt.tick(t0 + Duration::from_millis(16));
    eval(&mut rt, "requestAnimationFrame((t) => { ts2 = t; });");
    rt.tick(t0 + Duration::from_millis(32));
    let (ts1, ts2) = (eval_num(&mut rt, "ts1"), eval_num(&mut rt, "ts2"));
    assert!(ts2 > ts1, "ts1={ts1} ts2={ts2}");
    // The delta is the tick delta (16 ms), exactly — the
    // timestamp is `state.now - time_origin` at tick time.
    assert!((ts2 - ts1 - 16.0).abs() < 0.001, "ts1={ts1} ts2={ts2}");
}

// §3 — a callback registering a new rAF during a drain: the new
// callback fires on the NEXT tick, not this one (spec snapshot
// semantics).
#[test]
fn raf_registered_during_drain_fires_next_tick() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    eval(
        &mut rt,
        "let inner = false; requestAnimationFrame(() => { requestAnimationFrame(() => { inner = true; }); });",
    );
    rt.tick(t0 + Duration::from_millis(16));
    assert!(!eval_bool(&mut rt, "inner"), "inner fired in the same drain");
    rt.tick(t0 + Duration::from_millis(32));
    assert!(eval_bool(&mut rt, "inner"));
}

// §3 — cancel before tick: the callback never runs; cancelling
// an unknown id is a no-op.
#[test]
fn raf_cancel_before_tick_never_runs() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    eval(
        &mut rt,
        "let ran = false; const id = requestAnimationFrame(() => { ran = true; });",
    );
    eval(&mut rt, "cancelAnimationFrame(id);");
    eval(&mut rt, "cancelAnimationFrame(9999);");
    rt.tick(t0 + Duration::from_millis(16));
    assert!(!eval_bool(&mut rt, "ran"));
}

// §3 — a throwing rAF callback records a script error and never
// stops the other callbacks; the engine lives.
#[test]
fn raf_throwing_callback_records_error_and_others_run() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    eval(&mut rt, "let second = false;");
    eval(
        &mut rt,
        "requestAnimationFrame(() => { throw new Error('raf boom'); });",
    );
    eval(&mut rt, "requestAnimationFrame(() => { second = true; });");
    rt.tick(t0 + Duration::from_millis(16));
    assert!(eval_bool(&mut rt, "second"));
    assert_eq!(rt.script_errors().len(), 1);
    assert!(rt.script_errors()[0].message.contains("raf boom"));
    assert_eq!(eval(&mut rt, "1 + 1"), JsValue::Number(2.0));
}

// §3 — a non-function rAF argument is a TypeError.
#[test]
fn raf_non_function_argument_is_type_error() {
    let mut rt = new_rt();
    let err = eval_err(&mut rt, "requestAnimationFrame(42);");
    assert!(
        err.contains("requestAnimationFrame requires a function argument"),
        "err: {err}"
    );
}

// §3 — `performance.now()` increases across ticks by the tick
// delta; `timeOrigin` is a number and does not move.
#[test]
fn performance_now_increases_and_time_origin_stable() {
    let mut rt = new_rt();
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0), 0);
    assert_eq!(eval_str(&mut rt, "typeof performance.now"), "function");
    assert_eq!(eval_str(&mut rt, "typeof performance.timeOrigin"), "number");
    let origin_before = eval_num(&mut rt, "performance.timeOrigin");
    let now1 = eval_num(&mut rt, "performance.now()");
    assert!(now1 >= 0.0, "now1: {now1}");
    rt.tick(t0 + Duration::from_millis(100));
    let now2 = eval_num(&mut rt, "performance.now()");
    assert!((now2 - now1 - 100.0).abs() < 0.001, "now1={now1} now2={now2}");
    assert_eq!(eval_num(&mut rt, "performance.timeOrigin"), origin_before);
    // `timeOrigin` is epoch ms: within a minute of `Date.now()`.
    let date_now = eval_num(&mut rt, "Date.now()");
    assert!(
        (date_now - origin_before).abs() < 60_000.0,
        "origin={origin_before} date_now={date_now}"
    );
}

// §3 — the bare runtime has no layout hook, so
// `getBoundingClientRect()` throws a TypeError — never fake
// zeros.
#[test]
fn rect_without_layout_hook_is_type_error() {
    let mut rt = new_rt();
    let err = eval_err(
        &mut rt,
        "document.getElementById('target').getBoundingClientRect();",
    );
    assert!(
        err.contains("requires a layout engine"),
        "err: {err}"
    );
}
