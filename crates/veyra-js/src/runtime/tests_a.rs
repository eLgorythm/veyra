use super::*;
use veyra_core::VEYRA_USER_AGENT;
use veyra_dom::get_element_by_id;
use veyra_html::parse_document;

pub(super) fn runtime_for(html: &str) -> BoaRuntime {
    BoaRuntime::new(&parse_document(html).document).expect("runtime creation")
}

pub(super) fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "test").expect("eval succeeds")
}

pub(super) fn eval_str(rt: &mut BoaRuntime, src: &str) -> String {
    match eval(rt, src) {
        JsValue::String(s) => s,
        other => panic!("expected a string from {src:?}, got {other:?}"),
    }
}

pub(super) fn eval_num(rt: &mut BoaRuntime, src: &str) -> f64 {
    match eval(rt, src) {
        JsValue::Number(n) => n,
        other => panic!("expected a number from {src:?}, got {other:?}"),
    }
}

pub(super) fn eval_bool(rt: &mut BoaRuntime, src: &str) -> bool {
    match eval(rt, src) {
        JsValue::Bool(b) => b,
        other => panic!("expected a bool from {src:?}, got {other:?}"),
    }
}

// M222: dialog showModal/close/returnValue + InvalidStateError.
#[test]

fn m222_dialog_show_modal_close() {
    let mut rt = runtime_for(
        "<html><body><dialog id=d><button id=b>ok</button></dialog></body></html>",
    );
    assert_eq!(
        eval_str(&mut rt, "var d=document.getElementById('d'); d.showModal(); d.open+':'+document.activeElement.id"),
        "true:b"
    );
    assert_eq!(
        eval_str(&mut rt, "try{document.getElementById('d').showModal();'no'}catch(e){e.name}"),
        "InvalidStateError"
    );
    assert_eq!(
        eval_str(&mut rt, "d.close('yes'); d.open+':'+d.returnValue"),
        "false:yes"
    );
}

// M202: CSP without 'unsafe-eval' blocks page eval /
// Function / string timers with EvalError, while the
// automation path (rt.eval itself) keeps working; with
// 'unsafe-eval' all three work, incl. direct-eval scope.
#[test]
fn m202_csp_eval_blocked_and_allowed() {
    let policy = |v: &str| {
        veyra_core::DocumentPolicy::from_headers(&[(
            "content-security-policy".to_string(),
            v.to_string(),
        )])
    };
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.set_document_policy(policy("script-src 'self'"), None);
    // Automation evaluate is not page eval.
    assert_eq!(eval_num(&mut rt, "1 + 1"), 2.0);
    for src in [
        "eval('1 + 1')",
        "(0, eval)('1 + 1')",
        "new Function('return 1')()",
        "Function('return 1')()",
        "(() => {}).constructor('return 1')()",
        "(async () => {}).constructor('return 1')",
        "setTimeout('1 + 1', 0)",
        "setInterval('1 + 1', 0)",
    ] {
        let out = eval_str(
            &mut rt,
            &format!(
                "try {{ {src}; 'no-throw' }} catch (e) {{ e.name }}"
            ),
        );
        assert_eq!(out, "EvalError", "{src}");
    }
    // Violation reports queued (eval stub + string timers).
    assert!(!rt.take_csp_reports().is_empty());

    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.set_document_policy(
        policy("script-src 'self' 'unsafe-eval'"),
        None,
    );
    assert_eq!(eval_num(&mut rt, "eval('1 + 1')"), 2.0);
    // Direct eval sees local scope (intrinsic untouched).
    assert_eq!(
        eval_num(&mut rt, "(() => { const x = 41; return eval('x + 1'); })()"),
        42.0
    );
    assert_eq!(
        eval_num(&mut rt, "new Function('return 7')()"),
        7.0
    );
    // String timer compiles and fires.
    eval(&mut rt, "window.__st = 0; setTimeout('window.__st = 5', 10);");
    let t0 = Instant::now();
    assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
    assert_eq!(eval_num(&mut rt, "window.__st"), 5.0);

    // No CSP at all: string timer works too.
    let mut rt = BoaRuntime::new_empty().unwrap();
    eval(&mut rt, "window.__st = 0; setTimeout('window.__st = 3', 10);");
    assert_eq!(rt.tick(Instant::now() + Duration::from_millis(20)), 1);
    assert_eq!(eval_num(&mut rt, "window.__st"), 3.0);
}

#[test]
fn eval_arithmetic_and_closures() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    assert_eq!(eval(&mut rt, "1 + 2"), JsValue::Number(3.0));
    assert_eq!(
        eval(&mut rt, "const add = (a, b) => a + b; add(20, 22)"),
        JsValue::Number(42.0)
    );
    assert_eq!(
        eval(&mut rt, "class A { constructor() { this.x = 9; } } new A().x"),
        JsValue::Number(9.0)
    );
    assert_eq!(
        eval(&mut rt, "`hello ${1 + 1}`"),
        JsValue::String("hello 2".to_string())
    );
}

#[test]
fn eval_exception_becomes_js_error() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let err = rt.eval("throw new Error('boom')", "test").unwrap_err();
    assert!(err.message.contains("boom"), "message: {}", err.message);
    assert_eq!(err.filename.as_deref(), Some("test"));
    // The engine is still alive after a throwing eval.
    assert_eq!(eval(&mut rt, "40 + 2"), JsValue::Number(42.0));
}

#[test]
fn eval_syntax_error() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let err = rt.eval("const x = ;", "test").unwrap_err();
    assert!(!err.message.is_empty());
}

/// M139: a direct parse error reports its REAL position —
/// Boa's message carries `at line 1, col 11 (native)` and
/// `boa_error_to_js` extracts it via shape (3). The page
/// path (`run_scripts` → `eval_with_thrown`) uses the same
/// function, so the CDP `Runtime.exceptionThrown` event for
/// a page `<script>` syntax error carries (2, 10) 0-based
/// (audit probe `m131-audit-probe-cdp.log`).
#[test]
fn eval_syntax_error_reports_real_position() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let err = rt.eval("const x = ;", "test").unwrap_err();
    assert_eq!(err.line, Some(1), "message: {}", err.message);
    assert_eq!(err.column, Some(11), "message: {}", err.message);
}

/// M139: a promise rejection whose reason is an Error
/// object reports the throw site — `settle_if_done` used
/// to drop the reason's `.stack` and always report (0,0).
/// The `new Error` call site is the `new` keyword (col 16
/// in this source); the stack's first frame is that site.
#[test]
fn awaited_rejection_with_error_reason_reports_position() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let err = rt
        .eval_awaited("Promise.reject(new Error('boom'))", "test", None)
        .unwrap_err();
    assert_eq!(err.line, Some(1), "message: {}", err.message);
    assert!(err.column.is_some(), "message: {}", err.message);
}

/// M139: a module that throws a PRIMITIVE reason reports
/// (None, None) — honestly (0,0). No `.stack` exists to
/// extract from (audit probe `m131-audit-probe.log` C).
/// This pins the (0,0) in the battery, not just the raw
/// gates (M131 check 5).
#[test]
fn module_primitive_reason_reports_no_position() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let (result, _thrown) =
        rt.eval_module("throw 'prim-reason';", "http://example.com/mod.mjs");
    let err = result.unwrap_err();
    assert_eq!(err.line, None, "message: {}", err.message);
    assert_eq!(err.column, None, "message: {}", err.message);
}

#[test]
fn async_await_and_queue_microtask_drain() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    eval(&mut rt, "let r = 0;");
    eval(
        &mut rt,
        "async function f() { return 42; } f().then(v => { r = v; });",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "r"), 42.0);

    eval(&mut rt, "let m = 0; queueMicrotask(() => { m = 7; });");
    let drained = rt.drain_jobs();
    assert!(drained >= 1, "drained: {drained}");
    assert_eq!(eval_num(&mut rt, "m"), 7.0);
}

