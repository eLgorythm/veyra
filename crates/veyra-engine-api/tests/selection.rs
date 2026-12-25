//! Gate 0 (M58): global `Document`, `DOMRect` /
//! `DOMRectReadOnly`, `window.getSelection()` /
//! `document.getSelection()` + `Selection`, `document.createTreeWalker()`
//! + `TreeWalker` / `NodeFilter`, `Element.isContentEditable`,
//! and the `Range.selectNode` / `selectNodeContents`
//! `DocumentType` guard.
//!
//! No live internet: `data:` pages cover everything (the
//! rect test uses an inline-styled div — no resources).

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Bool(b)) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn throws(engine: &mut Engine, expr: &str) -> String {
    eval_str(
        engine,
        &format!(
            "(() => {{ try {{ {expr}; return 'no-throw'; }} catch (e) {{ return 'threw:' + e.constructor.name + ':' + e.message; }} }})()"
        ),
    )
}

fn goto_data(engine: &mut Engine, html: &str) {
    engine.navigate(&format!("data:text/html,{html}")).unwrap();
}

const TREE_HTML: &str = "<div id=\"root\"><div id=\"x\"><p id=\"y\">deep</p></div><p id=\"z\">last</p></div>";
const PARA_HTML: &str = "<p id=\"p\">Hello world</p>";
const EDIT_HTML: &str = "<div id=\"e\" contenteditable=\"true\"><span id=\"c\">x</span></div><div id=\"f\" contenteditable=\"false\"><span id=\"g\">y</span></div><div id=\"h\" contenteditable=\"inherit\"><span id=\"i\">z</span></div><div id=\"n\">plain</div>";

#[test]
#[cfg(feature = "js")]
fn document_global_shape() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(eval_str(&mut engine, "typeof Document"), "function");
    assert!(eval_bool(&mut engine, "document instanceof Document"));
    assert!(eval_bool(&mut engine, "document instanceof Node"));
    // M242: the main document is an HTMLDocument; its
    // constructor is HTMLDocument, chained to Document.
    assert!(eval_bool(
        &mut engine,
        "document.constructor === HTMLDocument"
    ));
    assert!(eval_bool(&mut engine, "document instanceof HTMLDocument"));
    assert!(eval_bool(
        &mut engine,
        "Document.prototype.constructor === Document"
    ));
    assert!(eval_bool(
        &mut engine,
        "Object.getPrototypeOf(Document.prototype) === Node.prototype"
    ));
    assert_eq!(
        eval_str(&mut engine, "Document.prototype.constructor.name"),
        "Document"
    );
}

