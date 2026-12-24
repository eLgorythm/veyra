// Global `Element` / `HTMLElement` / `HTML*Element` + `Range`
// + `HTMLImageElement` bindings tests (M54).
//
// Bare-runtime tests (no layout hook, no image hook): the
// rect and image members that need an engine prove their
// no-hook behaviour here (a `TypeError`, never fake zeros /
// fake `complete`); the with-engine behaviour lives in the
// engine-api img test and the devtools gates.

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\"><p id=\"para\">Para One</p><input id=\"inp\" type=\"text\" value=\"v0\"><textarea id=\"ta\">ta0</textarea><img id=\"good\" src=\"https://example.com/a.png\"><img id=\"nosrc\"><div id=\"plain\">text</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "element_global_test").expect("eval succeeds")
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_json(rt: &mut BoaRuntime, expr: &str) -> String {
    eval_str(rt, &format!("JSON.stringify({expr})"))
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "element_global_test").unwrap_err().to_string()
}

// §3 Gate 0 — the globals exist and are functions with the
// right names.
#[test]
fn element_globals_exist() {
    let mut rt = new_rt();
    assert_eq!(
        eval_json(
            &mut rt,
            "[typeof Element, typeof HTMLElement, typeof HTMLDivElement, \
             typeof HTMLInputElement, typeof HTMLTextAreaElement, \
             typeof HTMLImageElement, typeof HTMLAnchorElement, \
             typeof HTMLUnknownElement, typeof Range, typeof Node]"
        ),
        "[\"function\",\"function\",\"function\",\"function\",\"function\",\
         \"function\",\"function\",\"function\",\"function\",\"function\"]"
    );
    assert_eq!(
        eval_json(
            &mut rt,
            "[Element.name, HTMLElement.name, HTMLDivElement.name, \
             HTMLInputElement.name, HTMLImageElement.name, \
             HTMLHeadingElement.name, HTMLTableCellElement.name, Range.name]"
        ),
        "[\"Element\",\"HTMLElement\",\"HTMLDivElement\",\"HTMLInputElement\",\
         \"HTMLImageElement\",\"HTMLHeadingElement\",\"HTMLTableCellElement\",\"Range\"]"
    );
}

// §3 Gate 0 — `instanceof` across the chain, incl. the
// shared-tag mappings (h1 → HTMLHeadingElement, td →
// HTMLTableCellElement) and the unknown-tag fallback.
#[test]
fn element_instanceof_chain() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof HTMLDivElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof HTMLElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof Element"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof Node"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof HTMLInputElement"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('plain') instanceof HTMLSpanElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('inp') instanceof HTMLInputElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('ta') instanceof HTMLTextAreaElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('good') instanceof HTMLImageElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('para') instanceof HTMLParagraphElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('h2') instanceof HTMLHeadingElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('td') instanceof HTMLTableCellElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('thead') instanceof HTMLTableSectionElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('weirdtag') instanceof HTMLUnknownElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('weirdtag') instanceof HTMLElement"
    ));
    // The document is a Node but not an Element.
    assert!(!eval_bool(&mut rt, "document instanceof Element"));
    assert!(eval_bool(&mut rt, "document instanceof Node"));
    // Text nodes are Nodes, not Elements.
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('para').firstChild instanceof Element"
    ));
}

// §3 Gate 0 — prototype identity: direct proto is the
// per-tag proto; the chain is tag → HTMLElement → Element →
// Node; `constructor` points back at the same constructor.
#[test]
fn element_prototype_identity() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(document.getElementById('plain')) === HTMLDivElement.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(HTMLDivElement.prototype) === HTMLElement.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(HTMLElement.prototype) === Element.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Element.prototype) === Node.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "HTMLDivElement.prototype.constructor === HTMLDivElement"
    ));
    assert!(eval_bool(
        &mut rt,
        "HTMLElement.prototype.constructor === HTMLElement"
    ));
    assert!(eval_bool(&mut rt, "Element.prototype.constructor === Element"));
    assert!(eval_bool(
        &mut rt,
        "HTMLDivElement.prototype.isPrototypeOf(document.getElementById('plain'))"
    ));
    assert!(eval_bool(
        &mut rt,
        "Element.prototype.isPrototypeOf(document.getElementById('inp'))"
    ));
}

// §3 Gate 0 — abstract constructors throw `Illegal
// constructor`, both `new` and plain-call; `Range` is the
// exception (`new Range()` legal, plain `Range()` throws).
#[test]
fn element_constructors_illegal() {
    let mut rt = new_rt();
    for src in [
        "new Element()",
        "Element()",
        "new HTMLElement()",
        "HTMLElement()",
        "new HTMLDivElement()",
        "HTMLDivElement()",
        "new HTMLInputElement()",
        "new HTMLUnknownElement()",
    ] {
        let err = eval_err(&mut rt, src);
        assert!(
            err.contains("Illegal constructor"),
            "{src} error: {err}"
        );
    }
    // `Range` constructs; the plain call throws TypeError.
    assert!(eval_bool(&mut rt, "new Range() instanceof Range"));
    let err = eval_err(&mut rt, "Range()");
    assert!(err.contains("TypeError"), "Range() error: {err}");
    assert_eq!(eval_str(&mut rt, "typeof Range"), "function");
    assert_eq!(eval_str(&mut rt, "Range.name"), "Range");
}

