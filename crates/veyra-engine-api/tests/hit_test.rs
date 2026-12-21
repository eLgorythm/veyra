// Hit-testing + `Engine::dispatch_mouse_event` tests (M37).
//
// The geometry is hand-computed from the fixture: `body`
// margin 0, `#btn` a 200×100 block at (0, 0), `#inner` a
// 50×20 block at (0, 0) inside it. `element_from_point` /
// `elements_from_point` exercise the real `dom::hit_test`
// over the engine's geometry map (the JS binding tests use a
// hand-rolled hook instead).

use veyra_engine_api::{Config, Engine, JsValue, MouseEventKind};

const HTML: &str = r#"<!doctype html><html><head><style>
body { margin: 0; }
#btn { display: block; width: 200px; height: 100px; }
#btn span { display: block; width: 50px; height: 20px; }
</style></head><body>
<button id="btn"><span id="inner">x</span></button>
<script>
window.__clicks = 0; window.__dbl = 0; window.__moves = 0; window.__downs = 0;
const btn = document.getElementById('btn');
btn.addEventListener('click', () => { window.__clicks += 1; });
btn.addEventListener('dblclick', () => { window.__dbl += 1; });
btn.addEventListener('mousemove', () => { window.__moves += 1; });
btn.addEventListener('mousedown', () => { window.__downs += 1; });
</script>
</body></html>"#;

fn engine_with() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", HTML);
    engine
}

fn tag_of(engine: &mut Engine, x: f64, y: f64) -> Option<String> {
    engine
        .element_from_point(x, y)
        .and_then(|n| n.borrow().tag_name().map(str::to_string))
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

#[cfg(feature = "js")]
fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

// M126 fixture: five focusable/unfocusable targets stacked
// as 200×30 blocks from y=0 — #a input (0–30), #b input
// (30–60), #btn button (60–90), #dis disabled input
// (90–120), #plain div (120–150). The #a mousedown listener
// cancels the event while `window.__block` is set.
#[cfg(feature = "js")]
const FOCUS_HTML: &str = r#"<!doctype html><html><head><style>
body { margin: 0; }
#a, #b, #btn, #dis, #plain { display: block; width: 200px; height: 30px; }
</style></head><body>
<input id="a" type="text">
<input id="b" type="text">
<button id="btn">Go</button>
<input id="dis" type="text" disabled>
<div id="plain">plain text</div>
<script>
window.__block = false;
window.__c = {};
for (const id of ['a', 'b', 'btn', 'dis', 'plain']) {
  const el = document.getElementById(id);
  window.__c[id] = { focus: 0, focusin: 0, focusout: 0, blur: 0 };
  for (const t of ['focus', 'focusin', 'focusout', 'blur']) {
    el.addEventListener(t, () => { window.__c[id][t]++; });
  }
}
document.getElementById('a').addEventListener('mousedown', (e) => {
  if (window.__block) e.preventDefault();
});
</script>
</body></html>"#;

#[cfg(feature = "js")]
fn focus_engine_with() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", FOCUS_HTML);
    engine
}

#[cfg(feature = "js")]
fn active_id(engine: &mut Engine) -> String {
    eval_str(engine, "document.activeElement.id")
}

#[cfg(feature = "js")]
fn active_tag(engine: &mut Engine) -> String {
    eval_str(engine, "document.activeElement.tagName")
}

#[cfg(feature = "js")]
fn focus_count(engine: &mut Engine, id: &str, event: &str) -> f64 {
    eval_num(engine, &format!("window.__c['{id}']['{event}']"))
}

// M126 §3 — a Press focuses the hit target when it is
// focusable: input, then click-away to the second input
// (blur on the first), then the button. Focus fires
// synchronously inside `dispatch_mouse_event`.
#[test]
#[cfg(feature = "js")]
fn dispatch_mouse_press_focuses_hit_target() {
    let mut engine = focus_engine_with();
    assert_eq!(active_tag(&mut engine), "BODY");
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 15.0, 0, 1, 1);
    assert_eq!(active_id(&mut engine), "a");
    assert_eq!(focus_count(&mut engine, "a", "focus"), 1.0);
    assert_eq!(focus_count(&mut engine, "a", "focusin"), 1.0);
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 45.0, 0, 1, 1);
    assert_eq!(active_id(&mut engine), "b");
    assert_eq!(focus_count(&mut engine, "a", "focusout"), 1.0);
    assert_eq!(focus_count(&mut engine, "a", "blur"), 1.0);
    assert_eq!(focus_count(&mut engine, "b", "focus"), 1.0);
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 75.0, 0, 1, 1);
    assert_eq!(active_id(&mut engine), "btn");
    assert_eq!(focus_count(&mut engine, "btn", "focus"), 1.0);
}

