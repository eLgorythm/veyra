// Event constructor batch tests (M235).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\">hi</div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "event_ctors_test").expect("eval succeeds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

#[test]
fn pointer_wheel_drag_inherit_mouse() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const e = new PointerEvent('pointerdown', {pointerId: 7, pointerType: 'touch', isPrimary: true, pressure: 0.5, clientX: 3, ctrlKey: true}); return e instanceof PointerEvent && e instanceof MouseEvent && e instanceof UIEvent && e instanceof Event && e.pointerId === 7 && e.pointerType === 'touch' && e.isPrimary && e.pressure === 0.5 && e.width === 1 && e.clientX === 3 && e.ctrlKey && e.getModifierState('Control') && !e.getModifierState('Shift') && Array.isArray(e.getCoalescedEvents()); })()"));
    assert!(eval_bool(&mut rt, "(() => { const e = new WheelEvent('wheel', {deltaY: 120, deltaMode: WheelEvent.DOM_DELTA_LINE}); return e instanceof MouseEvent && e.deltaY === 120 && e.deltaMode === 1 && WheelEvent.DOM_DELTA_PIXEL === 0 && e.DOM_DELTA_PAGE === 2; })()"));
    assert!(eval_bool(&mut rt, "(() => { const dt = new DataTransfer(); const e = new DragEvent('drop', {dataTransfer: dt}); const c = new ClipboardEvent('paste'); return e.dataTransfer === dt && c.clipboardData === null && new DragEvent('drag').dataTransfer === null; })()"));
}

#[test]
fn ui_family_and_mouse_modifiers() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const el = document.getElementById('app'); const f = new FocusEvent('focus', {relatedTarget: el, detail: 2}); const c = new CompositionEvent('compositionupdate', {data: 'x'}); return f instanceof UIEvent && f.relatedTarget === el && f.detail === 2 && f.view === null && c.data === 'x' && c instanceof UIEvent; })()"));
    assert!(eval_bool(&mut rt, "(() => { const e = new MouseEvent('mousedown', {clientX: 10, clientY: 20, button: 2, shiftKey: true, movementX: 4, movementY: -1}); return e.shiftKey && !e.altKey && e.getModifierState('Shift') && e.movementX === 4 && e.movementY === -1 && e.offsetX === 10 && e.pageY === 20 && e.x === 10 && e.which === 3 && e instanceof UIEvent; })()"));
    assert!(eval_bool(&mut rt, "new KeyboardEvent('keydown', {key: 'a', keyCode: 65}) instanceof UIEvent && new KeyboardEvent('keydown', {keyCode: 65}).which === 65"));
}

#[test]
fn misc_event_classes() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { const h = new HashChangeEvent('hashchange', {oldURL: 'a', newURL: 'b'}); const p = new PopStateEvent('popstate', {state: {n: 1}}); const s = new StorageEvent('storage', {key: 'k', oldValue: '1', newValue: null, url: 'u'}); return h.oldURL === 'a' && h.newURL === 'b' && p.state.n === 1 && s.key === 'k' && s.newValue === null && s.storageArea === null; })()"));
    assert!(eval_bool(&mut rt, "(() => { const c = new CloseEvent('close', {wasClean: true, code: 1000, reason: 'bye'}); const a = new AnimationEvent('animationend', {animationName: 'fade', elapsedTime: 0.5}); const t = new TransitionEvent('transitionend', {propertyName: 'opacity', elapsedTime: 1}); const tg = new ToggleEvent('toggle', {oldState: 'closed', newState: 'open'}); return c.wasClean && c.code === 1000 && c.reason === 'bye' && a.animationName === 'fade' && a.elapsedTime === 0.5 && t.propertyName === 'opacity' && tg.newState === 'open'; })()"));
    assert!(eval_bool(&mut rt, "(() => { const b = new BeforeUnloadEvent('beforeunload'); b.returnValue = 'sure?'; const el = document.getElementById('app'); const s = new SubmitEvent('submit', {submitter: el}); const f = new FormDataEvent('formdata'); f.formData.append('a', '1'); return b.returnValue === 'sure?' && s.submitter === el && f.formData.get('a') === '1'; })()"));
}

#[test]
fn constructors_require_new_and_type() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "(() => { let a = '', b = ''; try { PointerEvent('x'); } catch (e) { a = e.name; } try { new PointerEvent(); } catch (e) { b = e.name; } return a === 'TypeError' && b === 'TypeError'; })()"));
    assert!(eval_bool(&mut rt, "'onpointerdown' in window && 'ontouchstart' in document.body && 'onanimationend' in document.body && 'ontransitionend' in window && 'onfullscreenchange' in document && 'onvisibilitychange' in document"));
}