#[test]
fn console_captures_all_levels_in_order() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    eval(
        &mut rt,
        "console.log('a', 1); console.info('b'); console.warn('c'); console.error('d');",
    );
    let logs = rt.console_logs();
    assert_eq!(logs.len(), 4);
    assert_eq!(logs[0].level, ConsoleLevel::Log);
    assert_eq!(logs[0].message, "a 1");
    assert_eq!(logs[1].level, ConsoleLevel::Info);
    assert_eq!(logs[1].message, "b");
    assert_eq!(logs[2].level, ConsoleLevel::Warn);
    assert_eq!(logs[3].level, ConsoleLevel::Error);
    rt.clear_console();
    assert!(rt.console_logs().is_empty());
}

#[test]
fn timers_timeout_fires_once() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let t0 = Instant::now();
    // Anchor the runtime's timer clock explicitly: `setTimeout`
    // schedules against `HostState.now`, which is set when the
    // runtime is created — and creation can take >50 ms under
    // parallel load (a full `boa_gc` sweep), which made the
    // first `tick(t0 + 50ms)` below fire the 100 ms timer and
    // fail the test ~20% of runs. `tick` sets `state.now`,
    // so this tick makes `due == t0 + 100ms` exact instead of
    // approximate. No timer is scheduled yet, so it fires 0.
    assert_eq!(rt.tick(t0), 0);
    eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
    assert_eq!(rt.tick(t0 + Duration::from_millis(50)), 0);
    assert_eq!(eval_num(&mut rt, "n"), 0.0);
    assert_eq!(rt.tick(t0 + Duration::from_millis(150)), 1);
    assert_eq!(eval_num(&mut rt, "n"), 1.0);
    assert_eq!(rt.tick(t0 + Duration::from_millis(500)), 0);
    assert_eq!(eval_num(&mut rt, "n"), 1.0);
}

#[test]
fn timers_interval_repeats_and_clear_cancels() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let t0 = Instant::now();
    eval(&mut rt, "let n = 0; const id = setInterval(() => { n += 1; }, 100);");
    assert_eq!(rt.tick(t0 + Duration::from_millis(100)), 1);
    assert_eq!(rt.tick(t0 + Duration::from_millis(200)), 1);
    assert_eq!(eval_num(&mut rt, "n"), 2.0);
    eval(&mut rt, "clearInterval(id);");
    assert_eq!(rt.tick(t0 + Duration::from_millis(300)), 0);
    assert_eq!(eval_num(&mut rt, "n"), 2.0);
}

#[test]
fn timers_zero_interval_does_not_spin() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let t0 = Instant::now();
    eval(&mut rt, "let n = 0; setInterval(() => { n += 1; }, 0);");
    assert_eq!(rt.tick(t0), 1);
    assert_eq!(rt.tick(t0 + Duration::from_millis(1)), 1);
    assert_eq!(rt.tick(t0 + Duration::from_millis(2)), 1);
    assert_eq!(eval_num(&mut rt, "n"), 3.0);
}

// M114 §4.3(a): `refresh_now` is a clock set, not a tick —
// it fires NO timers by itself.
#[test]
fn refresh_now_fires_no_timers() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
    rt.refresh_now();
    assert_eq!(eval_num(&mut rt, "n"), 0.0);
}

// M114 §4.3(b): a timer created AFTER the refresh has
// `due == fresh_now + delay`, where `fresh_now` is read back
// from `performance.now()` right after the refresh.
#[test]
fn refresh_now_anchors_post_refresh_timer_due() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.refresh_now();
    let perf_ms = eval_num(&mut rt, "performance.now()");
    let origin = rt.state.borrow().shared.borrow().time_origin;
    let fresh_now = origin + Duration::from_secs_f64(perf_ms / 1000.0);
    eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
    assert_eq!(rt.tick(fresh_now + Duration::from_millis(99)), 0);
    assert_eq!(eval_num(&mut rt, "n"), 0.0);
    assert_eq!(rt.tick(fresh_now + Duration::from_millis(100)), 1);
    assert_eq!(eval_num(&mut rt, "n"), 1.0);
}

#[test]
fn timers_throwing_callback_records_error_and_engine_lives() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let t0 = Instant::now();
    eval(&mut rt, "setTimeout(() => { throw new Error('timer boom'); }, 10);");
    assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
    assert_eq!(rt.script_errors().len(), 1);
    assert!(rt.script_errors()[0].message.contains("timer boom"));
    assert_eq!(eval(&mut rt, "1 + 1"), JsValue::Number(2.0));
}

#[test]
fn timer_throw_reports_window_error_event_once() {
    // M176 (chain item 20): a timer throw fires the window
    // `error` event (real `ErrorEvent`, bare message,
    // identical thrown object, cancelable) AND the
    // 5-argument `onerror` call — while the script error is
    // still recorded exactly once.
    let mut rt = runtime_for("<html><body></body></html>");
    let t0 = Instant::now();
    eval(
        &mut rt,
        "window.__errs = []; window.__args = null; \
         window.addEventListener('error', (e) => window.__errs.push(e)); \
         window.onerror = function(m, s, l, c, e) { window.__args = [m, typeof s, typeof l, typeof c, e === window.__thrown]; }; \
         window.__thrown = new Error('timer boom'); \
         setTimeout(() => { throw window.__thrown; }, 10);",
    );
    assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
    assert_eq!(rt.script_errors().len(), 1);
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const e = window.__errs[0]; return [window.__errs.length, e instanceof ErrorEvent, e.message, e.error === window.__thrown, e.cancelable].join(','); })()"
        ),
        "1,true,timer boom,true,true"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__args.join(',')"),
        "timer boom,string,number,number,true"
    );
}

#[test]
fn listener_and_inline_throws_report_and_dispatch_continues() {
    // M176: an `addEventListener` throw reports at the
    // window and sibling listeners still run; an inline
    // handler throw reports the same way.
    let mut rt = runtime_for(
        "<html><body><button id=\"b\" onclick=\"throw new Error('inline boom')\">x</button></body></html>",
    );
    eval(
        &mut rt,
        "window.__msgs = []; window.__sibling = 0; \
         window.addEventListener('error', (e) => window.__msgs.push(e.message)); \
         const b = document.getElementById('b'); \
         b.addEventListener('click', () => { throw new Error('listener boom'); }); \
         b.addEventListener('click', () => { window.__sibling += 1; }); \
         b.click();",
    );
    assert_eq!(eval_str(&mut rt, "window.__msgs.join(',')"), "listener boom,inline boom");
    assert_eq!(eval_num(&mut rt, "window.__sibling"), 1.0);
    assert_eq!(rt.script_errors().len(), 2);
}

#[test]
fn microtask_throw_reports_and_throwing_onerror_does_not_redispatch() {
    // M176: `queueMicrotask` throws report; a throwing
    // `onerror` handler records a script error and never
    // re-dispatches (the M175 re-entrancy guard).
    let mut rt = runtime_for("<html><body></body></html>");
    eval(
        &mut rt,
        "window.__n = 0; \
         window.addEventListener('error', () => { window.__n += 1; }); \
         window.onerror = () => { throw new Error('onerror boom'); }; \
         queueMicrotask(() => { throw new Error('micro boom'); });",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
    // micro boom + onerror boom, each recorded once.
    assert_eq!(rt.script_errors().len(), 2);
    assert_eq!(eval(&mut rt, "1 + 1"), JsValue::Number(2.0));
}

#[test]
fn timers_non_function_argument_is_type_error() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    assert!(rt.eval("setTimeout(42, 10);", "test").is_err());
    assert!(rt.eval("queueMicrotask('x');", "test").is_err());
}