// M126 §3 — a Press on a non-focusable target (plain div)
// or a disabled input leaves the focus where it was.
#[test]
#[cfg(feature = "js")]
fn dispatch_mouse_press_skips_unfocusable() {
    let mut engine = focus_engine_with();
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 135.0, 0, 1, 1);
    assert_eq!(active_tag(&mut engine), "BODY");
    assert_eq!(focus_count(&mut engine, "plain", "focus"), 0.0);
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 105.0, 0, 1, 1);
    assert_eq!(active_tag(&mut engine), "BODY");
    assert_eq!(focus_count(&mut engine, "dis", "focus"), 0.0);
}

// M126 §3 — a canceled mousedown prevents the focus (HTML
// §6.6.4 + Pointer Events §"The `mousedown` event" note),
// and a JS `el.click()` never focuses (HTML §6.6.4 note:
// "calling the `click()` method on an element ... won't
// cause the element to get focused").
#[test]
#[cfg(feature = "js")]
fn dispatch_mouse_press_mousedown_prevented_and_js_click() {
    let mut engine = focus_engine_with();
    engine
        .evaluate_js("window.__block = true")
        .expect("set __block");
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 15.0, 0, 1, 1);
    assert_eq!(active_tag(&mut engine), "BODY");
    assert_eq!(focus_count(&mut engine, "a", "focus"), 0.0);
    engine
        .evaluate_js("window.__block = false")
        .expect("clear __block");
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 15.0, 0, 1, 1);
    assert_eq!(active_id(&mut engine), "a");
    engine
        .evaluate_js("document.getElementById('b').click()")
        .expect("js click");
    assert_eq!(active_id(&mut engine), "a");
    assert_eq!(focus_count(&mut engine, "b", "focus"), 0.0);
}

// §3 — the deepest element at the point wins; ancestors
// also contain the point (their boxes enclose the child's),
// so (250, 50) is `body`, not nothing — only a point
// outside the viewport hits nothing.
#[test]
fn element_from_point_returns_deepest() {
    let mut engine = engine_with();
    assert_eq!(tag_of(&mut engine, 10.0, 10.0), Some("span".to_string()));
    assert_eq!(
        tag_of(&mut engine, 150.0, 50.0),
        Some("button".to_string())
    );
    assert_eq!(tag_of(&mut engine, 250.0, 50.0), Some("body".to_string()));
    // Half-open containment: the button's right edge belongs
    // to `body`, not the button.
    assert_eq!(tag_of(&mut engine, 200.0, 50.0), Some("body".to_string()));
    // Outside the 800-wide viewport: nothing.
    assert_eq!(tag_of(&mut engine, 900.0, 50.0), None);
}

// §3 — `elements_from_point` is topmost-first, ancestors
// included (their boxes enclose the child's).
#[test]
fn elements_from_point_topmost_first() {
    let mut engine = engine_with();
    let hits = engine.elements_from_point(10.0, 10.0);
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[0].borrow().tag_name(), Some("span"));
    assert_eq!(hits[1].borrow().tag_name(), Some("button"));
    assert_eq!(hits[2].borrow().tag_name(), Some("body"));
    assert_eq!(hits[3].borrow().tag_name(), Some("html"));
    let hits = engine.elements_from_point(150.0, 50.0);
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].borrow().tag_name(), Some("button"));
    assert_eq!(hits[1].borrow().tag_name(), Some("body"));
    assert_eq!(hits[2].borrow().tag_name(), Some("html"));
    assert!(engine.elements_from_point(900.0, 50.0).is_empty());
}

// §3 — a released press dispatches `mouseup` + `click` on
// the hit target; a move dispatches `mousemove`; a second
// click (`click_count: 2`) adds `dblclick` after `click`.
#[test]
fn dispatch_mouse_event_click_and_dblclick() {
    let mut engine = engine_with();
    engine.dispatch_mouse_event(MouseEventKind::Moved, 10.0, 10.0, 0, 0, 0);
    assert_eq!(eval_num(&mut engine, "window.__moves"), 1.0);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 0.0);
    engine.dispatch_mouse_event(MouseEventKind::Pressed, 10.0, 10.0, 0, 1, 1);
    assert_eq!(eval_num(&mut engine, "window.__downs"), 1.0);
    engine.dispatch_mouse_event(MouseEventKind::Released, 10.0, 10.0, 0, 1, 1);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 1.0);
    assert_eq!(eval_num(&mut engine, "window.__dbl"), 0.0);
    engine.dispatch_mouse_event(MouseEventKind::Released, 10.0, 10.0, 0, 1, 2);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 2.0);
    assert_eq!(eval_num(&mut engine, "window.__dbl"), 1.0);
}

// §3 — a point with no hit dispatches nothing and does not
// error (Chrome dispatches no element event for an empty
// point either).
#[test]
fn dispatch_mouse_event_empty_point_is_noop() {
    let mut engine = engine_with();
    engine.dispatch_mouse_event(MouseEventKind::Released, 500.0, 500.0, 0, 1, 1);
    assert_eq!(eval_num(&mut engine, "window.__clicks"), 0.0);
    engine.dispatch_mouse_event(MouseEventKind::Moved, 500.0, 500.0, 0, 0, 0);
    assert_eq!(eval_num(&mut engine, "window.__moves"), 0.0);
}
