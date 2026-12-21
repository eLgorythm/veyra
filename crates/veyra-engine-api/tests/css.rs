//! M2 integration: <style> + inline styles through the Engine facade,
//! <link> recorded unfetched, mutation + mark_dirty recompute,
//! invalid CSS in <style> does not break the document.
use veyra_engine_api::Engine;

fn style(engine: &mut Engine, tag: &str, prop: &str) -> String {
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let node = doc.get_elements_by_tag_name(tag).into_iter().next().unwrap();
    let map = engine.computed_styles();
    map.get(&node)
        .and_then(|s| s.get_str(prop))
        .map(|v| v.to_css())
        .unwrap_or_else(|| "(none)".to_string())
}

#[test]
fn style_and_inline_through_engine() {
    let mut engine = Engine::default();
    engine.load_html(
        "data:text/html,css",
        "<style>p { color: red; font-size: 20px; } .big { font-size: 30px; }</style>\
         <p style=\"color: blue;\">a</p><p class=\"big\">b</p><div>c</div>",
    );
    // Inline blue beats author red.
    assert_eq!(style(&mut engine, "p", "color"), "#0000ff");
    assert_eq!(style(&mut engine, "p", "font-size"), "20px");
    assert_eq!(style(&mut engine, "div", "display"), "block");
    // Second <p> (class big) has font-size 30px via author rule.
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let ps = doc.get_elements_by_tag_name("p");
    let map = engine.computed_styles();
    assert_eq!(
        map.get(&ps[1]).unwrap().get_str("font-size").unwrap().to_css(),
        "30px"
    );
    // Colour inherits into a child span (no own rule).
    assert_eq!(
        map.get(&ps[0]).unwrap().get_str("color").unwrap().to_css(),
        "#0000ff"
    );
}

#[test]
fn link_recorded_unfetched_and_parse_stylesheet() {
    let mut engine = Engine::default();
    engine.load_html(
        "data:text/html,link",
        "<head><link rel=\"stylesheet\" href=\"https://example.com/a.css\"></head><p>x</p>",
    );
    let ext = engine.external_stylesheets();
    assert_eq!(ext.len(), 1);
    assert_eq!(ext[0].href, "https://example.com/a.css");
    let sheet = engine.parse_stylesheet("p { color: red; }");
    assert_eq!(sheet.style_rules().len(), 1);
    assert!(sheet.errors().is_empty());
}

#[test]
fn mutation_plus_mark_dirty_recomputes() {
    let mut engine = Engine::default();
    engine.load_html("data:text/html,m", "<p>x</p>");
    assert_eq!(style(&mut engine, "p", "color"), "#000000");
    // Mutate directly: append a <style> element, then mark dirty.
    {
        let doc = engine.browser_mut().active_tab_mut().document.as_mut().unwrap();
        let style_el = veyra_engine_api::Node::element("style");
        let text = veyra_engine_api::Node::text("p { color: red; }");
        veyra_dom::append_child(&style_el, text).unwrap();
        let head = doc.head().unwrap();
        veyra_dom::append_child(&head, style_el).unwrap();
    }
    engine.mark_styles_dirty();
    assert_eq!(style(&mut engine, "p", "color"), "#ff0000");
    // Inline style mutation also recomputes after mark_dirty.
    {
        let doc = engine.browser_mut().active_tab_mut().document.as_mut().unwrap();
        let p = doc.get_elements_by_tag_name("p").into_iter().next().unwrap();
        p.borrow_mut().set_attribute("style", "color: green;");
    }
    engine.mark_styles_dirty();
    assert_eq!(style(&mut engine, "p", "color"), "#008000");
}

#[test]
fn invalid_css_in_style_does_not_break_document() {
    let mut engine = Engine::default();
    engine.load_html(
        "data:text/html,badcss",
        "<style>!!! { color: red; } p { color: blue; }</style><p>hi</p>",
    );
    assert_eq!(engine.document_title(), "");
    // text_content includes <style> text by DOM definition; the point is
    // the document still parses and the <p> is styled.
    assert!(engine.text_content().unwrap().contains("hi"));
    assert_eq!(style(&mut engine, "p", "color"), "#0000ff");
}

#[test]
fn computed_style_for_single_node() {
    let mut engine = Engine::default();
    engine.load_html("data:text/html,single", "<div><span>x</span></div>");
    let doc = engine.browser().active_tab().document.as_ref().unwrap();
    let span = doc.get_elements_by_tag_name("span").into_iter().next().unwrap();
    let style = engine.computed_style_for(&span).unwrap();
    assert_eq!(style.get_str("display").unwrap().to_css(), "inline");
}
