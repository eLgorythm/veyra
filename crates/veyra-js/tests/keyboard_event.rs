// `KeyboardEvent` / `InputEvent` tests (M38).
//
// The constructors, their properties, `instanceof Event`, and
// `getModifierState`. Listener observations are written to
// `window.__*` globals by the callbacks themselves, so the
// assertions read plain JS values back through `eval` — the M24
// / M28 pattern.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\">hi</div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "keyboard_event_test").expect("eval succeeds")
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

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "keyboard_event_test")
        .unwrap_err()
        .to_string()
}

// §3 — constructor exposes key / code / keyCode / charCode /
// location / repeat / modifiers; `which` aliases `keyCode`.
#[test]
fn keyboard_event_constructor_exposes_key_fields() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new KeyboardEvent('keydown', { key: 'a', code: 'KeyA', keyCode: 65, charCode: 97, location: 1, ctrlKey: true });",
    );
    assert_eq!(eval_str(&mut rt, "__e.type"), "keydown");
    assert_eq!(eval_str(&mut rt, "__e.key"), "a");
    assert_eq!(eval_str(&mut rt, "__e.code"), "KeyA");
    assert_eq!(eval_num(&mut rt, "__e.keyCode"), 65.0);
    assert_eq!(eval_num(&mut rt, "__e.charCode"), 97.0);
    assert_eq!(eval_num(&mut rt, "__e.which"), 65.0);
    assert_eq!(eval_num(&mut rt, "__e.location"), 1.0);
    assert!(eval_bool(&mut rt, "__e.ctrlKey"));
    assert!(!eval_bool(&mut rt, "__e.shiftKey"));
    assert!(!eval_bool(&mut rt, "__e.altKey"));
    assert!(!eval_bool(&mut rt, "__e.metaKey"));
    assert!(!eval_bool(&mut rt, "__e.repeat"));
}

// §3 — no init: strings are empty, numbers 0, flags false.
#[test]
fn keyboard_event_defaults_are_empty() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__e = new KeyboardEvent('keyup');");
    assert_eq!(eval_str(&mut rt, "__e.key"), "");
    assert_eq!(eval_str(&mut rt, "__e.code"), "");
    assert_eq!(eval_num(&mut rt, "__e.keyCode"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.charCode"), 0.0);
    assert_eq!(eval_num(&mut rt, "__e.which"), 0.0);
    assert!(!eval_bool(&mut rt, "__e.repeat"));
    assert!(!eval_bool(&mut rt, "__e.bubbles"));
}

// §3 — `instanceof Event` is true (the chain — there is no
// `UIEvent` in Veyra); a plain `Event` has no `key`.
#[test]
fn keyboard_event_is_an_event_and_plain_event_has_no_key() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new KeyboardEvent('keydown', { key: 'a' }); window.__p = new Event('keydown');",
    );
    assert!(eval_bool(&mut rt, "__e instanceof Event"));
    assert!(eval_bool(&mut rt, "__e instanceof KeyboardEvent"));
    assert!(eval_bool(&mut rt, "__p.key === undefined"));
    assert!(eval_bool(&mut rt, "__p.code === undefined"));
    assert!(eval_bool(&mut rt, "__p.keyCode === undefined"));
}

// §3 — `getModifierState` maps the modifier flags; unknown /
// lock modifiers are false (no layout table, no lock state).
#[test]
fn keyboard_event_get_modifier_state() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, shiftKey: true });",
    );
    assert!(eval_bool(&mut rt, "__e.getModifierState('Control')"));
    assert!(eval_bool(&mut rt, "__e.getModifierState('Shift')"));
    assert!(!eval_bool(&mut rt, "__e.getModifierState('Alt')"));
    assert!(!eval_bool(&mut rt, "__e.getModifierState('Meta')"));
    assert!(!eval_bool(&mut rt, "__e.getModifierState('AltGraph')"));
    assert!(!eval_bool(&mut rt, "__e.getModifierState('CapsLock')"));
}

// §3 — the constructor requires `new` and a type argument
// (the `Event` constructor's rule).
#[test]
fn keyboard_event_requires_new_and_type() {
    let mut rt = new_rt();
    assert!(eval_err(&mut rt, "KeyboardEvent('keydown')").contains("requires 'new'"));
    assert!(eval_err(&mut rt, "new KeyboardEvent()").contains("requires a type argument"));
}

// §3 — `InputEvent` exposes `data` / `inputType` /
// `isComposing`; defaults are `null` / `""` / `false`.
#[test]
fn input_event_constructor_exposes_data() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new InputEvent('beforeinput', { data: 'x', inputType: 'insertText', isComposing: true }); window.__d = new InputEvent('input');",
    );
    assert_eq!(eval_str(&mut rt, "__e.data"), "x");
    assert_eq!(eval_str(&mut rt, "__e.inputType"), "insertText");
    assert!(eval_bool(&mut rt, "__e.isComposing"));
    assert!(eval_bool(&mut rt, "__d.data === null"));
    assert_eq!(eval_str(&mut rt, "__d.inputType"), "");
    assert!(!eval_bool(&mut rt, "__d.isComposing"));
}

// §3 — `instanceof Event` is true; a plain `Event` has no
// `data` / `inputType`.
#[test]
fn input_event_is_an_event_and_plain_event_has_no_data() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__e = new InputEvent('input', { data: 'x' }); window.__p = new Event('input');",
    );
    assert!(eval_bool(&mut rt, "__e instanceof Event"));
    assert!(eval_bool(&mut rt, "__e instanceof InputEvent"));
    assert!(eval_bool(&mut rt, "__p.data === undefined"));
    assert!(eval_bool(&mut rt, "__p.inputType === undefined"));
}

// §3 — dispatched `KeyboardEvent` / `InputEvent` objects carry
// the same properties through the unified walk (the
// `dispatch_mouse_event` pattern for keyboards).
#[test]
fn dispatched_keyboard_event_reaches_listener() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__seen = ''; document.getElementById('app').addEventListener('keydown', e => { window.__seen = e.key + ':' + e.keyCode + ':' + e.getModifierState('Shift'); });",
    );
    eval(
        &mut rt,
        "document.getElementById('app').dispatchEvent(new KeyboardEvent('keydown', { key: 'A', keyCode: 65, shiftKey: true, bubbles: true }));",
    );
    assert_eq!(eval_str(&mut rt, "__seen"), "A:65:true");
}