#[test]
fn document_basics_and_wrapper_identity() {
    let mut rt = runtime_for(
        "<html><head><title>Hi</title></head><body><p id=\"a\">hello</p></body></html>",
    );
    assert_eq!(eval_str(&mut rt, "document.title"), "Hi");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('a').textContent"),
        "hello"
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('a') === document.getElementById('a')"
    ));
    assert!(eval_bool(&mut rt, "window === globalThis"));
    assert!(eval_bool(&mut rt, "window.document === document"));
    assert_eq!(
        eval_str(&mut rt, "document.documentElement.tagName"),
        "HTML"
    );
    assert_eq!(eval_str(&mut rt, "document.body.tagName"), "BODY");
    assert_eq!(eval_num(&mut rt, "document.body.nodeType"), 1.0);
    assert_eq!(eval_str(&mut rt, "document.body.nodeName"), "BODY");
}

#[test]
fn query_selector_uses_full_selectors() {
    let mut rt = runtime_for(
        "<html><body><div class=\"wrap\"><p class=\"a\">one</p><p class=\"b\">two</p></div></body></html>",
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('div > p.b').textContent"),
        "two"
    );
    assert_eq!(
        eval_num(&mut rt, "document.querySelectorAll('div p').length"),
        2.0
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('p:first-child').textContent"),
        "one"
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('.wrap p:nth-child(2)').textContent"),
        "two"
    );
    assert!(matches!(
        eval(&mut rt, "document.querySelector('span.nope')"),
        JsValue::Null
    ));
    assert!(rt.eval("document.querySelector('div | span');", "test").is_err());
}

#[test]
fn dom_mutation_sets_mutated_flag() {
    let mut rt = runtime_for("<html><body><p id=\"a\">old</p></body></html>");
    assert!(!rt.take_mutated());
    eval(&mut rt, "document.getElementById('a').textContent = 'new';");
    assert!(rt.take_mutated());
    assert!(!rt.take_mutated());
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('a').textContent"),
        "new"
    );
}

#[test]
fn inner_html_round_trip_and_create_append() {
    let mut rt = runtime_for("<html><body><div id=\"a\"></div></body></html>");
    eval(
        &mut rt,
        "document.getElementById('a').innerHTML = '<b>bold</b> text';",
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('a').innerHTML"),
        "<b>bold</b> text"
    );
    eval(
        &mut rt,
        "const el = document.createElement('span'); el.textContent = 'x'; document.body.appendChild(el);",
    );
    assert_eq!(
        eval_num(&mut rt, "document.body.children.length"),
        2.0
    );
    assert_eq!(
        eval_str(&mut rt, "document.body.children[1].tagName"),
        "SPAN"
    );
    eval(
        &mut rt,
        "const t = document.createTextNode('!'); document.body.appendChild(t);",
    );
    assert_eq!(eval_str(&mut rt, "document.body.textContent"), "bold textx!");
}

/// M139: the `outerHTML` setter replaces the node with the
/// parsed fragment's children (fragment context = the
/// parent element).
#[test]
fn outer_html_setter_replaces_node() {
    let mut rt = runtime_for(
        "<html><body><div id=\"a\">old</div><span id=\"b\">keep</span></body></html>",
    );
    eval(
        &mut rt,
        "document.getElementById('a').outerHTML = '<p id=\"y\">hi</p>';",
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('a') === null"
    ));
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('y').tagName"),
        "P"
    );
    assert_eq!(
        eval_str(&mut rt, "document.body.innerHTML"),
        "<p id=\"y\">hi</p><span id=\"b\">keep</span>"
    );
}

/// M139: setting `outerHTML` on a node with no parent is a
/// no-op (spec) — no throw, no change.
#[test]
fn outer_html_setter_on_parentless_node_is_noop() {
    let mut rt = runtime_for("<html><body></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "const d = document.createElement('div'); d.textContent = 'x'; d.outerHTML = '<p>y</p>'; d.outerHTML;"
        ),
        "<div>x</div>"
    );
}

/// M139: setting `outerHTML` on a node whose parent is a
/// Document throws `NoModificationAllowedError` (spec).
#[test]
fn outer_html_setter_on_document_child_throws() {
    let mut rt = runtime_for("<html><body></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { try { document.documentElement.outerHTML = '<p>x</p>'; return 'no-throw'; } catch (e) { return e.name; } })()"
        ),
        "NoModificationAllowedError"
    );
}

/// M175: `DOMException` constructor shape — defaults, a
/// legacy name with its code, an unknown name (code 0),
/// the `*_ERR` constants, and NOT-an-`Error`
/// (`instanceof Error === false`).
#[test]
fn dom_exception_constructor_shape() {
    let mut rt = runtime_for("<html><body></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = new DOMException(); return [d.name, d.message, d.code, d instanceof DOMException, d instanceof Error].join(','); })()"
        ),
        "Error,,0,true,false"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = new DOMException('m', 'IndexSizeError'); return [d.name, d.message, d.code, d instanceof DOMException, d instanceof Error].join(','); })()"
        ),
        "IndexSizeError,m,1,true,false"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const d = new DOMException('m', 'NoSuchError'); return [d.name, d.message, d.code].join(','); })()"
        ),
        "NoSuchError,m,0"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "DOMException.INDEX_SIZE_ERR + ',' + DOMException.DATA_CLONE_ERR + ',' + DOMException.SYNTAX_ERR"
        ),
        "1,25,12"
    );
    // The full legacy table through the public surface.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const names = ['IndexSizeError','DOMStringSizeError','HierarchyRequestError','WrongDocumentError','InvalidCharacterError','NoDataAllowedError','NoModificationAllowedError','NotFoundError','NotSupportedError','InUseAttributeError','InvalidStateError','SyntaxError','InvalidModificationError','NamespaceError','InvalidAccessError','ValidationError','TypeMismatchError','SecurityError','NetworkError','AbortError','URLMismatchError','QuotaExceededError','TimeoutError','InvalidNodeTypeError','DataCloneError']; return names.map((n, i) => new DOMException('', n).code === i + 1 ? '1' : '0').join(''); })()"
        ),
        "1111111111111111111111111"
    );
}

/// M175: `ErrorEvent` constructor shape — defaults, init
/// round-trip, `instanceof Event` + `ErrorEvent`, and
/// `EventInit` flags.
#[test]
fn error_event_constructor_shape() {
    let mut rt = runtime_for("<html><body></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const e = new ErrorEvent('error'); return [e.message, e.filename, e.lineno, e.colno, e.error, e instanceof Event, e instanceof ErrorEvent, e.cancelable].join(','); })()"
        ),
        ",,0,0,,true,true,false"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const err = new Error('x'); const e = new ErrorEvent('error', {message: 'm', filename: 'f.js', lineno: 3, colno: 7, error: err, bubbles: true, cancelable: true}); return [e.message, e.filename, e.lineno, e.colno, e.error === err, e.bubbles, e.cancelable].join(','); })()"
        ),
        "m,f.js,3,7,true,true,true"
    );
}

/// M175: a converted throw site throws a real
/// `DOMException` — `classList.add("a b")` is
/// `InvalidCharacterError`, `instanceof DOMException`
/// true, `instanceof Error` false, message verbatim.
/// (The empty token is a pure-JS `SyntaxError` by spec —
/// see `validate_token` — and stays one.)
#[test]
fn class_list_add_whitespace_throws_dom_exception() {
    let mut rt = runtime_for("<html><body><div id=\"a\"></div></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { try { document.getElementById('a').classList.add('a b'); return 'no-throw'; } catch (e) { return [e.name, e.message, e.code, e instanceof DOMException, e instanceof Error].join(','); } })()"
        ),
        "InvalidCharacterError,The token provided contains ASCII whitespace.,5,true,false"
    );
}

