//! M86: `document.createElementNS` + SVG / MathML / arbitrary-namespace
//! elements, DOM-level Tier 1 (no rendering). Shape: the harness
//! helpers of `canvas.rs` (`BoaRuntime::new(&doc)` + `eval_*`).
//!
//! Expectations are the DOM Standard + WPT
//! `dom/nodes/Document-createElementNS.html`, read directly
//! 2026-11-16 — NOT the M86 plan's §2 group 2, which was wrong
//! in two places (recorded in `docs/SVG_EVALUATION.md` §2):
//!   * `createElementNS(svgNS, 'svg').tagName` is `'svg'`, not
//!     `'SVG'` — `tagName` returns the HTML-uppercased qualified
//!     name, which uppercases only for the HTML namespace.
//!   * a null / undefined / `""` namespace is the DOM null
//!     namespace (`namespaceURI` null, plain `Element`), not the
//!     HTML namespace.
//! And `createElementNS` does NOT lowercase: `createElementNS
//! (HTMLNS, "SPAN")` has localName `"SPAN"` and is an
//! `HTMLUnknownElement`, while `createElementNS(HTMLNS,
//! "html:span")` IS an `HTMLSpanElement` (interface lookup is by
//! local name).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";

const SVG_FIXTURE: &str = "<!doctype html><html><head><title>t</title></head><body>\
     <svg id=\"s\" viewBox=\"0 0 10 10\"><rect id=\"r\" width=\"5\" height=\"5\"/>\
     <foreignObject id=\"f\"></foreignObject></svg>\
     <math id=\"m\"><mi id=\"i\">x</mi></math></body></html>";

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

fn new_rt() -> BoaRuntime {
    let doc = parse_document(HTML).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn new_rt_fixture() -> BoaRuntime {
    let doc = parse_document(SVG_FIXTURE).document;
    BoaRuntime::new(&doc).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "svg_test").expect("eval succeeds")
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
        other => panic!("{expr} is not a boolean: {other:?}"),
    }
}

fn eval_throws(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(
        rt,
        &format!(
            "(() => {{ try {{ {expr}; return 'no-throw'; }} catch (e) {{ return e.name + ': ' + e.message; }} }})()"
        ),
    )
}

fn eval_ok(rt: &mut BoaRuntime, expr: &str) -> bool {
    eval_bool(
        rt,
        &format!(
            "(() => {{ try {{ {expr}; return true; }} catch (e) {{ return false; }} }})()"
        ),
    )
}

#[test]
fn create_element_ns_present() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "typeof document.createElementNS"),
        "function"
    );
}

#[test]
fn svg_element_creation() {
    let mut rt = new_rt();
    // tagName keeps the qualified name as-is for foreign elements
    // (HTML-uppercased qualified name uppercases only HTML).
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{SVG_NS}', 'svg'); \
                 return [el.tagName, el.nodeName, el.localName, el.prefix, el.namespaceURI].join('|'); }})()"
            )
        ),
        // (`[null].join('|')` is `""` — JS stringifies null as
        // empty in a join, so the null prefix shows as an empty
        // segment here and below.)
        format!("svg|svg|svg||{SVG_NS}")
    );
    assert!(eval_bool(
        &mut rt,
        &format!(
            "(() => {{ const el = document.createElementNS('{SVG_NS}', 'svg'); \
             return el instanceof SVGElement && el instanceof Element && el instanceof Node \
             && !(el instanceof HTMLElement); }})()"
        )
    ));
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{SVG_NS}', 'rect'); \
                 return [el.tagName, el.localName, el instanceof SVGElement].join('|'); }})()"
            )
        ),
        "rect|rect|true"
    );
}

#[test]
fn html_namespace_via_xhtml_uri() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{XHTML_NS}', 'span'); \
                 return [el.tagName, el.localName, el.prefix, el.namespaceURI, \
                 el instanceof HTMLSpanElement, el instanceof HTMLElement].join('|'); }})()"
            )
        ),
        format!("SPAN|span||{XHTML_NS}|true|true")
    );
    // Prefixed HTML name: interface lookup is by local name, and
    // tagName uppercases the whole qualified name.
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{XHTML_NS}', 'html:span'); \
                 return [el.tagName, el.localName, el.prefix, \
                 el instanceof HTMLSpanElement].join('|'); }})()"
            )
        ),
        "HTML:SPAN|span|html|true"
    );
}

#[test]
fn uppercase_html_is_unknown_element() {
    let mut rt = new_rt();
    // createElementNS does NOT lowercase (contrast createElement):
    // localName stays "SPAN", so the element is an
    // HTMLUnknownElement, not an HTMLSpanElement (WPT).
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{XHTML_NS}', 'SPAN'); \
                 return [el.tagName, el.localName, el instanceof HTMLElement, \
                 el instanceof HTMLUnknownElement, el instanceof HTMLSpanElement].join('|'); }})()"
            )
        ),
        "SPAN|SPAN|true|true|false"
    );
}

