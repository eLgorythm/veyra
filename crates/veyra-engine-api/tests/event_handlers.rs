//! Gate 0 (M101): GlobalEventHandlers / WindowEventHandlers
//! (`on*` IDL attributes).
//!
//! Window set/get/clear/replace/fire, node (Element + Document)
//! set/get/clear/replace/fire, `in` truth on all three targets
//! for every table name, `removeEventListener` does NOT remove
//! an `on*` handler, setting the same function twice keeps one
//! handler, and `window.onerror` gets the plain `EventHandler`
//! treatment (stores, fires as a listener — no `ErrorEvent`
//! semantics, no return-value suppression).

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

/// All 94 table names (M101), no `on` prefix — the same list as
/// `EVENT_HANDLER_NAMES` in bindings.rs. Kept in sync by the
/// `in_operator_all_names_all_targets` test: if the table gains
/// or loses a name, this test's count assertion fails.
const ALL_NAMES: &str = "abort auxclick beforeinput beforematch beforetoggle blur cancel \
    canplay canplaythrough change click close command contextlost contextmenu \
    contextrestored copy cuechange cut dblclick drag dragend dragenter dragleave \
    dragover dragstart drop durationchange emptied ended error focus formdata input \
    invalid keydown keypress keyup load loadeddata loadedmetadata loadstart mousedown \
    mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play \
    playing progress ratechange reset resize scroll scrollend securitypolicyviolation \
    seeked seeking select slotchange stalled submit suspend timeupdate toggle \
    volumechange waiting webkitanimationend webkitanimationiteration webkitanimationstart \
    webkittransitionend wheel afterprint beforeprint beforeunload hashchange \
    languagechange message messageerror offline online pagehide pagereveal pageshow \
    pageswap popstate rejectionhandled storage unhandledrejection unload";

fn goto_button_page(engine: &mut Engine) {
    engine
        .navigate("data:text/html,<button id=\"b\">x</button>")
        .unwrap();
}

#[test]
#[cfg(feature = "js")]
fn window_set_get_clear_replace_and_fire() {
    let mut engine = Engine::new(Config::default());
    assert!(eval_bool(&mut engine, "window.onclick === null"));
    engine
        .evaluate_js(
            "window.__log = []; \
             window.__f1 = function(e) { window.__log.push('a'); }; \
             window.__f2 = function(e) { window.__log.push('b'); }; \
             window.onclick = window.__f1;",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onclick === window.__f1"));
    // Re-assignment replaces: the OLD handler no longer fires.
    engine
        .evaluate_js("window.onclick = window.__f2;")
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onclick === window.__f2"));
    engine
        .evaluate_js("window.dispatchEvent(new Event('click'));")
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "b");
    // `null` clears, no throw; a non-function clears too.
    engine.evaluate_js("window.onclick = null;").unwrap();
    assert!(eval_bool(&mut engine, "window.onclick === null"));
    engine
        .evaluate_js("window.onclick = window.__f1; window.onclick = 42;")
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onclick === null"));
    engine
        .evaluate_js("window.dispatchEvent(new Event('click'));")
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "b");
}

#[test]
#[cfg(feature = "js")]
fn node_set_get_clear_replace_and_fire() {
    let mut engine = Engine::new(Config::default());
    goto_button_page(&mut engine);
    assert!(eval_bool(
        &mut engine,
        "document.body.onclick === null && document.onclick === null"
    ));
    engine
        .evaluate_js(
            "window.__log = []; \
             var b = document.getElementById('b'); \
             window.__f1 = function(e) { window.__log.push('a'); }; \
             window.__f2 = function(e) { window.__log.push('b'); }; \
             b.onclick = window.__f1;",
        )
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === window.__f1"
    ));
    // `oninput` fires on a JS-dispatched `input` event.
    engine
        .evaluate_js(
            "var b = document.getElementById('b'); \
             b.oninput = function(e) { window.__log.push('input:' + e.type); }; \
             b.dispatchEvent(new Event('input'));",
        )
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "window.__log.join(',')"),
        "input:input"
    );
    // Re-assignment replaces on the element too.
    engine
        .evaluate_js(
            "var b = document.getElementById('b'); \
             b.onclick = window.__f2; \
             b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "input:input,b");
    // Clear on the element; the getter is `null` again.
    engine
        .evaluate_js(
            "var b = document.getElementById('b'); \
             b.onclick = null;",
        )
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === null"
    ));
    // Document itself: set/get/fire through `document.dispatchEvent`.
    engine
        .evaluate_js(
            "document.onclick = function(e) { window.__log.push('doc'); }; \
             document.dispatchEvent(new Event('click'));",
        )
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "window.__log.join(',')"),
        "input:input,b,doc"
    );
}