/// M175: `AbortController.abort()`'s default reason is a
/// real `AbortError` `DOMException`.
#[test]
fn abort_default_reason_is_dom_exception() {
    let mut rt = runtime_for("<html><body></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const c = new AbortController(); c.abort(); const r = c.signal.reason; return [r.name, r.message, r instanceof DOMException, r instanceof Error].join(','); })()"
        ),
        "AbortError,The operation was aborted,true,false"
    );
}

#[test]
fn attributes_and_class_name() {
    let mut rt = runtime_for("<html><body><div id=\"a\" class=\"x\"></div></body></html>");
    assert_eq!(eval_str(&mut rt, "document.getElementById('a').id"), "a");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('a').className"),
        "x"
    );
    eval(&mut rt, "document.getElementById('a').setAttribute('data-n', '5');");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('a').getAttribute('data-n')"),
        "5"
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('a').hasAttribute('data-n')"
    ));
    eval(&mut rt, "document.getElementById('a').className = 'y z';");
    assert_eq!(
        eval_num(&mut rt, "document.getElementsByClassName('y z').length"),
        1.0
    );
    assert_eq!(
        eval_num(&mut rt, "document.getElementsByClassName('y').length"),
        1.0
    );
    assert_eq!(
        eval_num(&mut rt, "document.getElementsByClassName('q').length"),
        0.0
    );
    assert!(matches!(
        eval(&mut rt, "document.getElementById('a').getAttribute('nope')"),
        JsValue::Null
    ));
}

#[test]
fn title_setter_creates_title_element() {
    let doc = parse_document("<html><head></head><body></body></html>").document;
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(&mut rt, "document.title = 'New Title';");
    assert_eq!(eval_str(&mut rt, "document.title"), "New Title");
    assert_eq!(doc.title(), "New Title");
}

#[test]
fn unimplemented_web_apis_are_reference_errors() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    // `fetch` and `URL` arrived in M8; `navigator` arrived
    // in M40 (minimal: only `maxTouchPoints` — see the
    // assertions below); `history` arrived in M52 (minimal:
    // only the `length` getter) and grew into the full JS
    // history API in M57 (see the assertions below);
    // everything else here is still unimplemented and must
    // stay a ReferenceError.
    // M234: `alert` arrived (auto-dismissed dialog);
    // `Notification` is still absent.
    for name in ["Notification"] {
        assert_eq!(
            eval_str(&mut rt, &format!("typeof {name}")),
            "undefined",
            "{name} must not exist"
        );
        let err = rt.eval(&format!("{name}('x');"), "test").unwrap_err();
        assert!(
            err.message.contains("ReferenceError") || err.message.contains("not defined"),
            "{name}: {}",
            err.message
        );
    }
    // No host-OS access either.
    for name in ["fs", "process", "require", "Buffer"] {
        assert_eq!(
            eval_str(&mut rt, &format!("typeof {name}")),
            "undefined",
            "{name} must not exist"
        );
    }
    // `navigator` exists since M40; since M134 it has three
    // getters — `maxTouchPoints`, `userAgent` (the ONE shared
    // identity), and `platform` — nothing else. Never fake the rest.
    assert_eq!(
        eval_str(&mut rt, "typeof navigator"),
        "object",
        "navigator exists"
    );
    // `history` exists since M52; since M57 it is the full
    // JS history API — `length`, `state` (null here: the
    // empty runtime has no engine tab behind it),
    // `scrollRestoration` (`"auto"`), and the five methods.
    // Calling a method in the empty runtime only queues a
    // deferred action (no engine drains it), so it is a
    // no-op, never a throw.
    assert_eq!(
        eval_str(&mut rt, "typeof history"),
        "object",
        "history exists"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof history.length"),
        "number",
        "history.length is a number"
    );
    assert_eq!(
        eval_str(&mut rt, "String(history.length)"),
        "0",
        "history.length is 0 in the empty runtime"
    );
    assert_eq!(
        eval_str(&mut rt, "String(history.state)"),
        "null",
        "history.state is null in the empty runtime"
    );
    assert_eq!(
        eval_str(&mut rt, "history.scrollRestoration"),
        "auto",
        "history.scrollRestoration is auto in the empty runtime"
    );
    for name in ["back", "forward", "go", "pushState", "replaceState"] {
        assert_eq!(
            eval_str(&mut rt, &format!("typeof history.{name}")),
            "function",
            "history.{name} exists since M57"
        );
    }
    assert_eq!(
        eval_str(&mut rt, "typeof navigator.maxTouchPoints"),
        "number",
        "navigator.maxTouchPoints exists"
    );
    // M134: `userAgent` exists — the ONE shared identity,
    // byte-identical to the wire UA; `platform` exists too.
    assert_eq!(
        eval_str(&mut rt, "navigator.userAgent"),
        VEYRA_USER_AGENT,
        "navigator.userAgent is the wire string"
    );
    assert_eq!(
        eval_str(&mut rt, "typeof navigator.platform"),
        "string",
        "navigator.platform exists since M134"
    );
}

#[test]
fn location_is_read_only() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    assert_eq!(eval_str(&mut rt, "location.href"), "about:blank");
    // Sloppy-mode assignment is silently ignored.
    eval(&mut rt, "location.href = 'https://example.com';");
    assert_eq!(eval_str(&mut rt, "location.href"), "about:blank");
}

/// A runtime bound to a document at `http://example.com/page.html`.
pub(super) fn runtime_at_example(html: &str) -> BoaRuntime {
    let mut doc = parse_document(html).document;
    doc.url = Some("http://example.com/page.html".to_string());
    BoaRuntime::new(&doc).unwrap()
}

/// Install a canned fetch hook: `/api/data` → 200 JSON-ish,
/// `/gone` → 404, anything else → error. Records the calls it
/// receives (url, method, headers, credentials mode) in `seen`.
/// M140: the recorded tuple gains the mode (4th element).
pub(super) fn canned_hook(
    seen: Rc<RefCell<Vec<(String, String, Vec<(String, String)>, CredentialsMode)>>> ,
) -> FetchHook {
    Rc::new(
        move |url: &str,
              method: &str,
              headers: &[(String, String)],
              _body: Option<&[u8]>,
              credentials: CredentialsMode| {
            seen.borrow_mut().push((
                url.to_string(),
                method.to_string(),
                headers.to_vec(),
                credentials,
            ));
        match url {
            "http://example.com/api/data" => Ok(FetchResult {
                status: 200,
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: b"{\"a\":1}".to_vec(),
                final_url: url.to_string(),
                redirected: false,
            }),
            "http://example.com/gone" => Ok(FetchResult {
                status: 404,
                headers: vec![],
                body: b"nope".to_vec(),
                final_url: url.to_string(),
                redirected: false,
            }),
            _ => Err("network down".to_string()),
        }
    })
}