#[test]
#[cfg(feature = "js")]
fn document_ctor_throws() {
    // M242: Document is constructible (spec); it mints a
    // plain Document, not an HTMLDocument. The plain call
    // still throws, as does `new HTMLDocument()`.
    let mut engine = Engine::new(Config::default());
    assert!(eval_bool(
        &mut engine,
        "(() => { const d = new Document(); return d instanceof Document && !(d instanceof HTMLDocument) && d.nodeType === 9; })()"
    ));
    assert!(throws(&mut engine, "Document()").starts_with("threw:TypeError"));
    assert!(throws(&mut engine, "new HTMLDocument()")
        .starts_with("threw:TypeError:Illegal constructor"));
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_construction_defaults() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(eval_str(&mut engine, "typeof DOMRect"), "function");
    assert_eq!(eval_str(&mut engine, "typeof DOMRectReadOnly"), "function");
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRect(); return r.x === 0 && r.y === 0 && r.width === 0 && r.height === 0 && r.top === 0 && r.left === 0 && r.right === 0 && r.bottom === 0; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRect(1, 2, 3, 4); return r.x === 1 && r.y === 2 && r.width === 3 && r.height === 4 && r.top === 2 && r.left === 1 && r.right === 4 && r.bottom === 6; })()"
    ));
    // NaN → 0, undefined → 0, strings coerce.
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRect(NaN, undefined, '5', 0); return r.x === 0 && r.y === 0 && r.width === 5 && r.height === 0; })()"
    ));
    // Setters move the derived edges.
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRect(1, 2, 3, 4); r.x = 10; r.width = 5; return r.x === 10 && r.left === 10 && r.right === 15 && r.top === 2; })()"
    ));
    // instanceof chain: DOMRect → DOMRectReadOnly → Object.
    assert!(eval_bool(
        &mut engine,
        "new DOMRect() instanceof DOMRect && new DOMRect() instanceof DOMRectReadOnly"
    ));
    assert!(eval_bool(
        &mut engine,
        "new DOMRectReadOnly() instanceof DOMRectReadOnly && !(new DOMRectReadOnly() instanceof DOMRect)"
    ));
    assert_eq!(
        eval_str(&mut engine, "DOMRect.prototype.constructor.name"),
        "DOMRect"
    );
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_plain_call_throws() {
    let mut engine = Engine::new(Config::default());
    assert!(throws(&mut engine, "DOMRect()")
        .starts_with("threw:TypeError:DOMRect constructor requires 'new'"));
    assert!(throws(&mut engine, "DOMRectReadOnly()")
        .starts_with("threw:TypeError:DOMRectReadOnly constructor requires 'new'"));
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_readonly_fields() {
    let mut engine = Engine::new(Config::default());
    // Sloppy-mode assignment to a getter-only accessor is
    // silently ignored (no setter on the readonly proto).
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRectReadOnly(1, 2, 3, 4); r.x = 9; r.width = 9; return r.x === 1 && r.width === 3 && r.right === 4; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRectReadOnly(1, 2, 3, 4); return JSON.stringify(r.toJSON()) === '{\"x\":1,\"y\":2,\"width\":3,\"height\":4,\"top\":2,\"right\":4,\"bottom\":6,\"left\":1}'; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_to_json_plain() {
    let mut engine = Engine::new(Config::default());
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = new DOMRect(1, 2, 3, 4); const j = r.toJSON(); return !(j instanceof DOMRect) && j.x === 1 && j.bottom === 6 && Object.keys(j).length === 8; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_from_rect_tier2() {
    let mut engine = Engine::new(Config::default());
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = DOMRect.fromRect({x: 1, y: 2, width: 3, height: 4}); return r instanceof DOMRect && r.x === 1 && r.right === 4; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = DOMRect.fromRect({width: 7}); return r.x === 0 && r.y === 0 && r.width === 7 && r.height === 0; })()"
    ));
    assert!(throws(&mut engine, "DOMRect.fromRect()")
        .starts_with("threw:TypeError:DOMRect.fromRect() requires an object argument"));
}

#[test]
#[cfg(feature = "js")]
fn rect_methods_return_dom_rect() {
    let mut engine = Engine::new(Config::default());
    goto_data(
        &mut engine,
        "<div id=\"b\" style=\"width:100px;height:50px\">x</div>",
    );
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.getElementById('b').getBoundingClientRect(); return r instanceof DOMRect && r instanceof DOMRectReadOnly && r.width === 100 && r.height === 50 && r.top === r.y && r.left === r.x && r.right === r.x + r.width && r.bottom === r.y + r.height; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const rs = document.getElementById('b').getClientRects(); return rs.length === 1 && rs[0] instanceof DOMRect && rs[0].width === 100 && rs[0].height === 50; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('b')); const a = r.getBoundingClientRect(); const b = document.getElementById('b').getBoundingClientRect(); return a instanceof DOMRect && a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('b')); const rs = r.getClientRects(); return rs.length === 1 && rs[0] instanceof DOMRect; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn selection_singleton_and_empty() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(eval_str(&mut engine, "typeof Selection"), "function");
    assert!(eval_bool(
        &mut engine,
        "window.getSelection() === document.getSelection()"
    ));
    assert!(eval_bool(
        &mut engine,
        "window.getSelection() === window.getSelection()"
    ));
    assert!(throws(&mut engine, "new Selection()")
        .starts_with("threw:TypeError:Illegal constructor"));
    assert_eq!(eval_num(&mut engine, "window.getSelection().rangeCount"), 0.0);
    assert_eq!(eval_str(&mut engine, "window.getSelection().toString()"), "");
    assert!(eval_bool(
        &mut engine,
        "window.getSelection().isCollapsed"
    ));
    assert!(eval_bool(
        &mut engine,
        "window.getSelection().anchorNode === null && window.getSelection().focusNode === null"
    ));
    assert_eq!(
        eval_num(&mut engine, "window.getSelection().anchorOffset"),
        0.0
    );
    assert!(throws(&mut engine, "window.getSelection().getRangeAt(0)")
        .starts_with("threw:DOMException:getRangeAt() index out of range"));
}

