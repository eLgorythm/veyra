//! Engine-level `Element.classList` tests (M132): the live
//! `DOMTokenList`-like object — presence / `length` / `value`,
//! `add` / `remove` / `contains`, `toggle`, `replace`,
//! `item` / indexed access, iteration / `toString` / the
//! `value` setter, liveness in both directions, identity,
//! invalid-token errors, the serialization pin, and
//! non-elements. No live internet is used.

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

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

const PAGE: &str = "<!DOCTYPE html><html><body>\
    <div id=\"a\" class=\"x y\"></div><div id=\"b\"></div>\
    <p id=\"c\">text</p></body></html>";

#[test]
fn present_length_value_and_typeof() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(&mut engine, "typeof document.getElementById('a').classList"),
        "object"
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').classList !== null"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('a').classList.length"),
        2.0
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').classList.value"),
        "x y"
    );
    // Empty class → length 0, value "".
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('b').classList.length"),
        0.0
    );
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('b').classList.value"),
        ""
    );
}

#[test]
fn add_remove_contains() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.add('p'); true"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.add('q', 'r'); true"
    ));
    // Duplicate add is a no-op (set semantics).
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.add('p'); true"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('b').classList.length"),
        3.0
    );
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.contains('p')"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.contains('r')"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('b').classList.contains('z')"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.remove('q'); true"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('b').classList.length"),
        2.0
    );
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('b').classList.contains('q')"
    ));
    // Removing an absent token is a no-op.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('b').classList.remove('zz'); true"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('b').classList.length"),
        2.0
    );
}

#[test]
fn toggle_and_replace() {
    let mut engine = engine_with(PAGE);
    let b = "document.getElementById('b').classList";
    assert!(eval_bool(&mut engine, &format!("{b}.toggle('m')")));
    assert!(eval_bool(&mut engine, &format!("{b}.contains('m')")));
    assert!(!eval_bool(&mut engine, &format!("{b}.toggle('m')")));
    assert!(!eval_bool(&mut engine, &format!("{b}.contains('m')")));
    // Force semantics + return values.
    assert!(eval_bool(&mut engine, &format!("{b}.toggle('m', true)")));
    assert!(eval_bool(&mut engine, &format!("{b}.toggle('m', true)")));
    assert!(!eval_bool(&mut engine, &format!("{b}.toggle('m', false)")));
    assert!(!eval_bool(&mut engine, &format!("{b}.toggle('m', false)")));
    // Replace: present → true, in place.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').classList.replace('x', 'w')"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').classList.value"),
        "w y"
    );
    // Absent → false, unchanged.
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('a').classList.replace('z', 'q')"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').classList.value"),
        "w y"
    );
    // Infra ordered-set replace: new already present LATER →
    // new takes old's position, the later instance is removed.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').classList.replace('w', 'y')"
    ));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').classList.value"),
        "y"
    );
}

#[test]
fn item_and_indexed_access() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a').classList";
    assert_eq!(eval_str(&mut engine, &format!("{a}.item(0)")), "x");
    assert_eq!(eval_str(&mut engine, &format!("{a}.item(1)")), "y");
    assert!(eval_bool(&mut engine, &format!("{a}.item(2) === null")));
    assert!(eval_bool(&mut engine, &format!("{a}.item(-1) === null")));
    assert_eq!(eval_str(&mut engine, &format!("{a}[0]")), "x");
    assert_eq!(eval_str(&mut engine, &format!("{a}[1]")), "y");
    assert!(eval_bool(&mut engine, &format!("{a}[2] === undefined")));
}

#[test]
fn iteration_to_string_and_value_setter() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a').classList";
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ let out=[]; for (const t of {a}) out.push(t); return out.join(','); }})()")
        ),
        "x,y"
    );
    assert_eq!(
        eval_str(&mut engine, &format!("[...{a}].join(',')")),
        "x,y"
    );
    assert_eq!(
        eval_str(&mut engine, &format!("Array.from({a}).join(',')")),
        "x,y"
    );
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.toString()")),
        "x y"
    );
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.toString() === {a}.value")
    ));
    // The `value` setter writes the attribute raw.
    assert!(eval_bool(&mut engine, &format!("{a}.value = 'p q'; true")));
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('a').className"),
        "p q"
    );
    assert_eq!(
        eval_num(&mut engine, &format!("{a}.length")),
        2.0
    );
}

