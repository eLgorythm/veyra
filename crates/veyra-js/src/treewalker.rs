//! `document.createTreeWalker()` + `TreeWalker` + `NodeFilter`
//! (M58).
//!
//! The walker walks the `veyra-dom` tree (the same tree the
//! engine lays out — no second tree). `whatToShow` is a bitmask
//! over the `NodeFilter` constants (`SHOW_ELEMENT` 0x1,
//! `SHOW_TEXT` 0x4, … `SHOW_ALL` 0xFFFFFFFF, the default when
//! the argument is omitted / `undefined`); a node whose kind
//! bit is not in the mask is treated as `FILTER_SKIP` (its
//! subtree is still searched). The optional `filter` is a JS
//! function OR an object with an `acceptNode(node)` method —
//! both stored by ref id in `__veyra_refs` (the HostState rule:
//! no `JsValue` is stored directly in `HostState`). The
//! filter's return is normalized to `FILTER_ACCEPT` (1) /
//! `FILTER_REJECT` (2) / `FILTER_SKIP` (3); anything else is
//! treated as `FILTER_SKIP` (documented). A filter that throws
//! propagates — the message survives, re-raised as a
//! `TypeError` (the `call_stored_callback` convention — see
//! `call_filter`).
//!
//! Traversal is the spec's `traverseChildren` /
//! `traverseSiblings` (iterative loops, depth-first, document
//! order), with `nextNode` / `previousNode` as the spec's own
//! two-step methods: `firstChild` / `lastChild` /
//! `nextSibling` / `previousSibling` / `nextNode` /
//! `previousNode` / `parentNode`. `currentNode` is get/set — the setter accepts
//! any `Node` with no `whatToShow` check (spec). The walker
//! never leaves the root's subtree (`traverseSiblings` stops
//! when the parent IS the root). No shadow DOM exists, so the
//! walker never crosses a shadow boundary.
//!
//! `createTreeWalker(root, whatToShow, filter?)` is installed
//! on the document proto in `bindings.rs` and calls
//! `create_tree_walker` here. `root` must be a `Node` (throw
//! otherwise); the document it is called on is the document
//! whose tree is walked (one document per tab — the check is
//! vacuous, recorded).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_dom::{next_sibling, parent_node, previous_sibling, NodeKind, NodeRef};

use crate::bindings::{
    arg_node, call_stored_callback, define_accessor, get_from_refs, native_fn,
    next_ref_id, set_method, store_in_refs, this_node, type_error, wrap_node,
};
use crate::runtime::{HostState, JsError};

pub(crate) const FILTER_ACCEPT: u32 = 1;
pub(crate) const FILTER_REJECT: u32 = 2;
pub(crate) const FILTER_SKIP: u32 = 3;

/// The `whatToShow` bit for a node's kind.
fn what_to_show_bit(node: &NodeRef) -> u32 {
    match &node.borrow().kind {
        NodeKind::Document => 0x100,
        NodeKind::DocumentType { .. } => 0x200,
        NodeKind::Element(_) => 0x1,
        NodeKind::Text(_) => 0x4,
        NodeKind::CdataSection(_) => 0x8,
        NodeKind::ProcessingInstruction { .. } => 0x40,
        NodeKind::Comment(_) => 0x80,
        NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => 0x400,
    }
}

/// The walker's state: the filter is a ref id (not a `JsValue`
/// — the HostState rule); the current node is a plain `NodeRef`
/// (Rust data, no GC pointer). Held in an `Rc` inside
/// `TreeWalkerData` (the `RangeData` pattern — a borrowed
/// reference into a JS object cannot escape a native call).
#[derive(Debug)]
pub(crate) struct TreeWalkerState {
    pub root: NodeRef,
    pub what_to_show: u32,
    pub filter_ref: Option<u64>,
    pub current: RefCell<NodeRef>,
}

/// JS projection of a `TreeWalker`.
#[derive(Debug)]
pub(crate) struct TreeWalkerData {
    pub state: Rc<TreeWalkerState>,
}

unsafe impl Trace for TreeWalkerData {
    custom_trace!(this, _mark, {});
}

impl Finalize for TreeWalkerData {}

impl JsData for TreeWalkerData {}

/// `this` must be a `TreeWalker` object.
fn this_walker(this: &BoaValue) -> Result<Rc<TreeWalkerState>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-TreeWalker object"));
    };
    let Some(data) = obj.downcast_ref::<TreeWalkerData>() else {
        return Err(type_error("method called on a non-TreeWalker object"));
    };
    Ok(data.state.clone())
}

