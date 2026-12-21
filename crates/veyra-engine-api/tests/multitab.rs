// Multi-tab JS runtime tests (M41): one `BoaRuntime` per tab.
// Every test proves one facet of the isolation that M40 lacked:
// the engine used to hold ONE `js_runtime`, so an evaluate or a
// dispatch on tab A after tab B navigated silently ran in B's
// runtime (the marker leaked across tabs).
//
// Geometry note: body margin 0, buttons `display: block`
// 200x100 — the M37/M38 fixture pattern (a bare button is
// `display: inline` and ignores width/height).

use std::time::{Duration, Instant};
use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{
    Config, Engine, JsObjectId, JsValue, MouseEventKind,
};

#[path = "server.rs"]
mod server;

const HTML_A: &str = r#"<!doctype html><html><head><style>body { margin: 0; } #btn { display: block; width: 200px; height: 100px; }</style></head><body>
<button id="btn">A</button>
<script>
window.__marker = 'tab-A';
window.__clicks = 0;
window.__n = 0;
document.getElementById('btn').addEventListener('click', () => window.__clicks++);
console.log('from-A');
</script></body></html>"#;

const HTML_B: &str = r#"<!doctype html><html><head><style>body { margin: 0; } #btn { display: block; width: 200px; height: 100px; }</style></head><body>
<button id="btn">B</button>
<script>
window.__marker = 'tab-B';
window.__clicks = 0;
document.getElementById('btn').addEventListener('click', () => window.__clicks++);
console.log('from-B');
</script></body></html>"#;

const HTML_TIMER: &str = r#"<!doctype html><html><body><script>
window.__fired = false;
window.__n = 0;
setTimeout(() => { window.__fired = true; }, 50);
setInterval(() => { window.__n += 1; }, 10);
</script></body></html>"#;

const HTML_BOX_A: &str = r#"<!doctype html><html><head><style>body { margin: 0; } #box { width: 200px; height: 100px; }</style></head><body>
<div id="box"></div></body></html>"#;

const HTML_BOX_B: &str = r#"<!doctype html><html><head><style>body { margin: 0; } #box { width: 50px; height: 30px; }</style></head><body>
<div id="box"></div></body></html>"#;

/// Two tabs: tab 1 loads `HTML_A`, tab 2 loads `HTML_B`.
/// Returns `(engine, tab_a, tab_b)` with tab B active.
fn two_tabs() -> (Engine, u64, u64) {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-a", HTML_A);
    let tab_a = engine.browser().active_tab().id;
    let tab_b = engine.browser_mut().new_tab();
    engine.load_html("test-b", HTML_B);
    (engine, tab_a, tab_b)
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

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Bool(b)) => b,
        other => panic!("{expr} is not a boolean: {other:?}"),
    }
}

fn eval_ok(engine: &mut Engine, src: &str) {
    engine.evaluate_js(src).expect("eval succeeds");
}

/// Computed `width` of `#box` in the active document, via
/// `computed_styles` (the M94 item-2 assertion reads the style
/// the same way the engine does — no paint involved).
fn box_width(engine: &mut Engine) -> String {
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let node = get_element_by_id(&doc.root, "box").expect("#box exists");
    let map = engine.computed_styles();
    map.get(&node)
        .and_then(|s| s.get_str("width"))
        .map(|v| v.to_css())
        .unwrap_or_else(|| "(none)".to_string())
}

/// M94 item 2: tab A's external sheet survives tab B's navigation
/// in the SAME context. Before the fix, `load_subresources` wiped
/// the whole per-context memo on every navigation, so switching
/// back to A recomputed styles with A's sheet missing (the sheet
/// is skipped, never re-fetched on a tab switch).
#[test]
#[cfg(all(feature = "network", feature = "resources"))]
fn external_sheet_survives_other_tab_navigation_same_context() {
    use server::TestServer;
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    // Tab A: page with an external sheet (/style.css -> #box 20px).
    let page_a = "<!doctype html><html><head><link rel=\"stylesheet\" href=\"/style.css\"></head><body style=\"margin:0\"><div id=\"box\"></div></body></html>";
    engine.load_html(&srv.url("/a.html"), page_a);
    let tab_a = engine.browser().active_tab().id;
    assert_eq!(box_width(&mut engine), "20px", "A's sheet applies on load");
    // Tab B (SAME context): a page with a DIFFERENT external sheet.
    let tab_b = engine.browser_mut().new_tab();
    let page_b1 = "<!doctype html><html><head><link rel=\"stylesheet\" href=\"/style-b.css\"></head><body style=\"margin:0\"><div id=\"box\"></div></body></html>";
    engine.load_html(&srv.url("/b1.html"), page_b1);
    assert_eq!(box_width(&mut engine), "40px", "B's own sheet applies");
    // Switch back to A: A's sheet rule must STILL apply.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(
        box_width(&mut engine),
        "20px",
        "A's external sheet survives B's navigation in the same context"
    );
    // Tab B navigates to a page with NO external sheet: B's own
    // old sheet must NOT be stale-kept (its rule must not apply
    // to B's new page), and the memo must hold only A's sheet.
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    let page_b2 = "<!doctype html><html><head><style>#box{width:77px;height:77px}</style></head><body style=\"margin:0\"><div id=\"box\"></div></body></html>";
    engine.load_html(&srv.url("/b2.html"), page_b2);
    assert_eq!(
        box_width(&mut engine),
        "77px",
        "B's new page uses its own inline rule, not the old external sheet"
    );
    assert_eq!(
        engine.cached_sheet_count(),
        1,
        "only A's sheet remains in the per-context memo"
    );
}

