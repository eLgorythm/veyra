//! Integration tests: HTML parsing against fixture files and inline input.

use veyra_dom::outer_html;
use veyra_html::{parse_document, parse_fragment};

fn fixture(name: &str) -> String {
    let path = format!(
        "{}/../../tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

#[test]
fn basic_fixture_parses_completely() {
    let out = parse_document(&fixture("basic.html"));
    assert!(!out.document.quirks_mode);
    assert_eq!(out.document.title(), "Veyra Test Page");
    assert!(out.diagnostics.is_empty(), "diagnostics: {:?}", out.diagnostics);
    let html = outer_html(&out.document.root);
    assert!(html.contains("<h1 id=\"main-title\">Hello, Veyra</h1>"));
    assert!(html.contains("lighter way"));
    assert!(html.contains("&amp;"));
    assert_eq!(
        out.document
            .get_elements_by_tag_name("li")
            .len(),
        2
    );
    assert!(out
        .document
        .get_element_by_id("main-title")
        .is_some());
}

#[test]
fn malformed_fixture_recovers_without_panicking() {
    let out = parse_document(&fixture("malformed.html"));
    // Missing doctype → quirks mode.
    assert!(out.document.quirks_mode);
    assert_eq!(out.document.title(), "Broken");
    let html = outer_html(&out.document.root);
    assert!(html.contains("one"));
    assert!(html.contains("two"));
    assert!(html.contains("cell1"));
    assert!(html.contains("cell3"));
    assert!(html.contains("unclosed at end"));
    assert!(!out.diagnostics.is_empty());
}

#[test]
fn table_fixture_autocloses_cells() {
    let out = parse_document(&fixture("table.html"));
    let html = outer_html(&out.document.root);
    assert!(html.contains("<td>Ada</td>"));
    assert!(html.contains("<td>95</td>"));
    assert!(html.contains("<th>Name</th>"));
}

#[test]
fn form_fixture_keeps_values_and_raw_script() {
    let out = parse_document(&fixture("form.html"));
    let html = outer_html(&out.document.root);
    assert!(html.contains("value=\"el\""));
    assert!(html.contains("Hello &amp; welcome"));
    assert!(html.contains("<script>var x = 1 < 2 && true;</script>"));
    assert_eq!(out.document.get_elements_by_tag_name("option").len(), 2);
}

#[test]
fn entities_and_comments() {
    let out = parse_document("<!--c--><p>&lt;tag&gt; &copy; &#65;</p>");
    let text = out.document.text_content();
    assert!(text.contains("<tag> © A"));
    let html = outer_html(&out.document.root);
    assert!(html.contains("<!--c-->"));
}

#[test]
fn duplicate_attributes_first_wins_at_parse_time() {
    let out = parse_document("<div id=\"first\" id=\"second\"></div>");
    let div = out
        .document
        .get_elements_by_tag_name("div")
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(div.borrow().get_attribute("id"), Some("first"));
}

#[test]
fn fragment_parsing_returns_children() {
    let nodes = parse_fragment("<li>one</li><li>two</li>", "ul");
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[1].borrow().tag_name(), Some("li"));
}
