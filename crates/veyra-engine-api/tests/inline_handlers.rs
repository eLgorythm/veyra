//! Gate 0 (M106): inline event-handler content attributes
//! (`onclick="..."` etc.) are wired by lazy compilation at
//! dispatch time.
//!
//! A parser-set `on*` attribute fires on dispatch (`this` is the
//! element, `event` is the event); the handler also fires on
//! bubbled clicks (bubble phase, once); `setAttribute` wires and
//! swaps bodies, `removeAttribute` unwires; the M101 IDL setter
//! overrides the attribute, `null` clears it without
//! reactivating the attribute, and a later `setAttribute`
//! re-activates it (most recent writer wins); `el.onclick`
//! returns the compiled function; a syntax-error body never
//! fires and is recorded exactly once via `script_errors()`;
//! `addEventListener` + `onclick` both fire, and
//! `removeEventListener` cannot remove the inline handler;
//! `oninput` proves the mechanism is not click-specific; an
//! `on<type>` attribute for a non-table type never compiles.

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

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

fn log(engine: &mut Engine) -> String {
    eval_str(engine, "window.__log.join(',')")
}

fn click_b(engine: &mut Engine) {
    engine
        .evaluate_js("document.getElementById('b').dispatchEvent(new Event('click'));")
        .unwrap();
}

fn click_b_bubbling(engine: &mut Engine) {
    engine
        .evaluate_js(
            "document.getElementById('b').dispatchEvent(new Event('click', { bubbles: true }));",
        )
        .unwrap();
}

#[test]
#[cfg(feature = "js")]
fn parser_onclick_fires_this_and_event() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onclick=\"window.__log.push('click:' + this.id + ':' + event.type + ':' + event.target.id)\">x</button>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "click:b:click:b");
    // An unrelated event type does not run the onclick body.
    engine
        .evaluate_js("document.getElementById('b').dispatchEvent(new Event('mouseover'));")
        .unwrap();
    assert_eq!(log(&mut engine), "click:b:click:b");
}

#[test]
#[cfg(feature = "js")]
fn parent_onclick_fires_once_on_bubbled_click_and_remove_attribute_unwires() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<div id=\"p\" onclick=\"window.__log.push('parent')\"><button id=\"b\">x</button></div>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    click_b_bubbling(&mut engine);
    // Exactly once: the bubble-phase handler runs in the bubble
    // phase only, not in the capture phase.
    assert_eq!(log(&mut engine), "parent");
    engine
        .evaluate_js("document.getElementById('p').removeAttribute('onclick');")
        .unwrap();
    click_b_bubbling(&mut engine);
    assert_eq!(log(&mut engine), "parent");
}

#[test]
#[cfg(feature = "js")]
fn set_attribute_wires_and_change_swaps_body() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate("data:text/html,<button id=\"b\">x</button>")
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    engine
        .evaluate_js("document.getElementById('b').setAttribute('onclick', \"window.__log.push('one')\");")
        .unwrap();
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "one");
    engine
        .evaluate_js("document.getElementById('b').setAttribute('onclick', \"window.__log.push('two')\");")
        .unwrap();
    click_b(&mut engine);
    // The old body never runs again.
    assert_eq!(log(&mut engine), "one,two");
}

#[test]
#[cfg(feature = "js")]
fn idl_override_null_and_re_set_attribute() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onclick=\"window.__log.push('attr')\">x</button>",
        )
        .unwrap();
    engine
        .evaluate_js(
            "window.__log = []; \
             window.__f = function() { window.__log.push('idl'); };",
        )
        .unwrap();
    // IDL setter overrides the attribute handler.
    engine
        .evaluate_js("document.getElementById('b').onclick = window.__f;")
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === window.__f"
    ));
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "idl");
    // `null` clears the handler AND the attribute does not
    // reactivate (one slot).
    engine
        .evaluate_js("document.getElementById('b').onclick = null;")
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === null"
    ));
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "idl");
    // A LATER setAttribute re-activates the attribute handler
    // (most recent writer wins).
    engine
        .evaluate_js("document.getElementById('b').setAttribute('onclick', \"window.__log.push('attr2')\");")
        .unwrap();
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "idl,attr2");
}

#[test]
#[cfg(feature = "js")]
fn getter_returns_compiled_function() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onclick=\"window.__log.push('x')\">x</button>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    assert!(eval_bool(
        &mut engine,
        "typeof document.getElementById('b').onclick === 'function'"
    ));
    // Same identity on repeated reads (one compiled function).
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === document.getElementById('b').onclick"
    ));
    // The returned function IS the handler: calling it directly
    // runs the body.
    engine
        .evaluate_js("document.getElementById('b').onclick(new Event('click'));")
        .unwrap();
    assert_eq!(log(&mut engine), "x");
}

#[test]
#[cfg(feature = "js")]
fn syntax_error_recorded_once_then_fixed() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onclick=\"this is not js\">x</button>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    click_b(&mut engine);
    click_b(&mut engine);
    // Never fires, never crashes, recorded exactly once for the
    // repeated dispatches with the same source.
    assert_eq!(log(&mut engine), "");
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "expected 1 script error, got {errors:?}");
    assert!(
        errors[0].message.contains("SyntaxError"),
        "unexpected error: {}",
        errors[0].message
    );
    // Fixing the attribute makes it fire, with no new error.
    engine
        .evaluate_js("document.getElementById('b').setAttribute('onclick', \"window.__log.push('fixed')\");")
        .unwrap();
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "fixed");
    assert_eq!(engine.script_errors().len(), 1);
}

#[test]
#[cfg(feature = "js")]
fn add_event_listener_and_onclick_both_fire_in_order() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onclick=\"window.__log.push('inline')\">x</button>",
        )
        .unwrap();
    engine
        .evaluate_js(
            "window.__log = []; \
             document.getElementById('b').addEventListener('click', function() { window.__log.push('ael'); });",
        )
        .unwrap();
    click_b(&mut engine);
    // The inline handler counts as registered when first
    // compiled — at the first dispatch — so it runs after the
    // addEventListener entry.
    assert_eq!(log(&mut engine), "ael,inline");
    // removeEventListener must NOT remove the inline handler
    // (M101 guard, extended M106).
    engine
        .evaluate_js("document.getElementById('b').removeEventListener('click', document.getElementById('b').onclick);")
        .unwrap();
    click_b(&mut engine);
    assert_eq!(log(&mut engine), "ael,inline,ael,inline");
}

#[test]
#[cfg(feature = "js")]
fn oninput_fires_on_dispatched_input_event() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<input id=\"b\" oninput=\"window.__log.push('input:' + event.type)\">",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    engine
        .evaluate_js("document.getElementById('b').dispatchEvent(new Event('input'));")
        .unwrap();
    assert_eq!(log(&mut engine), "input:input");
}

#[test]
#[cfg(feature = "js")]
fn unknown_on_attribute_never_compiles() {
    let mut engine = Engine::new(Config::default());
    engine
        .navigate(
            "data:text/html,<button id=\"b\" onmyevent=\"window.__log.push('bad')\">x</button>",
        )
        .unwrap();
    engine.evaluate_js("window.__log = [];").unwrap();
    engine
        .evaluate_js("document.getElementById('b').dispatchEvent(new Event('myevent'));")
        .unwrap();
    assert_eq!(log(&mut engine), "");
}
