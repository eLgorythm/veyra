//! Element/Node method batch + `document.cookie` (M233,
//! audit M231 tier-1 #3+#6): `toggleAttribute`,
//! `getAttributeNames`, `insertAdjacentHTML/Text/Element`,
//! ChildNode `before`/`after`/`replaceWith`, ParentNode
//! `replaceChildren`, Node `compareDocumentPosition` /
//! `normalize` / `isEqualNode` / `isSameNode`, and a real
//! `document.cookie` backed by the context cookie jar via
//! the host hook (before M233 the property was absent, so
//! assignment created an expando that replaced instead of
//! accumulating and leaked attributes like `path=/`).
//!
//! Placement follows the existing prototype shape: Node
//! methods on the node proto, Element methods on the
//! element proto, `replaceChildren` next to
//! `append`/`prepend` (ParentNode), ChildNode methods on
//! the node proto with a kind guard (Veyra has no
//! CharacterData proto — the `remove()` precedent; the
//! methods are therefore also visible, but throw, on
//! Document/DocumentFragment — recorded remainder).
//!
//! Mutation records mirror the neighbouring bindings:
//! one merged ChildList record per insertion/removal
//! batch, Attributes records for `toggleAttribute`,
//! CharacterData + ChildList for `normalize`.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsError as BoaError, JsObject, JsValue as BoaValue};

use veyra_dom::{
    append_child, insert_before, next_sibling, parent_node, previous_sibling,
    remove_child, Node, NodeKind, NodeRef,
};
use veyra_html::parse_fragment;

use crate::bindings::{
    arg_node, arg_node_or_null, arg_string, define_accessor, dom_err, js_bool,
    js_str, mark_mutated, native_fn, record_dom_mutation, set_method,
    this_node, throw_dom_exception, type_error, value_to_node, wrap_node,
};
use crate::observer::MutationEvent;
use crate::runtime::HostState;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Convert `(Node or DOMString)...` arguments to nodes
/// (strings become text nodes) — the ParentNode/ChildNode
/// conversion `append`/`prepend` already use.
fn args_to_nodes(
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<Vec<NodeRef>, BoaError> {
    let mut nodes = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        match value_to_node(arg) {
            Some(node) => nodes.push(node),
            None => nodes.push(Node::text(&arg_string(args, i, ctx)?)),
        }
    }
    Ok(nodes)
}

fn record_child_list(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    target: &NodeRef,
    added: Vec<NodeRef>,
    removed: Vec<NodeRef>,
    previous_sibling: Option<NodeRef>,
    next_sibling: Option<NodeRef>,
) {
    if added.is_empty() && removed.is_empty() {
        return;
    }
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::ChildList {
            target: target.clone(),
            added,
            removed,
            previous_sibling,
            next_sibling,
        },
    );
}

