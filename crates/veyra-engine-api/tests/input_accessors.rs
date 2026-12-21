//! Gate 0 (M100): `input.type` / `input.defaultValue`
//! setters. Both were getter-only until M100; React's input
//! render assigns both in strict mode, so the missing setters
//! threw and the TodoMVC bundle never mounted (the mount
//! gate's second missing piece after `location.hash`).

#![cfg(all(feature = "network", feature = "js"))]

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

fn eval_void(engine: &mut Engine, expr: &str) {
    engine
        .evaluate_js(expr)
        .unwrap_or_else(|e| panic!("{expr}: {e:?}"));
}

fn load(engine: &mut Engine) {
    engine.load_html(
        "test",
        "<!DOCTYPE html><html><body>\
         <input id=\"a\" type=\"text\" value=\"orig\">\
         <textarea id=\"t\">hello</textarea>\
         </body></html>",
    );
}

#[test]
fn input_type_setter() {
    let mut engine = Engine::new(Config::default());
    load(&mut engine);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').type"),
        "text"
    );
    eval_void(
        &mut engine,
        "document.getElementById('a').type = 'checkbox'",
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').type"),
        "checkbox"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').getAttribute('type')"
        ),
        "checkbox"
    );
    // Unknown type falls back to text on read (attribute keeps it).
    eval_void(
        &mut engine,
        "document.getElementById('a').type = 'bogus'",
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').type"),
        "text"
    );
    // Strict-mode assignment must not throw (the React path).
    assert_eq!(
        eval_str(
            &mut engine,
            "'use strict'; var i = document.getElementById('a'); i.type = 'radio'; i.type"
        ),
        "radio"
    );
    // Textarea has no type.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('t').type === undefined"
    ));
}

#[test]
fn input_default_value_setter() {
    let mut engine = Engine::new(Config::default());
    load(&mut engine);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').defaultValue"),
        "orig"
    );
    eval_void(
        &mut engine,
        "document.getElementById('a').defaultValue = 'changed'",
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').defaultValue"),
        "changed"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').getAttribute('value')"
        ),
        "changed"
    );
    // The live value is left alone by a defaultValue write.
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').value"),
        "orig"
    );
    // Strict-mode assignment must not throw (the React path).
    eval_void(
        &mut engine,
        "'use strict'; document.getElementById('a').defaultValue = 'strict';",
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').defaultValue"),
        "strict"
    );
    // Textarea: the stored default updates.
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').defaultValue"),
        "hello"
    );
    eval_void(
        &mut engine,
        "document.getElementById('t').defaultValue = 'world'",
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('t').defaultValue"),
        "world"
    );
}