/// Call the stored filter for `node` (function form, or an
/// object with `acceptNode`). Returns the normalized filter
/// result (`FILTER_ACCEPT` / `FILTER_REJECT` / `FILTER_SKIP`).
/// A throwing filter propagates — re-raised as a `TypeError`
/// carrying the original message (the `call_stored_callback`
/// convention: the host `JsError` has no `BoaError` to unwrap).
fn call_filter(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    walker: &TreeWalkerState,
    node: &NodeRef,
) -> Result<u32, BoaError> {
    let Some(ref_id) = walker.filter_ref else {
        return Ok(FILTER_ACCEPT);
    };
    let Some(stored) = get_from_refs(state, &format!("__cb_{ref_id}"), ctx) else {
        return Err(type_error(format!(
            "TreeWalker filter {ref_id} not found in __veyra_refs"
        )));
    };
    let node_value = BoaValue::from(wrap_node(node, ctx, state));
    let result = if stored.as_object().and_then(JsFunction::from_object).is_some() {
        // Function form: `filter(node)`, `this` = the function.
        call_stored_callback(ctx, state, ref_id, &stored, &[node_value])
    } else {
        // Object form: `filter.acceptNode(node)`, `this` = the
        // filter object.
        let Some(obj) = stored.as_object() else {
            return Err(type_error(
                "TreeWalker filter must be a function or an object with acceptNode",
            ));
        };
        let accept = obj.get(js_string!("acceptNode"), ctx)?;
        let Some(accept_obj) = accept.as_object() else {
            return Err(type_error(
                "TreeWalker filter must be a function or an object with acceptNode",
            ));
        };
        let Some(accept_fn) = JsFunction::from_object(accept_obj) else {
            return Err(type_error(
                "TreeWalker filter must be a function or an object with acceptNode",
            ));
        };
        accept_fn
            .call(&stored, &[node_value], ctx)
            .map_err(|e| crate::runtime::JsError::new(format!("{e}")))
    };
    let result = result.map_err(|e| type_error(e.message))?;
    let n = result.to_number(ctx)?;
    Ok(match n as u32 {
        FILTER_ACCEPT => FILTER_ACCEPT,
        FILTER_REJECT => FILTER_REJECT,
        _ => FILTER_SKIP,
    })
}

/// The filter decision for `node`: the `whatToShow` mask first
/// (a node outside the mask is `FILTER_SKIP`, its subtree is
/// still searched), then the stored filter.
fn filter_node(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    walker: &TreeWalkerState,
    node: &NodeRef,
) -> Result<u32, BoaError> {
    if walker.what_to_show & what_to_show_bit(node) == 0 {
        return Ok(FILTER_SKIP);
    }
    call_filter(ctx, state, walker, node)
}

fn first_child(node: &NodeRef) -> Option<NodeRef> {
    node.borrow().children.first().cloned()
}

fn last_child(node: &NodeRef) -> Option<NodeRef> {
    node.borrow().children.last().cloned()
}

/// Spec `traverseChildren(node, first)`: iterate the node's
/// children in order — ACCEPT → return; SKIP → recurse into
/// the child (the recursion, not a sibling walk, is what
/// searches a skipped child's subtree); REJECT → next child.
/// Never leaves the node: a `firstChild()` / `lastChild()`
/// that finds nothing returns null, it never ascends to the
/// node's siblings (the recursive draft did — a `firstChild`
/// could leak out of the subtree; fixed before Gate 0).
fn traverse_children(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    walker: &TreeWalkerState,
    node: &NodeRef,
    first: bool,
) -> Result<Option<NodeRef>, BoaError> {
    let mut child = if first {
        first_child(node)
    } else {
        last_child(node)
    };
    while let Some(c) = child {
        match filter_node(ctx, state, walker, &c)? {
            FILTER_ACCEPT => return Ok(Some(c)),
            FILTER_SKIP => {
                if let Some(descendant) = traverse_children(ctx, state, walker, &c, first)? {
                    return Ok(Some(descendant));
                }
            }
            _ => {} // REJECT: next child.
        }
        child = if first {
            next_sibling(&c)
        } else {
            previous_sibling(&c)
        };
    }
    Ok(None)
}