/// Install a canned CORS fetch hook for `http://other.com/*`
/// (cross-origin from the `example.com` document) plus the
/// same-origin `/api/data`. Records every call (url, method,
/// headers, credentials mode) in `seen`. M140: the recorded
/// tuple gains the mode (4th element). The canned responses
/// are the gate fixture in miniature: `/allow` (ACAO `*`, an
/// exposed and a hidden header), `/deny` (no ACAO),
/// `/origin-allow` / `/origin-other` (specific origins),
/// `/put` + `/put-deny` (preflight allow/deny), `/headers` +
/// `/headers-deny` (Allow-Headers allow/deny), `/cred-wild` +
/// `/cred` (credentials matrix), `/notmodified` (304, no ACAO).
pub(super) fn cors_canned_hook(
    seen: Rc<RefCell<Vec<(String, String, Vec<(String, String)>, CredentialsMode)>>> ,
) -> FetchHook {
    Rc::new(
        move |url: &str,
              method: &str,
              headers: &[(String, String)],
              _body: Option<&[u8]>,
              credentials: CredentialsMode| {
            seen.borrow_mut().push((
                url.to_string(),
                method.to_string(),
                headers.to_vec(),
                credentials,
            ));
            let ok = |status: u16, headers: Vec<(String, String)>, body: &[u8]| {
                Ok(FetchResult {
                    status,
                    headers,
                    body: body.to_vec(),
                    final_url: url.to_string(),
                    redirected: false,
                })
            };
            let acao_star = ("Access-Control-Allow-Origin".to_string(), "*".to_string());
            match (url, method) {
                ("http://example.com/api/data", _) => ok(
                    200,
                    vec![("Content-Type".to_string(), "application/json".to_string())],
                    b"{\"a\":1}",
                ),
                ("http://other.com/allow", "GET") => ok(
                    200,
                    vec![
                        acao_star,
                        ("Content-Type".to_string(), "text/plain".to_string()),
                        ("X-Secret".to_string(), "1".to_string()),
                        ("X-Exposed".to_string(), "1".to_string()),
                        (
                            "Access-Control-Expose-Headers".to_string(),
                            "X-Exposed".to_string(),
                        ),
                    ],
                    b"ok",
                ),
                ("http://other.com/deny", "GET") => {
                    ok(200, vec![], b"nope")
                }
                ("http://other.com/origin-allow", "GET") => ok(
                    200,
                    vec![(
                        "Access-Control-Allow-Origin".to_string(),
                        "http://example.com".to_string(),
                    )],
                    b"ok",
                ),
                ("http://other.com/origin-other", "GET") => ok(
                    200,
                    vec![(
                        "Access-Control-Allow-Origin".to_string(),
                        "http://third.example".to_string(),
                    )],
                    b"nope",
                ),
                ("http://other.com/put", "OPTIONS") => ok(
                    204,
                    vec![
                        acao_star.clone(),
                        ("Access-Control-Allow-Methods".to_string(), "PUT".to_string()),
                        ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                    ],
                    b"",
                ),
                ("http://other.com/put", "PUT") => ok(200, vec![acao_star], b"put-ok"),
                ("http://other.com/put-deny", "OPTIONS") => ok(
                    204,
                    vec![
                        acao_star.clone(),
                        ("Access-Control-Allow-Methods".to_string(), "GET".to_string()),
                    ],
                    b"",
                ),
                ("http://other.com/put-deny", "PUT") => ok(200, vec![acao_star], b"put-ok"),
                ("http://other.com/headers", "OPTIONS") => ok(
                    204,
                    vec![
                        acao_star.clone(),
                        ("Access-Control-Allow-Methods".to_string(), "POST".to_string()),
                        ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                    ],
                    b"",
                ),
                ("http://other.com/headers", "POST") => ok(200, vec![acao_star], b"post-ok"),
                ("http://other.com/headers-deny", "OPTIONS") => ok(
                    204,
                    vec![
                        acao_star.clone(),
                        ("Access-Control-Allow-Methods".to_string(), "POST".to_string()),
                    ],
                    b"",
                ),
                ("http://other.com/headers-deny", "POST") => {
                    ok(200, vec![acao_star], b"post-ok")
                }
                ("http://other.com/cred-wild", "GET") => ok(200, vec![acao_star], b"ok"),
                ("http://other.com/cred", "GET") => ok(
                    200,
                    vec![
                        (
                            "Access-Control-Allow-Origin".to_string(),
                            "http://example.com".to_string(),
                        ),
                        (
                            "Access-Control-Allow-Credentials".to_string(),
                            "true".to_string(),
                        ),
                    ],
                    b"ok",
                ),
                // M140: the credentialed preflight pair — the
                // OPTIONS + PUT both carry the SPECIFIC origin
                // + Allow-Credentials, so a `credentials:
                // 'include'` PUT resolves (unlike `/put`,
                // whose `*` ACAO rejects credentialed
                // requests per the M139 preflight rule).
                ("http://other.com/put-cred", "OPTIONS") => ok(
                    204,
                    vec![
                        (
                            "Access-Control-Allow-Origin".to_string(),
                            "http://example.com".to_string(),
                        ),
                        (
                            "Access-Control-Allow-Credentials".to_string(),
                            "true".to_string(),
                        ),
                        ("Access-Control-Allow-Methods".to_string(), "PUT".to_string()),
                        ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                    ],
                    b"",
                ),
                ("http://other.com/put-cred", "PUT") => ok(
                    200,
                    vec![
                        (
                            "Access-Control-Allow-Origin".to_string(),
                            "http://example.com".to_string(),
                        ),
                        (
                            "Access-Control-Allow-Credentials".to_string(),
                            "true".to_string(),
                        ),
                    ],
                    b"put-ok",
                ),
                ("http://other.com/notmodified", "GET") => ok(304, vec![], b""),
                _ => Err("network down".to_string()),
            }
        },
    )
}

#[test]
fn url_constructor_fields_and_relative_resolution() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    assert_eq!(
        eval_str(
            &mut rt,
            "new URL('https://example.com:8080/a/b?x=1').href"
        ),
        "https://example.com:8080/a/b?x=1"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').protocol"),
        "https:"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').host"),
        "example.com:8080"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').hostname"),
        "example.com"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').port"),
        "8080"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').pathname"),
        "/a/b"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').search"),
        "?x=1"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').hash"),
        ""
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com:443/a').port"),
        "",
        "default port is not shown"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com').pathname"),
        "/"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com').toString()"),
        "https://example.com/"
    );
    // Relative against the document URL.
    let mut rt2 = runtime_at_example("<html><body></body></html>");
    assert_eq!(
        eval_str(&mut rt2, "new URL('/p?q=2', 'http://example.com/base/').href"),
        "http://example.com/p?q=2"
    );
    assert_eq!(
        eval_str(&mut rt2, "new URL('other', 'http://example.com/base/').href"),
        "http://example.com/base/other"
    );
    // No base and no document URL: a relative input throws.
    assert!(rt.eval("new URL('/relative');", "test").is_err());
    assert!(rt.eval("new URL('not a url');", "test").is_err());
}

#[test]
fn fetch_same_origin_resolves_and_text_json_work() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/data');
            const t = await r.text();
            const j = await (await fetch('/api/data')).json();
            window.__out = r.status + ':' + r.ok + ':' + r.url + ':' + t + ':' + j.a + ':' + r.headers.get('content-type') + ':' + r.headers.has('X-Nope');
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__out"),
        "200:true:http://example.com/api/data:{\"a\":1}:1:application/json:false"
    );
    // The hook saw the resolved absolute URL, GET, no headers.
    assert_eq!(seen.borrow().len(), 2);
    assert_eq!(seen.borrow()[0].0, "http://example.com/api/data");
    assert_eq!(seen.borrow()[0].1, "GET");
    assert!(seen.borrow()[0].2.is_empty());
}

#[test]
fn fetch_url_object_input_and_init_headers() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch(new URL('/api/data'), { headers: { 'X-Test': 'yes' } });
            window.__out = r.status;
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "window.__out"), 200.0);
    assert_eq!(seen.borrow().len(), 1);
    assert_eq!(
        seen.borrow()[0].2,
        vec![("X-Test".to_string(), "yes".to_string())]
    );
}

