// `Element.innerText` getter + setter and `Node.namespaceURI`
// tests (M48).
//
// The style hook is fed by a REAL cascade: `StyleEngine::new()`
// (UA sheet included) + the fixture's author sheets +
// `compute(&doc)`, installed via `BoaRuntime::set_style_hook`
// — the same wiring `Engine::setup_js` does (the computed_style
// test pattern). The no-hook `TypeError` is asserted on a bare
// runtime. All expected strings are hand-computed from the §1
// rules in `docs/M48_PLAN.md`.

#![cfg(feature = "js")]

use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::BoaRuntime;
use veyra_js::JsValue;
use veyra_style::{collect_author_stylesheets, StyleEngine};

const HTML: &str = "<!doctype html><html><head><title>t</title><style>\
#hidden { display: none; } \
#vis { visibility: hidden; } \
#pre { white-space: pre; } \
#preline { white-space: pre-line; } \
</style></head><body>\
<h1 id=\"h\">Example Domain</h1>\
<p id=\"p1\">Hello world</p>\
<div id=\"paras\"><p>a</p><p>b</p></div>\
<div id=\"nested\"><div>one<div>two</div></div><span>three</span></div>\
<div id=\"inline\">Hello <b>bold</b> and <span>span</span> world</div>\
<div id=\"brs\">a<br>b<br><br>c</div>\
<div id=\"hidden\">Hidden text</div>\
<div id=\"vis\">Invisible text</div>\
<div id=\"pre\">  a\n  b  </div>\
<div id=\"preline\">a   b\nc   d</div>\
<div id=\"collapse\">a   b\n  c</div>\
<div id=\"imgwrap\">see <img alt=\"hello\"> now</div>\
<textarea id=\"ta\">line1\nline2</textarea>\
<div id=\"ed\">old</div>\
<script>var x = 'script text';</script>\
<style>#ed { color: red; }</style>\
<svg id=\"svg1\"><circle id=\"circ\" /></svg>\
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
    rt.eval(src, "inner_text_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "inner_text_test")
        .unwrap_err()
        .to_string()
}

// §1 — the getter's named cases, through the real cascade.
#[test]
fn inner_text_getter_cases() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('h').innerText"),
        "Example Domain"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('p1').innerText"),
        "Hello world"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('paras').innerText"),
        "a\nb"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('nested').innerText"),
        "one\ntwo\nthree"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('inline').innerText"),
        "Hello bold and span world"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('brs').innerText"),
        "a\nb\n\nc"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('hidden').innerText"),
        ""
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('vis').innerText"),
        ""
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('pre').innerText"),
        "  a\n  b  "
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('preline').innerText"),
        "a b\nc d"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('collapse').innerText"),
        "a b c"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('imgwrap').innerText"),
        "see hello now"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('ta').innerText"),
        "line1\nline2"
    );
}

// §1 — the whole body, hand-computed: script/style subtrees are
// excluded through the UA sheet (`display: none`), the svg
// contributes no text, the textarea renders its default value.
#[test]
fn inner_text_body() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.body.innerText"),
        "Example Domain\nHello world\na\nb\none\ntwo\nthree\n\
         Hello bold and span world\na\nb\n\nc\n  a\n  b  \n\
         a b\nc d\na b c\nsee hello now\nline1\nline2\nold"
    );
}

// §1 — the setter splits on `\n` and joins with `<br>`; the
// read-back is the same string; an empty set clears.
#[test]
fn inner_text_setter_round_trip() {
    let mut rt = new_rt();
    eval(
        &mut rt,
        "window.__ed = document.getElementById('ed'); __ed.innerText = 'x\\ny';",
    );
    assert_eq!(eval_str(&mut rt, "__ed.innerHTML"), "x<br>y");
    assert_eq!(eval_str(&mut rt, "__ed.innerText"), "x\ny");
    eval(&mut rt, "__ed.innerText = '';");
    assert_eq!(eval_str(&mut rt, "__ed.innerHTML"), "");
    assert_eq!(eval_str(&mut rt, "__ed.innerText"), "");
}

// D1 — `namespaceURI`: the XHTML URI for HTML elements, the SVG
// URI for foreign elements, `null` for the Document. It needs no
// style hook (no style is read).
#[test]
fn namespace_uri_values() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('h').namespaceURI"),
        "http://www.w3.org/1999/xhtml"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('svg1').namespaceURI"),
        "http://www.w3.org/2000/svg"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('circ').namespaceURI"),
        "http://www.w3.org/2000/svg"
    );
    assert_eq!(eval(&mut rt, "document.namespaceURI"), JsValue::Null);
}

// §1 — without a style hook the getter throws a `TypeError`
// (never a silently wrong empty string); `namespaceURI` still
// works, because it reads no style.
#[test]
fn inner_text_no_hook_throws() {
    let doc = parse_document(HTML).document;
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    let err = eval_err(&mut rt, "document.getElementById('h').innerText");
    assert!(err.contains("layout engine"), "error: {err}");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('h').namespaceURI"),
        "http://www.w3.org/1999/xhtml"
    );
}