#[test]
#[cfg(feature = "js")]
fn selection_add_range_round_trip() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, PARA_HTML);
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('p')); window.getSelection().addRange(r); const s = window.getSelection(); return s.rangeCount === 1 && s.toString() === 'Hello world' && !s.isCollapsed; })()"
    ));
    // `selectNodeContents(p)` anchors on the ELEMENT (p, 0) →
    // (p, childCount 1) — not on its first text child.
    assert!(eval_bool(
        &mut engine,
        "(() => { const s = window.getSelection(); const p = document.getElementById('p'); return s.anchorNode === p && s.anchorOffset === 0 && s.focusNode === p && s.focusOffset === 1; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const s = window.getSelection(); const g = s.getRangeAt(0); return g instanceof Range && g.toString() === 'Hello world'; })()"
    ));
    assert!(throws(&mut engine, "window.getSelection().getRangeAt(1)")
        .starts_with("threw:DOMException:getRangeAt() index out of range"));
}

#[test]
#[cfg(feature = "js")]
fn selection_add_range_copies_boundaries() {
    // M236: spec behaviour — addRange stores the caller's
    // range itself (no copy); mutating it moves the
    // selection, and getRangeAt identity is stable. (This
    // test previously pinned the copying deviation.)
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, PARA_HTML);
    assert!(eval_bool(
        &mut engine,
        "(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById('p')); window.getSelection().addRange(r); const identity = window.getSelection().getRangeAt(0) === r; r.collapse(false); return identity && window.getSelection().toString() === ''; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "window.getSelection().getRangeAt(0) === window.getSelection().getRangeAt(0)"
    ));
}

#[test]
#[cfg(feature = "js")]
fn selection_collapse_remove_and_select_all() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, PARA_HTML);
    assert!(eval_bool(
        &mut engine,
        "(() => { const s = window.getSelection(); s.collapse(document.getElementById('p').firstChild, 3); return s.rangeCount === 1 && s.isCollapsed && s.anchorOffset === 3 && s.focusOffset === 3 && s.toString() === ''; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const s = window.getSelection(); s.removeAllRanges(); return s.rangeCount === 0 && s.toString() === '' && s.isCollapsed && s.anchorNode === null; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const s = window.getSelection(); s.selectAllChildren(document.getElementById('p')); return s.rangeCount === 1 && s.toString() === 'Hello world' && s.anchorOffset === 0 && s.focusOffset === 1; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn node_filter_constants() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(eval_str(&mut engine, "typeof NodeFilter"), "object");
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_ALL"), 4_294_967_295.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_ELEMENT"), 1.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_ATTRIBUTE"), 2.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_TEXT"), 4.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_CDATA_SECTION"), 8.0);
    assert_eq!(
        eval_num(&mut engine, "NodeFilter.SHOW_ENTITY_REFERENCE"),
        16.0
    );
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_ENTITY"), 32.0);
    assert_eq!(
        eval_num(&mut engine, "NodeFilter.SHOW_PROCESSING_INSTRUCTION"),
        64.0
    );
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_COMMENT"), 128.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_DOCUMENT"), 256.0);
    assert_eq!(
        eval_num(&mut engine, "NodeFilter.SHOW_DOCUMENT_TYPE"),
        512.0
    );
    assert_eq!(
        eval_num(&mut engine, "NodeFilter.SHOW_DOCUMENT_FRAGMENT"),
        1024.0
    );
    assert_eq!(eval_num(&mut engine, "NodeFilter.SHOW_NOTATION"), 2048.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.FILTER_ACCEPT"), 1.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.FILTER_REJECT"), 2.0);
    assert_eq!(eval_num(&mut engine, "NodeFilter.FILTER_SKIP"), 3.0);
    assert_eq!(
        eval_str(&mut engine, "typeof document.createTreeWalker"),
        "function"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_element_order() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id || n.tagName); return JSON.stringify(out); })()"
        ),
        "[\"root\",\"x\",\"y\",\"z\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_text_order() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.textContent); return JSON.stringify(out); })()"
        ),
        "[\"deep\",\"last\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_all_default() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    // Default `whatToShow` is SHOW_ALL: elements, text, and
    // (no comment in this fixture — the comment case is in
    // `treewalker_comment_node`).
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.nodeName); return JSON.stringify(out); })()"
        ),
        "[\"DIV\",\"DIV\",\"P\",\"#text\",\"P\",\"#text\"]"
    );
    assert_eq!(
        eval_num(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body); return w.whatToShow; })()"
        ),
        4_294_967_295.0
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_comment_node() {
    let mut engine = Engine::new(Config::default());
    goto_data(
        &mut engine,
        "<div id=\"root\"><p id=\"a\">one</p><!--c--><span id=\"b\">two</span></div>",
    );
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body, NodeFilter.SHOW_COMMENT); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.nodeName + ':' + n.nodeType + ':' + n.nodeValue); return JSON.stringify(out); })()"
        ),
        "[\"#comment:8:c\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_filter_reject_vs_skip() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    // REJECT on #x: the whole subtree is skipped — #y never
    // appears.
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, { acceptNode(n) { return n.id === 'x' ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT; } }); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()"
        ),
        "[\"z\"]"
    );
    // SKIP on #x: the node is skipped but its subtree is
    // searched — #y appears.
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, { acceptNode(n) { return n.id === 'x' ? NodeFilter.FILTER_SKIP : NodeFilter.FILTER_ACCEPT; } }); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()"
        ),
        "[\"y\",\"z\"]"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_filter_function_form() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT, function(n) { return n.id === 'y' ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP; }); const out = []; let n; while ((n = w.nextNode()) !== null) out.push(n.id); return JSON.stringify(out); })()"
        ),
        "[\"y\"]"
    );
    // A non-function, non-object filter throws.
    assert!(throws(
        &mut engine,
        "document.createTreeWalker(document.body, 1, 42)"
    )
    .starts_with("threw:TypeError:"));
    // A non-Node root throws.
    assert!(throws(&mut engine, "document.createTreeWalker('x')")
        .starts_with("threw:TypeError:"));
}

