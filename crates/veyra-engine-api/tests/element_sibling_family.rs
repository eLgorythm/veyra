//! Engine-level sibling-family tests (M171, chain item 15):
//! `lastElementChild` / `childElementCount` /
//! `previousElementSibling` / `nextElementSibling` — presence,
//! element-only filtering (text / comment siblings skipped),
//! null edges, identity with `children[...]`, `document`
//! reads, liveness (append / remove / insertBefore), and the
//! D1 over-exposure pin (`document` / doctype read `null` for
//! the sibling pair). No live internet is used.

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr).unwrap() {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

const PAGE: &str = "<!DOCTYPE html><html><body>\
    <div id=\"a\">text<span id=\"s1\"></span><!--c--><span id=\"s2\"></span>tail</div>\
    <div id=\"b\"><span id=\"s3\"></span>tail</div>\
    <p id=\"c\">only text</p><div id=\"d\"></div>\
    <div id=\"row\"><span id=\"r1\"></span>sep<span id=\"r2\"></span><!--x--><span id=\"r3\"></span></div>\
    </body></html>";

#[test]
fn last_element_child_is_the_last_element() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('a').lastElementChild.id"
        ),
        "s2"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('b').lastElementChild.id"
        ),
        "s3"
    );
}

#[test]
fn last_element_child_null_edges() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').lastElementChild === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('d').lastElementChild === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').firstChild.lastElementChild === null"
    ));
}

#[test]
fn last_element_child_identity_with_children_last() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('a').lastElementChild === document.getElementById('a').children[document.getElementById('a').children.length - 1]"
    ));
}

#[test]
fn document_last_element_child_is_html() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(&mut engine, "document.lastElementChild.tagName"),
        "HTML"
    );
    assert!(eval_bool(
        &mut engine,
        "document.lastElementChild === document.documentElement"
    ));
}

#[test]
fn child_element_count_counts_elements_only() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('a').childElementCount"
        ),
        2.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('b').childElementCount"
        ),
        1.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('c').childElementCount"
        ),
        0.0
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "document.getElementById('d').childElementCount"
        ),
        0.0
    );
    assert_eq!(
        eval_num(&mut engine, "document.childElementCount"),
        1.0
    );
}

#[test]
fn child_element_count_type_is_number() {
    let mut engine = engine_with(PAGE);
    assert_eq!(
        eval_str(
            &mut engine,
            "typeof document.getElementById('a').childElementCount"
        ),
        "number"
    );
}

#[test]
fn siblings_skip_text_and_comments() {
    let mut engine = engine_with(PAGE);
    // #r2 sits between text ("sep") and a comment; both
    // directions skip to the element.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('r2').previousElementSibling.id"
        ),
        "r1"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('r2').nextElementSibling.id"
        ),
        "r3"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('r1').nextElementSibling.id"
        ),
        "r2"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('r3').previousElementSibling.id"
        ),
        "r2"
    );
}

#[test]
fn sibling_null_edges() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('r1').previousElementSibling === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('r3').nextElementSibling === null"
    ));
    // A lone element has no element siblings either way.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('s3').previousElementSibling === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('s3').nextElementSibling === null"
    ));
}

#[test]
fn text_and_comment_nodes_read_siblings() {
    let mut engine = engine_with(PAGE);
    // The text node "sep" between #r1 and #r2 (CharacterData
    // has the pair per spec §4.2.7).
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('row').childNodes[1].previousElementSibling.id"
        ),
        "r1"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('row').childNodes[1].nextElementSibling.id"
        ),
        "r2"
    );
    // The comment node between #r2 and #r3.
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('row').childNodes[3].previousElementSibling.id"
        ),
        "r2"
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "document.getElementById('row').childNodes[3].nextElementSibling.id"
        ),
        "r3"
    );
}

#[test]
fn detached_node_reads_null_siblings() {
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "var x = document.createElement('span'); x.previousElementSibling === null && x.nextElementSibling === null"
    ));
}

#[test]
fn liveness_append_remove_insert() {
    let mut engine = engine_with(PAGE);
    // #d is empty; appending moves lastElementChild + count.
    // (`var`, not `const`: each step is a separate evaluate in
    // the same realm, and Boa rejects a duplicate lexical
    // declaration across evaluates.)
    assert!(eval_bool(
        &mut engine,
        "var d = document.getElementById('d'); \
         var n = document.createElement('em'); n.id = 'new'; \
         d.appendChild(n); d.lastElementChild === n && d.childElementCount === 1"
    ));
    // Prepending moves the sibling pointers of the old child.
    assert!(eval_bool(
        &mut engine,
        "var m = document.createElement('strong'); m.id = 'pre'; \
         d.insertBefore(m, d.firstChild); \
         d.lastElementChild.id === 'new' && n.previousElementSibling === m && m.nextElementSibling === n"
    ));
    // Removing the first element falls the count back.
    assert!(eval_bool(
        &mut engine,
        "d.removeChild(m); d.childElementCount === 1 && d.lastElementChild.id === 'new' && n.previousElementSibling === null"
    ));
    // Removing the last element leaves null + 0.
    assert!(eval_bool(
        &mut engine,
        "d.removeChild(n); d.lastElementChild === null && d.childElementCount === 0"
    ));
}

#[test]
fn document_and_doctype_sibling_pair_read_null() {
    // M171 D1 (pinned, not spec-faithful): the sibling pair
    // lives on the Node proto, so Document / DocumentType
    // over-expose it. The VALUES follow the tree: the
    // document has no parent (both null); the doctype has no
    // preceding sibling (null) and `<html>` follows it.
    let mut engine = engine_with(PAGE);
    assert!(eval_bool(
        &mut engine,
        "document.previousElementSibling === null && document.nextElementSibling === null"
    ));
    assert!(eval_bool(
        &mut engine,
        "document.doctype.previousElementSibling === null && document.doctype.nextElementSibling === document.documentElement"
    ));
}

#[test]
fn accessors_are_get_only() {
    let mut engine = engine_with(PAGE);
    // Assigning does not stick (get-only accessor); the
    // descriptor has a getter and no setter.
    assert!(eval_bool(
        &mut engine,
        "var el = document.getElementById('a'); \
         var d = Object.getOwnPropertyDescriptor(Node.prototype, 'lastElementChild'); \
         typeof d.get === 'function' && d.set === undefined"
    ));
    assert!(eval_bool(
        &mut engine,
        "var el = document.getElementById('a'); \
         el.lastElementChild = null; el.lastElementChild !== null"
    ));
}