#[test]
fn fetch_404_is_a_response_not_an_error() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/gone');
            window.__out = r.ok + ':' + r.status + ':' + r.statusText + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "false:404:Not Found:nope");
}

/// M138 (rework of `fetch_cross_origin_rejects_with_type_error`,
/// M137 §3.2 precedent — rework, never weaken): the old
/// rejection survives ONLY under `mode: 'same-origin'`. In
/// the default `mode: 'cors'` a cross-origin GET resolves
/// when the response allows it (`*` or the serialized
/// origin) and rejects with the CORS-check message — never
/// "not supported" — when it does not.
#[test]
fn fetch_cross_origin_cors_allow_resolves_and_deny_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            const a = await fetch('http://other.com/allow');
            window.__out = (await a.text()) + ':' + a.type;
            const b = await fetch('http://other.com/origin-allow');
            window.__out += '|' + (await b.text()) + ':' + b.type;
            const s = await fetch('/api/data');
            window.__out += '|' + s.type;
            try { await fetch('http://other.com/deny'); }
            catch (e) { window.__err = e.name + ':' + e.message; }
            try { await fetch('http://other.com/origin-other'); }
            catch (e) { window.__err += '|' + e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "ok:cors|ok:cors|basic");
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:CORS check failed: response has no Access-Control-Allow-Origin header\
         |TypeError:CORS check failed: Access-Control-Allow-Origin \"http://third.example\" \
         does not match origin \"http://example.com\""
    );
    // All five GETs reached the hook (simple requests need
    // no preflight); the four cross-origin ones carried the
    // serialized Origin, the same-origin one did not (Tier 1
    // sends no Origin same-origin).
    let seen = seen.borrow();
    assert_eq!(seen.len(), 5);
    for (url, method, headers, _mode) in seen.iter() {
        assert_eq!(method, "GET");
        let has_origin = headers
            .iter()
            .any(|(k, v)| k == "Origin" && v == "http://example.com");
        if url.starts_with("http://other.com") {
            assert!(has_origin, "Origin sent for {url}: {headers:?}");
        } else {
            assert!(!has_origin, "no Origin same-origin: {headers:?}");
        }
    }
}

/// M138: the old rejection survives ONLY here — `mode:
/// 'same-origin'` keeps the OLD behavior byte-identically,
/// including the old message, and the hook is never called.
#[test]
fn fetch_cross_origin_same_origin_mode_keeps_old_rejection() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__err = '';
        (async () => {
            try { await fetch('http://other.com/allow', { mode: 'same-origin' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:cross-origin fetch not supported"
    );
    assert!(seen.borrow().is_empty(), "the hook was never called");
}

/// M138 (rework of `fetch_other_methods_reject_and_hook_error_
/// rejects`): the GET/POST-only restriction is LIFTED — a
/// same-origin PUT resolves through the hook. The hook-error
/// half is unchanged.
#[test]
fn fetch_put_resolves_through_hook_and_hook_error_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__err = '';
        (async () => {
            const r = await fetch('/api/data', { method: 'PUT' });
            window.__err = r.status + ':' + (await r.text());
            try { await fetch('/boom'); }
            catch (e) { window.__err += '|' + e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "200:{\"a\":1}|TypeError:network down"
    );
    // The PUT reached the hook; so did the failing URL.
    assert_eq!(seen.borrow().len(), 2);
    assert_eq!(seen.borrow()[0].1, "PUT");
    assert_eq!(seen.borrow()[1].0, "http://example.com/boom");
}

/// M138: a cross-origin PUT preflights (OPTIONS with the
/// serialized Origin + `Access-Control-Request-Method`), and
/// resolves when the preflight allows it; a PUT whose
/// preflight does NOT list the method rejects with the
/// preflight message (distinct from the CORS-check message),
/// and the PUT itself never reaches the hook.
#[test]
fn fetch_cors_preflight_put_resolves_and_denied_put_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            const r = await fetch('http://other.com/put', { method: 'PUT' });
            window.__out = (await r.text()) + ':' + r.type;
            try { await fetch('http://other.com/put-deny', { method: 'PUT' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "put-ok:cors");
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:CORS preflight failed: method PUT is not in Access-Control-Allow-Methods"
    );
    let seen = seen.borrow();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].1, "OPTIONS");
    assert_eq!(seen[0].0, "http://other.com/put");
    assert!(
        seen[0]
            .2
            .iter()
            .any(|(k, v)| k == "Origin" && v == "http://example.com"),
        "preflight carries Origin: {:?}",
        seen[0].2
    );
    assert!(
        seen[0]
            .2
            .iter()
            .any(|(k, v)| k == "Access-Control-Request-Method" && v == "PUT"),
        "preflight carries ACRM: {:?}",
        seen[0].2
    );
    assert_eq!(seen[1].1, "PUT");
    assert_eq!(seen[2].1, "OPTIONS");
    assert_eq!(seen[2].0, "http://other.com/put-deny");
}

/// M138: the second identical preflightable PUT skips the
/// OPTIONS call entirely — the cache holds, one OPTIONS
/// total for two PUTs.
#[test]
fn fetch_cors_preflight_cache_skips_second_options() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            await fetch('http://other.com/put', { method: 'PUT' });
            const r = await fetch('http://other.com/put', { method: 'PUT' });
            window.__out = await r.text();
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "put-ok");
    let seen = seen.borrow();
    assert_eq!(
        seen.iter().filter(|(_, m, _, _)| m == "OPTIONS").count(),
        1,
        "one OPTIONS total: {:?}",
        *seen
    );
    assert_eq!(seen.iter().filter(|(_, m, _, _)| m == "PUT").count(), 2);
}

/// M138: a POST with a CORS-unsafe header preflights, and
/// resolves when the preflight lists the header; without the
/// listing it rejects at preflight and the POST never
/// reaches the hook.
#[test]
fn fetch_cors_preflight_unsafe_header_needs_allow_headers() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            const r = await fetch('http://other.com/headers', { method: 'POST', headers: { 'X-Custom': '1' } });
            window.__out = await r.text();
            try { await fetch('http://other.com/headers-deny', { method: 'POST', headers: { 'X-Custom': '1' } }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "post-ok");
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:CORS preflight failed: header x-custom is not in Access-Control-Allow-Headers"
    );
    let seen = seen.borrow();
    assert_eq!(
        seen.iter().filter(|(_, m, _, _)| m == "POST").count(),
        1,
        "only the allowed POST reached the hook: {:?}",
        *seen
    );
}

/// M138: `credentials: 'include'` + `Allow-Origin: *`
/// rejects (the wildcard does not apply with credentials);
/// `include` + a specific origin + `Allow-Credentials: true`
/// resolves.
#[test]
fn fetch_cors_credentials_include_wildcard_rejects_and_specific_resolves() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            try { await fetch('http://other.com/cred-wild', { credentials: 'include' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
            const r = await fetch('http://other.com/cred', { credentials: 'include' });
            window.__out = await r.text();
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:CORS check failed: Access-Control-Allow-Origin \"*\" does not match origin \"http://example.com\""
    );
    assert_eq!(eval_str(&mut rt, "window.__out"), "ok");
}

/// M138: a cross-origin response's projected `Headers`
/// expose ONLY the CORS-safelisted response headers plus
/// the `Access-Control-Expose-Headers` names — `X-Secret`
/// is invisible, `X-Exposed` reads back.
#[test]
fn fetch_cors_response_headers_filtered() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('http://other.com/allow');
            window.__out = r.headers.get('X-Secret') + ':' + r.headers.get('X-Exposed') + ':' + r.headers.get('content-type');
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "null:1:text/plain");
}