#[test]
fn liveness_attribute_to_list() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a')";
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.className = 'm n'; true")
    ));
    assert_eq!(
        eval_num(&mut engine, &format!("{a}.classList.length")),
        2.0
    );
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList.contains('n')")
    ));
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.setAttribute('class', 'z'); true")
    ));
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.classList.value")),
        "z"
    );
    assert_eq!(
        eval_num(&mut engine, &format!("{a}.classList.length")),
        1.0
    );
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.removeAttribute('class'); true")
    ));
    assert_eq!(
        eval_num(&mut engine, &format!("{a}.classList.length")),
        0.0
    );
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.classList.value")),
        ""
    );
}

#[test]
fn liveness_list_to_attribute() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a')";
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList.add('k'); true")
    ));
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.className.includes('k')")
    ));
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.getAttribute('class')")),
        "x y k"
    );
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList.remove('k'); true")
    ));
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.getAttribute('class')")),
        "x y"
    );
}

#[test]
fn identity_and_two_elements_independent() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a')";
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList === {a}.classList")
    ));
    // Identity survives an intervening `className` write.
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.className = 'm'; {a}.classList === {a}.classList")
    ));
    // Two elements are independent.
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList.add('q'); true")
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('b').classList.contains('q')"
    ));
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('b').classList.length"
        ),
        0.0
    );
}

#[test]
fn invalid_tokens_throw_and_list_unchanged() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a').classList";
    // Empty → SyntaxError; ASCII whitespace →
    // InvalidCharacterError (live DOM Standard §7.1).
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ try {{ {a}.add(''); }} catch (e) {{ return e.name; }} return 'no-throw'; }})()")
        ),
        "SyntaxError"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ try {{ {a}.add('p q'); }} catch (e) {{ return e.name; }} return 'no-throw'; }})()")
        ),
        "InvalidCharacterError"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ try {{ {a}.remove(''); }} catch (e) {{ return e.name; }} return 'no-throw'; }})()")
        ),
        "SyntaxError"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ try {{ {a}.toggle('p q'); }} catch (e) {{ return e.name; }} return 'no-throw'; }})()")
        ),
        "InvalidCharacterError"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            &format!("(function(){{ try {{ {a}.replace('x', 'p q'); }} catch (e) {{ return e.name; }} return 'no-throw'; }})()")
        ),
        "InvalidCharacterError"
    );
    // `contains` does NOT validate: false, never a throw.
    assert!(!eval_bool(
        &mut engine,
        &format!("{a}.contains('')")
    ));
    assert!(!eval_bool(
        &mut engine,
        &format!("{a}.contains('p q')")
    ));
    // The list is unchanged after every throw above.
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.value")),
        "x y"
    );
    // `add()` / `remove()` with zero args are no-ops.
    assert!(eval_bool(&mut engine, &format!("{a}.add(); true")));
    assert!(eval_bool(&mut engine, &format!("{a}.remove(); true")));
    assert_eq!(
        eval_num(&mut engine, &format!("{a}.length")),
        2.0
    );
}

#[test]
fn serialization_pin_and_non_elements() {
    let mut engine = engine_with(PAGE);
    let a = "document.getElementById('a')";
    // A mutation RE-SERIALIZES the whole attribute
    // (DOM §1.2 ordered-set serializer): the double space is
    // normalized away.
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.className = 'a  b'; true")
    ));
    assert!(eval_bool(
        &mut engine,
        &format!("{a}.classList.add('c'); true")
    ));
    assert_eq!(
        eval_str(&mut engine, &format!("{a}.getAttribute('class')")),
        "a b c"
    );
    // Non-elements stay `undefined`.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').firstChild.classList === undefined"
    ));
    assert!(eval_bool(&mut engine, "document.classList === undefined"));
}
