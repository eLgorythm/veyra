// Touch tests (M40): `Engine::dispatch_touch_event` —
// tap (touchstart + touchend + the compatibility mouse
// sequence), cancel suppression, multi-point tracking, empty
// `touchEnd` ending every active touch, `touchCancel`, and the
// touch-emulation toggle behind `navigator.maxTouchPoints`.
//
// Geometry: body margin 0, `#btn` 200x100 at (0,0) (centre
// (100,50)), `#btn2` 200x100 at (0,100) (centre (100,150)).
// The event log is read back as one joined string (the M38
// pattern).

use veyra_engine_api::{Config, Engine, JsValue, TouchEventKind, TouchPointInput};

const HTML: &str = r#"<!doctype html><html><head><style>body { margin: 0; } #btn, #btn2 { display: block; width: 200px; height: 100px; }</style></head><body>
<button id="btn">tap</button><button id="btn2">two</button>
<script>
window.__touch = [];
window.__clicks = 0;
window.__cancelStart = false;
window.__cancelEnd = false;
function rec(e) { window.__touch.push(e.type + ':' + e.touches.length + '/' + e.targetTouches.length + '/' + e.changedTouches.length + ':' + (e.changedTouches[0] ? e.changedTouches[0].clientX + ',' + e.changedTouches[0].clientY + '#' + e.changedTouches[0].identifier : '')); }
const btn = document.getElementById('btn');
btn.addEventListener('touchstart', rec);
btn.addEventListener('touchmove', rec);
btn.addEventListener('touchend', rec);
btn.addEventListener('touchcancel', rec);
btn.addEventListener('touchstart', e => { if (window.__cancelStart) e.preventDefault(); });
btn.addEventListener('touchend', e => { if (window.__cancelEnd) e.preventDefault(); });
btn.addEventListener('click', () => window.__clicks++);
const btn2 = document.getElementById('btn2');
btn2.addEventListener('touchstart', rec);
btn2.addEventListener('touchmove', rec);
btn2.addEventListener('touchend', rec);
btn2.addEventListener('touchcancel', rec);
btn2.addEventListener('click', () => window.__clicks++);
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

fn touch_log(engine: &mut Engine) -> String {
    eval_str(engine, "window.__touch.join('|')")
}

fn clicks(engine: &mut Engine) -> f64 {
    eval_num(engine, "window.__clicks")
}

fn point(id: i64, x: f64, y: f64) -> TouchPointInput {
    TouchPointInput {
        id,
        x,
        y,
        radius_x: 1.0,
        radius_y: 1.0,
        rotation_angle: 0.0,
        force: 1.0,
    }
}

fn tap(engine: &mut Engine, id: i64, x: f64, y: f64) {
    engine.dispatch_touch_event(TouchEventKind::Start, &[point(id, x, y)]);
    engine.dispatch_touch_event(TouchEventKind::End, &[]);
}

// §3.2 — a tap fires `touchstart` + `touchend` with the
// Chrome-shaped lists, then exactly one compatibility click.
#[test]
fn tap_fires_touch_events_and_one_compat_click() {
    let mut engine = engine_with();
    tap(&mut engine, 0, 100.0, 50.0);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:1/1/1:100,50#0|touchend:0/0/1:100,50#0"
    );
    assert_eq!(clicks(&mut engine), 1.0);
}

// §3.2 — a cancelled `touchstart` suppresses the mouse
// sequence (the `touchend` still fires).
#[test]
fn cancel_touchstart_suppresses_click() {
    let mut engine = engine_with();
    eval_ok(&mut engine, "window.__cancelStart = true;");
    tap(&mut engine, 0, 100.0, 50.0);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:1/1/1:100,50#0|touchend:0/0/1:100,50#0"
    );
    assert_eq!(clicks(&mut engine), 0.0);
}

// §3.2 — a cancelled `touchend` suppresses the mouse sequence
// too (both ends must be uncancelled).
#[test]
fn cancel_touchend_suppresses_click() {
    let mut engine = engine_with();
    eval_ok(&mut engine, "window.__cancelEnd = true;");
    tap(&mut engine, 0, 100.0, 50.0);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:1/1/1:100,50#0|touchend:0/0/1:100,50#0"
    );
    assert_eq!(clicks(&mut engine), 0.0);
}

