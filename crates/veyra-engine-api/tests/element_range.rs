// Engine-level `HTMLImageElement` + `Range` rect tests (M54
// Gate 0): the image-state map is populated by `load_images`
// (good → Loaded 100×100, 404 → Failed, no-src → never
// attempted, src-set-after-load → never attempted), and a
// `Range` over visible text returns the parent element's rect
// while a `display:none` range returns zeros — the documented
// M54 approximation (text nodes have no geometry entries).
//
// The 1×1 base64 PNG pattern from `cdp-preload.mjs:57` is the
// NODE-gate fixture; the engine gate uses the server's
// `/img.png` 100×100 fixture instead (it also proves the
// resolved-URL key matches between the loader and the binding).

#![cfg(all(feature = "network", feature = "resources", feature = "js"))]

use veyra_engine_api::{Config, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn goto_img_page() -> (TestServer, Engine) {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page-img.html")).unwrap();
    (srv, engine)
}

#[test]
fn img_good_complete_with_natural_size() {
    let (_srv, mut engine) = goto_img_page();
    // The good img fetched + decoded 100×100.
    assert!(eval_bool(&mut engine, "document.getElementById('good').complete"));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('good').naturalWidth"),
        100.0
    );
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('good').naturalHeight"),
        100.0
    );
    // `src` reflects the resolved absolute URL.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('good').src.endsWith('/img.png')"
    ));
}

#[test]
fn img_broken_complete_but_no_natural_size() {
    let (_srv, mut engine) = goto_img_page();
    // A 404 is a FAILED load — but `complete` is still `true`
    // (Chrome: a failed image is complete), natural size 0.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('broken').complete"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('broken').naturalWidth"),
        0.0
    );
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('broken').naturalHeight"),
        0.0
    );
}

#[test]
fn img_no_src_and_late_src() {
    let (_srv, mut engine) = goto_img_page();
    // No `src` at all: never fetched, `complete` is `true`.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('nosrc').complete"
    ));
    assert_eq!(eval_str(&mut engine, "document.getElementById('nosrc').src"), "");
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('nosrc').naturalWidth"),
        0.0
    );
    // `src` set by script AFTER load: the setter updates the
    // attribute only (no reactive fetch — named follow-up), so
    // the new URL was never attempted: `complete` is `false`,
    // natural size 0 — even though the URL would decode fine.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('late').src.endsWith('/img.png?late=1')"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('late').complete"
    ));
    assert_eq!(
        eval_num(&mut engine, "document.getElementById('late').naturalWidth"),
        0.0
    );
}

#[test]
fn range_rect_visible_text_uses_parent_rect() {
    let (_srv, mut engine) = goto_img_page();
    // Visible text: the range rect is the parent `<p>`'s rect
    // (non-empty, and identical to the element's own rect —
    // the M54 approximation, asserted as behaviour, not exact
    // coordinates).
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); const a = r.getBoundingClientRect(); const b = document.getElementById('para').getBoundingClientRect(); return a.width > 0 && a.height > 0 && a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height; })()"
    ));
    // `getClientRects` returns an ARRAY of one plain rect.
    assert_eq!(
        eval_num(
            &mut engine,
            "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.getClientRects().length; })()"
        ),
        1.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('para').getClientRects().length"
        ),
        1.0
    );
    // A `display:none` range has no box: all zeros.
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('hidden')); const a = r.getBoundingClientRect(); return a.width === 0 && a.height === 0 && a.x === 0 && a.y === 0; })()"
    ));
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('hidden').getClientRects().length"
        ),
        0.0
    );
    // A collapsed range returns zeros (the M54 `range_rect`
    // rule), not the caret position.
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); const t = document.getElementById('para').firstChild; r.setStart(t, 2); r.setEnd(t, 2); const a = r.getBoundingClientRect(); return a.width === 0 && a.height === 0; })()"
    ));
}
