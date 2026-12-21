//! Sandbox runtimes (M111): one shared document, one Boa global
//! per realm.
//!
//! 1. A title set via a sandbox runtime reads back via the main
//!    runtime (and vice versa) — the DOM is shared.
//! 2. Globals are isolated: a sandbox global is `undefined` in
//!    the main realm and in every other sandbox.
//! 3. Wrapper identity: `document.body === document.body`
//!    within each realm; the two realms' wrappers are different
//!    objects (different handle ids) that resolve to the SAME
//!    BiDi `sharedId`.
//! 4. The release trap: releasing the main runtime's document
//!    while a sandbox runtime lives does NOT nuke the shared
//!    document — the sandbox still reads it.
//! 5. `document.readyState` / `window.history.length` read the
//!    same from both runtimes (shared state, set via the engine
//!    setters on the main runtime).

#![cfg(feature = "js")]

use veyra_engine_api::{parse_document, BoaRuntime, Config, Engine, JsValue};

const HTML: &str =
    "<!DOCTYPE html><html><head><title>t</title></head><body><div id=\"x\">x</div></body></html>";

fn engine() -> Engine {
    Engine::new(Config::default())
}

fn tab_id(engine: &Engine) -> u64 {
    engine.browser().active_tab().id
}

fn loaded() -> Engine {
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML);
    engine
}

fn eval(engine: &mut Engine, src: &str) -> JsValue {
    engine.evaluate_js(src).unwrap_or_else(|e| panic!("{src} failed: {e:?}"))
}

fn eval_in(engine: &mut Engine, src: &str, sandbox: &str) -> JsValue {
    engine
        .evaluate_js_in_realm(src, Some(sandbox))
        .unwrap_or_else(|e| panic!("{src} in sandbox {sandbox} failed: {e:?}"))
}

fn eval_str(engine: &mut Engine, src: &str) -> String {
    match eval(engine, src) {
        JsValue::String(s) => s,
        other => panic!("{src} is not a string: {other:?}"),
    }
}