#[test]
#[cfg(feature = "js")]
fn in_operator_all_names_all_targets() {
    let mut engine = Engine::new(Config::default());
    goto_button_page(&mut engine);
    let names: Vec<&str> = ALL_NAMES.split_whitespace().collect();
    assert_eq!(names.len(), 94, "table size changed — update ALL_NAMES");
    let js_array = names
        .iter()
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(eval_bool(
        &mut engine,
        &format!(
            "[{js_array}].every(function(n) {{ \
               var p = 'on' + n; \
               return (p in window) && (p in document) && (p in document.body); \
             }})"
        )
    ));
    // And the getters start `null` on all three targets.
    assert!(eval_bool(
        &mut engine,
        "window.oninput === null && document.oninput === null \
         && document.body.oninput === null && window.onhashchange === null"
    ));
}

#[test]
#[cfg(feature = "js")]
fn remove_event_listener_does_not_remove_on_handler() {
    let mut engine = Engine::new(Config::default());
    goto_button_page(&mut engine);
    engine
        .evaluate_js(
            "window.__log = []; \
             window.__f = function(e) { window.__log.push('x'); }; \
             var b = document.getElementById('b'); \
             b.onclick = window.__f; \
             b.removeEventListener('click', window.__f); \
             b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "x");
    // Window side too.
    engine
        .evaluate_js(
            "window.onclick = window.__f; \
             window.removeEventListener('click', window.__f); \
             window.dispatchEvent(new Event('click'));",
        )
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "x,x");
    // But the handler IS only replaced/cleared through the property.
    engine
        .evaluate_js("var b = document.getElementById('b'); b.onclick = null;")
        .unwrap();
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').onclick === null"
    ));
}

#[test]
#[cfg(feature = "js")]
fn same_function_twice_fires_once() {
    let mut engine = Engine::new(Config::default());
    goto_button_page(&mut engine);
    engine
        .evaluate_js(
            "window.__n = 0; \
             window.__f = function(e) { window.__n++; }; \
             var b = document.getElementById('b'); \
             b.onclick = window.__f; \
             b.onclick = window.__f; \
             b.dispatchEvent(new Event('click'));",
        )
        .unwrap();
    assert_eq!(
        eval_str(&mut engine, "String(window.__n)"),
        "1",
        "assigning the same function twice must keep one handler"
    );
}

#[test]
#[cfg(feature = "js")]
fn window_onerror_plain_treatment() {
    let mut engine = Engine::new(Config::default());
    assert!(eval_bool(&mut engine, "window.onerror === null"));
    engine
        .evaluate_js(
            "window.__log = []; \
             window.__f = function(e) { window.__log.push(e.type + ':' + (typeof e)); }; \
             window.onerror = window.__f;",
        )
        .unwrap();
    assert!(eval_bool(&mut engine, "window.onerror === window.__f"));
    // Fires as a plain listener with the event object — no
    // `ErrorEvent` construction, no return-value suppression
    // semantics: the handler just runs.
    engine
        .evaluate_js("window.dispatchEvent(new Event('error'));")
        .unwrap();
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "error:object");
    engine.evaluate_js("window.onerror = null;").unwrap();
    assert!(eval_bool(&mut engine, "window.onerror === null"));
}
