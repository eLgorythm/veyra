// Selection/Range Tier 1 tests (M236): live-range tracking,
// UTF-16 boundaries, spec exceptions, Selection identity.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\">hello <b id=\"b\">world</b> tail</div><input id=\"i\" value=\"a\u{1F600}b\"></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match rt.eval(expr, "selection_range_test").expect("eval succeeds") {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

#[test]
fn live_range_insert_remove_adjust() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const app = document.getElementById('app'); const r = document.createRange(); r.setStart(app, 1); r.setEnd(app, 2); const s = document.createElement('span'); app.insertBefore(s, app.firstChild); const shifted = r.startOffset === 2 && r.endOffset === 3; s.remove(); return shifted && r.startOffset === 1 && r.endOffset === 2; })()"));
    // Removing an ancestor relocates boundaries to the removal point.
    assert!(eval_bool(&mut rt, "(() => { const b = document.getElementById('b'); const r = document.createRange(); r.setStart(b.firstChild, 1); r.setEnd(b.firstChild, 4); b.remove(); return r.startContainer === document.getElementById('app') && r.startOffset === 1 && r.collapsed; })()"));
}

#[test]
fn live_range_text_mutations_adjust() {
    let mut rt = new_rt();
    // splitText moves boundaries past the split into the tail.
    assert!(eval_bool(&mut rt, "(() => { const t = document.getElementById('app').firstChild; const r = document.createRange(); r.setStart(t, 2); r.setEnd(t, 5); const tail = t.splitText(3); return t.data === 'hel' && tail.data === 'lo ' && r.startContainer === t && r.startOffset === 2 && r.endContainer === tail && r.endOffset === 2; })()"));
    // replaceData / insertData / deleteData.
    assert!(eval_bool(&mut rt, "(() => { const t = document.getElementById('b').firstChild; const r = document.createRange(); r.setStart(t, 0); r.setEnd(t, 5); t.insertData(0, '>>'); const a = r.endOffset === 7; t.deleteData(0, 2); const b = r.endOffset === 5 && t.data === 'world'; t.replaceData(0, 5, 'there!'); return a && b && r.endOffset === 6 && t.substringData(0, 5) === 'there' && t.length === 6; })()"));
    // normalize merges and moves boundaries into the survivor.
    match rt.eval("(() => { const app = document.getElementById('app'); app.innerHTML = 'ab'; const t2 = document.createTextNode('cd'); app.appendChild(t2); const r = document.createRange(); r.setStart(t2, 1); r.setEnd(t2, 2); app.normalize(); return [app.childNodes.length, app.textContent, r.startContainer === app.firstChild, r.startOffset, r.endOffset, r.toString()].join('|'); })()", "dbg") {
        Ok(JsValue::String(v)) => assert_eq!(v, "1|abcd|true|3|4|d"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn utf16_boundaries_and_exceptions() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const app = document.getElementById('app'); app.innerHTML = 'a\\u{1F600}b'; const t = app.firstChild; const r = document.createRange(); r.selectNodeContents(t); const len = r.endOffset === 4; r.setStart(t, 1); r.setEnd(t, 3); return len && r.toString() === '\\u{1F600}'; })()"));
    match rt.eval("(() => { const t = document.getElementById('app').firstChild; const r = document.createRange(); let a = '', b = ''; try { r.setStart(t, 999); } catch (e) { a = e.name; } try { r.setStartBefore(document.createElement('div')); } catch (e) { b = e.name + ':' + e.message; } return a + '|' + b; })()", "dbg") {
        Ok(JsValue::String(v)) => assert!(v.starts_with("IndexSizeError|InvalidNodeTypeError"), "{v}"),
        other => panic!("{other:?}"),
    }
    assert!(eval_bool(&mut rt, "(() => { const app = document.getElementById('app'); const r = document.createRange(); r.selectNodeContents(app); const r2 = r.cloneRange(); return r.compareBoundaryPoints(Range.START_TO_START, r2) === 0 && r.compareBoundaryPoints(1, r2) === 1 && Range.END_TO_START === 3 && r.intersectsNode(app.firstChild) && r.isPointInRange(app, 1) && r.comparePoint(app, 0) === 0; })()"));
}

#[test]
fn selection_identity_and_single_range() {
    let mut rt = new_rt();
    // addRange stores the caller's range (no clone); a second
    // addRange silently aborts; getRangeAt identity stable.
    assert!(eval_bool(&mut rt, "(() => { const sel = getSelection(); sel.removeAllRanges(); const app = document.getElementById('app'); const r = document.createRange(); r.selectNodeContents(app); sel.addRange(r); const identity = sel.getRangeAt(0) === r && sel.getRangeAt(0) === sel.getRangeAt(0); const r2 = document.createRange(); r2.collapse(true); sel.addRange(r2); const aborted = sel.rangeCount === 1 && sel.getRangeAt(0) === r; r.setStart(app, 1); const live = sel.anchorNode === app && sel.anchorOffset === 1 && sel.type === 'Range'; sel.removeRange(r); return identity && aborted && live && sel.rangeCount === 0 && sel.type === 'None'; })()"));
    assert!(eval_bool(&mut rt, "(() => { const sel = getSelection(); const app = document.getElementById('app'); sel.collapse(app.firstChild, 2); const caret = sel.isCollapsed && sel.type === 'Caret'; sel.extend(app.firstChild, 5); const fwd = sel.toString() === 'llo' && sel.direction === 'forward'; sel.extend(app.firstChild, 0); const bwd = sel.direction === 'backward' && sel.anchorOffset === 2 && sel.focusOffset === 0; sel.collapseToEnd(); return caret && fwd && bwd && sel.isCollapsed && sel.anchorOffset === 2; })()"));
}

#[test]
fn text_control_utf16_and_direction() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const i = document.getElementById('i'); i.setSelectionRange(1, 3, 'backward'); return i.selectionStart === 1 && i.selectionEnd === 3 && i.selectionDirection === 'backward'; })()"));
    assert!(eval_bool(&mut rt, "(() => { const i = document.getElementById('i'); i.select(); return i.selectionStart === 0 && i.selectionEnd === 4 && i.selectionDirection === 'forward'; })()"));
}
