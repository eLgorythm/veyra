// Input value model tests (M38): `value` / `type` /
// `defaultValue` / `selectionStart` / `selectionEnd` /
// `setSelectionRange()` / `select()` on `<input>` /
// `<textarea>`.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><input id=\"name\" value=\"Elfan\"><input id=\"num\" type=\"number\" value=\"25\"><input id=\"plain\" type=\"TEXT\"><textarea id=\"bio\">hello</textarea><div id=\"box\">x</div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "input_value_test").expect("eval succeeds")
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
    rt.eval(src, "input_value_test").unwrap_err().to_string()
}

// §3.2 — initial value: the `value` attribute for `<input>`,
// the text content for `<textarea>`; the caret starts at the
// end, collapsed.
#[test]
fn value_reads_attribute_and_textarea_text() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "document.getElementById('name').value"), "Elfan");
    assert_eq!(eval_str(&mut rt, "document.getElementById('bio').value"), "hello");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').value"), "25");
    assert_eq!(eval_str(&mut rt, "document.getElementById('plain').value"), "");
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('name').selectionStart"),
        5.0
    );
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('name').selectionEnd"),
        5.0
    );
}

// §3.2 — the `value` setter dispatches NO event (spec) and
// moves the caret to the end.
#[test]
fn value_setter_fires_no_event_and_moves_caret_to_end() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__n = 0; const n = document.getElementById('name'); n.addEventListener('input', () => window.__n += 1); n.addEventListener('change', () => window.__n += 1); n.setSelectionRange(0, 0); n.value = 'X';",
    );
    assert_eq!(eval_str(&mut rt, "document.getElementById('name').value"), "X");
    assert_eq!(eval_num(&mut rt, "__n"), 0.0);
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('name').selectionStart"),
        1.0
    );
}

// §3.2 — `defaultValue` is the `value` attribute / initial
// text, unchanged by later edits.
#[test]
fn default_value_is_attribute_and_survives_edits() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('name').defaultValue"),
        "Elfan"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('bio').defaultValue"),
        "hello"
    );
    eval(&mut rt, "document.getElementById('name').value = 'X';");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('name').defaultValue"),
        "Elfan"
    );
}

// §3.2 — `type`: the attribute lowercased, `"text"` when
// absent; a textarea has no `type` (undefined).
#[test]
fn type_defaults_to_text_and_lowercases() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "document.getElementById('name').type"), "text");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').type"), "number");
    assert_eq!(eval_str(&mut rt, "document.getElementById('plain').type"), "text");
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('bio').type === undefined"
    ));
}

// §3.2 — `type=number` sanitizes non-numeric input to `""`
// (Chrome); `""` stays `""`.
#[test]
fn number_sanitizes_non_numeric() {
    let mut rt = new_rt();
    eval(&mut rt, "document.getElementById('num').value = 'abc';");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').value"), "");
    eval(&mut rt, "document.getElementById('num').value = '12.5';");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').value"), "12.5");
    eval(&mut rt, "document.getElementById('num').value = 'Infinity';");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').value"), "");
    eval(&mut rt, "document.getElementById('num').value = '';");
    assert_eq!(eval_str(&mut rt, "document.getElementById('num').value"), "");
}

// §3.2 — `setSelectionRange` clamps to the value length; a
// start past the end collapses both to the end; the setters
// collapse the other end when they cross it.
#[test]
fn selection_range_clamps_and_collapses() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "const n = document.getElementById('name'); n.setSelectionRange(1, 3);",
    );
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionStart"), 1.0);
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 3.0);
    // start > end → both collapse to the end.
    eval(
        &mut rt,
        "document.getElementById('name').setSelectionRange(4, 2);",
    );
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionStart"), 2.0);
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 2.0);
    // Clamped to the value length.
    eval(
        &mut rt,
        "document.getElementById('name').setSelectionRange(0, 100);",
    );
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 5.0);
    // selectionStart setter past the end pulls the end along.
    eval(
        &mut rt,
        "const n2 = document.getElementById('name'); n2.setSelectionRange(1, 3); n2.selectionStart = 5;",
    );
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionStart"), 5.0);
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 5.0);
    // selectionEnd setter below the start pulls the start along.
    eval(
        &mut rt,
        "const n3 = document.getElementById('name'); n3.setSelectionRange(2, 4); n3.selectionEnd = 1;",
    );
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionStart"), 1.0);
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 1.0);
}

// §3.2 — `select()` selects the whole value.
#[test]
fn select_selects_all() {
    let mut rt = new_rt();
    eval(&mut rt, "document.getElementById('name').select();");
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionStart"), 0.0);
    assert_eq!(eval_num(&mut rt, "document.getElementById('name').selectionEnd"), 5.0);
}

// §3.2 — the selection API does not exist on non-input/textarea
// elements at all (M54: the members moved off the shared element
// proto onto the input/textarea protos). `div.select` /
// `div.setSelectionRange` are `undefined` — calling them throws
// TypeError because undefined is not callable. `div.value`
// reads `undefined`, and writing it creates a plain own JS
// property (the M38 §3 deviation, closed by M54).
#[test]
fn selection_api_throws_on_non_input() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('box').select === undefined"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('box').setSelectionRange === undefined"
    ));
    assert!(eval_err(&mut rt, "document.getElementById('box').select()").contains("callable"));
    assert!(eval_err(
        &mut rt,
        "document.getElementById('box').setSelectionRange(0, 1)"
    )
    .contains("callable"));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('box').value === undefined"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('box').selectionStart === undefined"
    ));
    eval(&mut rt, "document.getElementById('box').value = 'x';");
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('box').value === 'x'"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.prototype.hasOwnProperty.call(document.getElementById('box'), 'value')"
    ));
}
