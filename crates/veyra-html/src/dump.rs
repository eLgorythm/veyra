//! HTML5 tree-construction test dump format (html5lib / WPT `.dat`).
//!
//! Renders a `veyra_dom` tree in the exact line format the `.dat`
//! files expect, so the WPT harness can compare strings:
//!
//! ```text
//! | <html>
//! |   <head>
//! |   <body>
//! |     <p class="x">
//! |       "text"
//! |     <!-- comment -->
//! | <!DOCTYPE html "public" "system">
//! ```
//!
//! Rules (verified against the vendored corpus):
//! - Indent is two spaces per depth; every line starts with `| `.
//! - Element attributes follow on lines at depth+1, sorted byte-wise
//!   (ASCII), as `name="value"`.
//! - Foreign elements carry a namespace prefix: `<svg tag>`,
//!   `<math tag>`.
//! - Text is `"literal text"` with no escaping; embedded newlines stay
//!   literal (they produce extra physical lines, as in the corpus).
//! - Comments are `<!-- data -->`.
//! - Doctype: `<!DOCTYPE name>`; when a public or system id is present,
//!   `"public"` is always printed (possibly empty) and `"system"` only
//!   when present.
//! - `<template>` children are shown under a `content` line at depth+1
//!   with the children at depth+2 (the parser keeps them as direct
//!   children; this is harness-side emulation of the template contents
//!   fragment).

use veyra_dom::{Document, Namespace, NodeKind, NodeRef};

/// Dump a whole document (its root's children at depth 0).
pub fn dump_document(doc: &Document) -> String {
    let children = doc.root.borrow().children.clone();
    dump_nodes(&children)
}

/// Dump a fragment result: the given nodes at depth 0.
pub fn dump_nodes(nodes: &[NodeRef]) -> String {
    let mut out = String::new();
    for node in nodes {
        dump_node(node, 0, &mut out);
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn dump_node(node: &NodeRef, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    let borrowed = node.borrow();
    match &borrowed.kind {
        NodeKind::Document
        | NodeKind::DocumentFragment
        | NodeKind::ShadowRoot { .. } => {
            for child in &borrowed.children {
                dump_node(child, depth, out);
            }
        }
        NodeKind::DocumentType {
            name,
            public_id,
            system_id,
        } => {
            let mut line = format!("| {indent}<!DOCTYPE {name}");
            if !public_id.is_empty() || !system_id.is_empty() {
                line.push_str(&format!(" \"{public_id}\""));
                if !system_id.is_empty() {
                    line.push_str(&format!(" \"{system_id}\""));
                }
            }
            line.push('>');
            out.push_str(&line);
            out.push('\n');
        }
        NodeKind::Element(data) => {
            // Foreign elements print the namespace FIRST: `<svg tag>`,
            // `<math tag>` (verified against the corpus).
            let tag = match &data.namespace {
                Namespace::Svg => format!("svg {}", data.tag),
                Namespace::MathMl => format!("math {}", data.tag),
                Namespace::Html => data.tag.clone(),
                // `Other` / `None` never arise from parsing; print the plain tag.
                Namespace::Other(_) => data.tag.clone(),
                Namespace::None => data.tag.clone(),
            };
            out.push_str(&format!("| {indent}<{tag}>\n"));
            let mut attrs: Vec<(&String, &String)> = data
                .attributes
                .iter()
                .map(|a| (&a.name, &a.value))
                .collect();
            attrs.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            for (name, value) in attrs {
                out.push_str(&format!("| {indent}  {name}=\"{value}\"\n"));
            }
            if data.tag == "template" {
                out.push_str(&format!("| {indent}  content\n"));
                for child in &borrowed.children {
                    dump_node(child, depth + 2, out);
                }
            } else {
                for child in &borrowed.children {
                    dump_node(child, depth + 1, out);
                }
            }
        }
        NodeKind::Text(text) => {
            out.push_str(&format!("| {indent}\"{text}\"\n"));
        }
        NodeKind::Comment(data) => {
            out.push_str(&format!("| {indent}<!-- {data} -->\n"));
        }
        NodeKind::CdataSection(data) => {
            out.push_str(&format!("| {indent}<![CDATA[{data}]]>\n"));
        }
        NodeKind::ProcessingInstruction { target, data } => {
            out.push_str(&format!("| {indent}<?{target} {data}?>\n"));
        }
    }
}
