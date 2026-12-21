// `window.getComputedStyle` / `document.defaultView` /
// `Element.checkVisibility` tests (M37).
//
// The style hook is fed by a REAL cascade: `StyleEngine::new()`
// (UA sheet included) + the fixture's author sheets +
// `compute(&doc)`, installed via `BoaRuntime::set_style_hook`
// — the same wiring `Engine::setup_js` does. The no-hook
// `TypeError` is asserted on a bare runtime (the M35 pattern).

#![cfg(feature = "js")]

use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::BoaRuntime;
use veyra_js::JsValue;
use veyra_style::{collect_author_stylesheets, StyleEngine};

const HTML: &str = "<!doctype html><html><head><title>t</title><style>\
#target { display: block; visibility: hidden; cursor: pointer; opacity: 0.5; } \
#gone { display: none; } \
#ghost { opacity: 0; } \
#plain { color: red; } \
</style></head><body>\
<div id=\"target\"><span id=\"child\">hi</span></div>\
<div id=\"gone\"><span id=\"gone-child\">no</span></div>\
<div id=\"ghost\">boo</div>\
<div id=\"plain\">x</div>\
<button id=\"bare-btn\">x</button>\
</body></html>";

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    let mut engine = StyleEngine::new();
    let (author, _external) = collect_author_stylesheets(&doc);
    for sheet in author {
        engine.add_author_stylesheet(sheet);
    }
    let map = Rc::new(engine.compute(&doc));
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_style_hook(Rc::new(move |node| map.get_rc(node)));
    rt
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "computed_style_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "computed_style_test")
        .unwrap_err()
        .to_string()
}

// §3 — author values win; the UA sheet supplies the rest
// (`div` is `display: block` even with no author rule);
// `getPropertyValue` takes kebab-case.
#[test]
fn computed_style_reads_author_and_ua() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__t = document.getElementById('target'); window.__p = document.getElementById('plain');",
    );
    assert_eq!(eval_str(&mut rt, "getComputedStyle(__t).display"), "block");
    assert_eq!(eval_str(&mut rt, "getComputedStyle(__t).visibility"), "hidden");
    // `cursor` is NOT a computed property in Veyra
    // (`PropertyId` has no `Cursor` — plan §3.1 audit), so the
    // author rule `cursor: pointer` is dropped by the parser
    // and the value is honestly `""`, not a guessed value.
    assert_eq!(eval_str(&mut rt, "getComputedStyle(__t).cursor"), "");
    assert_eq!(eval_str(&mut rt, "getComputedStyle(__t).opacity"), "0.5");
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t).getPropertyValue('display')"),
        "block"
    );
    // `cursor` is unmodeled (see above), so its
    // `getPropertyValue` is `""` too.
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t).getPropertyValue('cursor')"),
        ""
    );
    // UA sheet: an unstyled `div` is still `display: block`.
    assert_eq!(eval_str(&mut rt, "getComputedStyle(__p).display"), "block");
    // `getPropertyValue` serializes whatever the cascade
    // computed — `color` IS a modeled property (here the
    // initial `#000000`, since `#target` sets no color). Only
    // properties the engine does not model at all (like
    // `cursor`, above) serialize to `""`.
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t).getPropertyValue('color')"),
        "#000000"
    );
}

// §3 — `document.defaultView` is the same object as `window`.
#[test]
fn computed_style_default_view_is_window() {
    let mut rt = new_rt();
    assert!(eval_bool(&mut rt, "document.defaultView === window"));
}

// §3 — `display: none` hides the element AND its descendants
// (the walk climbs ancestors).
#[test]
fn check_visibility_display_none_hides_subtree() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__g = document.getElementById('gone'); window.__c = document.getElementById('gone-child');",
    );
    assert!(!eval_bool(&mut rt, "__g.checkVisibility()"));
    assert!(!eval_bool(&mut rt, "__c.checkVisibility()"));
}

