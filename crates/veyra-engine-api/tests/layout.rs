//! Engine-level layout integration tests (M3): HTML + `<style>` +
//! inline styles → geometry via `Engine::layout`; display:none
//! subtrees absent; dirty-flag invalidation; style-cache reuse.

use veyra_dom::traversal::get_elements_by_tag_name;
use veyra_engine_api::{Config, Engine};

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} != {b}");
}

#[test]
fn engine_layout_geometry_from_stylesheet_and_inline() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<style>div{width:200px;height:50px}</style>\
         <body style=\"margin:0\">\
         <div style=\"margin-left:auto;margin-right:auto\">hi</div>\
         <div style=\"display:none\"><p>hidden</p></div></body>",
    );
    // NodeRefs are Rc clones: take them before the layout borrow.
    let (divs, ps) = {
        let doc = engine.browser().active_tab().document.as_ref().unwrap();
        (
            get_elements_by_tag_name(&doc.root, "div"),
            get_elements_by_tag_name(&doc.root, "p"),
        )
    };
    let (x, w, h, hidden_absent) = {
        let tree = engine.layout(800.0, 600.0);
        let d = tree.find_by_node(&divs[0]).unwrap();
        // Author stylesheet width + inline auto margins centre it.
        (
            d.box_model.content.x,
            d.box_model.content.width,
            d.box_model.content.height,
            tree.find_by_node(&ps[0]).is_none(),
        )
    };
    approx(x, 300.0);
    approx(w, 200.0);
    approx(h, 50.0);
    // display:none subtree absent from the layout tree (DOM intact).
    assert_eq!(ps.len(), 1, "DOM still has the hidden <p>");
    assert!(hidden_absent);
    assert!(engine.layout_tree().is_some());
}

#[test]
fn engine_layout_reuses_cached_styles_on_second_layout() {
    let mut engine = Engine::default();
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:100px;height:10px\">hi</div></body>",
    );
    engine.layout(800.0, 600.0);
    let version = engine.style_engine().version;
    let count = engine.layout_count();
    // Second layout with no changes: no style recompute, no relayout.
    engine.layout(800.0, 600.0);
    assert_eq!(engine.style_engine().version, version);
    assert_eq!(engine.layout_count(), count);
}

#[test]
fn engine_layout_recomputes_after_mutation_and_dirty() {
    let mut engine = Engine::default();
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:100px;height:10px\">hi</div></body>",
    );
    engine.layout(800.0, 600.0);
    let count = engine.layout_count();
    // Direct DOM mutation: widen the div, then invalidate both.
    {
        let doc = engine
            .browser_mut()
            .active_tab_mut()
            .document
            .as_ref()
            .unwrap()
            .root
            .clone();
        let divs = get_elements_by_tag_name(&doc, "div");
        divs[0]
            .borrow_mut()
            .set_attribute("style", "width:300px;height:10px");
    }
    engine.mark_styles_dirty();
    engine.mark_layout_dirty();
    let divs = {
        let doc = engine.browser().active_tab().document.as_ref().unwrap();
        get_elements_by_tag_name(&doc.root, "div")
    };
    let width = {
        let tree = engine.layout(800.0, 600.0);
        tree.find_by_node(&divs[0]).unwrap().box_model.content.width
    };
    assert_eq!(engine.layout_count(), count + 1);
    approx(width, 300.0);
}

#[test]
fn engine_layout_default_document_is_empty_page() {
    let mut engine = Engine::default();
    // A fresh engine has an about:blank tab: html + body, no content.
    let tree = engine.layout(800.0, 600.0);
    assert!(tree.root.is_some());
    assert_eq!(tree.element_count(), 2);
    assert!(engine.layout_tree().is_some());
}

// ---- M9: grid hero + flex nav geometry through the Engine ----