#[test]
fn null_namespace_is_plain_element() {
    let mut rt = new_rt();
    for ns_expr in ["null", "undefined", "''"] {
        assert_eq!(
            eval_str(
                &mut rt,
                &format!(
                    "(() => {{ const el = document.createElementNS({ns_expr}, 'span'); \
                     return [el.tagName, el.localName, el.prefix, el.namespaceURI, \
                     el instanceof Element, el instanceof HTMLElement, \
                     el instanceof HTMLSpanElement].join('|'); }})()"
                )
            ),
            "span|span|||true|false|false",
            "namespace arg {ns_expr}"
        );
    }
    // (A missing namespace argument would pass the qualified name
    // as the namespace and leave the qualified name missing — that
    // is a call-shape error, not a namespace-resolution case; the
    // `undefined` case above already covers the null namespace.)
}

#[test]
fn qualified_names() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{SVG_NS}', 'x:rect'); \
                 return [el.tagName, el.localName, el.prefix].join('|'); }})()"
            )
        ),
        "x:rect|rect|x"
    );
    // `foreignObject` keeps its mixed case.
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{SVG_NS}', 'foreignObject'); \
                 return [el.tagName, el.localName, el.prefix].join('|'); }})()"
            )
        ),
        "foreignObject|foreignObject|"
    );
    // HTML elements created the ordinary way have a local name and
    // no prefix.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const el = document.createElement('div'); \
             return [el.localName, el.prefix].join('|'); })()"
        ),
        "div|"
    );
}

#[test]
fn qualified_name_errors() {
    let mut rt = new_rt();
    for (expr, name) in [
        ("document.createElementNS(null, '')", "InvalidCharacterError"),
        ("document.createElementNS(null, 'a b')", "InvalidCharacterError"),
        (
            "document.createElementNS(null, 'a:b:c')",
            "InvalidCharacterError",
        ),
        (
            "document.createElementNS(null, 'x:rect')",
            "NamespaceError",
        ),
        (
            "document.createElementNS('http://www.w3.org/2000/svg', 'xmlns')",
            "NamespaceError",
        ),
        (
            "document.createElementNS('http://www.w3.org/2000/xmlns/', 'x:xmlns')",
            "NamespaceError",
        ),
        (
            "document.createElementNS('http://www.w3.org/2000/svg', 'xml:foo')",
            "NamespaceError",
        ),
    ] {
        let got = eval_throws(&mut rt, expr);
        assert!(
            got.starts_with(name),
            "{expr} threw {got:?}, expected {name}"
        );
    }
    // Spec-full xmlns cases: `xmlns` with the XMLNS namespace and
    // `xml:foo` with the XML namespace are valid.
    assert!(eval_ok(
        &mut rt,
        &format!("document.createElementNS('{XMLNS_NS}', 'xmlns')")
    ));
    assert!(eval_ok(
        &mut rt,
        &format!("document.createElementNS('{XML_NS}', 'xml:foo')")
    ));
}

#[test]
fn parsed_svg_elements() {
    let mut rt = new_rt_fixture();
    assert!(eval_bool(
        &mut rt,
        "(() => { const s = document.getElementById('s'); \
         return s instanceof SVGElement && !(s instanceof HTMLElement) \
         && s.namespaceURI === 'http://www.w3.org/2000/svg' \
         && s.tagName === 'svg'; })()"
    ));
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = document.getElementById('r'); \
         return r instanceof SVGElement && r.tagName === 'rect'; })()"
    ));
    assert_eq!(
        eval_str(
            &mut rt,
            "document.getElementById('f').tagName"
        ),
        "foreignObject"
    );
    // Parsed <math> is a plain Element, not an HTMLElement.
    assert!(eval_bool(
        &mut rt,
        "(() => { const m = document.getElementById('m'); \
         return m instanceof Element && !(m instanceof HTMLElement) \
         && m.namespaceURI === 'http://www.w3.org/1998/Math/MathML'; })()"
    ));
    assert!(eval_bool(
        &mut rt,
        "(() => { const i = document.getElementById('i'); \
         return i instanceof Element && !(i instanceof HTMLElement); })()"
    ));
}

#[test]
fn m71_payoff_check() {
    let mut rt = new_rt();
    // The M71 probe's exact check (was "threw:not a callable
    // function" before M86).
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{SVG_NS}', 'svg'); \
                 return 'created:' + (el.tagName || el.nodeName); }})()"
            )
        ),
        "created:svg"
    );
}

#[test]
fn other_namespace() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const el = document.createElementNS('urn:example:foo', 'bar'); \
             return [el.tagName, el.localName, el.prefix, el.namespaceURI, \
             el instanceof Element, el instanceof HTMLElement].join('|'); })()"
        ),
        "bar|bar||urn:example:foo|true|false"
    );
}

#[test]
fn mathml_namespace() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            &format!(
                "(() => {{ const el = document.createElementNS('{MATHML_NS}', 'math'); \
                 return [el.tagName, el.namespaceURI, el instanceof Element, \
                 el instanceof HTMLElement].join('|'); }})()"
            )
        ),
        format!("math|{MATHML_NS}|true|false")
    );
}