// §3 — `visibility: hidden` and `opacity: 0` hide ONLY when
// the matching flag is passed (Chrome semantics).
#[test]
fn check_visibility_flags() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__t = document.getElementById('target'); window.__g = document.getElementById('ghost');",
    );
    // `#target` is `visibility: hidden`.
    assert!(eval_bool(&mut rt, "__t.checkVisibility()"));
    assert!(!eval_bool(
        &mut rt,
        "__t.checkVisibility({ checkVisibilityCSS: true })"
    ));
    assert!(eval_bool(
        &mut rt,
        "__t.checkVisibility({ checkOpacity: true })"
    ));
    // `#ghost` is `opacity: 0`.
    assert!(eval_bool(&mut rt, "__g.checkVisibility()"));
    assert!(eval_bool(
        &mut rt,
        "__g.checkVisibility({ checkVisibilityCSS: true })"
    ));
    assert!(!eval_bool(
        &mut rt,
        "__g.checkVisibility({ checkOpacity: true })"
    ));
    assert!(!eval_bool(
        &mut rt,
        "__g.checkVisibility({ checkVisibilityCSS: true, checkOpacity: true })"
    ));
}

// §3 — a plain visible element is visible.
#[test]
fn check_visibility_visible_element() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__p = document.getElementById('plain');");
    assert!(eval_bool(&mut rt, "__p.checkVisibility()"));
    assert!(eval_bool(
        &mut rt,
        "__p.checkVisibility({ checkVisibilityCSS: true, checkOpacity: true })"
    ));
}

// §3 — a pseudo-element argument returns an EMPTY declaration
// (Veyra computes no pseudo style — never the element's own).
#[test]
fn computed_style_pseudo_returns_empty() {
    let mut rt = new_rt();
    eval(&mut rt, "window.__t = document.getElementById('target');");
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t, '::before').display"),
        ""
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "getComputedStyle(__t, '::before').getPropertyValue('display')"
        ),
        ""
    );
    // `null` / `""` pseudo = the element itself.
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t, null).display"),
        "block"
    );
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__t, '').display"),
        "block"
    );
}

// §3 — a non-Element argument is a TypeError: a non-node
// (a string) fails in `arg_node` ("not a DOM node"); a node
// that is not an element (Document, a text node) fails in
// the Element check.
#[test]
fn computed_style_non_element_throws() {
    let mut rt = new_rt();
    let err = eval_err(&mut rt, "getComputedStyle('div')");
    assert!(err.contains("DOM node"), "error: {err}");
    let err = eval_err(&mut rt, "getComputedStyle(document)");
    assert!(err.contains("Element"), "error: {err}");
    let err = eval_err(
        &mut rt,
        "getComputedStyle(document.getElementById('plain').firstChild)",
    );
    assert!(err.contains("Element"), "error: {err}");
}

// §3 — without a style hook the bare runtime throws a
// `TypeError` (never guessed values).
#[test]
fn computed_style_and_check_visibility_no_hook_throw() {
    let doc = parse_document(HTML).document;
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    let err = eval_err(
        &mut rt,
        "getComputedStyle(document.getElementById('plain'))",
    );
    assert!(err.contains("layout engine"), "error: {err}");
    let err = eval_err(
        &mut rt,
        "document.getElementById('plain').checkVisibility()",
    );
    assert!(err.contains("layout engine"), "error: {err}");
}

// §3.5 — the UA sheet (M38 fix) gives a bare `<button>`
// `display: inline-block`, so width/height apply (Chrome).
// Before the fix the UA sheet had no `button` rule at all and
// a bare button laid out as `display: inline`, ignoring its
// size — the M37 §7 bug.
#[test]
fn ua_sheet_gives_bare_button_inline_block() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__b = document.getElementById('bare-btn');",
    );
    assert_eq!(
        eval_str(&mut rt, "getComputedStyle(__b).display"),
        "inline-block"
    );
}
