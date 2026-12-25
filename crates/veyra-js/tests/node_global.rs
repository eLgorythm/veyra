// Global `Node` constructor + traversal accessors tests (M29).
//
// Each test builds a runtime from a small parsed HTML fixture and
// evaluates JS through it (the M24/M28 pattern: observations are
// read back as plain JS values through `eval`).

#![cfg(feature = "js")]

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body><div id=\"app\"><div id=\"target\">hi</div><div id=\"sibling\">sib</div><div id=\"two\" data-a=\"1\" data-b=\"2\">x</div></div></body></html>";

fn new_rt() -> BoaRuntime {
    BoaRuntime::new(&parse_document(HTML).document).expect("runtime builds")
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "node_global_test").expect("eval succeeds")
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
    rt.eval(src, "node_global_test").unwrap_err().to_string()
}

// §4.2.1 — the 12 numeric constants, exactly 1–12.
#[test]
fn node_constants() {
    let mut rt = new_rt();
    assert_eq!(
        eval_json(
            &mut rt,
            "[Node.ELEMENT_NODE, Node.ATTRIBUTE_NODE, Node.TEXT_NODE, \
             Node.CDATA_SECTION_NODE, Node.ENTITY_REFERENCE_NODE, Node.ENTITY_NODE, \
             Node.PROCESSING_INSTRUCTION_NODE, Node.COMMENT_NODE, Node.DOCUMENT_NODE, \
             Node.DOCUMENT_TYPE_NODE, Node.DOCUMENT_FRAGMENT_NODE, Node.NOTATION_NODE]"
        ),
        "[1,2,3,4,5,6,7,8,9,10,11,12]"
    );
}

// §4.2.2 — `typeof Node` / `Node.name`.
#[test]
fn node_typeof_name() {
    let mut rt = new_rt();
    assert_eq!(eval_str(&mut rt, "typeof Node"), "function");
    assert_eq!(eval_str(&mut rt, "Node.name"), "Node");
}

// §4.2.3 — `Node.prototype` IS the `node_proto` object.
//
// NOTE (M54 update): the M29 comment below said an element
// reaches `Node.prototype` in two hops (div → element_proto →
// node_proto). M54 inserts the per-tag and Element/HTMLElement
// protos, so the chain is now four hops: div →
// HTMLDivElement.prototype → HTMLElement.prototype →
// Element.prototype → Node.prototype. The identity claim is
// unchanged — `Node.prototype` is the `node_proto` object
// itself — verified here: a text node's direct prototype IS
// `node_proto`; an element reaches it in four hops;
// `isPrototypeOf` sees it through the chain. Plus
// `Node.prototype.constructor === Node`.
#[test]
fn node_prototype_identity() {
    let mut rt = new_rt();
    // M242: text nodes chain Text → CharacterData → Node
    // → EventTarget (was directly Node.prototype).
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(document.createTextNode('x')) === Text.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Text.prototype) === CharacterData.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Node.prototype) === EventTarget.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('div') instanceof EventTarget"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(document.createElement('div')) === HTMLDivElement.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(document.createElement('div'))))) === Node.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Object.getPrototypeOf(document.createElement('div'))) === HTMLElement.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(document.createElement('div')))) === Element.prototype"
    ));
    assert!(eval_bool(
        &mut rt,
        "Node.prototype.isPrototypeOf(document.createElement('div'))"
    ));
    assert!(eval_bool(
        &mut rt,
        "Node.prototype.isPrototypeOf(document)"
    ));
    assert!(eval_bool(&mut rt, "Node.prototype.constructor === Node"));
}

// §4.2.4 — `instanceof Node` for elements and the document.
#[test]
fn node_instanceof_element() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.createElement('div') instanceof Node"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target') instanceof Node"
    ));
    assert!(eval_bool(&mut rt, "document instanceof Node"));
    assert!(eval_bool(&mut rt, "document.body instanceof Node"));
}

// §4.2.5 — `instanceof Node` for text and comment nodes.
#[test]
fn node_instanceof_text_comment() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.createTextNode('x') instanceof Node"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createComment('c') instanceof Node"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').firstChild instanceof Node"
    ));
}

// §4.2.6 — `instanceof Node` is false for non-nodes.
#[test]
fn node_instanceof_negative() {
    let mut rt = new_rt();
    assert!(!eval_bool(&mut rt, "({} instanceof Node)"));
    assert!(!eval_bool(&mut rt, "([] instanceof Node)"));
    assert!(!eval_bool(&mut rt, "(new Event('x') instanceof Node)"));
    assert!(!eval_bool(&mut rt, "('x' instanceof Node)"));
}