/// Insert `nodes` into `parent` before `reference` (append
/// when `None`), recording old-parent removals plus one
/// merged addition record. Returns the nodes that actually
/// landed as children (fragment children expanded).
fn insert_nodes(
    parent: &NodeRef,
    nodes: &[NodeRef],
    reference: Option<&NodeRef>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<Vec<NodeRef>, BoaError> {
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let olds: Vec<(NodeRef, Option<NodeRef>, Option<NodeRef>, Option<NodeRef>)> =
        nodes
            .iter()
            .map(|n| {
                (
                    n.clone(),
                    parent_node(n),
                    previous_sibling(n),
                    next_sibling(n),
                )
            })
            .collect();
    let before: Vec<NodeRef> = parent.borrow().children.clone();
    for node in nodes {
        insert_before(parent, node.clone(), reference).map_err(dom_err)?;
    }
    mark_mutated(state);
    for (node, old, prev, next) in olds {
        if let Some(old) = old {
            if !Rc::ptr_eq(&old, parent) {
                record_child_list(state, ctx, &old, Vec::new(), vec![node], prev, next);
            }
        }
    }
    let added: Vec<NodeRef> = parent
        .borrow()
        .children
        .iter()
        .filter(|c| !before.iter().any(|b| Rc::ptr_eq(b, c)))
        .cloned()
        .collect();
    if let (Some(first), Some(last)) = (added.first(), added.last()) {
        record_child_list(
            state,
            ctx,
            parent,
            added.clone(),
            Vec::new(),
            previous_sibling(first),
            next_sibling(last),
        );
    }
    Ok(added)
}

/// Remove `node` from its parent, recording the removal.
/// No-op when parentless.
fn remove_from_parent(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    if let Some(parent) = parent_node(node) {
        let prev = previous_sibling(node);
        let next = next_sibling(node);
        let removed = remove_child(&parent, node).map_err(dom_err)?;
        mark_mutated(state);
        record_child_list(state, ctx, &parent, Vec::new(), vec![removed], prev, next);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Node methods: compareDocumentPosition / normalize / isEqualNode / isSameNode
// ---------------------------------------------------------------------------

fn ancestors_inclusive(node: &NodeRef) -> Vec<NodeRef> {
    let mut out = vec![node.clone()];
    let mut current = node.clone();
    while let Some(parent) = parent_node(&current) {
        out.push(parent.clone());
        current = parent;
    }
    out
}

/// DOM `compareDocumentPosition`: how `other` is positioned
/// relative to `this`. Shadow trees are separate trees here
/// (non-composed roots), so cross-shadow comparisons report
/// disconnected — recorded remainder.
fn compare_document_position(this: &NodeRef, other: &NodeRef) -> u32 {
    const DISCONNECTED: u32 = 1;
    const PRECEDING: u32 = 2;
    const FOLLOWING: u32 = 4;
    const CONTAINS: u32 = 8;
    const CONTAINED_BY: u32 = 16;
    const IMPLEMENTATION_SPECIFIC: u32 = 32;
    if Rc::ptr_eq(this, other) {
        return 0;
    }
    let this_ancestors = ancestors_inclusive(this);
    let other_ancestors = ancestors_inclusive(other);
    if this_ancestors[1..].iter().any(|a| Rc::ptr_eq(a, other)) {
        return PRECEDING | CONTAINS;
    }
    if other_ancestors[1..].iter().any(|a| Rc::ptr_eq(a, this)) {
        return FOLLOWING | CONTAINED_BY;
    }
    let this_root = this_ancestors.last().expect("non-empty");
    let other_root = other_ancestors.last().expect("non-empty");
    if !Rc::ptr_eq(this_root, other_root) {
        // Implementation-specific but consistent: order by
        // root identity so the reverse comparison flips.
        let order = if (Rc::as_ptr(this_root) as usize)
            < (Rc::as_ptr(other_root) as usize)
        {
            FOLLOWING
        } else {
            PRECEDING
        };
        return DISCONNECTED | IMPLEMENTATION_SPECIFIC | order;
    }
    // Same tree: find the common ancestor, compare the child
    // of it on each side by index.
    let common = this_ancestors
        .iter()
        .find(|a| other_ancestors.iter().any(|b| Rc::ptr_eq(a, b)))
        .expect("same root implies a common ancestor")
        .clone();
    let child_towards = |ancestors: &[NodeRef]| -> NodeRef {
        let pos = ancestors
            .iter()
            .position(|a| Rc::ptr_eq(a, &common))
            .expect("common ancestor is in the chain");
        ancestors[pos - 1].clone()
    };
    let this_child = child_towards(&this_ancestors);
    let other_child = child_towards(&other_ancestors);
    let children = common.borrow().children.clone();
    let index_of = |n: &NodeRef| {
        children
            .iter()
            .position(|c| Rc::ptr_eq(c, n))
            .unwrap_or(usize::MAX)
    };
    if index_of(&other_child) < index_of(&this_child) {
        PRECEDING
    } else {
        FOLLOWING
    }
}

fn nodes_equal(a: &NodeRef, b: &NodeRef) -> bool {
    if Rc::ptr_eq(a, b) {
        return true;
    }
    let (a_kind, a_children) = {
        let borrowed = a.borrow();
        (borrowed.kind.clone(), borrowed.children.clone())
    };
    let (b_kind, b_children) = {
        let borrowed = b.borrow();
        (borrowed.kind.clone(), borrowed.children.clone())
    };
    let kinds_equal = match (&a_kind, &b_kind) {
        (NodeKind::Element(x), NodeKind::Element(y)) => {
            x.tag == y.tag
                && x.namespace == y.namespace
                && x.attributes.len() == y.attributes.len()
                && x.attributes
                    .iter()
                    .all(|a| y.get_attribute(&a.name) == Some(a.value.as_str()))
        }
        // ShadowRoot compares as its fragment self (children).
        (NodeKind::ShadowRoot { .. }, NodeKind::DocumentFragment)
        | (NodeKind::DocumentFragment, NodeKind::ShadowRoot { .. })
        | (NodeKind::ShadowRoot { .. }, NodeKind::ShadowRoot { .. }) => true,
        _ => a_kind == b_kind,
    };
    kinds_equal
        && a_children.len() == b_children.len()
        && a_children
            .iter()
            .zip(b_children.iter())
            .all(|(x, y)| nodes_equal(x, y))
}

/// Merge one run of adjacent text children of `parent`
/// starting at child index `start` (the run is maximal).
/// Returns true when anything changed.
fn normalize_run(
    parent: &NodeRef,
    start: usize,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> bool {
    let children = parent.borrow().children.clone();
    let mut run: Vec<NodeRef> = Vec::new();
    for child in children.iter().skip(start) {
        if matches!(child.borrow().kind, NodeKind::Text(_)) {
            run.push(child.clone());
        } else {
            break;
        }
    }
    if run.is_empty() {
        return false;
    }
    let merged: String = run
        .iter()
        .map(|n| match &n.borrow().kind {
            NodeKind::Text(data) => data.clone(),
            _ => String::new(),
        })
        .collect();
    let first = run[0].clone();
    let old_first = match &first.borrow().kind {
        NodeKind::Text(data) => data.clone(),
        _ => String::new(),
    };
    let removed: Vec<NodeRef> = if merged.is_empty() {
        run.clone()
    } else {
        run[1..].to_vec()
    };
    if removed.is_empty() && old_first == merged {
        return false;
    }
    if !merged.is_empty() && old_first != merged {
        if let NodeKind::Text(data) = &mut first.borrow_mut().kind {
            *data = merged;
        }
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::CharacterData {
                target: first.clone(),
                old_value: Some(old_first.clone()),
            },
        );
    }
    if !removed.is_empty() {
        // M236 normalize live-range step: boundaries in merged
        // nodes move into the surviving first node at their
        // cumulative UTF-16 offset (empty merge: all removed,
        // boundaries land on the parent at the run index).
        {
            let mut cumulative = 0usize;
            let mut removed_with_offsets: Vec<(NodeRef, usize)> = Vec::new();
            for node in &run {
                // The first node's data already holds the
                // merged text here — its contribution is the
                // OLD length.
                let len = if Rc::ptr_eq(node, &first) {
                    veyra_dom::live_range::utf16_len(&old_first)
                } else {
                    match &node.borrow().kind {
                        NodeKind::Text(data) => veyra_dom::live_range::utf16_len(data),
                        _ => 0,
                    }
                };
                if removed.iter().any(|r| Rc::ptr_eq(r, node)) {
                    removed_with_offsets.push((node.clone(), cumulative));
                }
                cumulative += len;
            }
            let empty_at = if removed.iter().any(|r| Rc::ptr_eq(r, &first)) { Some(start) } else { None };
            veyra_dom::live_range::on_normalize(
                parent,
                &first,
                start,
                &removed_with_offsets,
                empty_at,
            );
        }
        let prev = previous_sibling(&removed[0]);
        let next = next_sibling(removed.last().expect("non-empty"));
        {
            let mut parent_borrowed = parent.borrow_mut();
            parent_borrowed
                .children
                .retain(|c| !removed.iter().any(|r| Rc::ptr_eq(c, r)));
        }
        for node in &removed {
            node.borrow_mut().parent = None;
        }
        record_child_list(state, ctx, parent, Vec::new(), removed, prev, next);
    }
    mark_mutated(state);
    true
}

fn normalize_subtree(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    // A text node normalizes its own run among its siblings.
    if matches!(node.borrow().kind, NodeKind::Text(_)) {
        if let Some(parent) = parent_node(node) {
            let children = parent.borrow().children.clone();
            if let Some(index) = children.iter().position(|c| Rc::ptr_eq(c, node)) {
                let mut start = index;
                while start > 0
                    && matches!(children[start - 1].borrow().kind, NodeKind::Text(_))
                {
                    start -= 1;
                }
                normalize_run(&parent, start, state, ctx);
            }
        }
        return;
    }
    let targets = veyra_dom::descendants_inclusive(node);
    for target in targets {
        let mut index = 0;
        loop {
            let children = target.borrow().children.clone();
            if index >= children.len() {
                break;
            }
            if matches!(children[index].borrow().kind, NodeKind::Text(_)) {
                normalize_run(&target, index, state, ctx);
            }
            index += 1;
        }
    }
}

pub(crate) fn install_node_methods(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(
        proto,
        ctx,
        state,
        "compareDocumentPosition",
        1,
        |this, args, _state, _ctx| {
            let node = this_node(this)?;
            let other = arg_node(args, 0)?;
            Ok(BoaValue::from(compare_document_position(&node, &other)))
        },
    );
    set_method(proto, ctx, state, "normalize", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        normalize_subtree(&node, state, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "isEqualNode", 1, |this, args, _state, _ctx| {
        let node = this_node(this)?;
        match arg_node_or_null(args, 0)? {
            Some(other) => Ok(js_bool(nodes_equal(&node, &other))),
            None => Ok(js_bool(false)),
        }
    });
    set_method(proto, ctx, state, "isSameNode", 1, |this, args, _state, _ctx| {
        let node = this_node(this)?;
        match arg_node_or_null(args, 0)? {
            Some(other) => Ok(js_bool(Rc::ptr_eq(&node, &other))),
            None => Ok(js_bool(false)),
        }
    });
}

// ---------------------------------------------------------------------------
// ChildNode: before / after / replaceWith
// ---------------------------------------------------------------------------

fn child_node_guard(node: &NodeRef, name: &str) -> Result<(), BoaError> {
    match node.borrow().kind {
        NodeKind::Document | NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => {
            Err(type_error(format!(
                "{name} is not a method of this node type"
            )))
        }
        _ => Ok(()),
    }
}

pub(crate) fn install_child_node_methods(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(proto, ctx, state, "before", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        child_node_guard(&node, "before")?;
        let Some(parent) = parent_node(&node) else {
            return Ok(BoaValue::undefined());
        };
        let nodes = args_to_nodes(args, ctx)?;
        insert_nodes(&parent, &nodes, Some(&node), state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "after", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        child_node_guard(&node, "after")?;
        let Some(parent) = parent_node(&node) else {
            return Ok(BoaValue::undefined());
        };
        let nodes = args_to_nodes(args, ctx)?;
        // Viable next sibling: the first next sibling not
        // itself among the nodes being inserted.
        let mut reference = next_sibling(&node);
        while let Some(r) = &reference {
            if nodes.iter().any(|n| Rc::ptr_eq(n, r)) {
                reference = next_sibling(r);
            } else {
                break;
            }
        }
        insert_nodes(&parent, &nodes, reference.as_ref(), state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "replaceWith", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        child_node_guard(&node, "replaceWith")?;
        let Some(parent) = parent_node(&node) else {
            return Ok(BoaValue::undefined());
        };
        let nodes = args_to_nodes(args, ctx)?;
        let contains_self = nodes.iter().any(|n| Rc::ptr_eq(n, &node));
        let mut reference = next_sibling(&node);
        while let Some(r) = &reference {
            if nodes.iter().any(|n| Rc::ptr_eq(n, r)) {
                reference = next_sibling(r);
            } else {
                break;
            }
        }
        insert_nodes(&parent, &nodes, reference.as_ref(), state, ctx)?;
        if !contains_self {
            remove_from_parent(&node, state, ctx)?;
        }
        Ok(BoaValue::undefined())
    });
}

// ---------------------------------------------------------------------------
// ParentNode: replaceChildren
// ---------------------------------------------------------------------------

pub(crate) fn install_replace_children(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(
        proto,
        ctx,
        state,
        "replaceChildren",
        1,
        |this, args, state, ctx| {
            let parent = this_node(this)?;
            let nodes = args_to_nodes(args, ctx)?;
            // Validate before mutating: a node that cannot be
            // inserted (Document, shadow root, this itself or
            // an ancestor of this) fails the whole call with
            // the old children still in place.
            for node in &nodes {
                if matches!(
                    node.borrow().kind,
                    NodeKind::Document | NodeKind::ShadowRoot { .. }
                ) {
                    return Err(dom_err(veyra_dom::DomError::InvalidNodeType));
                }
                if Rc::ptr_eq(node, &parent)
                    || ancestors_inclusive(&parent)[1..]
                        .iter()
                        .any(|a| Rc::ptr_eq(a, node))
                {
                    return Err(dom_err(veyra_dom::DomError::HierarchyRequest));
                }
            }
            let old_children = parent.borrow().children.clone();
            // M236: through remove_child for live-range hooks.
            for child in &old_children {
                let _ = veyra_dom::remove_child(&parent, child);
            }
            let mut added = Vec::new();
            for node in &nodes {
                // Fragment children expand; append_child
                // detaches from any old parent.
                let before: Vec<NodeRef> = parent.borrow().children.clone();
                append_child(&parent, node.clone()).map_err(dom_err)?;
                for child in parent.borrow().children.iter() {
                    if !before.iter().any(|b| Rc::ptr_eq(b, child)) {
                        added.push(child.clone());
                    }
                }
            }
            mark_mutated(state);
            record_child_list(state, ctx, &parent, added, old_children, None, None);
            Ok(BoaValue::undefined())
        },
    );
}

// ---------------------------------------------------------------------------
// Element: toggleAttribute / getAttributeNames / insertAdjacent*
// ---------------------------------------------------------------------------

fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(|c| {
            matches!(c, ' ' | '\t' | '\n' | '\u{000C}' | '\r' | '/' | '>' | '=' | '"' | '\'' | '\0')
        })
}

#[derive(Clone, Copy, PartialEq)]
enum Adjacent {
    BeforeBegin,
    AfterBegin,
    BeforeEnd,
    AfterEnd,
}

fn parse_position(raw: &str, ctx: &mut Context) -> Result<Adjacent, BoaError> {
    match raw.to_ascii_lowercase().as_str() {
        "beforebegin" => Ok(Adjacent::BeforeBegin),
        "afterbegin" => Ok(Adjacent::AfterBegin),
        "beforeend" => Ok(Adjacent::BeforeEnd),
        "afterend" => Ok(Adjacent::AfterEnd),
        _ => Err(throw_dom_exception(
            ctx,
            "SyntaxError",
            &format!(
                "The value provided ('{raw}') is not one of 'beforeBegin', \
                 'afterBegin', 'beforeEnd', or 'afterEnd'."
            ),
        )),
    }
}

/// Insert `nodes` at `position` relative to `node`.
/// Returns false when beforebegin/afterend has no parent
/// (the spec's null return for insertAdjacentElement).
fn insert_adjacent(
    node: &NodeRef,
    position: Adjacent,
    nodes: &[NodeRef],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<bool, BoaError> {
    match position {
        Adjacent::BeforeBegin => {
            let Some(parent) = parent_node(node) else {
                return Ok(false);
            };
            insert_nodes(&parent, nodes, Some(node), state, ctx)?;
        }
        Adjacent::AfterEnd => {
            let Some(parent) = parent_node(node) else {
                return Ok(false);
            };
            let reference = next_sibling(node);
            insert_nodes(&parent, nodes, reference.as_ref(), state, ctx)?;
        }
        Adjacent::AfterBegin => {
            let reference = node.borrow().children.first().cloned();
            insert_nodes(node, nodes, reference.as_ref(), state, ctx)?;
        }
        Adjacent::BeforeEnd => {
            insert_nodes(node, nodes, None, state, ctx)?;
        }
    }
    Ok(true)
}

pub(crate) fn install_element_methods(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(
        proto,
        ctx,
        state,
        "toggleAttribute",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let name = arg_string(args, 0, ctx)?;
            if !valid_attribute_name(&name) {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidCharacterError",
                    &format!(
                        "The string contains invalid characters: '{name}' is not a valid attribute name."
                    ),
                ));
            }
            let force = match args.get(1) {
                None => None,
                Some(v) if v.is_undefined() => None,
                Some(v) => Some(v.to_boolean()),
            };
            let old_value = node.borrow().get_attribute(&name).map(|v| v.to_string());
            let present = old_value.is_some();
            let want = force.unwrap_or(!present);
            if want == present {
                return Ok(js_bool(present));
            }
            if want {
                node.borrow_mut().set_attribute(&name, "");
            } else {
                node.borrow_mut().remove_attribute(&name);
            }
            if name.eq_ignore_ascii_case("style") {
                node.borrow_mut().style_from_cssom = false;
            }
            if node.borrow().is_canvas_element()
                && matches!(name.to_ascii_lowercase().as_str(), "width" | "height")
            {
                state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
            }
            mark_mutated(state);
            let record_name = if matches!(
                node.borrow().namespace(),
                Some(veyra_dom::Namespace::Html) | None
            ) {
                name.to_ascii_lowercase()
            } else {
                name.clone()
            };
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::Attributes {
                    target: node.clone(),
                    name: record_name,
                    old_value,
                },
            );
            Ok(js_bool(want))
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "getAttributeNames",
        0,
        |this, _args, _state, ctx| {
            let node = this_node(this)?;
            let names: Vec<BoaValue> = match &node.borrow().kind {
                NodeKind::Element(data) => data
                    .attributes
                    .iter()
                    .map(|a| js_str(&a.name))
                    .collect(),
                _ => Vec::new(),
            };
            Ok(BoaValue::from(JsArray::from_iter(names, ctx)))
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "insertAdjacentHTML",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let position = parse_position(&arg_string(args, 0, ctx)?, ctx)?;
            let html = arg_string(args, 1, ctx)?;
            // Fragment context: the element itself for
            // afterbegin/beforeend, the parent element for
            // beforebegin/afterend (div fallback when the
            // parent is a fragment, the innerHTML precedent).
            let context_tag = match position {
                Adjacent::AfterBegin | Adjacent::BeforeEnd => {
                    node.borrow().tag_name().map(|t| t.to_string())
                }
                Adjacent::BeforeBegin | Adjacent::AfterEnd => {
                    match parent_node(&node) {
                        None => return Ok(BoaValue::undefined()),
                        Some(parent) => Some(
                            parent
                                .borrow()
                                .tag_name()
                                .map(|t| t.to_string())
                                .unwrap_or_else(|| "div".to_string()),
                        ),
                    }
                }
            };
            let Some(tag) = context_tag else {
                return Ok(BoaValue::undefined());
            };
            let fragment = parse_fragment(&html, &tag);
            insert_adjacent(&node, position, &fragment, state, ctx)?;
            veyra_dom::attach_declarative_shadow_roots(&node);
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "insertAdjacentElement",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let position = parse_position(&arg_string(args, 0, ctx)?, ctx)?;
            let element = arg_node(args, 1)?;
            if !matches!(element.borrow().kind, NodeKind::Element(_)) {
                return Err(type_error(
                    "insertAdjacentElement argument is not an Element",
                ));
            }
            let inserted =
                insert_adjacent(&node, position, &[element.clone()], state, ctx)?;
            if inserted {
                Ok(BoaValue::from(wrap_node(&element, ctx, state)))
            } else {
                Ok(BoaValue::null())
            }
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "insertAdjacentText",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let position = parse_position(&arg_string(args, 0, ctx)?, ctx)?;
            let text = arg_string(args, 1, ctx)?;
            insert_adjacent(&node, position, &[Node::text(&text)], state, ctx)?;
            Ok(BoaValue::undefined())
        },
    );
}

// ---------------------------------------------------------------------------
// document.cookie
// ---------------------------------------------------------------------------

pub(crate) fn install_document_cookie(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, "get cookie", 0, state, |this, _args, state, _ctx| {
        let root = this_node(this)?;
        let url = crate::frame_bindings::document_url_for(state, &root);
        let hook = state
            .borrow()
            .shared
            .borrow()
            .document_cookie_hook
            .clone();
        match hook {
            Some(hook) => Ok(js_str(&hook(&url, None))),
            // Bare runtime (no jar installed): the empty
            // string, never undefined.
            None => Ok(js_str("")),
        }
    });
    let set = native_fn(ctx, "set cookie", 1, state, |this, args, state, ctx| {
        let root = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        let url = crate::frame_bindings::document_url_for(state, &root);
        let hook = state
            .borrow()
            .shared
            .borrow()
            .document_cookie_hook
            .clone();
        if let Some(hook) = hook {
            hook(&url, Some(&value));
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "cookie", Some(get), Some(set), ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::append_child;

    fn el(tag: &str) -> NodeRef {
        Node::element(tag)
    }

    #[test]
    fn compare_positions() {
        let doc = Node::document();
        let a = el("div");
        let b = el("div");
        let inner = el("span");
        append_child(&doc, a.clone()).unwrap();
        append_child(&doc, b.clone()).unwrap();
        append_child(&a, inner.clone()).unwrap();
        assert_eq!(compare_document_position(&a, &a), 0);
        assert_eq!(compare_document_position(&a, &b), 4);
        assert_eq!(compare_document_position(&b, &a), 2);
        assert_eq!(compare_document_position(&inner, &a), 2 | 8);
        assert_eq!(compare_document_position(&a, &inner), 4 | 16);
        let detached = el("p");
        let fwd = compare_document_position(&a, &detached);
        let rev = compare_document_position(&detached, &a);
        assert_eq!(fwd & 1, 1);
        assert_eq!(fwd & 32, 32);
        // Preceding/Following flip between the two directions.
        assert_ne!(fwd & 2, rev & 2);
        assert_ne!(fwd & 4, rev & 4);
    }

    #[test]
    fn equal_nodes() {
        let a = el("div");
        a.borrow_mut().set_attribute("id", "x");
        a.borrow_mut().set_attribute("class", "y");
        append_child(&a, Node::text("hi")).unwrap();
        let b = el("div");
        b.borrow_mut().set_attribute("class", "y");
        b.borrow_mut().set_attribute("id", "x");
        append_child(&b, Node::text("hi")).unwrap();
        assert!(nodes_equal(&a, &b));
        append_child(&b, Node::text("more")).unwrap();
        assert!(!nodes_equal(&a, &b));
    }

    #[test]
    fn attribute_name_validation() {
        assert!(valid_attribute_name("data-x"));
        assert!(!valid_attribute_name(""));
        assert!(!valid_attribute_name("a b"));
        assert!(!valid_attribute_name("a=b"));
    }
}