fn eval_str_in(engine: &mut Engine, src: &str, sandbox: &str) -> String {
    match eval_in(engine, src, sandbox) {
        JsValue::String(s) => s,
        other => panic!("{src} in sandbox {sandbox} is not a string: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, src: &str) -> f64 {
    match eval(engine, src) {
        JsValue::Number(n) => n,
        other => panic!("{src} is not a number: {other:?}"),
    }
}

fn eval_num_in(engine: &mut Engine, src: &str, sandbox: &str) -> f64 {
    match eval_in(engine, src, sandbox) {
        JsValue::Number(n) => n,
        other => panic!("{src} in sandbox {sandbox} is not a number: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, src: &str) -> bool {
    match eval(engine, src) {
        JsValue::Bool(b) => b,
        other => panic!("{src} is not a boolean: {other:?}"),
    }
}

fn eval_bool_in(engine: &mut Engine, src: &str, sandbox: &str) -> bool {
    match eval_in(engine, src, sandbox) {
        JsValue::Bool(b) => b,
        other => panic!("{src} in sandbox {sandbox} is not a boolean: {other:?}"),
    }
}

fn is_undefined(engine: &mut Engine, src: &str) -> bool {
    matches!(eval(engine, src), JsValue::Undefined)
}

fn is_undefined_in(engine: &mut Engine, src: &str, sandbox: &str) -> bool {
    matches!(eval_in(engine, src, sandbox), JsValue::Undefined)
}

#[test]
fn sandbox_title_mutation_visible_from_main() {
    let mut engine = loaded();
    eval_in(&mut engine, "document.title = 'from-sandbox'", "iso");
    assert_eq!(eval_str(&mut engine, "document.title"), "from-sandbox");
    eval(&mut engine, "document.title = 'from-main'");
    assert_eq!(
        eval_str_in(&mut engine, "document.title", "iso"),
        "from-main"
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_globals_isolated() {
    let mut engine = loaded();
    eval(&mut engine, "window.__main = 1");
    eval_in(&mut engine, "window.__iso = 2", "iso");
    eval_in(&mut engine, "window.__iso2 = 3", "iso2");
    assert!(is_undefined(&mut engine, "window.__iso"));
    assert!(is_undefined(&mut engine, "window.__iso2"));
    assert!(is_undefined_in(&mut engine, "window.__main", "iso"));
    assert!(is_undefined_in(&mut engine, "window.__iso2", "iso"));
    assert!(is_undefined_in(&mut engine, "window.__iso", "iso2"));
    assert!(is_undefined_in(&mut engine, "window.__main", "iso2"));
    assert_eq!(eval_num(&mut engine, "window.__main"), 1.0);
    assert_eq!(eval_num_in(&mut engine, "window.__iso", "iso"), 2.0);
    assert_eq!(eval_num_in(&mut engine, "window.__iso2", "iso2"), 3.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn wrapper_identity_within_and_across_realms() {
    let mut engine = loaded();
    assert!(eval_bool(&mut engine, "document.body === document.body"));
    assert!(eval_bool_in(
        &mut engine,
        "document.body === document.body",
        "iso"
    ));
    // The two realms' wrappers are DIFFERENT objects (different
    // handle ids — per-realm refs) for the same node.
    let tab = tab_id(&engine);
    let main_id = match eval(&mut engine, "document.body") {
        JsValue::Object(id) => id,
        other => panic!("main document.body is not an object: {other:?}"),
    };
    let iso_id = match eval_in(&mut engine, "document.body", "iso") {
        JsValue::Object(id) => id,
        other => panic!("sandbox document.body is not an object: {other:?}"),
    };
    assert_ne!(main_id, iso_id);
    // ... but both resolve to the SAME BiDi sharedId (the node
    // store lives in `TabJs`, not in a runtime). Each handle
    // resolves in its OWN realm — the main-realm accessor
    // honestly returns `None` for the foreign handle (it is not
    // a node wrapper in the main realm's refs).
    let main_node = engine
        .bidi_node_for_object(tab, main_id)
        .expect("main body is a node");
    assert!(engine.bidi_node_for_object(tab, iso_id).is_none());
    let iso_node = engine
        .bidi_node_for_object_in_realm(tab, iso_id, Some("iso"))
        .expect("sandbox body is a node in its own realm");
    assert_eq!(iso_node.get("sharedId"), main_node.get("sharedId"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn release_main_runtime_keeps_shared_doc_for_sandbox() {
    let doc = parse_document(HTML).document;
    let mut main = BoaRuntime::new(&doc).expect("main runtime builds");
    let mut sandbox =
        BoaRuntime::new_sandbox(&main.shared_doc()).expect("sandbox runtime builds");
    assert_eq!(
        sandbox.eval("document.title", "<test>").unwrap(),
        JsValue::String("t".to_string())
    );
    // Release ONLY the main runtime's document state.
    main.release_document();
    // The shared document survives: the sandbox still reads it,
    // and its own globals survived the main release too.
    assert_eq!(
        sandbox.eval("document.title", "<test>").unwrap(),
        JsValue::String("t".to_string())
    );
    sandbox.eval("window.__s = 5", "<test>").unwrap();
    assert_eq!(
        sandbox.eval("window.__s", "<test>").unwrap(),
        JsValue::Number(5.0)
    );
}

#[test]
fn shared_ready_state_and_history_length() {
    let mut engine = loaded();
    assert_eq!(
        eval_str_in(&mut engine, "document.readyState", "iso"),
        "complete"
    );
    assert_eq!(
        eval_str(&mut engine, "document.readyState"),
        "complete"
    );
    let main_len = eval_num(&mut engine, "window.history.length");
    let iso_len = eval_num_in(&mut engine, "window.history.length", "iso");
    assert_eq!(main_len, iso_len);
    assert!(main_len >= 1.0);
    assert!(engine.script_errors().is_empty());
}

const HTML_SELECT: &str = "<!DOCTYPE html><html><head><title>t</title></head><body><select id=\"sel\" onchange=\"window.__log.push('change:' + this.value)\"><option value=\"a\">A</option><option value=\"b\">B</option></select></body></html>";

const HTML_CLICK: &str = "<!DOCTYPE html><html><head><title>Defer Fixture</title></head><body><button id=\"b\" onclick=\"document.title='handled'\">B</button><button id=\"c\">C</button><button id=\"d\" onclick=\"window.__n = (window.__n || 0) + 1\">D</button></body></html>";

#[test]
fn sandbox_dispatch_runs_inline_handler_in_main() {
    // M111 §2.9: `page.select` dispatches `change` from Puppeteer's
    // internal sandbox realm; the inline `onchange` handler belongs
    // to the element's node document, so it must run against the
    // MAIN global — `window.__log` (set by a main evaluate) is
    // `undefined` in the sandbox, and a sandbox-compiled handler
    // would throw there instead of logging. The engine drain replays
    // the dispatch in main after the sandbox eval, so the log is
    // updated by the time the next evaluate reads it.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_SELECT);
    eval(&mut engine, "window.__log = [];");
    eval_in(
        &mut engine,
        "document.getElementById('sel').dispatchEvent(new Event('change', {bubbles: true}));",
        "iso",
    );
    assert_eq!(eval_str(&mut engine, "window.__log.join(',')"), "change:a");
    // A second dispatch runs the handler exactly once more — the
    // drain must not double-run it (one entry per dispatch).
    eval_in(
        &mut engine,
        "document.getElementById('sel').dispatchEvent(new Event('change', {bubbles: true}));",
        "iso",
    );
    assert_eq!(
        eval_str(&mut engine, "window.__log.join(',')"),
        "change:a,change:a"
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_mutation_observer_sees_main_mutations() {
    // M111 §2.9: `waitForSelector` runs its MutationObserver in
    // Puppeteer's internal sandbox realm; a node appended by a
    // main-realm script must still notify it. Mutations go to the
    // shared log; every runtime's `tick()` drains the log into ITS
    // observers, and the delivery job runs at the end of the same
    // tick (main ticks first, then the sandbox, in one pass).
    use std::time::{Duration, Instant};
    let mut engine = loaded();
    eval_in(
        &mut engine,
        "window.__seen = []; new MutationObserver((recs) => { for (const r of recs) window.__seen.push(r.type + ':' + r.addedNodes.length); }).observe(document.body, {childList: true, subtree: true});",
        "iso",
    );
    eval(
        &mut engine,
        "const d = document.createElement('div'); d.id = 'late'; document.body.appendChild(d);",
    );
    engine.tick_js(Instant::now() + Duration::from_millis(100));
    assert_eq!(
        eval_str_in(&mut engine, "window.__seen.join(',')", "iso"),
        "childList:1"
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_await_resolves_on_main_timer() {
    // M111 §2.9: the WaitTask shape — a promise awaited in a
    // sandbox realm that resolves only when a MAIN-realm timer
    // mutates the DOM (the isolated MutationObserver fires on the
    // shared log). The old blocking await pumped only the
    // awaiting runtime's tick, so the main timer starved and the
    // await never settled; the engine-driven await ticks ALL
    // runtimes each round.
    use std::time::Duration;
    let mut engine = loaded();
    eval(
        &mut engine,
        "setTimeout(() => { const d = document.createElement('div'); d.id = 'late'; document.body.appendChild(d); }, 50);",
    );
    let v = engine
        .evaluate_js_awaited_in_realm(
            "new Promise((resolve) => { new MutationObserver(() => resolve('found')).observe(document.body, {childList: true, subtree: true}); })",
            Some(Duration::from_secs(10)),
            Some("iso"),
        )
        .unwrap_or_else(|e| panic!("sandbox await failed: {e:?}"));
    assert_eq!(v, JsValue::String("found".to_string()));
    assert!(engine.script_errors().is_empty());
}

const HTML_NESTED: &str = "<!DOCTYPE html><html><head><title>t</title></head><body><div id=\"g\"><div id=\"p\"><button id=\"c\">C</button></div></div><div id=\"flag\"></div></body></html>";

const HTML_CHECK: &str = "<!DOCTYPE html><html><head><title>t</title></head><body><input type=\"checkbox\" id=\"cb\"><input type=\"checkbox\" id=\"cb2\"></body></html>";

const HTML_ORDER: &str = "<!DOCTYPE html><html><head><title>t</title></head><body><button id=\"o\">O</button></body></html>";

#[test]
fn sandbox_click_runs_inline_handler_in_main_synchronously() {
    // M121 (M112 precedent — the expectation was wrong, not the
    // engine): the deferred drain is DELETED; the merged walk runs
    // the main realm's inline handler SYNCHRONOUSLY inside the
    // sandbox walk, so the title read INSIDE the sandbox evaluate
    // already shows 'handled' (before M121 it showed the fixture
    // title there and only the next main evaluate saw it).
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_CLICK);
    let inside = eval_in(
        &mut engine,
        "document.getElementById('b').click(); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("handled".to_string()));
    assert_eq!(eval_str(&mut engine, "document.title"), "handled");
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_click_exactly_once_over_two_clicks() {
    // M112 §2.2, updated M121: the drain is DELETED — the merged
    // walk runs the counting handler synchronously in main during
    // the sandbox walk, and a main dispatch has no peer (its
    // `merged_peer` is None), so the merge can never re-enter
    // itself. Two sandbox clicks run the counting handler exactly
    // twice — not three or four times.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_CLICK);
    eval(&mut engine, "window.__n = 0;");
    eval_in(
        &mut engine,
        "document.getElementById('d').click();",
        "iso",
    );
    eval_in(
        &mut engine,
        "document.getElementById('d').click();",
        "iso",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    // A second main read sees nothing new: still exactly 2.
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_click_main_listener_fires_synchronously() {
    // M121 (M112 precedent): the deferred drain is DELETED — the
    // merged walk runs the main `addEventListener` SYNCHRONOUSLY
    // inside the sandbox walk, so the shared-DOM title read INSIDE
    // the sandbox evaluate already shows 'fired-1' (before M121
    // it showed the fixture title there; the M112 deviation note
    // about the drain replay is now history).
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_CLICK);
    eval(
        &mut engine,
        "window.__n = 0; document.getElementById('c').addEventListener('click', () => { window.__n += 1; document.title = 'fired-' + window.__n; });",
    );
    let inside = eval_in(
        &mut engine,
        "document.getElementById('c').click(); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("fired-1".to_string()));
    assert_eq!(eval_str(&mut engine, "document.title"), "fired-1");
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_window_dispatch_runs_main_listener_synchronously() {
    // M121 (mirror of the M112 test correction): the deferred
    // drain is DELETED — the merged window walk runs the main
    // window listener SYNCHRONOUSLY inside the sandbox evaluate,
    // so the shared-DOM title read INSIDE already shows 'msg-1'.
    // Event type 'message': 'ping' has no `window.onping` IDL
    // (not one of the 94 M101 names), so the gate and these tests
    // use 'message' / `onmessage` instead (see eval §2).
    let mut engine = loaded();
    eval(
        &mut engine,
        "window.__n = 0; window.addEventListener('message', () => { window.__n += 1; document.title = 'msg-' + window.__n; });",
    );
    let inside = eval_in(
        &mut engine,
        "window.dispatchEvent(new Event('message')); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("msg-1".to_string()));
    assert_eq!(eval_str(&mut engine, "document.title"), "msg-1");
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_window_dispatch_exactly_once_over_two_dispatches() {
    // M113 (mirror of M112 test 10), updated M121: two window
    // dispatches run the main listener exactly twice — the merged
    // window walk runs it synchronously in main during the sandbox
    // walk, and a main dispatch has no peer, so the merge can never
    // re-enter itself. A second main read sees nothing new.
    let mut engine = loaded();
    eval(
        &mut engine,
        "window.__n = 0; window.addEventListener('message', () => { window.__n += 1; });",
    );
    eval_in(
        &mut engine,
        "window.dispatchEvent(new Event('message'));",
        "iso",
    );
    eval_in(
        &mut engine,
        "window.dispatchEvent(new Event('message'));",
        "iso",
    );
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    // A second main read sees nothing new: still exactly 2.
    assert_eq!(eval_num(&mut engine, "window.__n"), 2.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_window_dispatch_runs_sandbox_listener_synchronously() {
    // M113: the sandbox walk runs the sandbox's OWN window
    // listeners immediately — isolation means a sandbox dispatch
    // is visible to the sandbox itself, synchronously.
    let mut engine = loaded();
    let inside = eval_in(
        &mut engine,
        "window.__self = 0; window.addEventListener('message', () => { window.__self += 1; }); window.dispatchEvent(new Event('message')); window.__self",
        "iso",
    );
    assert_eq!(inside, JsValue::Number(1.0));
    // And the main realm never saw the sandbox's listener.
    assert!(is_undefined(&mut engine, "window.__self"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_window_dispatch_runs_main_onmessage_synchronously() {
    // M121 (M113 precedent): the deferred drain is DELETED — the
    // merged window walk runs the main `window.onmessage` IDL
    // handler (a `window_listeners` entry since M101)
    // SYNCHRONOUSLY inside the sandbox evaluate, so the title read
    // INSIDE already shows 'on-1'.
    let mut engine = loaded();
    eval(
        &mut engine,
        "window.__on = 0; window.onmessage = () => { window.__on += 1; document.title = 'on-' + window.__on; };",
    );
    let inside = eval_in(
        &mut engine,
        "window.dispatchEvent(new Event('message')); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("on-1".to_string()));
    assert_eq!(eval_str(&mut engine, "document.title"), "on-1");
    assert_eq!(eval_num(&mut engine, "window.__on"), 1.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_stop_propagation_stops_sandbox_bubble() {
    // M121 §2.2 / §3.2: a main bubble listener on #p calls
    // `stopPropagation()`; the sandbox bubble listener on the
    // HIGHER ancestor #g must NOT run — the merged walk reads the
    // shared `EventState` after each phase, so the main stop ends
    // the sandbox walk mid-walk. The sandbox listener writes to
    // shared DOM (#flag), so its (non-)run is observable from main.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_NESTED);
    eval(
        &mut engine,
        "window.__stop = 0; document.getElementById('p').addEventListener('click', (e) => { window.__stop += 1; e.stopPropagation(); }, false);",
    );
    let inside = eval_in(
        &mut engine,
        "document.getElementById('g').addEventListener('click', () => { document.getElementById('flag').textContent = 'high-ran'; }, false); document.getElementById('c').click(); document.getElementById('flag').textContent",
        "iso",
    );
    assert_eq!(inside, JsValue::String(String::new()));
    assert_eq!(eval_num(&mut engine, "window.__stop"), 1.0);
    assert_eq!(
        eval_str(&mut engine, "document.getElementById('flag').textContent"),
        ""
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_prevent_default_flips_return_and_suppresses_default() {
    // M121 §2.3 / §3.2: a main target listener on #cb calls
    // `preventDefault()`; the sandbox `dispatchEvent` must return
    // `false` AND the checkbox-toggle default action must be
    // suppressed — the merged `finish` consults the shared
    // `EventState`, and the default action consults that return
    // exactly once. Control (#cb2, no preventDefault): return
    // `true`, toggles exactly once per dispatch.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_CHECK);
    eval(
        &mut engine,
        "window.__prev = 0; document.getElementById('cb').addEventListener('click', (e) => { window.__prev += 1; e.preventDefault(); }, false);",
    );
    let inside = eval_in(
        &mut engine,
        "const cb = document.getElementById('cb'); const r = cb.dispatchEvent(new Event('click', {cancelable: true})); r + '|' + cb.checked",
        "iso",
    );
    assert_eq!(inside, JsValue::String("false|false".to_string()));
    assert_eq!(eval_num(&mut engine, "window.__prev"), 1.0);
    let control = eval_in(
        &mut engine,
        "const c = document.getElementById('cb2'); const a = c.dispatchEvent(new Event('click', {cancelable: true})); const first = c.checked; const b = c.dispatchEvent(new Event('click', {cancelable: true})); a + '|' + first + '|' + b + '|' + c.checked",
        "iso",
    );
    assert_eq!(
        control,
        JsValue::String("true|true|true|false".to_string())
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_main_listener_order_sandbox_before_main() {
    // M121 §3.2 order decision (a): Veyra-defined sandbox-first
    // per node/phase. The main listener on #o was registered
    // FIRST (before the sandbox listener below), so registration
    // order would put it first — the merged walk runs it second.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_ORDER);
    eval(
        &mut engine,
        "document.getElementById('o').addEventListener('click', () => { document.title += '|main'; });",
    );
    let inside = eval_in(
        &mut engine,
        "document.title = 't'; document.getElementById('o').addEventListener('click', () => { document.title += '|sb'; }); document.getElementById('o').click(); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("t|sb|main".to_string()));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_once_main_listener_fires_once_over_two_dispatches() {
    // M121 §4.3: a `once` main listener must fire exactly once
    // even though two runtimes touch the walk — the removal happens
    // from the main list in the merged main phase.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_CLICK);
    eval(
        &mut engine,
        "window.__once = 0; document.getElementById('c').addEventListener('click', () => { window.__once += 1; }, { once: true });",
    );
    eval_in(
        &mut engine,
        "document.getElementById('c').click(); document.getElementById('c').click();",
        "iso",
    );
    assert_eq!(eval_num(&mut engine, "window.__once"), 1.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_idl_onclick_fires_synchronously() {
    // M121 §2.1 (CLOSED-BY-PROBE): an IDL-set `onclick` with NO
    // content attribute on the element fires synchronously inside
    // the sandbox evaluate through the merged walk — the M112
    // full-walk drain replay already covered it deferred, so no
    // separate fix was built; this test pins the synchronous
    // behavior.
    let mut engine = engine();
    engine.load_html("http://127.0.0.1/page.html", HTML_ORDER);
    assert!(eval_bool_in(
        &mut engine,
        "document.getElementById('o').getAttribute('onclick') === null",
        "iso"
    ));
    eval(
        &mut engine,
        "document.getElementById('o').onclick = () => { document.title = 'idl-fired'; };",
    );
    let inside = eval_in(
        &mut engine,
        "document.getElementById('o').click(); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("idl-fired".to_string()));
    assert_eq!(eval_str(&mut engine, "document.title"), "idl-fired");
    assert!(engine.script_errors().is_empty());
}

#[test]
fn sandbox_window_dispatch_order_sandbox_before_main() {
    // M121 §3.2 order decision (a), window path: the main window
    // listener was registered FIRST; the merged window walk still
    // runs the sandbox listener first.
    let mut engine = loaded();
    eval(
        &mut engine,
        "window.addEventListener('message', () => { document.title += '|main'; });",
    );
    let inside = eval_in(
        &mut engine,
        "document.title = 't'; window.addEventListener('message', () => { document.title += '|sb'; }); window.dispatchEvent(new Event('message')); document.title",
        "iso",
    );
    assert_eq!(inside, JsValue::String("t|sb|main".to_string()));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn ensure_sandbox_runtime_creation_time_reported() {
    // M116: time `ensure_sandbox_runtime` in isolation. The
    // duration is REPORTED (stderr, visible with --nocapture),
    // never gated on an absolute number — the machine varies.
    // First call creates the runtime; second call is a no-op.
    let mut engine = loaded();
    let id = tab_id(&engine);
    let t0 = std::time::Instant::now();
    engine.ensure_sandbox_runtime(id, "iso").unwrap();
    let create_ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!("[m116] ensure_sandbox_runtime first create: {create_ms:.1} ms");
    let t1 = std::time::Instant::now();
    engine.ensure_sandbox_runtime(id, "iso").unwrap();
    let noop_ms = t1.elapsed().as_secs_f64() * 1000.0;
    eprintln!("[m116] ensure_sandbox_runtime second call (no-op): {noop_ms:.3} ms");
    assert!(engine.script_errors().is_empty());
}

#[test]
fn navigation_releases_sandbox_runtime() {
    // M116: a navigation drops the sandbox runtime — the same
    // sandbox name starts with a FRESH global afterwards (the
    // M107 "same ids, new origin" contract at engine level).
    let mut engine = loaded();
    eval_in(&mut engine, "window.__iso = 1", "iso");
    assert_eq!(eval_num_in(&mut engine, "window.__iso", "iso"), 1.0);
    engine.load_html("http://127.0.0.1/page2.html", HTML);
    assert!(is_undefined_in(&mut engine, "window.__iso", "iso"));
    // And the sandbox still works on the new document.
    eval_in(&mut engine, "window.__iso = 2", "iso");
    assert_eq!(eval_num_in(&mut engine, "window.__iso", "iso"), 2.0);
    assert!(engine.script_errors().is_empty());
}