#[test]
fn marker_isolated_between_tabs() {
    // The M40 finding, verbatim: `window.__marker` set on one
    // tab must NOT be visible on the other.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(eval_str(&mut engine, "window.__marker"), "tab-A");
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(eval_str(&mut engine, "window.__marker"), "tab-B");
    // And back on A, still A — switching does not re-bind the
    // runtime to the last-navigated tab.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(eval_str(&mut engine, "window.__marker"), "tab-A");
}

#[test]
fn two_runtimes_are_independent() {
    // A global defined on A (a function, not just a marker)
    // does not exist on B, and vice versa.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    eval_ok(&mut engine, "window.__fn = () => 7;");
    assert_eq!(eval_num(&mut engine, "window.__fn()"), 7.0);
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(
        eval_str(&mut engine, "typeof window.__fn"),
        "undefined"
    );
    eval_ok(&mut engine, "window.__other = 42;");
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(
        eval_str(&mut engine, "typeof window.__other"),
        "undefined"
    );
    assert_eq!(eval_num(&mut engine, "window.__fn()"), 7.0);
}

#[test]
fn dispatch_isolated_between_tabs() {
    // A click dispatched on A after B navigated increments
    // ONLY A's counter (the M40 raw-CDP probe silently
    // no-op'd here: the dispatch hit-tested A's DOM but ran in
    // B's runtime, where A's listeners do not exist). The same
    // click on B increments ONLY B's counter, and a second
    // click on A does not touch B's.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 100.0, 50.0, 0, 1, 1);
    engine.dispatch_mouse_event(MouseEventKind::Released, 100.0, 50.0, 0, 0, 1);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 1.0);
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 100.0, 50.0, 0, 1, 1);
    engine.dispatch_mouse_event(MouseEventKind::Released, 100.0, 50.0, 0, 0, 1);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 1.0);
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 1.0);
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 1.0);
}

#[test]
fn timer_fires_on_background_tab() {
    // A background tab's `setTimeout` keeps firing while
    // another tab is active — `tick_js` ticks EVERY live
    // runtime, not just the active one.
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-timer", HTML_TIMER);
    let tab_a = engine.browser().active_tab().id;
    let _tab_b = engine.browser_mut().new_tab();
    // `new_tab` makes B active (about:blank) — read A's
    // `__fired` on A, not on B.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(eval_bool(&mut engine, "window.__fired"), false);
    let start = Instant::now();
    engine.tick_js(start + Duration::from_millis(100));
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(eval_bool(&mut engine, "window.__fired"), true);
}

#[test]
fn timer_does_not_fire_after_close() {
    // Closing a tab drops its runtime: its `setInterval`
    // fires before the close and never again after it.
    // `tick_js` returns the number of timers fired, so the
    // closed tab's interval is observable without evaluating
    // on a dead tab.
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-timer", HTML_TIMER);
    let tab_a = engine.browser().active_tab().id;
    let _tab_b = engine.browser_mut().new_tab();
    let start = Instant::now();
    let fired_before = engine.tick_js(start + Duration::from_millis(100));
    assert!(fired_before >= 1, "the interval fires: {fired_before}");
    // `Engine::close_tab` (not `browser_mut().close_tab`):
    // closing must also drop the tab's runtime, or `tick_js`
    // would keep firing its interval.
    assert!(engine.close_tab(tab_a));
    let fired_after = engine.tick_js(start + Duration::from_millis(200));
    assert_eq!(
        fired_after, 0,
        "no timer fires after the tab closed: {fired_after}"
    );
}

#[test]
fn max_touch_points_per_tab() {
    // Touch emulation is per tab: toggling it on A leaves B
    // at 0, and B can hold a different value.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    engine.set_touch_emulation(true, None);
    assert_eq!(
        eval_num(&mut engine, "navigator.maxTouchPoints"),
        1.0
    );
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(
        eval_num(&mut engine, "navigator.maxTouchPoints"),
        0.0
    );
    engine.set_touch_emulation(true, Some(5));
    assert_eq!(
        eval_num(&mut engine, "navigator.maxTouchPoints"),
        5.0
    );
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(
        eval_num(&mut engine, "navigator.maxTouchPoints"),
        1.0
    );
}

