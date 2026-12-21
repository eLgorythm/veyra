//! Engine-level `Element.style` tests (M95): the live
//! `CSSStyleDeclaration`-like object — the `in` checks React
//! needs, camelCase read/write, the methods, `cssText`,
//! `length`/`item`/indexed access, invalid-value no-ops,
//! same-object identity, detached elements, the write-through
//! to the `style` attribute + computed style, and the
//! Attributes `MutationEvent` on style writes. No live
//! internet is used.

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_str_awaited(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js_awaited(expr, None).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

const PAGE: &str = "<!DOCTYPE html><html><body>\
    <div id=\"a\"></div><div id=\"b\" style=\"color: green; width: 5px\"></div>\
    </body></html>";

#[test]
fn in_operator_react_requirement() {
    let mut engine = engine_with(PAGE);
    // The M89 root cause, verbatim: React does
    // `"animation" in document.createElement("div").style`.
    assert!(eval_bool(
        &mut engine,
        "\"animation\" in document.createElement('div').style"
    ));
    // The six vendor names React probes (M95 §0.5, extracted
    // from the real React 19.2.5 bundle).
    for name in [
        "animation",
        "WebkitAnimation",
        "MozAnimation",
        "transition",
        "WebkitTransition",
        "MozTransition",
    ] {
        assert!(
            eval_bool(
                &mut engine,
                &format!("\"{name}\" in document.createElement('div').style")
            ),
            "{name} should be `in` style"
        );
    }
    // Unknown names are not `in` the object.
    assert!(!eval_bool(
        &mut engine,
        "\"foobar\" in document.createElement('div').style"
    ));
    // Every known property name is `in`, even when unset.
    assert!(eval_bool(
        &mut engine,
        "\"backgroundColor\" in document.createElement('div').style"
    ));
    assert!(eval_bool(
        &mut engine,
        "\"cssFloat\" in document.createElement('div').style"
    ));
    assert!(eval_bool(
        &mut engine,
        "\"color\" in document.createElement('div').style"
    ));
    assert_eq!(
        eval_str(
            &mut engine,
            "typeof document.createElement('div').style"
        ),
        "object"
    );
}

#[test]
fn style_undefined_on_non_elements() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.createTextNode('x').style === undefined"
    ));
    assert!(eval_bool(&mut engine, "document.style === undefined"));
}

#[test]
fn camel_case_read_write_and_attribute() {
    let mut engine = engine_with(PAGE);
    // Unset known properties read as "".
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style.color"),
        ""
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.backgroundColor"
        ),
        ""
    );
    // A camelCase write lands in the attribute, serialized.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.color = 'red'; true"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style.color"),
        "red"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').getAttribute('style')"
        ),
        "color: red"
    );
    // A second write appends (last occurrence wins on read).
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.width = '10px'; true"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style.width"),
        "10px"
    );
    // The pre-existing attribute on #b reads back.
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('b').style.color"),
        "green"
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('b').style.width"),
        "5px"
    );
    // Kebab-case access works too.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('b').style['background-color']"
        ),
        ""
    );
}

#[test]
fn methods_set_get_remove_priority() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "(function(){const s=document.getElementById('a').style;\
             s.setProperty('background-color','blue','important');\
             return s.getPropertyValue('background-color')+'|'\
             +s.getPropertyPriority('background-color');})()"
        ),
        "blue|important"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.getPropertyPriority('color')"
        ),
        ""
    );
    // removeProperty returns the old value and drops the
    // declaration.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.removeProperty('background-color')"
        ),
        "blue"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.getPropertyValue('background-color')"
        ),
        ""
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.removeProperty('background-color')"
        ),
        ""
    );
    // Custom properties go through the methods only.
    assert_eq!(
        eval_str(
            &mut engine,
            "(function(){const s=document.getElementById('a').style;\
             s.setProperty('--x','7px');\
             return s.getPropertyValue('--x')+'|'\
             +('--x' in s)+'|'+s.length;})()"
        ),
        "7px|true|1"
    );
}

#[test]
fn css_text_round_trip() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "(function(){const s=document.getElementById('a').style;\
             s.cssText='color: red; width: 10px';\
             return s.cssText;})()"
        ),
        "color: red; width: 10px"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').getAttribute('style')"
        ),
        "color: red; width: 10px"
    );
    // An invalid declaration in the new text is dropped, the
    // valid one survives.
    assert_eq!(
        eval_str(
            &mut engine,
            "(function(){const s=document.getElementById('a').style;\
             s.cssText='color: notacolor; width: 20px';\
             return s.cssText;})()"
        ),
        "width: 20px"
    );
    // Clearing the text clears the attribute.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.cssText=''; true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').getAttribute('style') === ''"
    ));
}

