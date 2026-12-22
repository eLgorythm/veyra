// Keyboard editing tests (M38): `Engine::insert_text` /
// `Engine::dispatch_key_event` — the full keydown / keypress /
// beforeinput / input / keyup sequence, Backspace/Delete,
// arrows, Enter in a textarea, and a prevented `beforeinput`.
//
// The geometry is irrelevant here (no layout assertions); the
// fixture's event log is read back as one joined string.

use veyra_engine_api::{Config, Engine, JsValue, KeyEventKind};

const HTML: &str = r#"<!doctype html><html><head><style>body { margin: 0; }</style></head><body>
<input id="name" value="Elfan"><textarea id="bio">hello</textarea><input id="num" type="number" value="25">
<script>
window.__events = [];
function log(e) { window.__events.push(e.type + ':' + (e.data === null || e.data === undefined ? '' : e.data) + ':' + (e.inputType || '')); }
const name = document.getElementById('name');
name.addEventListener('keydown', e => window.__events.push('keydown:' + e.key + ':' + e.keyCode));
name.addEventListener('keypress', e => window.__events.push('keypress:' + e.key + ':' + e.charCode));
name.addEventListener('beforeinput', log);
name.addEventListener('input', log);
name.addEventListener('keyup', e => window.__events.push('keyup:' + e.key + ':' + e.keyCode));
const bio = document.getElementById('bio');
bio.addEventListener('keydown', e => window.__events.push('bio-keydown:' + e.key));
bio.addEventListener('keypress', e => window.__events.push('bio-keypress:' + e.key));
bio.addEventListener('beforeinput', e => window.__events.push('bio-beforeinput:' + e.inputType));
bio.addEventListener('input', e => window.__events.push('bio-input:' + e.inputType));
</script></body></html>"#;

fn engine_with() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", HTML);
    engine
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_ok(engine: &mut Engine, src: &str) {
    engine.evaluate_js(src).expect("eval succeeds");
}

fn events(engine: &mut Engine) -> String {
    eval_str(engine, "window.__events.join('|')")
}

fn name_value(engine: &mut Engine) -> String {
    eval_str(engine, "document.getElementById('name').value")
}

fn focus_name(engine: &mut Engine) {
    eval_ok(engine, "document.getElementById('name').focus();");
}

fn keydown(engine: &mut Engine, key: &str, code: &str, text: &str, vk: i32, modifiers: u32) {
    engine.dispatch_key_event(KeyEventKind::KeyDown, key, code, text, vk, 0, modifiers);
}

fn keyup(engine: &mut Engine, key: &str, code: &str, vk: i32, modifiers: u32) {
    engine.dispatch_key_event(KeyEventKind::KeyUp, key, code, "", vk, 0, modifiers);
}

// §3.3 — `insert_text` replaces the selection, fires
// `beforeinput` + `input` (`inputType: "insertText"`), and
// leaves the caret after the inserted text.
#[test]
fn insert_text_replaces_selection_and_fires_events() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(&mut engine, "document.getElementById('name').select();");
    assert!(engine.insert_text("X"));
    assert_eq!(name_value(&mut engine), "X");
    assert_eq!(
        events(&mut engine),
        "beforeinput:X:insertText|input:X:insertText"
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        1.0
    );
}

// §3.3 — with no editable target, `insert_text` is a no-op
// returning `false` (Chrome inserts nothing with the body
// focused).
#[test]
fn insert_text_without_editable_target_is_noop() {
    let mut engine = engine_with();
    assert!(!engine.insert_text("x"));
    assert_eq!(name_value(&mut engine), "Elfan");
    assert_eq!(events(&mut engine), "");
}

// §3.3 — a printable `keyDown` fires keydown → keypress →
// beforeinput → input, then `keyUp` fires keyup. The char is
// inserted at the caret (here: position 0 after
// `setSelectionRange(0, 0)`).
#[test]
fn keydown_char_inserts_and_fires_full_sequence() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(
        &mut engine,
        "document.getElementById('name').setSelectionRange(0, 0);",
    );
    keydown(&mut engine, "!", "Digit1", "!", 49, 8);
    assert_eq!(name_value(&mut engine), "!Elfan");
    keyup(&mut engine, "!", "Digit1", 49, 8);
    assert_eq!(
        events(&mut engine),
        "keydown:!:49|keypress:!:33|beforeinput:!:insertText|input:!:insertText|keyup:!:49"
    );
}

// §3.3 — Backspace deletes the char before the caret through
// `beforeinput` / `input` (`deleteContentBackward`).
#[test]
fn backspace_deletes_before_caret() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(
        &mut engine,
        "document.getElementById('name').setSelectionRange(3, 3);",
    );
    keydown(&mut engine, "Backspace", "Backspace", "", 8, 0);
    assert_eq!(name_value(&mut engine), "Elan");
    assert_eq!(
        events(&mut engine),
        "keydown:Backspace:8|beforeinput::deleteContentBackward|input::deleteContentBackward"
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        2.0
    );
}