#[test]
#[cfg(feature = "js")]
fn treewalker_current_node_and_parent() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    assert!(eval_bool(
        &mut engine,
        "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); return w.root === document.getElementById('root') && w.whatToShow === 1 && w.currentNode === document.getElementById('root') && w.filter === null; })()"
    ));
    assert!(eval_bool(
        &mut engine,
        "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); w.firstChild(); return w.currentNode.id === 'x' && w.nextSibling().id === 'z' && w.previousSibling().id === 'x' && w.lastChild().id === 'y' && w.parentNode().id === 'x' && w.nextNode().id === 'y'; })()"
    ));
    // `currentNode` setter accepts any node (no whatToShow
    // check): set to #z, `nextNode` is null.
    assert!(eval_bool(
        &mut engine,
        "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); w.currentNode = document.getElementById('z'); return w.currentNode.id === 'z' && w.nextNode() === null; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn treewalker_next_node_from_leaf() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    // The leaf fallback: `nextNode` from the text node "deep"
    // is #z (the parent's next sibling) — not null. (The
    // first draft returned null here; fixed before Gate 0.)
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.body); w.nextNode(); w.nextNode(); w.nextNode(); w.nextNode(); const cur = w.currentNode.textContent; const nxt = w.nextNode(); return cur + '|' + (nxt ? nxt.id : 'null'); })()"
        ),
        "deep|z"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_previous_node_parent_fallback() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    // The parent fallback: `previousNode` from #y (a first
    // child) is #x (its parent) — not null. (The first draft
    // returned null here; fixed before Gate 0.)
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); w.nextNode(); w.nextNode(); return w.currentNode.id + '|' + w.previousNode().id; })()"
        ),
        "y|x"
    );
    // `previousNode` from #z is #x (previous sibling ACCEPT
    // is returned directly, NOT descended into — the spec's
    // asymmetry: `previousNode` is not the exact inverse of
    // `nextNode`).
    assert_eq!(
        eval_str(
            &mut engine,
            "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); w.nextNode(); w.nextNode(); w.nextNode(); return w.currentNode.id + '|' + w.previousNode().id; })()"
        ),
        "z|x"
    );
}