// §3.2 — an empty `touchEnd` ends every active touch (the
// shape the driver sends); the compatibility mouse sequence
// fires exactly once, for the first finger.
#[test]
fn empty_touch_end_ends_all_active_touches() {
    let mut engine = engine_with();
    engine.dispatch_touch_event(
        TouchEventKind::Start,
        &[point(0, 100.0, 50.0), point(1, 100.0, 150.0)],
    );
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:2/1/1:100,50#0|touchstart:2/1/1:100,150#1"
    );
    engine.dispatch_touch_event(TouchEventKind::End, &[]);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:2/1/1:100,50#0|touchstart:2/1/1:100,150#1|touchend:0/0/1:100,50#0|touchend:0/0/1:100,150#1"
    );
    assert_eq!(clicks(&mut engine), 1.0);
}

// §3.2 — `touchMove` updates the tracked point (the moved
// coords show up in `changedTouches`), and ending one finger
// while another is still down produces no mouse sequence.
#[test]
fn multi_point_start_move_end() {
    let mut engine = engine_with();
    engine.dispatch_touch_event(
        TouchEventKind::Start,
        &[point(0, 100.0, 50.0), point(1, 100.0, 150.0)],
    );
    engine.dispatch_touch_event(TouchEventKind::Move, &[point(0, 110.0, 60.0)]);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:2/1/1:100,50#0|touchstart:2/1/1:100,150#1|touchmove:2/1/1:110,60#0"
    );
    engine.dispatch_touch_event(TouchEventKind::End, &[point(0, 110.0, 60.0)]);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:2/1/1:100,50#0|touchstart:2/1/1:100,150#1|touchmove:2/1/1:110,60#0|touchend:1/0/1:110,60#0"
    );
    // One finger is still down: no compatibility mouse yet.
    assert_eq!(clicks(&mut engine), 0.0);
    engine.dispatch_touch_event(TouchEventKind::End, &[point(1, 100.0, 150.0)]);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:2/1/1:100,50#0|touchstart:2/1/1:100,150#1|touchmove:2/1/1:110,60#0|touchend:1/0/1:110,60#0|touchend:0/0/1:100,150#1"
    );
    assert_eq!(clicks(&mut engine), 1.0);
}

// §3.2 — `touchCancel` fires `touchcancel` and NEVER triggers
// the compatibility mouse sequence, even uncancelled.
#[test]
fn touch_cancel_never_triggers_click() {
    let mut engine = engine_with();
    engine.dispatch_touch_event(TouchEventKind::Start, &[point(0, 100.0, 50.0)]);
    engine.dispatch_touch_event(TouchEventKind::Cancel, &[]);
    assert_eq!(
        touch_log(&mut engine),
        "touchstart:1/1/1:100,50#0|touchcancel:0/0/1:100,50#0"
    );
    assert_eq!(clicks(&mut engine), 0.0);
}

// §3.2 — a `touchMove` for an unknown id is ignored (no error,
// no event); a `touchEnd` for an unknown id ends nothing.
#[test]
fn move_and_end_of_unknown_id_are_ignored() {
    let mut engine = engine_with();
    engine.dispatch_touch_event(TouchEventKind::Move, &[point(9, 100.0, 50.0)]);
    engine.dispatch_touch_event(TouchEventKind::End, &[point(9, 100.0, 50.0)]);
    assert_eq!(touch_log(&mut engine), "");
    assert_eq!(clicks(&mut engine), 0.0);
    // The engine is still healthy afterwards.
    tap(&mut engine, 0, 100.0, 50.0);
    assert_eq!(clicks(&mut engine), 1.0);
}

// §3.3 — the emulation toggle drives `navigator.maxTouchPoints`:
// 0 by default, 1 when enabled without a value, N when given,
// back to 0 when disabled.
#[test]
fn emulation_toggle_changes_max_touch_points() {
    let mut engine = engine_with();
    assert_eq!(eval_num(&mut engine, "navigator.maxTouchPoints"), 0.0);
    engine.set_touch_emulation(true, None);
    assert_eq!(eval_num(&mut engine, "navigator.maxTouchPoints"), 1.0);
    engine.set_touch_emulation(true, Some(5));
    assert_eq!(eval_num(&mut engine, "navigator.maxTouchPoints"), 5.0);
    engine.set_touch_emulation(false, None);
    assert_eq!(eval_num(&mut engine, "navigator.maxTouchPoints"), 0.0);
}

// A tap outside every button reaches no button listener and
// produces no button click.
#[test]
fn tap_outside_buttons_reaches_no_button() {
    let mut engine = engine_with();
    tap(&mut engine, 0, 500.0, 500.0);
    assert_eq!(touch_log(&mut engine), "");
    assert_eq!(clicks(&mut engine), 0.0);
}
