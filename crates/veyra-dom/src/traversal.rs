//! Tree traversal and query helpers.

use crate::node::{text_content, NodeRef};

/// All descendants of `node` in depth-first pre-order (excludes `node`).
pub fn descendants(node: &NodeRef) -> Vec<NodeRef> {
    let mut out = Vec::new();
    let children = node.borrow().children.clone();
    for child in children {
        out.push(child.clone());
        out.extend(descendants(&child));
    }
    out
}

/// `node` plus all its descendants, depth-first pre-order.
pub fn descendants_inclusive(node: &NodeRef) -> Vec<NodeRef> {
    let mut out = vec![node.clone()];
    out.extend(descendants(node));
    out
}

pub fn get_element_by_id(root: &NodeRef, id: &str) -> Option<NodeRef> {
    for node in descendants_inclusive(root) {
        let borrowed = node.borrow();
        if borrowed.get_attribute("id") == Some(id) {
            return Some(node.clone());
        }
    }
    None
}

pub fn get_elements_by_tag_name(root: &NodeRef, tag: &str) -> Vec<NodeRef> {
    let tag = tag.to_ascii_lowercase();
    descendants_inclusive(root)
        .into_iter()
        .filter(|node| {
            let borrowed = node.borrow();
            match borrowed.tag_name() {
                Some(t) => tag == "*" || t == tag,
                None => false,
            }
        })
        .collect()
}

pub fn get_elements_by_class_name(root: &NodeRef, class: &str) -> Vec<NodeRef> {
    descendants_inclusive(root)
        .into_iter()
        .filter(|node| {
            let borrowed = node.borrow();
            match borrowed.get_attribute("class") {
                Some(classes) => classes.split_ascii_whitespace().any(|c| c == class),
                None => false,
            }
        })
        .collect()
}

/// Minimal single-component selector: `tag`, `.class`, `#id`,
/// `tag.class`, `tag#id`. This is a query convenience, NOT a CSS engine —
/// full selector matching lives in the Phase 2 style engine.
pub fn matches_simple_selector(node: &NodeRef, selector: &str) -> bool {
    let selector = selector.trim();
    if selector.is_empty() {
        return false;
    }
    let borrowed = node.borrow();
    let Some(tag) = borrowed.tag_name() else {
        return false;
    };
    if let Some(rest) = selector.strip_prefix('.') {
        return borrowed
            .get_attribute("class")
            .map(|c| c.split_ascii_whitespace().any(|x| x == rest))
            .unwrap_or(false);
    }
    if let Some(rest) = selector.strip_prefix('#') {
        return borrowed.get_attribute("id") == Some(rest);
    }
    if let Some((t, class)) = selector.split_once('.') {
        if !t.is_empty() && t.to_ascii_lowercase() != tag {
            return false;
        }
        return borrowed
            .get_attribute("class")
            .map(|c| c.split_ascii_whitespace().any(|x| x == class))
            .unwrap_or(false);
    }
    if let Some((t, id)) = selector.split_once('#') {
        if !t.is_empty() && t.to_ascii_lowercase() != tag {
            return false;
        }
        return borrowed.get_attribute("id") == Some(id);
    }
    tag == selector.to_ascii_lowercase()
}

pub fn query_selector_all_simple(root: &NodeRef, selector: &str) -> Vec<NodeRef> {
    descendants_inclusive(root)
        .into_iter()
        .filter(|node| matches_simple_selector(node, selector))
        .collect()
}

pub fn node_count(root: &NodeRef) -> usize {
    descendants_inclusive(root).len()
}

pub fn element_count(root: &NodeRef) -> usize {
    descendants_inclusive(root)
        .iter()
        .filter(|n| n.borrow().is_element())
        .count()
}

/// Text of the first `<title>` element under `root`, if any.
pub fn document_title(root: &NodeRef) -> Option<String> {
    get_elements_by_tag_name(root, "title")
        .first()
        .map(|title| text_content(title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{append_child, Node};

    fn sample() -> NodeRef {
        let doc = Node::document();
        let html = Node::element("html");
        let body = Node::element("body");
        let div = Node::element("div");
        div.borrow_mut().set_attribute("id", "main");
        div.borrow_mut().set_attribute("class", "wrap box");
        let p = Node::element("p");
        append_child(&p, Node::text("hello")).unwrap();
        append_child(&div, p).unwrap();
        append_child(&body, div).unwrap();
        append_child(&html, body).unwrap();
        append_child(&doc, html).unwrap();
        doc
    }

    #[test]
    fn queries_find_nodes() {
        let doc = sample();
        assert_eq!(
            get_element_by_id(&doc, "main")
                .unwrap()
                .borrow()
                .tag_name(),
            Some("div")
        );
        assert_eq!(get_elements_by_tag_name(&doc, "p").len(), 1);
        assert_eq!(get_elements_by_class_name(&doc, "box").len(), 1);
        assert_eq!(query_selector_all_simple(&doc, "div.wrap").len(), 1);
        assert_eq!(query_selector_all_simple(&doc, "#main").len(), 1);
        assert_eq!(element_count(&doc), 4); // html, body, div, p
    }
}