#[test]
fn length_item_indexed_access() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.cssText='color: red; width: 10px'; true"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('a').style.length"),
        2.0
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.item(0)"
        ),
        "color"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.item(1)"
        ),
        "width"
    );
    // Out of range: "" (MDN-verified, M95 §0.4).
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').style.item(99)"
        ),
        ""
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style[0]"),
        "color"
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style[1]"),
        "width"
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style[2] === undefined"
    ));
    assert!(eval_bool(
        &mut engine,
        "'0' in document.getElementById('a').style"
    ));
    assert!(!eval_bool(
        &mut engine,
        "'2' in document.getElementById('a').style"
    ));
    assert_eq!(
        eval_str(
            &mut engine,
            "JSON.stringify(Object.keys(document.getElementById('a').style))"
        ),
        "[\"0\",\"1\"]"
    );
}

#[test]
fn invalid_value_is_silent_noop() {
    let mut engine = engine_with(PAGE);
    // Each of these must leave the attribute untouched (still
    // absent) and throw nothing.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.color='notacolor'; true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.setProperty('width','abc'); true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.setProperty('foobar','1px'); true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.opacity='2'; true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').getAttribute('style') === null"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').style.color"),
        ""
    );
    // A valid write after the no-ops still works.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.color='red'; true"
    ));
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').getAttribute('style')"
        ),
        "color: red"
    );
}

#[test]
fn same_object_identity() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style === document.getElementById('a').style"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').style === document.getElementById('b').style"
    ));
    // The object survives a direct attribute write (live).
    assert!(eval_bool(
        &mut engine,
        "(function(){const a=document.getElementById('a');\
         const s=a.style; a.setAttribute('style','color: blue');\
         return s===a.style && s.color==='blue';})()"
    ));
}

#[test]
fn detached_element_read_write() {
    let mut engine = engine_with(PAGE);
    // React's case is a detached div: no document, no layout.
    assert_eq!(
        eval_str(
            &mut engine,
            "(function(){const d=document.createElement('div');\
             d.style.color='red'; d.style.width='3px';\
             return d.style.color+'|'+d.style.width+'|'\
             +d.getAttribute('style');})()"
        ),
        "red|3px|color: red; width: 3px"
    );
}

#[test]
fn empty_value_removes_property() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.color='red'; true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.color=''; true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').getAttribute('style') === ''"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').style.setProperty('color',''); true"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('b').style.color"),
        ""
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('b').getAttribute('style')"
        ),
        "width: 5px"
    );
}

#[test]
fn computed_style_reflects_inline_write() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.display='none'; true"
    ));
    // `getComputedStyle` is a snapshot, re-taken after the
    // write (the next evaluate runs layout first).
    assert_eq!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('a')).display"
        ),
        "none"
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').style.display='block'; true"
    ));
    assert_eq!(
        eval_str(
            &mut engine,
            "getComputedStyle(document.getElementById('a')).display"
        ),
        "block"
    );
}

#[test]
fn style_write_records_attributes_mutation() {
    let mut engine = engine_with(PAGE);
    // The observer callback is a microtask: it runs when the
    // async function yields, and `evaluate_js_awaited` drains
    // until the promise settles. Plain `evaluate_js` does NOT
    // drain microtasks, so this test must await — TWICE: Boa
    // 0.22's `SimpleJobExecutor` drains promise jobs BEFORE
    // generic jobs in each round (`job.rs:1028` vs `:1036`),
    // so with one await the continuation resumes (and reads
    // `__seen`) before the observer's `GenericJob` runs; the
    // second await yields past it. The record itself is
    // queued synchronously (proven by `takeRecords()` in the
    // M95 debug session); only the delivery ordering is a
    // harness quirk. In the real servers the actor loop drains
    // between commands, so a driver reading in a later command
    // always sees the record.
    assert_eq!(
        eval_str_awaited(
            &mut engine,
            "(async function(){window.__seen=[];\
             const o=new MutationObserver(function(rs){for(const r of rs)window.__seen.push(r.type+':'+r.attributeName);});\
             o.observe(document.getElementById('a'),{attributes:true});\
             document.getElementById('a').style.color='red';\
             await Promise.resolve();\
             await Promise.resolve();\
             return JSON.stringify(window.__seen);})()"
        ),
        "[\"attributes:style\"]"
    );
    // A no-op write (same value) records nothing.
    assert_eq!(
        eval_str_awaited(
            &mut engine,
            "(async function(){window.__seen=[];\
             const o=new MutationObserver(function(rs){for(const r of rs)window.__seen.push(r.type+':'+r.attributeName);});\
             o.observe(document.getElementById('a'),{attributes:true});\
             document.getElementById('a').style.color='red';\
             await Promise.resolve();\
             await Promise.resolve();\
             return JSON.stringify(window.__seen);})()"
        ),
        "[]"
    );
}