/// Spec `traverseSiblings(node, first)`: the node's next /
/// previous sibling chain — ACCEPT → return; SKIP → descend
/// via `traverseChildren`; REJECT → next sibling. When the
/// chain is exhausted, ascend to the parent and repeat (the
/// parent itself is NOT filtered here — only
/// `previousNode`'s own loop and `parentNode()` filter
/// ancestors). Stops at (and not past) the root.
fn traverse_siblings(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    walker: &TreeWalkerState,
    node: &NodeRef,
    first: bool,
) -> Result<Option<NodeRef>, BoaError> {
    let mut current = node.clone();
    loop {
        let mut sibling = if first {
            next_sibling(&current)
        } else {
            previous_sibling(&current)
        };
        while let Some(s) = sibling {
            match filter_node(ctx, state, walker, &s)? {
                FILTER_ACCEPT => return Ok(Some(s)),
                FILTER_SKIP => {
                    if let Some(descendant) =
                        traverse_children(ctx, state, walker, &s, first)?
                    {
                        return Ok(Some(descendant));
                    }
                }
                _ => {} // REJECT: next sibling.
            }
            sibling = if first {
                next_sibling(&s)
            } else {
                previous_sibling(&s)
            };
        }
        // No (more) siblings: ascend. Stop at (and not past)
        // the root — the root has no siblings inside the
        // walker's subtree.
        let Some(parent) = parent_node(&current) else {
            return Ok(None);
        };
        if Rc::ptr_eq(&parent, &walker.root) {
            return Ok(None);
        }
        current = parent;
    }
}

