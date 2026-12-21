// `document.readyState` + `HTMLAnchorElement.href` tests (M80).
//
// Bare-runtime tests (no engine): the state machine is driven
// here through `BoaRuntime::set_ready_state` — the engine calls
// the same method from the navigate path. The engine-level
// transitions (DCL flip, load completion, failed navigation)
// live in `veyra-engine-api` tests/readystate.rs.
//
// One honest limit, stated here and in the eval doc: no page
// script can ever observe `"loading"` in this engine — scripts
// run deferred, after DOMContentLoaded — so the `"loading"`
// state is proven at this level (fresh-runtime default) and
// the `"interactive"` / `"complete"` states at both levels.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue, ReadyState};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body>\
    <a id=\"abs\" href=\"https://example.com/x?q=1\">abs</a>\
    <a id=\"rel\" href=\"/x\">rel</a>\
    <a id=\"dotdot\" href=\"../y\">dotdot</a>\
    <a id=\"page\" href=\"page2.html\">page</a>\
    <a id=\"nohref\">nohref</a>\
    <a id=\"bad\" href=\"1http://example.com\">bad</a>\
    <a id=\"frag\" href=\"https://example.com:8080/p/a/th?q=1&r=2#frag\">frag</a>\
    <a id=\"emptyfrag\" href=\"https://example.com/a#\">emptyfrag</a>\
    <img id=\"imgfrag\" src=\"https://example.com/p.png#frag\">\
    </body></html>";

const DOC_URL: &str = "https://example.com/a/b/page.html";

fn new_rt() -> BoaRuntime {
    let mut rt = BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds");
    rt.set_document_url(DOC_URL.to_string());
    rt
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "readystate_anchor_test").expect("eval succeeds")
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

#[test]
fn readystate_default_is_loading() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "document.readyState"), "loading");
    assert_eq!(eval_str(&mut rt, "typeof document.readyState"), "string");
    assert_eq!(rt.ready_state(), ReadyState::Loading);
}

#[test]
fn readystate_transitions() {
    let mut rt = new_rt();
    rt.set_ready_state(ReadyState::Interactive);
    assert_eq!(eval_str(&mut rt, "document.readyState"), "interactive");
    assert_eq!(rt.ready_state(), ReadyState::Interactive);
    rt.set_ready_state(ReadyState::Complete);
    assert_eq!(eval_str(&mut rt, "document.readyState"), "complete");
    assert_eq!(rt.ready_state(), ReadyState::Complete);
}

#[test]
fn readystate_is_per_runtime() {
    let mut a = new_rt();
    let mut b = new_rt();
    a.set_ready_state(ReadyState::Interactive);
    assert_eq!(eval_str(&mut a, "document.readyState"), "interactive");
    assert_eq!(eval_str(&mut b, "document.readyState"), "loading");
    assert_eq!(b.ready_state(), ReadyState::Loading);
}

#[test]
fn readystate_is_readonly() {
    let mut rt = new_rt();
    rt.set_ready_state(ReadyState::Complete);
    // Sloppy-mode assignment to a getter-only accessor is a
    // no-op (Boa's default accessor behaviour, not a custom
    // error): the state does not move.
    assert_eq!(
        eval_str(
            &mut rt,
            "document.readyState = 'loading'; document.readyState"
        ),
        "complete"
    );
    assert_eq!(rt.ready_state(), ReadyState::Complete);
}

#[test]
fn anchor_href_absolute() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#abs').href"),
        "https://example.com/x?q=1"
    );
}

#[test]
fn anchor_href_relative() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#rel').href"),
        "https://example.com/x"
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#dotdot').href"),
        "https://example.com/a/y"
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#page').href"),
        "https://example.com/a/b/page2.html"
    );
}

#[test]
fn anchor_href_missing_is_empty_string() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#nohref').href"),
        ""
    );
}

#[test]
fn anchor_href_unparseable_returns_raw() {
    // `1http://...` has a scheme starting with a digit —
    // `VeyraUrl` rejects it (`InvalidScheme`), so the getter
    // returns the raw attribute, never throws.
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#bad').href"),
        "1http://example.com"
    );
}

#[test]
fn anchor_href_setter_sets_attribute_no_navigate() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            "document.querySelector('#rel').href = '/set'; \
             document.querySelector('#rel').getAttribute('href')"
        ),
        "/set"
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#rel').href"),
        "https://example.com/set"
    );
    // The setter never navigates: the document URL is untouched.
    assert_eq!(eval_str(&mut rt, "location.href"), DOC_URL);
}

#[test]
fn anchor_prototype_is_html_anchor_element() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.querySelector('#abs') instanceof HTMLAnchorElement"
    ));
    assert_eq!(
        eval_str(
            &mut rt,
            "Object.getPrototypeOf(document.querySelector('#abs')).constructor.name"
        ),
        "HTMLAnchorElement"
    );
}

/// M124: URL serialization keeps the fragment (URL Standard §4.5
/// step 7, §6.1 `href` getter steps; HTML §4.6.4 anchor `href`,
/// §4.8.3 `ReflectURL` img `src`). `to_display()` is the fetch-safe
/// form and must never surface here.
#[test]
fn url_href_keeps_fragment() {
    let mut rt = new_rt();
    // 1. `URL.prototype.href` keeps `#frag` (the F3 repro).
    assert_eq!(
        eval_str(
            &mut rt,
            "new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href"
        ),
        "https://example.com:8080/p/a/th?q=1&r=2#frag"
    );
    // 2. `URL.prototype.toString()` is the same serialization
    // (URL Standard §6.1: `stringifier attribute USVString href`).
    assert_eq!(
        eval_str(
            &mut rt,
            "new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').toString()"
        ),
        "https://example.com:8080/p/a/th?q=1&r=2#frag"
    );
    // 3. `<a href="...#frag">` `.href` keeps the fragment.
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#frag').href"),
        "https://example.com:8080/p/a/th?q=1&r=2#frag"
    );
    // 4. `<img src="...#frag">` `.src` keeps the fragment.
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#imgfrag').src"),
        "https://example.com/p.png#frag"
    );
    // 5. No fragment → no `#` invented; empty fragment → bare `#`.
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com/a').href"),
        "https://example.com/a"
    );
    assert_eq!(
        eval_str(&mut rt, "new URL('https://example.com/a#').href"),
        "https://example.com/a#"
    );
    assert_eq!(
        eval_str(&mut rt, "document.querySelector('#emptyfrag').href"),
        "https://example.com/a#"
    );
    // `.hash` is unchanged by this milestone.
    assert_eq!(
        eval_str(
            &mut rt,
            "new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').hash"
        ),
        "#frag"
    );
}