// §3 Gate 0 — the M38 §3 deviation is CLOSED: `div.value = x`
// creates an OWN JS property (Chrome behaviour) instead of
// being swallowed by the shared element proto; input /
// textarea members still work on their own protos.
#[test]
fn div_value_own_property() {
    let mut rt = new_rt();
    eval(&mut rt, "document.getElementById('plain').value = 'x'");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('plain').value"),
        "x"
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain').hasOwnProperty('value')"
    ));
    // The own property does not leak to other divs.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('app').value === undefined"
    ));
    // `type` / `defaultValue` / selection members are not on a div either.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('plain').type === undefined"
    ));
    assert!(eval_bool(
        &mut rt,
        "typeof document.getElementById('plain').select === 'undefined'"
    ));
}

#[test]
fn input_value_still_works() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "document.getElementById('inp').value"), "v0");
    eval(&mut rt, "document.getElementById('inp').value = 'hello'");
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('inp').value"),
        "hello"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('inp').type"),
        "text"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('inp').defaultValue"),
        "v0"
    );
    // Caret follows the value set (M38).
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('inp').selectionStart"),
        5.0
    );
    // `select()` works on an input.
    eval(&mut rt, "document.getElementById('inp').select()");
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('inp').selectionStart"),
        0.0
    );
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('inp').selectionEnd"),
        5.0
    );
    // textarea value model too.
    assert_eq!(eval_str(&mut rt, "document.getElementById('ta').value"), "ta0");
    eval(&mut rt, "document.getElementById('ta').value = 'tb'");
    assert_eq!(eval_str(&mut rt, "document.getElementById('ta').value"), "tb");
    // `type=number` sanitizes non-numeric input to "". (`type`
    // has no setter in Veyra — M38 — so the type is set via the
    // attribute, as `setAttribute` does in Chrome.)
    eval(
        &mut rt,
        "const n = document.createElement('input'); n.setAttribute('type', 'number'); n.value = 'abc'; window.__n = n;",
    );
    assert_eq!(eval_str(&mut rt, "window.__n.value"), "");
    eval(&mut rt, "window.__n.value = '42'");
    assert_eq!(eval_str(&mut rt, "window.__n.value"), "42");
}

// §3 Gate 0 — `document.createRange()` + Range methods:
// boundaries, pull-along, collapse, clone, toString,
// setStart(document, 0).
#[test]
fn range_boundaries() {
    let mut rt = new_rt();
    // Fresh range: collapsed at the document root.
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = document.createRange(); return r.startContainer === document && r.startOffset === 0 && r.endContainer === document && r.endOffset === 0 && r.collapsed && r.commonAncestorContainer === document; })()"
    ));
    // `setStart(document, 0)` must not throw.
    eval(
        &mut rt,
        "(() => { const r = document.createRange(); r.setStart(document, 0); r.setEnd(document, 1); })()",
    );
    // setStart / setEnd on a text node; toString slices the text.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const t = document.getElementById('para').firstChild; const r = document.createRange(); r.setStart(t, 0); r.setEnd(t, 4); return r.toString(); })()"
        ),
        "Para"
    );
    // Setting start past end pulls end along (collapse to the new point).
    assert!(eval_bool(
        &mut rt,
        "(() => { const t = document.getElementById('para').firstChild; const r = document.createRange(); r.setStart(t, 0); r.setEnd(t, 4); r.setStart(t, 6); return r.collapsed && r.startOffset === 6 && r.endOffset === 6; })()"
    ));
    // selectNode / selectNodeContents.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const r = document.createRange(); r.selectNode(document.getElementById('para')); return r.toString(); })()"
        ),
        "Para One"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.toString(); })()"
        ),
        "Para One"
    );
    // collapse(toStart) / collapse(). The container is the
    // `<p>` element, so the offsets are CHILD indices (1 child),
    // not character offsets: collapse() lands at offset 1.
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); r.collapse(true); return r.collapsed && r.startOffset === 0; })()"
    ));
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); r.collapse(); return r.collapsed && r.startOffset === 1 && r.toString() === ''; })()"
    ));
    // cloneRange is independent (offsets on the TEXT node,
    // where they are character offsets).
    assert!(eval_bool(
        &mut rt,
        "(() => { const t = document.getElementById('para').firstChild; const r = document.createRange(); r.setStart(t, 0); r.setEnd(t, 8); const c = r.cloneRange(); c.setStart(t, 5); return r.startOffset === 0 && c.startOffset === 5 && c.toString() === 'One'; })()"
    ));
    // setStartBefore / setEndAfter span the node.
    assert_eq!(
        eval_str(
            &mut rt,
            "(() => { const r = document.createRange(); const p = document.getElementById('para'); r.setStartBefore(p); r.setEndAfter(p); return r.toString(); })()"
        ),
        "Para One"
    );
    // commonAncestorContainer of a text range is the text's parent.
    assert!(eval_bool(
        &mut rt,
        "(() => { const t = document.getElementById('para').firstChild; const r = document.createRange(); r.setStart(t, 0); r.setEnd(t, 4); return r.commonAncestorContainer === document.getElementById('para'); })()"
    ));
    // M236: offsets past the node length throw
    // IndexSizeError (spec; previously clamped).
    assert!(eval_bool(
        &mut rt,
        "(() => { const t = document.getElementById('para').firstChild; const r = document.createRange(); let name = ''; try { r.setStart(t, 99); } catch (e) { name = e.name; } return name === 'IndexSizeError'; })()"
    ));
    // `new Range()` starts at the document root too.
    assert!(eval_bool(
        &mut rt,
        "(() => { const r = new Range(); return r.startContainer === document && r.collapsed; })()"
    ));
}

