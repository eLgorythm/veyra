//! Gate 0 (M105): BiDi `script.callFunction` / `script.evaluate`
//! with `awaitPromise` waits in real time.
//!
//! The await path (`BoaRuntime::await_promise_value`) gains a
//! caller-supplied bound: `None` = today's behavior (10 fast
//! rounds, no sleep — the CDP fast-error contract), `Some(d)` =
//! sleep-sliced tick pumping up to `d` (BiDi only, 30 s). These
//! tests pin both sides at engine level: a 100 ms timer promise
//! settles only with the bound, errors fast without it; a
//! MutationObserver-resolved promise (the WaitTask shape) settles
//! with the bound; an already-resolved promise returns
//! immediately even with the bound.

#![cfg(feature = "network")]

use std::time::{Duration, Instant};
use veyra_engine_api::{Config, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

#[test]
#[cfg(feature = "js")]
fn bound_waits_for_a_future_timer_promise() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    // NOTE (M99): the engine's timer clock (`state.now`) only
    // moves on `tick` — in these tests there is no actor idle
    // tick, so it can lag real time by the whole `navigate`
    // (tens of ms on a loaded VM). A 100 ms timer scheduled
    // against that stale clock therefore fires after LESS
    // than 100 ms of REAL time. The robust assertion is on
    // the VIRTUAL clock (`performance.now()`, which reads
    // `state.now`): it must advance ~100 ms across the call,
    // proving the wait loop pumped `tick` forward instead of
    // returning instantly.
    let v0 = eval_num(&mut engine, "performance.now()");
    let start = Instant::now();
    let out = engine
        .call_function_on(
            "(function(){ return new Promise(r => setTimeout(() => r(42), 100)); })",
            None,
            &[],
            true,
            Some(Duration::from_secs(30)),
        )
        .expect("bound wait settles the 100 ms timer promise");
    let elapsed = start.elapsed();
    assert_eq!(out, JsValue::Number(42.0));
    let v1 = eval_num(&mut engine, "performance.now()");
    let virtual_elapsed = v1 - v0;
    assert!(
        virtual_elapsed >= 80.0,
        "virtual clock advanced only {virtual_elapsed} ms — the timer cannot have fired"
    );
    assert!(
        virtual_elapsed < 2000.0,
        "virtual clock advanced {virtual_elapsed} ms — must resolve near the timer, not the bound"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "took too long in real time ({elapsed:?}) — must resolve near the timer, not the bound"
    );
}

#[test]
#[cfg(feature = "js")]
fn none_path_still_errors_fast_on_a_future_timer_promise() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    // The timer is 5 s, not 100 ms, on purpose: the engine's
    // timer clock (`state.now`) can lag real time by the whole
    // `navigate` (see test 1's NOTE) — on a loaded VM that lag
    // exceeded 100 ms in the real-text battery, so a 100 ms
    // timer was ALREADY DUE at the first fast-round tick and
    // the `None` path settled it instead of erroring. A 5 s
    // timer is far beyond any plausible navigate lag, so the
    // `None` path must error fast.
    let start = Instant::now();
    let err = engine
        .call_function_on(
            "(function(){ return new Promise(r => setTimeout(() => r(42), 5000)); })",
            None,
            &[],
            true,
            None,
        )
        .expect_err("None path must not wait for the timer");
    let elapsed = start.elapsed();
    assert!(
        err.message.contains("did not settle"),
        "unexpected error: {}",
        err.message
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "None path must error fast, took {elapsed:?}"
    );
}

#[test]
#[cfg(feature = "js")]
fn bound_settles_a_mutation_observer_promise() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    // The WaitTask shape at engine level: a promise that
    // resolves in a MutationObserver callback after a timer
    // adds the node.
    let out = engine
        .evaluate_js_awaited(
            r#"(async () => {
              const p = new Promise((resolve) => {
                const obs = new MutationObserver(() => { obs.disconnect(); resolve('found'); });
                obs.observe(document.body, { childList: true });
                setTimeout(() => document.body.appendChild(document.createElement('div')), 50);
              });
              return await p;
            })()"#,
            Some(Duration::from_secs(30)),
        )
        .expect("bound wait settles the observer promise");
    assert_eq!(out, JsValue::String("found".to_string()));
}

#[test]
#[cfg(feature = "js")]
fn bound_returns_immediately_for_an_already_resolved_promise() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    let start = Instant::now();
    let out = engine
        .evaluate_js_awaited(
            "Promise.resolve(7)",
            Some(Duration::from_secs(30)),
        )
        .expect("already-resolved promise settles at once");
    let elapsed = start.elapsed();
    assert_eq!(out, JsValue::Number(7.0));
    assert!(
        elapsed < Duration::from_millis(500),
        "already-resolved promise must not sleep, took {elapsed:?}"
    );
    // The runtime is still usable afterwards.
    assert_eq!(eval_num(&mut engine, "1 + 1"), 2.0);
}