/// M138: a 304 response is EXEMPT from the CORS check (spec
/// §4.4) — it resolves with no `Access-Control-Allow-Origin`
/// at all.
#[test]
fn fetch_cors_304_exempt_from_check() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('http://other.com/notmodified');
            window.__out = r.status;
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "window.__out"), 304.0);
}

/// M138: `navigate` rejects honestly (no navigation
/// fetch), an unknown mode string rejects (WebIDL enum),
/// and an unknown credentials value rejects — all before
/// the hook runs. M151: `no-cors` no longer rejects —
/// same-origin it resolves `basic` (Fetch §4.1 step 12
/// rule 1), and the hook IS called for it.
#[test]
fn fetch_mode_and_credentials_rejections() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            const r = await fetch('/api/data', { mode: 'no-cors' });
            window.__out = r.type + ':' + r.status + ':' + (await r.text());
            try { await fetch('/api/data', { mode: 'navigate' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
            try { await fetch('/api/data', { mode: 'bogus' }); }
            catch (e) { window.__err += '|' + e.name + ':' + e.message; }
            try { await fetch('/api/data', { credentials: 'bogus' }); }
            catch (e) { window.__err += '|' + e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "basic:200:{\"a\":1}");
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:fetch() mode 'navigate' is not supported yet\
         |TypeError:fetch() mode 'bogus' is not supported\
         |TypeError:fetch() credentials 'bogus' is not supported"
    );
    // The no-cors same-origin fetch called the hook once;
    // the three rejections never did.
    assert_eq!(seen.borrow().len(), 1);
    assert_eq!(seen.borrow()[0].0, "http://example.com/api/data");
}

/// M151: cross-origin `mode: 'no-cors'` resolves an opaque
/// filtered response (Fetch §2.2.6) — type `opaque`, status
/// 0, `ok` false, url `""`, empty headers, `text()` `""`,
/// `json()` throws — with NO CORS check at all, so even
/// the no-ACAO `/deny` path resolves opaque. A
/// non-safelisted method rejects at construction, and
/// no-cors + redirect `manual` rejects (Fetch §4.1 step 12
/// rule 5). No preflight OPTIONS is ever sent.
#[test]
fn fetch_no_cors_cross_origin_opaque() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        window.__err = '';
        (async () => {
            const r = await fetch('http://other.com/allow', { mode: 'no-cors' });
            const t = await r.text();
            let j = '';
            try { await r.json(); } catch (e) { j = e.name; }
            window.__out = r.type + ':' + r.status + ':' + r.ok + ':' + r.url + ':' + r.statusText + ':' + t + ':' + j + ':' + r.headers.get('Content-Type');
            const r2 = await fetch('http://other.com/deny', { mode: 'no-cors' });
            window.__out += '|' + r2.type + ':' + r2.status;
            try { await fetch('http://other.com/allow', { method: 'PUT', mode: 'no-cors' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
            try { await fetch('http://other.com/allow', { mode: 'no-cors', redirect: 'manual' }); }
            catch (e) { window.__err += '|' + e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__out"),
        "opaque:0:false::::SyntaxError:null|opaque:0"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:fetch() mode 'no-cors' only allows CORS-safelisted methods\
         |TypeError:fetch() mode 'no-cors' requires redirect mode 'follow'"
    );
    // Two GETs reached the hook, no OPTIONS anywhere.
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2, "two no-cors GETs: {seen:?}");
    assert!(seen.iter().all(|(_, m, _, _)| m == "GET"));
}

/// M151: cross-origin XHR goes through real CORS (XHR
/// §3.5.6 `send()` step 6 — mode `"cors"`). A passing
/// ACAO resolves `load` with the body and CORS-filtered
/// headers (`X-Secret` hidden, `X-Exposed` visible); no
/// ACAO fails exactly like today's rejection (`error`,
/// status 0); a PUT preflights (one OPTIONS) and resolves;
/// `withCredentials` + specific ACAO + ACAC resolves,
/// M208 (A200-H11): an async hook that delays its
/// channel keeps the fetch promise pending across ticks
/// (other JS still runs), and the tick poll settles it
/// when the result arrives. The sync hook must NOT run.
#[test]
fn fetch_async_delayed_channel_settles_on_tick() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    let sender: Rc<
        RefCell<Option<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
    > = Rc::new(RefCell::new(None));
    let sender2 = sender.clone();
    rt.set_async_fetch_hook(Rc::new(move |req: AsyncFetchRequest| {
        assert_eq!(req.url, "http://example.com/api/data");
        assert_eq!(req.method, "GET");
        let (tx, rx) = std::sync::mpsc::channel();
        *sender2.borrow_mut() = Some(tx);
        Some(rx)
    }));
    eval(
        &mut rt,
        r#"
        window.__out = 'pending';
        (async () => {
            const r = await fetch('/api/data');
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
    // A tick with nothing on the channel settles nothing,
    // and unrelated JS evaluates fine meanwhile.
    rt.tick(Instant::now());
    assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
    assert_eq!(eval_str(&mut rt, "'alive'"), "alive");
    sender
        .borrow()
        .as_ref()
        .unwrap()
        .send(Ok(FetchResult {
            status: 200,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: b"{\"a\":1}".to_vec(),
            final_url: "http://example.com/api/data".to_string(),
            redirected: false,
        }))
        .unwrap();
    rt.tick(Instant::now());
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__out"),
        "200:{\"a\":1}"
    );
    assert!(seen.borrow().is_empty(), "sync hook must not run");
}

/// M208: aborting before the async result arrives
/// rejects at the next tick poll with the signal reason;
/// the late result is dropped, never resolves.
#[test]
fn fetch_async_abort_before_settle_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    let sender: Rc<
        RefCell<Option<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
    > = Rc::new(RefCell::new(None));
    let sender2 = sender.clone();
    rt.set_async_fetch_hook(Rc::new(move |_req: AsyncFetchRequest| {
        let (tx, rx) = std::sync::mpsc::channel();
        *sender2.borrow_mut() = Some(tx);
        Some(rx)
    }));
    eval(
        &mut rt,
        r#"
        window.__out = 'pending';
        window.__ctl = new AbortController();
        (async () => {
            try {
                const r = await fetch('/api/data', { signal: window.__ctl.signal });
                window.__out = 'resolved:' + r.status;
            } catch (e) {
                window.__out = 'rejected:' + e.name;
            }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
    eval(&mut rt, "window.__ctl.abort();");
    rt.tick(Instant::now());
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "rejected:AbortError");
    // Late arrival into the dropped receiver: no change.
    let _ = sender.borrow().as_ref().unwrap().send(Ok(FetchResult {
        status: 200,
        headers: vec![],
        body: b"late".to_vec(),
        final_url: "http://example.com/api/data".to_string(),
        redirected: false,
    }));
    rt.tick(Instant::now());
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "rejected:AbortError");
}

/// M208: an async hook returning `None` (host cannot
/// fork) falls back to the synchronous hook exactly as
/// before — same resolution, sync hook saw the call.
#[test]
fn fetch_async_none_falls_back_to_sync_hook() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    rt.set_async_fetch_hook(Rc::new(|_req: AsyncFetchRequest| None));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/data');
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
    assert_eq!(seen.borrow().len(), 1, "sync hook ran once");
}

/// M208: XHR over the async hook — `send()` returns with
/// readyState 1, delivery fires from the tick poll; an
/// `abort()` before arrival bumps the generation and the
/// late result never fires `load`.
#[test]
fn xhr_async_delayed_delivery_and_abort_drops() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    let senders: Rc<
        RefCell<Vec<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
    > = Rc::new(RefCell::new(Vec::new()));
    let senders2 = senders.clone();
    rt.set_async_fetch_hook(Rc::new(move |_req: AsyncFetchRequest| {
        let (tx, rx) = std::sync::mpsc::channel();
        senders2.borrow_mut().push(tx);
        Some(rx)
    }));
    eval(
        &mut rt,
        r#"
        window.__out = 'pending';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
        x.onerror = () => { window.__out = 'error:' + x.status; };
        x.open('GET', '/api/data');
        x.send();
        window.__rs = x.readyState;
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "window.__rs"), 1.0);
    rt.tick(Instant::now());
    assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
    senders.borrow()[0]
        .send(Ok(FetchResult {
            status: 200,
            headers: vec![],
            body: b"xhr-ok".to_vec(),
            final_url: "http://example.com/api/data".to_string(),
            redirected: false,
        }))
        .unwrap();
    rt.tick(Instant::now());
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:xhr-ok");
    // Abort arm: generation bump drops the pending entry.
    eval(
        &mut rt,
        r#"
        window.__out2 = 'pending';
        var y = new XMLHttpRequest();
        y.onload = () => { window.__out2 = 'load'; };
        y.onabort = () => { window.__out2 = 'abort'; };
        y.open('GET', '/api/data');
        y.send();
        y.abort();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out2"), "abort");
    let _ = senders.borrow()[1].send(Ok(FetchResult {
        status: 200,
        headers: vec![],
        body: b"late".to_vec(),
        final_url: "http://example.com/api/data".to_string(),
        redirected: false,
    }));
    rt.tick(Instant::now());
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out2"), "abort");
    assert!(seen.borrow().is_empty(), "sync hook must not run");
}

/// `withCredentials` + ACAO `*` fails (the M138 rule).
#[test]
fn xhr_cross_origin_cors() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    // (a) GET /allow → load, 200, body, filtered headers.
    eval(
        &mut rt,
        r#"
        window.__out = '';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText + ':' + x.getResponseHeader('X-Secret') + ':' + x.getResponseHeader('X-Exposed') + ':' + x.responseURL; };
        x.onerror = () => { window.__out = 'error:' + x.status; };
        x.open('GET', 'http://other.com/allow');
        x.send();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__out"),
        "load:200:ok:null:1:http://other.com/allow"
    );
    // (b) GET /deny (no ACAO) → error, status 0.
    eval(
        &mut rt,
        r#"
        window.__out = '';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status; };
        x.onerror = () => { window.__out = 'error:' + x.status + ':' + x.responseText; };
        x.open('GET', 'http://other.com/deny');
        x.send();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "error:0:");
    // (c) PUT /put → preflight OPTIONS, then load.
    eval(
        &mut rt,
        r#"
        window.__out = '';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
        x.onerror = () => { window.__out = 'error:' + x.status; };
        x.open('PUT', 'http://other.com/put');
        x.send();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:put-ok");
    // (d) withCredentials: /cred resolves, /cred-wild fails.
    eval(
        &mut rt,
        r#"
        window.__out = '';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
        x.onerror = () => { window.__out = 'error:' + x.status; };
        x.open('GET', 'http://other.com/cred');
        x.withCredentials = true;
        x.send();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:ok");
    eval(
        &mut rt,
        r#"
        window.__out = '';
        var x = new XMLHttpRequest();
        x.onload = () => { window.__out = 'load:' + x.status; };
        x.onerror = () => { window.__out = 'error:' + x.status; };
        x.open('GET', 'http://other.com/cred-wild');
        x.withCredentials = true;
        x.send();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "error:0");
    // The hook saw: GET allow, GET deny, OPTIONS put + PUT
    // put, GET cred, GET cred-wild — one OPTIONS total.
    let seen = seen.borrow();
    assert_eq!(
        seen.iter().filter(|(_, m, _, _)| m == "OPTIONS").count(),
        1,
        "one OPTIONS total: {seen:?}"
    );
    assert_eq!(seen.len(), 6, "six hook calls: {seen:?}");
}

/// M140: `fetch()` passes the parsed `init.credentials`
/// mode through the hook — `omit` here (the 4th recorded
/// element of the canned hook's `seen` tuple).
#[test]
fn fetch_binding_passes_omit_to_hook() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/data', { credentials: 'omit' });
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].3, CredentialsMode::Omit);
}