// §4.2.7 — `new Node()` and `Node()` both throw TypeError
// "Illegal constructor".
#[test]
fn node_new_throws() {
    let mut rt = new_rt();
    let err = eval_err(&mut rt, "new Node()");
    assert!(
        err.contains("Illegal constructor"),
        "new Node() error: {err}"
    );
    let err = eval_err(&mut rt, "Node()");
    assert!(err.contains("Illegal constructor"), "Node() error: {err}");
    // The constructor itself is still a function, not a plain value.
    assert_eq!(eval_str(&mut rt, "typeof Node"), "function");
}

// §4.2.8 — `nodeValue` on text nodes: read, set, identity.
#[test]
fn node_value_text() {
    let mut rt = new_rt();
    assert_eq!(
        eval_str(
            &mut rt,
            "document.getElementById('target').firstChild.nodeValue"
        ),
        "hi"
    );
    eval(
        &mut rt,
        "document.getElementById('target').firstChild.nodeValue = 'bye'",
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "document.getElementById('target').firstChild.nodeValue"
        ),
        "bye"
    );
    // The set is in place: `textContent` and `childNodes[0]`
    // observe the same value.
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('target').textContent"),
        "bye"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "document.getElementById('target').childNodes[0].nodeValue"
        ),
        "bye"
    );
    // Comment nodes carry their data too.
    assert_eq!(
        eval_str(&mut rt, "document.createComment('cmt').nodeValue"),
        "cmt"
    );
}

// §4.2.9 — `nodeValue` is null for elements/documents, and the
// setter on them is a silent no-op.
#[test]
fn node_value_null() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').nodeValue === null"
    ));
    assert!(eval_bool(&mut rt, "document.nodeValue === null"));
    eval(
        &mut rt,
        "document.getElementById('target').nodeValue = 'zz'",
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').nodeValue === null"
    ));
    // No throw, and the element's text is untouched.
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('target').textContent"),
        "hi"
    );
}

// §4.2.10 — traversal: first/last child, siblings, wrapper
// identity, null at the edges.
#[test]
fn node_traversal() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('app').firstChild === document.getElementById('target')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('app').lastChild === document.getElementById('two')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').nextSibling === document.getElementById('sibling')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('sibling').previousSibling === document.getElementById('target')"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').previousSibling === null"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('two').nextSibling === null"
    ));
    // Wrapper identity: `firstChild === childNodes[0]`.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('app').firstChild === document.getElementById('app').childNodes[0]"
    ));
    // A leaf has no children.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').firstChild !== null"
    ));
    assert_eq!(
        eval_num(
            &mut rt,
            "document.getElementById('target').childNodes.length"
        ),
        1.0
    );
    // `parentNode` still agrees with the traversal.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').parentNode === document.getElementById('app')"
    ));
}

// §4.2.11 — `ownerDocument`: nodes report the document, the
// document itself reports null.
#[test]
fn node_owner_document() {
    let mut rt = new_rt();
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').ownerDocument === document"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').firstChild.ownerDocument === document"
    ));
    assert!(eval_bool(
        &mut rt,
        "document.createElement('div').ownerDocument === document"
    ));
    assert!(eval_bool(&mut rt, "document.ownerDocument === null"));
}

// §4.2.12 — `attributes`: NamedNodeMap-minimal (length, [i],
// getNamedItem); `previewNode`-style loop; non-elements undefined.
#[test]
fn node_attributes() {
    let mut rt = new_rt();
    // No attributes → length 0, not undefined.
    assert_eq!(
        eval_num(
            &mut rt,
            "document.createElement('div').attributes.length"
        ),
        0.0
    );
    // Three attributes (`id` counts too): length, indexed name/value.
    assert_eq!(
        eval_num(
            &mut rt,
            "document.getElementById('two').attributes.length"
        ),
        3.0
    );
    assert_eq!(
        eval_json(
            &mut rt,
            "[document.getElementById('two').attributes[0].name, \
             document.getElementById('two').attributes[0].value, \
             document.getElementById('two').attributes[1].name, \
             document.getElementById('two').attributes[1].value, \
             document.getElementById('two').attributes[2].name, \
             document.getElementById('two').attributes[2].value]"
        ),
        "[\"id\",\"two\",\"data-a\",\"1\",\"data-b\",\"2\"]"
    );
    assert_eq!(
        eval_str(
            &mut rt,
            "document.getElementById('two').attributes.getNamedItem('data-b').value"
        ),
        "2"
    );
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('two').attributes.getNamedItem('nope') === null"
    ));
    // The `previewNode`-style loop runs over the map.
    assert_eq!(
        eval_json(
            &mut rt,
            "(() => { const a = document.getElementById('two').attributes; const out = []; for (let i = 0; i < a.length; i++) out.push(a[i].name + '=' + a[i].value); return out; })()"
        ),
		"[\"id=two\",\"data-a=1\",\"data-b=2\"]"
    );
    // Non-elements have no `attributes`.
    assert!(eval_bool(
        &mut rt,
        "document.getElementById('target').firstChild.attributes === undefined"
    ));
}