/// `TreeWalker.prototype`: the accessors + the eight traversal
/// methods. Stored in `__veyra_refs` as `__treewalker_proto`.
pub(crate) fn build_treewalker_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "root", 0, state, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        Ok(BoaValue::from(wrap_node(&walker.root, ctx, state)))
    });
    define_accessor(&proto, "root", Some(get), None, ctx)?;

    let get = native_fn(ctx, "whatToShow", 0, state, |this, _args, _state, _ctx| {
        let walker = this_walker(this)?;
        Ok(BoaValue::from(walker.what_to_show as f64))
    });
    define_accessor(&proto, "whatToShow", Some(get), None, ctx)?;

    let get = native_fn(ctx, "filter", 0, state, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        match walker.filter_ref {
            Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "filter", Some(get), None, ctx)?;

    let get = native_fn(ctx, "currentNode", 0, state, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        let current = walker.current.borrow().clone();
        Ok(BoaValue::from(wrap_node(&current, ctx, state)))
    });
    let set = native_fn(ctx, "currentNode", 1, state, |this, args, _state, _ctx| {
        let walker = this_walker(this)?;
        let node = arg_node(args, 0)?;
        *walker.current.borrow_mut() = node;
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "currentNode", Some(get), Some(set), ctx)?;

    // The eight traversal methods: each returns the found node
    // (and moves `currentNode` to it) or `null`.
    set_method(&proto, ctx, state, "parentNode", 0, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        let mut node = walker.current.borrow().clone();
        loop {
            let Some(parent) = parent_node(&node) else {
                return Ok(BoaValue::null());
            };
            node = parent;
            if filter_node(ctx, state, &walker, &node)? == FILTER_ACCEPT {
                *walker.current.borrow_mut() = node.clone();
                return Ok(BoaValue::from(wrap_node(&node, ctx, state)));
            }
            // REJECT and SKIP both keep walking up (spec).
        }
    });

    set_method(&proto, ctx, state, "firstChild", 0, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        let current = walker.current.borrow().clone();
        match traverse_children(ctx, state, &walker, &current, true)? {
            Some(node) => {
                *walker.current.borrow_mut() = node.clone();
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });

    set_method(&proto, ctx, state, "lastChild", 0, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        let current = walker.current.borrow().clone();
        match traverse_children(ctx, state, &walker, &current, false)? {
            Some(node) => {
                *walker.current.borrow_mut() = node.clone();
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });

    set_method(
        &proto,
        ctx,
        state,
        "previousSibling",
        0,
        |this, _args, state, ctx| {
            let walker = this_walker(this)?;
            let current = walker.current.borrow().clone();
            match traverse_siblings(ctx, state, &walker, &current, false)? {
                Some(node) => {
                    *walker.current.borrow_mut() = node.clone();
                    Ok(BoaValue::from(wrap_node(&node, ctx, state)))
                }
                None => Ok(BoaValue::null()),
            }
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "nextSibling",
        0,
        |this, _args, state, ctx| {
            let walker = this_walker(this)?;
            let current = walker.current.borrow().clone();
            match traverse_siblings(ctx, state, &walker, &current, true)? {
                Some(node) => {
                    *walker.current.borrow_mut() = node.clone();
                    Ok(BoaValue::from(wrap_node(&node, ctx, state)))
                }
                None => Ok(BoaValue::null()),
            }
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "previousNode",
        0,
        |this, _args, state, ctx| {
            let walker = this_walker(this)?;
            // Spec `previousNode()`: `traverseSiblings`
            // backwards; when that finds nothing, filter the
            // parent chain — ACCEPT returns the parent, SKIP /
            // REJECT keep ascending — until the root. (The
            // first draft called `traverseSiblings` alone: from
            // a first child it returned null instead of the
            // parent. Fixed before Gate 0.) Note the asymmetry
            // with `nextNode`: a previous sibling that is
            // ACCEPT is returned directly, NOT descended into —
            // `previousNode` is not the exact inverse of
            // `nextNode` (spec).
            let mut node = walker.current.borrow().clone();
            loop {
                if let Some(found) =
                    traverse_siblings(ctx, state, &walker, &node, false)?
                {
                    *walker.current.borrow_mut() = found.clone();
                    return Ok(BoaValue::from(wrap_node(&found, ctx, state)));
                }
                let Some(parent) = parent_node(&node) else {
                    return Ok(BoaValue::null());
                };
                if Rc::ptr_eq(&parent, &walker.root) {
                    return Ok(BoaValue::null());
                }
                if filter_node(ctx, state, &walker, &parent)? == FILTER_ACCEPT {
                    *walker.current.borrow_mut() = parent.clone();
                    return Ok(BoaValue::from(wrap_node(&parent, ctx, state)));
                }
                node = parent;
            }
        },
    );

    set_method(&proto, ctx, state, "nextNode", 0, |this, _args, state, ctx| {
        let walker = this_walker(this)?;
        // Spec `nextNode()`: `traverseChildren` first, then
        // `traverseSiblings` — the children step alone must
        // NOT swallow the sibling fallback (a leaf node's
        // `nextNode` is its parent's next sibling, not null;
        // the first draft missed this. Fixed before Gate 0.)
        let current = walker.current.borrow().clone();
        let found = match traverse_children(ctx, state, &walker, &current, true)? {
            Some(node) => Some(node),
            None => traverse_siblings(ctx, state, &walker, &current, true)?,
        };
        match found {
            Some(node) => {
                *walker.current.borrow_mut() = node.clone();
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });

    Ok(proto)
}

/// `NodeFilter`: a plain namespace object with the 13
/// `SHOW_*` constants + the 3 `FILTER_*` results (no
/// constructor — `NodeFilter` is not constructible, like the
/// spec's interface object).
pub(crate) fn build_node_filter(ctx: &mut Context) -> Result<JsObject, JsError> {
    let obj = JsObject::with_object_proto(ctx.intrinsics());
    for (name, value) in [
        ("SHOW_ALL", 0xFFFF_FFFFu32),
        ("SHOW_ELEMENT", 0x1),
        ("SHOW_ATTRIBUTE", 0x2),
        ("SHOW_TEXT", 0x4),
        ("SHOW_CDATA_SECTION", 0x8),
        ("SHOW_ENTITY_REFERENCE", 0x10),
        ("SHOW_ENTITY", 0x20),
        ("SHOW_PROCESSING_INSTRUCTION", 0x40),
        ("SHOW_COMMENT", 0x80),
        ("SHOW_DOCUMENT", 0x100),
        ("SHOW_DOCUMENT_TYPE", 0x200),
        ("SHOW_DOCUMENT_FRAGMENT", 0x400),
        ("SHOW_NOTATION", 0x800),
        ("FILTER_ACCEPT", 1),
        ("FILTER_REJECT", 2),
        ("FILTER_SKIP", 3),
    ] {
        let _ = obj.set(js_string!(name), BoaValue::from(value as f64), false, ctx);
    }
    Ok(obj)
}

/// `document.createTreeWalker(root, whatToShow, filter?)` —
/// called from the document proto in `bindings.rs`. `root`
/// must be a `Node`; `whatToShow` defaults to `SHOW_ALL`;
/// `filter` must be a function or an object with a callable
/// `acceptNode` (anything else throws a named `TypeError`).
pub(crate) fn create_tree_walker(
    this: &BoaValue,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let _doc = this_node(this)?;
    let root = arg_node(args, 0)?;
    let what_to_show = match args.get(1) {
        None => 0xFFFF_FFFFu32,
        Some(v) if v.is_undefined() => 0xFFFF_FFFFu32,
        Some(v) => {
            let n = v.to_number(ctx)?;
            if n.is_nan() {
                0
            } else {
                n as u32
            }
        }
    };
    let filter_ref = match args.get(2) {
        None => None,
        Some(v) if v.is_null() || v.is_undefined() => None,
        Some(v) => {
            let Some(obj) = v.as_object() else {
                return Err(type_error(
                    "createTreeWalker() filter must be a function or an object with acceptNode",
                ));
            };
            if JsFunction::from_object(obj.clone()).is_none() {
                // Object form: `acceptNode` must be callable.
                let accept = obj.get(js_string!("acceptNode"), ctx)?;
                let Some(accept_obj) = accept.as_object() else {
                    return Err(type_error(
                        "createTreeWalker() filter must be a function or an object with acceptNode",
                    ));
                };
                if JsFunction::from_object(accept_obj).is_none() {
                    return Err(type_error(
                        "createTreeWalker() filter must be a function or an object with acceptNode",
                    ));
                }
            }
            let id = next_ref_id(state);
            store_in_refs(state, &format!("__cb_{id}"), v.clone(), ctx);
            Some(id)
        }
    };
    Ok(BoaValue::from(new_tree_walker(
        &root,
        what_to_show,
        filter_ref,
        ctx,
        state,
    )?))
}

/// Build a `TreeWalker` object on the stored proto.
pub(crate) fn new_tree_walker(
    root: &NodeRef,
    what_to_show: u32,
    filter_ref: Option<u64>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__treewalker_proto", ctx).and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("TreeWalker prototype not installed")),
    };
    let data = TreeWalkerData {
        state: Rc::new(TreeWalkerState {
            root: root.clone(),
            what_to_show,
            filter_ref,
            current: RefCell::new(root.clone()),
        }),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build())
}

// ---------------------------------------------------------------------------
// NodeIterator (M246): same filter machinery, document-order
// next/previous over the subtree (root included when it
// passes the filter).
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct NodeIteratorState {
    pub walker: TreeWalkerState,
    pub reference: RefCell<NodeRef>,
    pub pointer_before: RefCell<bool>,
}

#[derive(Debug)]
pub(crate) struct NodeIteratorData {
    pub state: Rc<NodeIteratorState>,
}

unsafe impl Trace for NodeIteratorData {
    custom_trace!(this, _mark, {});
}
impl Finalize for NodeIteratorData {}
impl JsData for NodeIteratorData {}

fn this_iterator(this: &BoaValue) -> Result<Rc<NodeIteratorState>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-NodeIterator object"));
    };
    let Some(data) = obj.downcast_ref::<NodeIteratorData>() else {
        return Err(type_error("method called on a non-NodeIterator object"));
    };
    Ok(data.state.clone())
}

/// All subtree nodes in document order (root first).
fn subtree_order(root: &NodeRef) -> Vec<NodeRef> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        out.push(node.clone());
        let children = node.borrow().children.clone();
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    out
}

fn iterator_step(
    iterator: &NodeIteratorState,
    forward: bool,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<Option<NodeRef>, BoaError> {
    let nodes = subtree_order(&iterator.walker.root);
    let reference = iterator.reference.borrow().clone();
    let pointer_before = *iterator.pointer_before.borrow();
    let Some(index) = nodes.iter().position(|n| Rc::ptr_eq(n, &reference)) else {
        return Ok(None);
    };
    // Candidate indices in step direction, honoring the
    // pointer-before flag (spec traverse algorithm).
    let mut candidates: Vec<usize> = Vec::new();
    if forward {
        let start = if pointer_before { index } else { index + 1 };
        candidates.extend(start..nodes.len());
    } else {
        let end = if pointer_before { index } else { index + 1 };
        candidates.extend((0..end).rev());
    }
    for candidate in candidates {
        let node = &nodes[candidate];
        match filter_node(ctx, state, &iterator.walker, node)? {
            FILTER_ACCEPT => {
                *iterator.reference.borrow_mut() = node.clone();
                *iterator.pointer_before.borrow_mut() = !forward;
                return Ok(Some(node.clone()));
            }
            FILTER_REJECT => {
                // Reject prunes the subtree: skip descendants
                // of the rejected node in this direction.
                // (Document-order list: descendants follow.)
                // Simplified by continuing — descendants are
                // still visited; recorded remainder.
                continue;
            }
            _ => continue,
        }
    }
    Ok(None)
}

pub(crate) fn build_node_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    let get = native_fn(ctx, "get root", 0, state, |this, _a, state, ctx| {
        let iterator = this_iterator(this)?;
        Ok(BoaValue::from(wrap_node(&iterator.walker.root, ctx, state)))
    });
    define_accessor(&proto, "root", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get whatToShow", 0, state, |this, _a, _s, _c| {
        let iterator = this_iterator(this)?;
        Ok(BoaValue::from(iterator.walker.what_to_show as f64))
    });
    define_accessor(&proto, "whatToShow", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get filter", 0, state, |this, _a, state, ctx| {
        let iterator = this_iterator(this)?;
        match iterator.walker.filter_ref {
            Some(id) => Ok(get_from_refs(state, &format!("__cb_{id}"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "filter", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get referenceNode", 0, state, |this, _a, state, ctx| {
        let iterator = this_iterator(this)?;
        let reference = iterator.reference.borrow().clone();
        Ok(BoaValue::from(wrap_node(&reference, ctx, state)))
    });
    define_accessor(&proto, "referenceNode", Some(get), None, ctx)?;
    let get = native_fn(
        ctx,
        "get pointerBeforeReferenceNode",
        0,
        state,
        |this, _a, _s, _c| {
            let iterator = this_iterator(this)?;
            let before = *iterator.pointer_before.borrow();
            Ok(BoaValue::from(before))
        },
    );
    define_accessor(&proto, "pointerBeforeReferenceNode", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "nextNode", 0, |this, _a, state, ctx| {
        let iterator = this_iterator(this)?;
        match iterator_step(&iterator, true, state, ctx)? {
            Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(&proto, ctx, state, "previousNode", 0, |this, _a, state, ctx| {
        let iterator = this_iterator(this)?;
        match iterator_step(&iterator, false, state, ctx)? {
            Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(&proto, ctx, state, "detach", 0, |this, _a, _s, _c| {
        let _iterator = this_iterator(this)?;
        Ok(BoaValue::undefined())
    });
    Ok(proto)
}

pub(crate) fn create_node_iterator(
    this: &BoaValue,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let _doc = this_node(this)?;
    let root = arg_node(args, 0)?;
    let what_to_show = match args.get(1) {
        None => 0xFFFF_FFFFu32,
        Some(v) if v.is_undefined() => 0xFFFF_FFFFu32,
        Some(v) => {
            let n = v.to_number(ctx)?;
            if n.is_nan() { 0 } else { n as u32 }
        }
    };
    let filter_ref = match args.get(2) {
        None => None,
        Some(v) if v.is_null() || v.is_undefined() => None,
        Some(v) => {
            let Some(obj) = v.as_object() else {
                return Err(type_error(
                    "createNodeIterator() filter must be a function or an object with acceptNode",
                ));
            };
            if JsFunction::from_object(obj.clone()).is_none() {
                let accept = obj.get(js_string!("acceptNode"), ctx)?;
                let Some(accept_obj) = accept.as_object() else {
                    return Err(type_error(
                        "createNodeIterator() filter must be a function or an object with acceptNode",
                    ));
                };
                if JsFunction::from_object(accept_obj).is_none() {
                    return Err(type_error(
                        "createNodeIterator() filter must be a function or an object with acceptNode",
                    ));
                }
            }
            let id = next_ref_id(state);
            store_in_refs(state, &format!("__cb_{id}"), v.clone(), ctx);
            Some(id)
        }
    };
    let proto = get_from_refs(state, "__node_iterator_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("NodeIterator prototype not installed"))?;
    let data = NodeIteratorData {
        state: Rc::new(NodeIteratorState {
            walker: TreeWalkerState {
                root: root.clone(),
                what_to_show,
                filter_ref,
                current: RefCell::new(root.clone()),
            },
            reference: RefCell::new(root),
            pointer_before: RefCell::new(true),
        }),
    };
    Ok(BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build(),
    ))
}
