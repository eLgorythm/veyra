//! Serialization: `outer_html` / `inner_html` / `text_content`.

use crate::node::{is_void_element, text_content, Namespace, NodeKind, NodeRef};

/// Maximum serialization depth; deeper subtrees are cut off rather than
/// overflowing the stack on hostile input.
const MAX_SERIALIZE_DEPTH: usize = 512;

pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn escape_attribute(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_raw_text(tag: &str) -> bool {
    matches!(tag, "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes")
}

fn serialize_into(node: &NodeRef, depth: usize, out: &mut String) {
    if depth > MAX_SERIALIZE_DEPTH {
        return;
    }
    let borrowed = node.borrow();
    match &borrowed.kind {
        NodeKind::Document
        | NodeKind::DocumentFragment
        | NodeKind::ShadowRoot { .. } => {
            let children = borrowed.children.clone();
            drop(borrowed);
            for child in children {
                serialize_into(&child, depth + 1, out);
            }
        }
        NodeKind::DocumentType {
            name,
            public_id,
            system_id,
        } => {
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            if !public_id.is_empty() {
                out.push_str(" PUBLIC \"");
                out.push_str(public_id);
                out.push('"');
                if !system_id.is_empty() {
                    out.push_str(" \"");
                    out.push_str(system_id);
                    out.push('"');
                }
            } else if !system_id.is_empty() {
                out.push_str(" SYSTEM \"");
                out.push_str(system_id);
                out.push('"');
            }
            out.push('>');
        }
        NodeKind::Element(data) => {
            let tag = data.tag.clone();
            let attrs = data.attributes.clone();
            let children = borrowed.children.clone();
            // M243: void/raw-text rules are HTML-namespace
            // only — an XML <link> or <script> serializes with
            // its end tag and escaped text (XMLSerializer
            // roundtrip of a DOMParser XML document).
            let html_ns = data.namespace == Namespace::Html;
            let raw = html_ns && is_raw_text(&tag);
            drop(borrowed);
            out.push('<');
            out.push_str(&tag);
            for attr in &attrs {
                out.push(' ');
                out.push_str(&attr.name);
                out.push_str("=\"");
                out.push_str(&escape_attribute(&attr.value));
                out.push('"');
            }
            out.push('>');
            if html_ns && is_void_element(&tag) {
                return;
            }
            for child in children {
                if raw {
                    // Raw-text content is serialized verbatim.
                    out.push_str(&text_content(&child));
                } else {
                    serialize_into(&child, depth + 1, out);
                }
            }
            out.push_str("</");
            out.push_str(&tag);
            out.push('>');
        }
        NodeKind::Text(data) => {
            out.push_str(&escape_text(data));
        }
        NodeKind::Comment(data) => {
            out.push_str("<!--");
            out.push_str(data);
            out.push_str("-->");
        }
        NodeKind::CdataSection(data) => {
            out.push_str("<![CDATA[");
            out.push_str(data);
            out.push_str("]]>");
        }
        NodeKind::ProcessingInstruction { target, data } => {
            out.push_str("<?");
            out.push_str(target);
            if !data.is_empty() {
                out.push(' ');
                out.push_str(data);
            }
            out.push_str("?>");
        }
    }
}

/// Serialize a node including itself.
pub fn outer_html(node: &NodeRef) -> String {
    let mut out = String::new();
    serialize_into(node, 0, &mut out);
    out
}

/// Serialize only a node's children.
pub fn inner_html(node: &NodeRef) -> String {
    let children = node.borrow().children.clone();
    let mut out = String::new();
    for child in children {
        serialize_into(&child, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{append_child, Node};

    #[test]
    fn round_trips_basic_markup() {
        let div = Node::element("div");
        div.borrow_mut().set_attribute("class", "a\"b");
        append_child(&div, Node::text("1 < 2 & 3 > 2")).unwrap();
        append_child(&div, Node::element("br")).unwrap();
        assert_eq!(
            outer_html(&div),
            "<div class=\"a&quot;b\">1 &lt; 2 &amp; 3 &gt; 2<br></div>"
        );
    }

    #[test]
    fn script_content_is_raw() {
        let script = Node::element("script");
        append_child(&script, Node::text("if (a < b) { x && y; }")).unwrap();
        assert_eq!(
            outer_html(&script),
            "<script>if (a < b) { x && y; }</script>"
        );
    }
}