// §3.3 — Delete removes the char after the caret
// (`deleteContentForward`); Backspace at position 0 deletes
// nothing and fires no `input`.
#[test]
fn delete_removes_after_caret_and_backspace_at_start_is_noop() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(
        &mut engine,
        "document.getElementById('name').setSelectionRange(1, 1);",
    );
    keydown(&mut engine, "Delete", "Delete", "", 46, 0);
    assert_eq!(name_value(&mut engine), "Efan");
    assert_eq!(
        events(&mut engine),
        "keydown:Delete:46|beforeinput::deleteContentForward|input::deleteContentForward"
    );
    eval_ok(
        &mut engine,
        "window.__events = []; document.getElementById('name').setSelectionRange(0, 0);",
    );
    keydown(&mut engine, "Backspace", "Backspace", "", 8, 0);
    assert_eq!(name_value(&mut engine), "Efan");
    assert_eq!(
        events(&mut engine),
        "keydown:Backspace:8|beforeinput::deleteContentBackward"
    );
}

// §3.3 — Shift+ArrowLeft extends the selection from the
// anchor; plain ArrowLeft collapses a selection to its start.
#[test]
fn arrow_left_with_shift_extends_selection() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    // Caret at the end (5) after focus.
    keydown(&mut engine, "ArrowLeft", "ArrowLeft", "", 37, 8);
    keydown(&mut engine, "ArrowLeft", "ArrowLeft", "", 37, 8);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        3.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionEnd"
        ),
        5.0
    );
    // No `beforeinput` / `input` for caret moves.
    assert_eq!(events(&mut engine), "keydown:ArrowLeft:37|keydown:ArrowLeft:37");
}

#[test]
fn arrow_left_collapses_selection_to_start() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(&mut engine, "document.getElementById('name').select();");
    keydown(&mut engine, "ArrowLeft", "ArrowLeft", "", 37, 0);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        0.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionEnd"
        ),
        0.0
    );
}

// §3.3 — Enter in a textarea inserts `"\n"` through
// `beforeinput` / `input` (`insertLineBreak`); Enter in a
// single-line input inserts nothing (no submit — plan §8).
#[test]
fn enter_in_textarea_inserts_newline() {
    let mut engine = engine_with();
    eval_ok(&mut engine, "document.getElementById('bio').focus();");
    keydown(&mut engine, "Enter", "Enter", "\r", 13, 0);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('bio').value"),
        "hello\n"
    );
    assert_eq!(
        events(&mut engine),
        "bio-keydown:Enter|bio-keypress:Enter|bio-beforeinput:insertLineBreak|bio-input:insertLineBreak"
    );
}

#[test]
fn enter_in_single_line_input_inserts_nothing() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    keydown(&mut engine, "Enter", "Enter", "\r", 13, 0);
    assert_eq!(name_value(&mut engine), "Elfan");
    assert_eq!(
        events(&mut engine),
        "keydown:Enter:13|keypress:Enter:13"
    );
}

// §3.3 — a prevented `beforeinput` blocks the insertion (and
// the `input` event); the `keydown` / `keypress` /
// `beforeinput` events themselves still fired.
#[test]
fn beforeinput_prevented_blocks_insertion() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    eval_ok(
        &mut engine,
        "document.getElementById('name').addEventListener('beforeinput', e => e.preventDefault());",
    );
    keydown(&mut engine, "x", "KeyX", "x", 88, 0);
    assert_eq!(name_value(&mut engine), "Elfan");
    assert_eq!(
        events(&mut engine),
        "keydown:x:88|keypress:x:120|beforeinput:x:insertText"
    );
}

// §3.3 — ArrowUp / ArrowDown move by line in a textarea,
// preserving the column; they are a no-op in a single-line
// input (no scrolling, no line model).
#[test]
fn arrow_up_down_move_lines_in_textarea() {
    let mut engine = engine_with();
    eval_ok(
        &mut engine,
        "document.getElementById('bio').value = 'ab\\ncd\\nef'; document.getElementById('bio').focus();",
    );
    // Caret at the end (8); Up → line 2, column 2 → index 5.
    keydown(&mut engine, "ArrowUp", "ArrowUp", "", 38, 0);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('bio').selectionStart"
        ),
        5.0
    );
    // Down → back to the end (8).
    keydown(&mut engine, "ArrowDown", "ArrowDown", "", 40, 0);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('bio').selectionStart"
        ),
        8.0
    );
}

// §3.3 — Home / End move the caret to the line ends (the value
// ends for a single-line input).
#[test]
fn home_end_move_caret() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    keydown(&mut engine, "Home", "Home", "", 36, 0);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        0.0
    );
    keydown(&mut engine, "End", "End", "", 35, 0);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('name').selectionStart"
        ),
        5.0
    );
}

// M227 — Tab dispatches `keydown` (no keypress/edit) and then
// sequential focus navigation moves to the next focusable.
#[test]
fn tab_traverses_focus() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    keydown(&mut engine, "Tab", "Tab", "", 9, 0);
    assert_eq!(name_value(&mut engine), "Elfan");
    assert_eq!(events(&mut engine), "keydown:Tab:9");
    assert!(eval_str(
        &mut engine,
        "document.activeElement === document.getElementById('bio') ? 'yes' : 'no'"
    ) == "yes");
}

// §3.3 — a modifier key dispatches `keydown` only (no
// keypress, no edit).
#[test]
fn modifier_key_dispatches_keydown_only() {
    let mut engine = engine_with();
    focus_name(&mut engine);
    keydown(&mut engine, "Shift", "ShiftLeft", "", 16, 8);
    assert_eq!(name_value(&mut engine), "Elfan");
    assert_eq!(events(&mut engine), "keydown:Shift:16");
}