#[test]
#[cfg(feature = "js")]
fn treewalker_first_child_stays_inside() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, TREE_HTML);
    // `firstChild` of #y (SHOW_ELEMENT) is null — #y has no
    // element children, and the walk must NOT leak to #y's
    // siblings. (The recursive draft leaked to #z here; fixed
    // before Gate 0.)
    assert!(eval_bool(
        &mut engine,
        "(() => { const w = document.createTreeWalker(document.getElementById('root'), NodeFilter.SHOW_ELEMENT); w.currentNode = document.getElementById('y'); return w.firstChild() === null && w.lastChild() === null; })()"
    ));
}

#[test]
#[cfg(feature = "js")]
fn is_content_editable_values() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, EDIT_HTML);
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('e').isContentEditable"
    ));
    // Inheritance: the span inherits `true` from its parent.
    assert!(eval_bool(
        &mut engine,
        "document.getElementById('c').isContentEditable"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('f').isContentEditable"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('g').isContentEditable"
    ));
    // `inherit` with no editable ancestor → false.
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('h').isContentEditable"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('i').isContentEditable"
    ));
    assert!(!eval_bool(
        &mut engine,
        "document.getElementById('n').isContentEditable"
    ));
    assert!(!eval_bool(&mut engine, "document.body.isContentEditable"));
}

#[test]
#[cfg(feature = "js")]
fn dom_rect_serializes_by_value() {
    // M58 deviation fix: a DOMRect returned with `returnByValue`
    // (CDP `Runtime.evaluate`, BiDi `script.evaluate`) must
    // serialize as its `toJSON()` shape — the frozen
    // `cdp-raf-rect.mjs` reads the rect object itself, and
    // without this branch the serializer refused it (prototype
    // is not `Object.prototype`) and the gate read `undefined`.
    let mut engine = Engine::new(Config::default());
    goto_data(
        &mut engine,
        "<div id=\"b\" style=\"width:100px;height:50px\">x</div>",
    );
    let id = match engine.evaluate_js("document.getElementById('b').getBoundingClientRect()") {
        Ok(JsValue::Object(id)) => id,
        other => panic!("rect is not an object: {other:?}"),
    };
    let json = engine
        .serialize_object(id, 4)
        .expect("DOMRect serializes by value")
        .to_json()
        .expect("rect tree is JSON-shaped");
    assert_eq!(json["width"].as_f64(), Some(100.0));
    assert_eq!(json["height"].as_f64(), Some(50.0));
    assert_eq!(json["top"].as_f64(), json["y"].as_f64());
    assert_eq!(json["left"].as_f64(), json["x"].as_f64());
    assert_eq!(
        json["right"].as_f64(),
        Some(json["x"].as_f64().unwrap() + 100.0)
    );
    assert_eq!(
        json["bottom"].as_f64(),
        Some(json["y"].as_f64().unwrap() + 50.0)
    );
    // An array of rects (`getClientRects`) serializes too.
    let id2 = match engine.evaluate_js("document.getElementById('b').getClientRects()") {
        Ok(JsValue::Object(id)) => id,
        other => panic!("rects is not an object: {other:?}"),
    };
    let json2 = engine
        .serialize_object(id2, 4)
        .expect("rect array serializes by value")
        .to_json()
        .expect("rect array tree is JSON-shaped");
    assert_eq!(json2[0]["width"].as_f64(), Some(100.0));
}

#[test]
#[cfg(feature = "js")]
fn select_node_doctype_throws() {
    let mut engine = Engine::new(Config::default());
    goto_data(&mut engine, "<!DOCTYPE html><p id=\"p\">x</p>");
    // Fixture check: the parser puts the doctype first.
    assert_eq!(eval_num(&mut engine, "document.firstChild.nodeType"), 10.0);
    assert!(throws(
        &mut engine,
        "document.createRange().selectNode(document.firstChild)"
    )
    .starts_with("threw:DOMException:"));
    assert!(throws(
        &mut engine,
        "document.createRange().selectNodeContents(document.firstChild)"
    )
    .starts_with("threw:DOMException:"));
}