/// M140: `credentials: 'include'` reaches the hook as
/// `Include` (cross-origin `/cred` resolves: specific
/// ACAO + Allow-Credentials).
#[test]
fn fetch_binding_passes_include_to_hook() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('http://other.com/cred', { credentials: 'include' });
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "200:ok");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].3, CredentialsMode::Include);
}

/// M140: the default (`credentials` unset) reaches the hook
/// as `SameOrigin`.
#[test]
fn fetch_binding_passes_same_origin_to_hook() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/data');
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].3, CredentialsMode::SameOrigin);
}

/// M140: a preflight OPTIONS call ALWAYS reaches the hook
/// as `Omit` — even when the main fetch is `include`
/// (the preflight never carries credentials, Fetch §4.6).
/// The main PUT then carries the parsed `Include`.
/// (`/put-cred`: the canned pair whose OPTIONS + PUT both
/// carry the specific origin + Allow-Credentials, so the
/// credentialed PUT resolves.)
#[test]
fn fetch_preflight_passes_omit_to_hook() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('http://other.com/put-cred', {
                method: 'PUT',
                headers: { 'X-Custom': '1' },
                credentials: 'include',
            });
            window.__out = r.status + ':' + (await r.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "200:put-ok");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2, "preflight + main: {seen:?}");
    assert_eq!(seen[0].1, "OPTIONS");
    assert_eq!(seen[0].3, CredentialsMode::Omit);
    assert_eq!(seen[1].1, "PUT");
    assert_eq!(seen[1].3, CredentialsMode::Include);
}

/// M140: XHR passes `Include` when `withCredentials` is
/// true, `SameOrigin` otherwise (the stored flag, mapped
/// at `send()`).
#[test]
fn xhr_passes_include_when_with_credentials() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        const x = new XMLHttpRequest();
        x.open('GET', '/api/data');
        x.withCredentials = true;
        x.send();
        const y = new XMLHttpRequest();
        y.open('GET', '/api/data');
        y.send();
        "#,
    );
    rt.drain_jobs();
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2, "two XHR sends: {seen:?}");
    assert_eq!(seen[0].3, CredentialsMode::Include);
    assert_eq!(seen[1].3, CredentialsMode::SameOrigin);
}

/// M138: a GET (or HEAD) with a body rejects in the init
/// path, before the hook runs.
#[test]
fn fetch_get_with_body_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__err = '';
        (async () => {
            try { await fetch('/api/data', { method: 'GET', body: 'x' }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:fetch() GET/HEAD requests cannot have a body"
    );
    assert!(seen.borrow().is_empty(), "the hook was never called");
}

/// M138: a caller-set `Origin` header is stripped silently
/// (forbidden-header rule) — same-origin the hook sees no
/// `Origin` at all, cross-origin it sees exactly ONE
/// `Origin`, the engine's serialized document origin.
#[test]
fn fetch_cors_forbidden_origin_header_is_stripped() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(cors_canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            await fetch('/api/data', { headers: { 'Origin': 'http://evil.example' } });
            await fetch('http://other.com/allow', { headers: { 'Origin': 'http://evil.example' } });
            window.__out = 'done';
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "done");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2);
    assert!(
        !seen[0].2.iter().any(|(k, _)| k.eq_ignore_ascii_case("origin")),
        "same-origin sees no Origin: {:?}",
        seen[0].2
    );
    let origins: Vec<&(String, String)> = seen[1]
        .2
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("origin"))
        .collect();
    assert_eq!(origins.len(), 1, "exactly one Origin: {:?}", seen[1].2);
    assert_eq!(origins[0].1, "http://example.com");
}

