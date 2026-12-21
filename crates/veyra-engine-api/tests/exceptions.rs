//! Engine-level exception-surfacing tests (M96): a throw from
//! `evaluate_js` / `evaluate_js_awaited` / `call_function_on`
//! is recorded in `Engine::script_errors()` exactly once (before
//! M96 those throws were return-only and invisible to both
//! drivers), a clean command after a throw adds nothing, and the
//! list is per-document (cleared on navigation). No live
//! internet is used; the driver-level events are asserted by the
//! `cdp-exceptions` / `puppeteer-exceptions-bidi` gate scripts.

#![cfg(all(feature = "network", feature = "js"))]

use veyra_engine_api::{CallArgument, Config, Engine};

fn clean_engine() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test-exceptions",
        "<!DOCTYPE html><html><body><div id=\"t\">ok</div></body></html>",
    );
    assert!(engine.script_errors().is_empty());
    engine
}

#[test]
fn evaluate_throw_is_recorded_exactly_once() {
    let mut engine = clean_engine();
    let err = engine
        .evaluate_js("throw new Error('eval-boom')")
        .unwrap_err();
    assert!(err.message.contains("eval-boom"), "{}", err.message);
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("eval-boom"), "{}", errors[0].message);
    // A clean evaluate after the throw adds nothing — the list
    // only grows when a NEW error is recorded.
    assert!(engine.evaluate_js("1 + 1").is_ok());
    assert_eq!(engine.script_errors().len(), 1);
}

#[test]
fn each_evaluate_throw_is_its_own_recording() {
    let mut engine = clean_engine();
    let _ = engine.evaluate_js("throw new Error('one')");
    let _ = engine.evaluate_js("throw new Error('two')");
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].message.contains("one"));
    assert!(errors[1].message.contains("two"));
}

#[test]
fn awaited_rejection_is_recorded_exactly_once() {
    let mut engine = clean_engine();
    let err = engine
        .evaluate_js_awaited("Promise.reject(new Error('rej-boom'))", None)
        .unwrap_err();
    assert!(err.message.contains("rej-boom"), "{}", err.message);
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("rej-boom"));
}

#[test]
fn call_function_throw_is_recorded_exactly_once() {
    let mut engine = clean_engine();
    let err = engine
        .call_function_on(
            "function () { throw new Error('call-boom'); }",
            None,
            &[],
            false,
            None,
        )
        .unwrap_err();
    assert!(err.message.contains("call-boom"), "{}", err.message);
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("call-boom"));
}

#[test]
fn script_errors_are_per_document() {
    let mut engine = Engine::new(Config::default());
    // A throwing inline script is recorded on load (the M89
    // shape, at the engine level).
    engine.load_html(
        "test-exceptions-a",
        "<!DOCTYPE html><html><body><script>throw new Error('load-boom');</script></body></html>",
    );
    assert_eq!(engine.script_errors().len(), 1);
    assert!(engine.script_errors()[0].message.contains("load-boom"));
    // Navigating to a clean document clears the list.
    engine.load_html(
        "test-exceptions-b",
        "<!DOCTYPE html><html><body><div>clean</div></body></html>",
    );
    assert!(engine.script_errors().is_empty());
    // And a throwing second document records only its own error.
    engine.load_html(
        "test-exceptions-c",
        "<!DOCTYPE html><html><body><script>throw new Error('load-boom-2');</script></body></html>",
    );
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("load-boom-2"));
}
