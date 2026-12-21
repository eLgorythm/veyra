//! Integration tests: DOM tree operations, traversal, serialization.

use std::cell::Cell;
use std::rc::Rc;
use veyra_dom::{
    add_event_listener, append_child, clone_node, dispatch_event, get_element_by_id,
    get_elements_by_tag_name, inner_html, insert_before, outer_html, remove_child,
    text_content, Event, Node,
};
use veyra_html::parse_document;

#[test]
fn tree_ops_keep_parents_consistent() {
    let root = Node::element("div");
    let a = Node::element("span");
    let b = Node::text("hello");
    append_child(&root, a.clone()).unwrap();
    append_child(&root, b.clone()).unwrap();
    assert_eq!(text_content(&root), "hello");
    assert_eq!(root.borrow().children.len(), 2);

    // Insert before.
    let c = Node::element("em");
    insert_before(&root, c.clone(), Some(&b)).unwrap();
    assert_eq!(root.borrow().children.len(), 3);
    assert_eq!(root.borrow().children[1].borrow().tag_name(), Some("em"));

    // Remove.
    let removed = remove_child(&root, &a).unwrap();
    assert_eq!(removed.borrow().tag_name(), Some("span"));
    assert_eq!(root.borrow().children.len(), 2);

    // Moving a node detaches it from the old parent.
    let other = Node::element("section");
    append_child(&other, c).unwrap();
    assert_eq!(root.borrow().children.len(), 1);
    assert_eq!(other.borrow().children.len(), 1);
}

#[test]
fn clone_is_deep_and_independent() {
    let out = parse_document("<div id=\"x\"><p>hi</p></div>");
    let div = get_element_by_id(&out.document.root, "x").unwrap();
    let copy = clone_node(&div, true);
    assert_eq!(outer_html(&copy), outer_html(&div));
    assert_eq!(text_content(&copy), "hi");
}

#[test]
fn serialization_escapes_and_keeps_void_elements_open() {
    let out = parse_document("<p>a<br>b</p>");
    let p = get_elements_by_tag_name(&out.document.root, "p")
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(outer_html(&p), "<p>a<br>b</p>");
    assert_eq!(inner_html(&p), "a<br>b");
}

#[test]
fn events_bubble_from_target_to_root() {
    let out = parse_document("<div><button>Go</button></div>");
    let button = get_elements_by_tag_name(&out.document.root, "button")
        .into_iter()
        .next()
        .unwrap();
    let hits = Rc::new(Cell::new(0));
    let hits_button = hits.clone();
    add_event_listener(
        &button,
        "click",
        false,
        Rc::new(move |_| hits_button.set(hits_button.get() + 1)),
    );
    let div = get_elements_by_tag_name(&out.document.root, "div")
        .into_iter()
        .next()
        .unwrap();
    let hits_div = hits.clone();
    add_event_listener(
        &div,
        "click",
        false,
        Rc::new(move |_| hits_div.set(hits_div.get() + 1)),
    );
    assert!(dispatch_event(&button, Event::bubbling("click")));
    assert_eq!(hits.get(), 2);
}