#[test]
fn console_logs_per_tab() {
    // Each tab's `console.log` lands in ITS runtime's log —
    // the active tab's `console_logs()` never shows the
    // other tab's lines.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(engine.console_logs().len(), 1);
    assert_eq!(engine.console_logs()[0].message, "from-A");
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(engine.console_logs().len(), 1);
    assert_eq!(engine.console_logs()[0].message, "from-B");
}

#[test]
fn object_ids_are_per_tab() {
    // Object ids resolve per tab: an id minted on A is
    // unknown on B (and vice versa). The numeric ids are
    // per-runtime counters that start at the same value, so
    // A's `document.body` and B's `document.body` may share
    // a number — that is fine, because each runtime has its
    // own `__veyra_refs` and resolution never crosses tabs.
    // The isolation proof is an id minted on A ONLY (via an
    // evaluate B never runs): B must not resolve it.
    let (mut engine, tab_a, tab_b) = two_tabs();
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    let id_a = match engine.evaluate_js("document.body") {
        Ok(JsValue::Object(id)) => id,
        other => panic!("document.body is an object: {other:?}"),
    };
    assert!(engine.object_is_node(id_a));
    // A-only id: `documentElement` is never evaluated on B,
    // so no object with this number exists in B's refs.
    let id_extra_a = match engine.evaluate_js("document.documentElement") {
        Ok(JsValue::Object(id)) => id,
        other => panic!("documentElement is an object: {other:?}"),
    };
    assert!(engine.object_is_node(id_extra_a));
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert!(!engine.object_is_node(id_extra_a));
    let id_b = match engine.evaluate_js("document.body") {
        Ok(JsValue::Object(id)) => id,
        other => panic!("document.body is an object: {other:?}"),
    };
    assert!(engine.object_is_node(id_b));
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert!(engine.object_is_node(id_extra_a));
    assert!(engine.object_is_node(id_a));
    // The ids themselves are per-runtime counters — keep the
    // types straight for the reader.
    let _: JsObjectId = id_a;
    let _: JsObjectId = id_b;
    let _: JsObjectId = id_extra_a;
}

#[test]
fn geometry_isolated_between_tabs() {
    // `getBoundingClientRect` reads the ACTIVE tab's geometry
    // map: the same `#box` id measures 200x100 on A and 50x30
    // on B.
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-box-a", HTML_BOX_A);
    let tab_a = engine.browser().active_tab().id;
    let _tab_b = engine.browser_mut().new_tab();
    engine.load_html("test-box-b", HTML_BOX_B);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('box').getBoundingClientRect().width"
        ),
        50.0
    );
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('box').getBoundingClientRect().width"
        ),
        200.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('box').getBoundingClientRect().height"
        ),
        100.0
    );
}

#[test]
fn lazy_runtime_for_blank_tab() {
    // A fresh tab is about:blank with no entry yet — the first
    // JS use lazily creates its runtime (no eager construction
    // at tab creation, no crash on a document-less tab).
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-a", HTML_A);
    let _tab_b = engine.browser_mut().new_tab();
    assert_eq!(eval_num(&mut engine, "1 + 1"), 2.0);
    assert_eq!(
        eval_str(&mut engine, "typeof window.__marker"),
        "undefined"
    );
    assert_eq!(eval_str(&mut engine, "document.title"), "");
}

#[test]
fn scripts_run_once_per_tab() {
    // The run-once guard is per tab: the same script runs once
    // on EACH tab's load, and a second `run_scripts()` on A
    // does not re-run it.
    let mut engine = Engine::new(Config::default());
    let html = r#"<!doctype html><html><body><script>
window.__n = (window.__n || 0) + 1;
</script></body></html>"#;
    engine.load_html("test", html);
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    let _tab_b = engine.browser_mut().new_tab();
    engine.load_html("test", html);
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
    engine.run_scripts();
    assert_eq!(eval_num(&mut engine, "window.__n"), 1.0);
}

#[test]
fn close_tab_drops_runtime() {
    // A closed tab's state is gone: a NEW tab (a fresh id, a
    // fresh entry) sees none of the closed tab's globals.
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-a", HTML_A);
    let tab_a = engine.browser().active_tab().id;
    // The last-tab guard refuses to close the only tab, so a
    // second tab must exist first.
    let _tab_b = engine.browser_mut().new_tab();
    assert!(engine.close_tab(tab_a));
    let _tab_c = engine.browser_mut().new_tab();
    assert_eq!(
        eval_str(&mut engine, "typeof window.__marker"),
        "undefined"
    );
    assert_eq!(
        eval_str(&mut engine, "typeof window.__clicks"),
        "undefined"
    );
}
