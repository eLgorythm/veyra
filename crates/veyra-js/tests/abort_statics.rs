// AbortSignal statics + {signal} listener removal (M238).

#![cfg(feature = "js")]

use std::time::{Duration, Instant};

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = r#"<!doctype html><html><head><title>t</title></head>
<body><div id="d">x</div></body></html>"#;

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match rt.eval(expr, "abort_statics_test").expect("eval succeeds") {
        JsValue::Bool(b) => b,
        other => panic!("expected bool from {expr:?}, got {other:?}"),
    }
}

#[test]
fn abort_static_reason_and_throw() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const s = AbortSignal.abort(); \
         return s instanceof AbortSignal && s.aborted && \
         s.reason instanceof DOMException && s.reason.name === 'AbortError'; })()"
    ));
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = new Error('mine'); const s = AbortSignal.abort(r); \
         let thrown = null; try { s.throwIfAborted(); } catch (e) { thrown = e; } \
         return s.reason === r && thrown === r; })()"
    ));
}

#[test]
fn any_follows_first_abort_with_reason() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const a = new AbortController(), b = new AbortController(); \
         const s = AbortSignal.any([a.signal, b.signal]); \
         if (s.aborted) return false; \
         const r = new Error('b-first'); b.abort(r); \
         return s.aborted && s.reason === r; })()"
    ));
    // Already-aborted source: dependent starts aborted.
    assert!(eval_bool(
        &mut rt,
        "(() => { const s = AbortSignal.any([new AbortController().signal, AbortSignal.abort('pre')]); \
         return s.aborted && s.reason === 'pre'; })()"
    ));
    // Empty + non-signal validation.
    assert!(eval_bool(
        &mut rt,
        "(() => { const s = AbortSignal.any([]); let threw = false; \
         try { AbortSignal.any([{}]); } catch (e) { threw = e instanceof TypeError; } \
         return !s.aborted && threw; })()"
    ));
}

#[test]
fn timeout_aborts_with_timeout_error() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "globalThis.__s = AbortSignal.timeout(30); !__s.aborted"
    ));
    rt.tick(Instant::now() + Duration::from_millis(60));
    assert!(eval_bool(
        &mut rt,
        "__s.aborted && __s.reason instanceof DOMException && __s.reason.name === 'TimeoutError'"
    ));
}

#[test]
fn signal_option_removes_listener() {
    let mut rt = new_rt();
    // Node listener removed on abort; plain listener unaffected.
    assert!(eval_bool(
        &mut rt,
        "(() => { const c = new AbortController(); let a = 0, b = 0; \
         const d = document.getElementById('d'); \
         d.addEventListener('click', () => a++, { signal: c.signal }); \
         d.addEventListener('click', () => b++); \
         d.dispatchEvent(new Event('click')); \
         c.abort(); \
         d.dispatchEvent(new Event('click')); \
         return a === 1 && b === 2; })()"
    ));
    // Already-aborted signal: listener never added.
    assert!(eval_bool(
        &mut rt,
        "(() => { let n = 0; const d = document.getElementById('d'); \
         d.addEventListener('ping', () => n++, { signal: AbortSignal.abort() }); \
         d.dispatchEvent(new Event('ping')); return n === 0; })()"
    ));
    // Window + document targets, re-add after abort works.
    assert!(eval_bool(
        &mut rt,
        "(() => { const c = new AbortController(); let n = 0; const fn = () => n++; \
         window.addEventListener('ping2', fn, { signal: c.signal }); \
         document.addEventListener('ping2', fn, { signal: c.signal }); \
         c.abort(); \
         window.dispatchEvent(new Event('ping2')); \
         document.dispatchEvent(new Event('ping2')); \
         document.addEventListener('ping2', fn); \
         document.dispatchEvent(new Event('ping2')); \
         return n === 1; })()"
    ));
    // Non-signal option value throws TypeError.
    assert!(eval_bool(
        &mut rt,
        "(() => { let threw = false; \
         try { document.addEventListener('x', () => {}, { signal: {} }); } \
         catch (e) { threw = e instanceof TypeError; } return threw; })()"
    ));
}

#[test]
fn onabort_and_abort_event_order() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "(() => { const c = new AbortController(); const order = []; \
         c.signal.addEventListener('abort', e => order.push('listener:' + (e.target === c.signal))); \
         c.signal.onabort = () => order.push('onabort'); \
         const dep = AbortSignal.any([c.signal]); \
         dep.addEventListener('abort', () => order.push('dependent')); \
         c.abort(); c.abort(); \
         return order.join(',') === 'listener:true,onabort,dependent'; })()"
    ));
}