#[test]
fn engine_layout_grid_hero_two_columns() {
    // CSS Grid §7.2.3: a grid hero splits 800px into two 400px
    // columns; the second cell starts at x=400.
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\">\
         <div style=\"display:grid;grid-template-columns:1fr 1fr;width:800px\">\
         <div style=\"height:100px\">left</div>\
         <div style=\"height:100px\">right</div></div></body>",
    );
    let divs = {
        let doc = engine.browser().active_tab().document.as_ref().unwrap();
        get_elements_by_tag_name(&doc.root, "div")
    };
    let tree = engine.layout(800.0, 600.0);
    let hero = tree.find_by_node(&divs[0]).unwrap();
    approx(hero.box_model.content.width, 800.0);
    approx(hero.box_model.content.height, 100.0);
    approx(tree.find_by_node(&divs[1]).unwrap().box_model.content.width, 400.0);
    approx(tree.find_by_node(&divs[2]).unwrap().box_model.content.x, 400.0);
}

#[test]
fn engine_layout_flex_nav_space_between() {
    // CSS Flexbox §9.2: space-between on an 800px nav with three
    // 100px items puts them at x=0, 350, 700.
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\">\
         <div style=\"display:flex;width:800px;justify-content:space-between\">\
         <div style=\"width:100px;height:20px\">a</div>\
         <div style=\"width:100px;height:20px\">b</div>\
         <div style=\"width:100px;height:20px\">c</div></div></body>",
    );
    let divs = {
        let doc = engine.browser().active_tab().document.as_ref().unwrap();
        get_elements_by_tag_name(&doc.root, "div")
    };
    let tree = engine.layout(800.0, 600.0);
    approx(tree.find_by_node(&divs[1]).unwrap().box_model.content.x, 0.0);
    approx(tree.find_by_node(&divs[2]).unwrap().box_model.content.x, 350.0);
    approx(tree.find_by_node(&divs[3]).unwrap().box_model.content.x, 700.0);
}

#[test]
#[cfg(feature = "js")]
fn engine_layout_js_classname_block_to_grid_relayouts() {
    // M7 dirty chain + M9 grid: a script flips a block div into a
    // grid via className, and the next layout must place the
    // children in two 100px columns of the 200px grid.
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<style>.grid{display:grid;grid-template-columns:1fr 1fr;width:200px}</style>\
         <body style=\"margin:0\">\
         <div id=\"g\"><div style=\"height:10px\">a</div><div style=\"height:10px\">b</div></div>\
         <script>document.getElementById('g').className = 'grid';</script></body>",
    );
    let divs = {
        let doc = engine.browser().active_tab().document.as_ref().unwrap();
        get_elements_by_tag_name(&doc.root, "div")
    };
    assert!(engine.script_errors().is_empty());
    let tree = engine.layout(800.0, 600.0);
    approx(tree.find_by_node(&divs[0]).unwrap().box_model.content.width, 200.0);
    approx(tree.find_by_node(&divs[1]).unwrap().box_model.content.width, 100.0);
    approx(tree.find_by_node(&divs[2]).unwrap().box_model.content.x, 100.0);
}

#[test]
fn evaluate_lays_out_once_then_is_noop_when_clean() {
    // M35: `evaluate_js` / `call_function_on` lay out first so
    // `getBoundingClientRect()` sees the current box — but a
    // clean tree must NOT rebuild: the first evaluate lays out
    // once, the second (and a callFunctionOn) are no-ops.
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test",
        "<body style=\"margin:0\"><div style=\"width:100px;height:10px\">hi</div></body>",
    );
    assert_eq!(engine.layout_count(), 0);
    let _ = engine.evaluate_js("1+1");
    assert_eq!(engine.layout_count(), 1, "first evaluate lays out once");
    let _ = engine.evaluate_js("1+1");
    assert_eq!(engine.layout_count(), 1, "second evaluate is a no-op when clean");
    let _ = engine.call_function_on("(function(){ return 1; })", None, &[], false, None);
    assert_eq!(
        engine.layout_count(),
        1,
        "callFunctionOn is a no-op when clean too"
    );
}
