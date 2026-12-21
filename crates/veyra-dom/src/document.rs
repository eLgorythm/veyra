//! `Document`: the root of a parsed page.

use crate::node::{append_child, Node, NodeRef};
use crate::serialize::{inner_html, outer_html};
use crate::traversal::{
    document_title, get_element_by_id, get_elements_by_class_name,
    get_elements_by_tag_name, query_selector_all_simple,
};

/// A parsed document. `root` is always a `Document` node.
#[derive(Debug)]
pub struct Document {
    pub root: NodeRef,
    /// True when the doctype was missing or legacy (quirks mode).
    pub quirks_mode: bool,
    /// URL the document was loaded from, if any.
    pub url: Option<String>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Document {
            root: Node::document(),
            quirks_mode: false,
            url: None,
        }
    }

    pub fn create_element(&self, tag: &str) -> NodeRef {
        Node::element(tag)
    }

    pub fn create_text_node(&self, data: &str) -> NodeRef {
        Node::text(data)
    }

    pub fn create_comment(&self, data: &str) -> NodeRef {
        Node::comment(data)
    }

    /// The `<html>` element, if the document has one.
    pub fn document_element(&self) -> Option<NodeRef> {
        get_elements_by_tag_name(&self.root, "html").into_iter().next()
    }

    pub fn head(&self) -> Option<NodeRef> {
        get_elements_by_tag_name(&self.root, "head").into_iter().next()
    }

    pub fn body(&self) -> Option<NodeRef> {
        get_elements_by_tag_name(&self.root, "body").into_iter().next()
    }

    /// Text of the first `<title>` element, or an empty string.
    pub fn title(&self) -> String {
        document_title(&self.root).unwrap_or_default()
    }

    pub fn get_element_by_id(&self, id: &str) -> Option<NodeRef> {
        get_element_by_id(&self.root, id)
    }

    pub fn get_elements_by_tag_name(&self, tag: &str) -> Vec<NodeRef> {
        get_elements_by_tag_name(&self.root, tag)
    }

    pub fn get_elements_by_class_name(&self, class: &str) -> Vec<NodeRef> {
        get_elements_by_class_name(&self.root, class)
    }

    pub fn query_selector_all_simple(&self, selector: &str) -> Vec<NodeRef> {
        query_selector_all_simple(&self.root, selector)
    }

    pub fn outer_html(&self) -> String {
        outer_html(&self.root)
    }

    pub fn inner_html(&self) -> String {
        inner_html(&self.root)
    }

    pub fn text_content(&self) -> String {
        crate::node::text_content(&self.root)
    }

    /// Append a node directly under the document node (used by the parser
    /// for the doctype and the `<html>` element).
    pub fn append_to_root(&self, child: NodeRef) -> Result<(), crate::node::DomError> {
        append_child(&self.root, child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_document_has_no_title() {
        let doc = Document::new();
        assert_eq!(doc.title(), "");
        assert!(doc.document_element().is_none());
    }
}