// §3 Gate 0 — rects without a layout hook throw a TypeError
// (never fake zeros); `shadowRoot` is `null`.
#[test]
fn range_rects_no_hook_throw() {
    let mut rt = new_rt();
    let err = eval_err(
        &mut rt,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.getBoundingClientRect(); })()",
    );
    assert!(err.contains("TypeError"), "range rect error: {err}");
    let err = eval_err(
        &mut rt,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('para')); return r.getClientRects(); })()",
    );
    assert!(err.contains("TypeError"), "range rects error: {err}");
    let err = eval_err(
        &mut rt,
        "document.getElementById('para').getBoundingClientRect()",
    );
    assert!(err.contains("TypeError"), "element rect error: {err}");
    let err = eval_err(
        &mut rt,
        "document.getElementById('para').getClientRects()",
    );
    assert!(err.contains("TypeError"), "element rects error: {err}");
}

#[test]
fn element_shadow_root_null() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('para').shadowRoot === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('inp').shadowRoot === null"
    ));
}

// §3 Gate 0 — `Node.contains` (M54, found by Gate 1: the
// Playwright text engine calls `document.head.contains(el)`
// for every element).
#[test]
fn node_contains() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('app').contains(document.getElementById('para'))"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('para').contains(document.getElementById('para'))"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.contains(document.getElementById('para'))"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('para').contains(document.getElementById('app'))"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('para').contains(null)"
    ));
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('para').contains(document.createElement('div'))"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.head.contains(document.createElement('div')) === false"
    ));
    let err = eval_err(&mut rt, "document.getElementById('para').contains({})");
    assert!(err.contains("TypeError"), "contains({{}}) error: {err}");
}

// §3 Gate 0 — `ShadowRoot` global (M54, found by Gate 3:
// Puppeteer's PQuery `domSort` runs `node instanceof
// ShadowRoot` for every `::-p-text` result). No shadow DOM
// exists, so nothing is ever an instance — but the global
// must exist for the check to evaluate instead of throwing.
#[test]
fn shadow_root_global() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "typeof ShadowRoot"), "function");
    assert_eq!(eval_str(&mut rt, "ShadowRoot.name"), "ShadowRoot");
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('para') instanceof ShadowRoot"
    ));
    assert!(eval_bool(
        &mut rt,
        "ShadowRoot.prototype.constructor === ShadowRoot"
    ));
    for src in ["new ShadowRoot()", "ShadowRoot()"] {
        let err = eval_err(&mut rt, src);
        assert!(err.contains("Illegal constructor"), "{src} error: {err}");
    }
}

// §3 Gate 0 — img members in the bare runtime (no image
// hook): absolute `src` resolves to itself, `complete` is
// `false` (never attempted), natural size 0; no `src` →
// `complete` is `true`, natural size 0, `src` is `""`.
#[test]
fn img_members_bare_runtime() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('good').src"),
        "https://example.com/a.png"
    );
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('good').complete"
    ));
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('good').naturalWidth"),
        0.0
    );
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('good').naturalHeight"),
        0.0
    );
    assert_eq!(eval_str(&mut rt, "document.getElementById('nosrc').src"), "");
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('nosrc').complete"
    ));
    assert_eq!(
        eval_num(&mut rt, "document.getElementById('nosrc').naturalWidth"),
        0.0
    );
    // The setter updates the attribute (no fetch from a binding).
    eval(
        &mut rt,
        "document.getElementById('nosrc').src = 'https://example.com/b.png'",
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('nosrc').src"),
        "https://example.com/b.png"
    );
    assert!(!eval_bool(
        &mut rt,
        "document.getElementById('nosrc').complete"
    ));
}
