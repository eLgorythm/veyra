//! `Range` + `document.createRange()` (M54).
//!
//! A `Range` is a (start, end) boundary pair over the DOM tree:
//! each boundary is a (container node, offset) — an offset into a
//! text node's characters, or a child index into an element /
//! document. `new Range()` is legal (boundaries at the document
//! root, offsets 0); a plain `Range()` call throws `TypeError`
//! (WebIDL — unlike the abstract `Node` / `Element`
//! constructors).
//!
//! Rect semantics (the load-bearing part — Playwright's text
//! engine reads `range.getBoundingClientRect()` to decide
//! whether a text node is visible): an element range returns
//! the layout-hook rect of the boundary container; a TEXT-node
//! range returns the PARENT ELEMENT's rect — text nodes have no
//! geometry entries (layout fragments are keyed by the parent
//! element's pointer, `collect_geometry` in veyra-engine-api),
//! so the parent box is the documented approximation (see the
//! eval). Partial ranges (`setStart` / `setEnd` mid-text) do
//! NOT shrink the rect. No layout box (`display:none`,
//! detached) → all zeros, Chrome's behaviour; a collapsed
//! range → all zeros (the caret position needs text metrics
//! Veyra does not have). No layout hook (bare runtime) → the
//! rect methods throw `TypeError`, like `getBoundingClientRect`.
//!
//! Mutation methods (M189): `deleteContents`,
//! `extractContents`, `cloneContents`, `insertNode`,
//! `surroundContents` per the DOM Standard.
//!
//! M236: ranges are LIVE — state is
//! `veyra_dom::live_range::LiveRangeState`, registered in the
//! dom registry; the central mutation primitives
//! (append/insert/remove/detach) plus replace-data / split /
//! normalize hooks adjust every boundary per the DOM
//! Standard. Character-data offsets are UTF-16 code units
//! (was: char indices — astral text now measures like JS).
//! Setters throw spec exceptions (`IndexSizeError` past the
//! container length, `InvalidNodeTypeError` for doctype /
//! parentless setStartBefore) instead of clamping. Queries:
//! `compareBoundaryPoints`, `intersectsNode`,
//! `isPointInRange`, `comparePoint`, `detach` (no-op).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::live_range::{
    boundary_length, new_live_range, on_replace_data, on_split, slice_utf16, suppress,
    LiveRangeRef, LiveRangeState,
};
use veyra_dom::{
    append_child, clone_node, insert_before, parent_node, remove_child, text_content, Node,
    NodeKind, NodeRef,
};

use crate::bindings::{
    arg_node, define_accessor, get_from_refs, js_bool, js_str, make_native, mark_mutated,
    native_fn, set_method, this_is_constructed, throw_dom_exception, type_error, wrap_node,
};
use crate::domrect::new_dom_rect;
use crate::runtime::{HostState, JsError};

/// M236: range state IS the dom live-range state (registered
/// for boundary adjustment). Alias kept for call-site churn.
pub(crate) type RangeState = LiveRangeState;

/// JS projection of a `Range`. Holds only the shared `RangeState`
/// (plain Rust data, no GC-managed pointer).
#[derive(Debug)]
pub(crate) struct RangeData {
    pub state: LiveRangeRef,
}

unsafe impl Trace for RangeData {
    custom_trace!(this, _mark, {});
}

impl Finalize for RangeData {}

impl JsData for RangeData {}

/// `this` must be a `Range` object.
pub(crate) fn this_range(this: &BoaValue) -> Result<LiveRangeRef, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Range object"));
    };
    let Some(data) = obj.downcast_ref::<RangeData>() else {
        return Err(type_error("method called on a non-Range object"));
    };
    Ok(data.state.clone())
}

/// Build a fresh `Range` object whose boundaries are both the
/// given node at offset 0 (`new Range()` starts at the document
/// root; `document.createRange()` passes the document root).
pub(crate) fn new_range(
    root: &NodeRef,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    range_with_state(new_live_range(root.clone(), 0, root.clone(), 0), ctx, state)
}

/// Wrap an EXISTING live-range state in a `Range` object
/// (M236: `Selection.getRangeAt` returns the stored range
/// itself — identity; the caller caches the JS object).
pub(crate) fn range_with_state(
    range_state: LiveRangeRef,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__range_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("Range prototype not installed")),
    };
    let data = RangeData { state: range_state };
    Ok(ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build())
}

/// If `range` is the document selection's range, queue a
/// coalesced `selectionchange` (weak back-reference: identity
/// comparison against the selection's state, no back-pointer
/// stored in the range).
pub(crate) fn note_range_changed(state: &Rc<RefCell<HostState>>, range: &LiveRangeRef) {
    let selected = state.borrow().selection.borrow().clone();
    if let Some(selected) = selected.as_ref() {
        if Rc::ptr_eq(selected, range) {
            crate::selection::queue_selectionchange(state);
        }
    }
}

/// Length of a boundary container (M236: UTF-16 units for
/// character data, child count otherwise).
pub(crate) fn node_length(node: &NodeRef) -> usize {
    boundary_length(node)
}

/// Index of `node` among its parent's children, or `None` when
/// it has no parent.
/// Spec boundary offset: WebIDL unsigned long (NaN → 0,
/// negative wraps huge), past container length →
/// `IndexSizeError`; doctype container →
/// `InvalidNodeTypeError`.
pub(crate) fn boundary_offset(
    args: &[BoaValue],
    i: usize,
    container: &NodeRef,
    ctx: &mut Context,
) -> Result<usize, BoaError> {
    if matches!(container.borrow().kind, NodeKind::DocumentType { .. }) {
        return Err(throw_dom_exception(
            ctx,
            "InvalidNodeTypeError",
            "boundary point node is a DocumentType",
        ));
    }
    let v = args.get(i).and_then(|v| v.as_number()).unwrap_or(0.0);
    let offset = if v.is_nan() || v < 0.0 {
        if v < 0.0 {
            usize::MAX
        } else {
            0
        }
    } else {
        v as usize
    };
    if offset > node_length(container) {
        return Err(throw_dom_exception(
            ctx,
            "IndexSizeError",
            "boundary offset out of range",
        ));
    }
    Ok(offset)
}

fn child_index(node: &NodeRef) -> Option<usize> {
    let parent = parent_node(node)?;
    let index = parent
        .borrow()
        .children
        .iter()
        .position(|c| Rc::ptr_eq(c, node));
    index
}

/// `true` when `ancestor` is `node` itself or one of its
/// ancestors (parent-chain walk).
fn is_ancestor_or_self(ancestor: &NodeRef, node: &NodeRef) -> bool {
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if Rc::ptr_eq(&candidate, ancestor) {
            return true;
        }
        current = parent_node(&candidate);
    }
    false
}

/// The child-index path from the document root down to `node`
/// (each entry is the index among its parent's children). Two
/// boundary points compare lexicographically by path, then by
/// offset when the paths are equal; a prefix path (an ancestor)
/// sorts before its descendants.
fn node_path(node: &NodeRef) -> Vec<usize> {
    let mut path = Vec::new();
    let mut current = Some(node.clone());
    while let Some(candidate) = current {
        if let Some(index) = child_index(&candidate) {
            path.push(index);
        }
        current = parent_node(&candidate);
    }
    path.reverse();
    path
}

/// Compare two boundary points: -1 / 0 / 1.
pub(crate) fn compare_points(a: &NodeRef, a_offset: usize, b: &NodeRef, b_offset: usize) -> i32 {
    let path_a = node_path(a);
    let path_b = node_path(b);
    for (x, y) in path_a.iter().zip(path_b.iter()) {
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    if path_a.len() != path_b.len() {
        // One node is an ancestor of the other (M189 fix): the
        // ancestor boundary compares against the index of the
        // child on the path to the descendant — at-or-before
        // that index sits before the descendant's content,
        // past it sits after.
        if path_a.len() < path_b.len() {
            let index = path_b[path_a.len()];
            return if a_offset <= index { -1 } else { 1 };
        }
        let index = path_a[path_b.len()];
        return if b_offset <= index { 1 } else { -1 };
    }
    if a_offset == b_offset {
        0
    } else if a_offset < b_offset {
        -1
    } else {
        1
    }
}

/// Nearest common ancestor of two nodes (walking the `start`
/// ancestors into a set, then up from `end`). `None` when the
/// nodes are in different trees.
fn common_ancestor(a: &NodeRef, b: &NodeRef) -> Option<NodeRef> {
    // DOM spec (`Range.commonAncestorContainer`): when both
    // boundaries sit in the SAME character-data node (text /
    // comment), the container is that node's PARENT — a leaf
    // cannot contain a boundary point. (An element/document
    // container is returned as-is: `selectNodeContents(p)` →
    // `p` itself.)
    let (a, b) = if Rc::ptr_eq(a, b)
        && matches!(a.borrow().kind, NodeKind::Text(_) | NodeKind::Comment(_))
    {
        match parent_node(a) {
            Some(parent) => (parent.clone(), parent),
            None => return None,
        }
    } else {
        (a.clone(), b.clone())
    };
    let mut ancestors: Vec<usize> = Vec::new();
    let mut current = Some(a.clone());
    while let Some(candidate) = current {
        ancestors.push(Rc::as_ptr(&candidate) as usize);
        current = parent_node(&candidate);
    }
    let mut current = Some(b.clone());
    while let Some(candidate) = current {
        if ancestors.contains(&(Rc::as_ptr(&candidate) as usize)) {
            return Some(candidate);
        }
        current = parent_node(&candidate);
    }
    None
}

/// Clamp an offset argument (text-control convention).
/// Range/Selection boundary setters use `boundary_offset`
/// (spec exceptions) instead.
pub(crate) fn clamp_offset(args: &[BoaValue], i: usize, container: &NodeRef) -> usize {
    let len = node_length(container);
    let v = args.get(i).and_then(|v| v.as_number()).unwrap_or(0.0);
    if v.is_nan() {
        0
    } else {
        (v as usize).min(len)
    }
}

/// The layout-hook rect for one boundary container: a text
/// node's rect is its PARENT ELEMENT's rect (the documented
/// approximation — text nodes have no geometry entries); any
/// other node reads its own rect. `None` = no layout box.
/// No hook installed → `TypeError` (never fake zeros).
fn container_rect(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
) -> Result<Option<(f32, f32, f32, f32)>, BoaError> {
    let hook = state.borrow().shared.borrow().layout_hook.clone();
    let Some(hook) = hook else {
        return Err(type_error(
            "Range rect methods require a layout engine (no layout hook installed)",
        ));
    };
    let target = match &node.borrow().kind {
        NodeKind::Text(_) => match parent_node(node) {
            Some(parent) => parent,
            None => return Ok(None),
        },
        _ => node.clone(),
    };
    Ok(hook(&target))
}

/// The range's rect: the start container's rect, unioned with
/// the end container's when the boundaries sit in different
/// containers (partial ranges do NOT shrink the rect — see the
/// module docs). Collapsed → `None` (all zeros). No box on
/// either side → `None`.
fn range_rect(
    state: &Rc<RefCell<HostState>>,
    range: &RangeState,
) -> Result<Option<(f32, f32, f32, f32)>, BoaError> {
    if Rc::ptr_eq(&range.start, &range.end) && range.start_offset == range.end_offset {
        return Ok(None);
    }
    let start_rect = container_rect(state, &range.start)?;
    if Rc::ptr_eq(&range.start, &range.end) {
        return Ok(start_rect);
    }
    let end_rect = container_rect(state, &range.end)?;
    Ok(match (start_rect, end_rect) {
        (Some(a), Some(b)) => Some((
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 + a.2).max(b.0 + b.2) - a.0.min(b.0),
            (a.1 + a.3).max(b.1 + b.3) - a.1.min(b.1),
        )),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    })
}

/// The text of the range (for `toString()`): a document-order
/// walk from the common ancestor, collecting text nodes between
/// the boundaries (boundary text nodes sliced by offset,
/// boundary elements sliced by child index). Text offsets are
/// char indices (M38 convention). `pub(crate)` (M58):
/// `Selection.toString()` reuses this gathering — no third
/// text walker.
pub(crate) fn range_text(range: &RangeState) -> String {
    let mut out = String::new();
    let mut started = false;
    let mut finished = false;
    // A range whose boundaries share no tree has no text.
    let Some(root) = common_ancestor(&range.start, &range.end) else {
        return out;
    };
    collect_text(&root, range, &mut started, &mut finished, &mut out);
    out
}

fn collect_text(
    node: &NodeRef,
    range: &RangeState,
    started: &mut bool,
    finished: &mut bool,
    out: &mut String,
) {
    if *finished {
        return;
    }
    match &node.borrow().kind {
        NodeKind::Text(data) => {
            if !*started {
                if Rc::ptr_eq(node, &range.start) {
                    *started = true;
                    if Rc::ptr_eq(node, &range.end) {
                        out.push_str(&slice_utf16(data, range.start_offset, range.end_offset));
                        *finished = true;
                    } else {
                        out.push_str(&slice_utf16(data, range.start_offset, usize::MAX));
                    }
                }
            } else if Rc::ptr_eq(node, &range.end) {
                out.push_str(&slice_utf16(data, 0, range.end_offset));
                *finished = true;
            } else {
                out.push_str(data);
            }
        }
        NodeKind::Element(_) | NodeKind::Document => {
            let children = node.borrow().children.clone();
            if !*started {
                if Rc::ptr_eq(node, &range.start) {
                    *started = true;
                    let from = range.start_offset.min(children.len());
                    if Rc::ptr_eq(node, &range.end) {
                        let to = range.end_offset.min(children.len());
                        for child in &children[from..to] {
                            collect_text(child, range, started, finished, out);
                        }
                        *finished = true;
                    } else {
                        for child in &children[from..] {
                            collect_text(child, range, started, finished, out);
                        }
                    }
                } else if is_ancestor_or_self(node, &range.start) {
                    for child in &children {
                        collect_text(child, range, started, finished, out);
                        if *finished {
                            return;
                        }
                    }
                }
            } else if Rc::ptr_eq(node, &range.end) {
                let to = range.end_offset.min(children.len());
                for child in &children[..to] {
                    collect_text(child, range, started, finished, out);
                }
                *finished = true;
            } else if is_ancestor_or_self(node, &range.end) {
                for child in &children {
                    collect_text(child, range, started, finished, out);
                    if *finished {
                        return;
                    }
                }
            } else {
                // Fully contained: the whole subtree's text.
                out.push_str(&text_content(node));
            }
        }
        // Comments (and anything else) contribute no text.
        _ => {}
    }
}


// -- M189 mutation methods --

#[derive(Clone, Copy, PartialEq)]
enum ContentsMode {
    Clone,
    Extract,
    Delete,
}

fn is_char_data(node: &NodeRef) -> bool {
    matches!(node.borrow().kind, NodeKind::Text(_) | NodeKind::Comment(_))
}

fn char_data(node: &NodeRef) -> String {
    match &node.borrow().kind {
        NodeKind::Text(d) | NodeKind::Comment(d) => d.clone(),
        _ => String::new(),
    }
}

fn set_char_data(node: &NodeRef, data: String) {
    match &mut node.borrow_mut().kind {
        NodeKind::Text(d) | NodeKind::Comment(d) => *d = data,
        _ => {}
    }
}

fn slice_chars(s: &str, from: usize, to: usize) -> String {
    slice_utf16(s, from, to)
}

/// Node fully contained in range: start at-or-before the node,
/// end at-or-after it.
fn node_contained(range: &RangeState, node: &NodeRef) -> bool {
    let Some(parent) = parent_node(node) else {
        return false;
    };
    let Some(index) = child_index(node) else {
        return false;
    };
    compare_points(&range.start, range.start_offset, &parent, index) <= 0
        && compare_points(&range.end, range.end_offset, &parent, index + 1) >= 0
}

/// Recursive clone/extract/delete contents (DOM Standard).
/// Returns the fragment (empty for delete).
fn contents(range: &RangeState, mode: ContentsMode) -> NodeRef {
    let fragment = Node::document_fragment();
    if Rc::ptr_eq(&range.start, &range.end) && range.start_offset == range.end_offset {
        return fragment;
    }
    let Some(common) = common_ancestor(&range.start, &range.end) else {
        return fragment;
    };
    let children = common.borrow().children.clone();
    // Classify children of the common ancestor.
    let mut first_partial: Option<NodeRef> = None;
    let mut last_partial: Option<NodeRef> = None;
    let mut contained: Vec<NodeRef> = Vec::new();
    for child in &children {
        if node_contained(range, child) {
            contained.push(child.clone());
        } else if is_ancestor_or_self(child, &range.start)
            || is_ancestor_or_self(child, &range.end)
        {
            if first_partial.is_none() {
                first_partial = Some(child.clone());
            }
            last_partial = Some(child.clone());
        }
    }
    let same_partial = match (&first_partial, &last_partial) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        _ => false,
    };

    // First partially contained child (document order first).
    if let Some(first) = &first_partial {
        if is_char_data(first) {
            let to = if same_partial {
                range.end_offset
            } else {
                node_length(first)
            };
            if mode != ContentsMode::Delete {
                let piece = slice_chars(&char_data(first), range.start_offset, to);
                let clone = clone_node(first, false);
                set_char_data(&clone, piece);
                let _ = append_child(&fragment, clone);
            }
            if mode != ContentsMode::Clone {
                // M236 replace-data hook: other live ranges in
                // the deleted span collapse to its start.
                on_replace_data(first, range.start_offset, to - range.start_offset, 0);
                let kept = if same_partial {
                    format!(
                        "{}{}",
                        slice_chars(&char_data(first), 0, range.start_offset),
                        slice_chars(&char_data(first), range.end_offset, usize::MAX)
                    )
                } else {
                    slice_chars(&char_data(first), 0, range.start_offset)
                };
                set_char_data(first, kept);
            }
        } else {
            let sub_end = if same_partial {
                (range.end.clone(), range.end_offset)
            } else {
                (first.clone(), node_length(first))
            };
            let sub = RangeState {
                start: range.start.clone(),
                start_offset: range.start_offset,
                end: sub_end.0,
                end_offset: sub_end.1,
                changed: false,
            };
            let inner = contents(&sub, mode);
            if mode != ContentsMode::Delete {
                let clone = clone_node(first, false);
                let _ = append_child(&clone, inner);
                let _ = append_child(&fragment, clone);
            }
        }
    }

    // Fully contained children.
    for child in contained {
        match mode {
            ContentsMode::Clone => {
                let _ = append_child(&fragment, clone_node(&child, true));
            }
            ContentsMode::Extract => {
                // Move, not remove: ranges inside follow.
                let _guard = suppress();
                let _ = append_child(&fragment, child);
            }
            ContentsMode::Delete => {
                let _ = remove_child(&common, &child);
            }
        }
    }

    // Last partially contained child (when distinct).
    if !same_partial {
        if let Some(last) = &last_partial {
            if is_char_data(last) {
                if mode != ContentsMode::Delete {
                    let piece = slice_chars(&char_data(last), 0, range.end_offset);
                    let clone = clone_node(last, false);
                    set_char_data(&clone, piece);
                    let _ = append_child(&fragment, clone);
                }
                if mode != ContentsMode::Clone {
                    on_replace_data(last, 0, range.end_offset, 0);
                    let kept = slice_chars(&char_data(last), range.end_offset, usize::MAX);
                    set_char_data(last, kept);
                }
            } else {
                let sub = RangeState {
                    start: last.clone(),
                    start_offset: 0,
                    end: range.end.clone(),
                    end_offset: range.end_offset,
                    changed: false,
                };
                let inner = contents(&sub, mode);
                if mode != ContentsMode::Delete {
                    let clone = clone_node(last, false);
                    let _ = append_child(&clone, inner);
                    let _ = append_child(&fragment, clone);
                }
            }
        }
    }
    fragment
}

/// Any partially contained non-char-data node? (surroundContents
/// validity). Walks the common ancestor's subtree.
fn has_partial_non_char(range: &RangeState, node: &NodeRef) -> bool {
    for child in node.borrow().children.clone() {
        if node_contained(range, &child) {
            continue;
        }
        if is_ancestor_or_self(&child, &range.start) || is_ancestor_or_self(&child, &range.end) {
            if !is_char_data(&child) {
                // The child itself is partially contained; only
                // invalid when it is not merely an ancestor
                // chain to a char-data boundary... spec: any
                // partially contained node that is not char data
                // (ancestors of the boundary containers count).
                return true;
            }
        }
    }
    false
}

fn insert_node_at(range: &mut RangeState, node: NodeRef) -> Result<(), String> {
    if matches!(range.start.borrow().kind, NodeKind::DocumentType { .. }) {
        return Err("HierarchyRequestError".into());
    }
    let (parent, reference) = if is_char_data(&range.start) {
        let Some(parent) = parent_node(&range.start) else {
            return Err("HierarchyRequestError".into());
        };
        // Split the text node at the offset.
        let data = char_data(&range.start);
        let tail = slice_chars(&data, range.start_offset, usize::MAX);
        set_char_data(&range.start, slice_chars(&data, 0, range.start_offset));
        let new_node = clone_node(&range.start, false);
        set_char_data(&new_node, tail);
        let next = child_index(&range.start)
            .and_then(|i| parent.borrow().children.get(i + 1).cloned());
        // M236 split hook adjusts other ranges; the tail
        // insertion itself must not re-shift parent boundaries.
        on_split(&range.start.clone(), range.start_offset, &new_node);
        {
            let _guard = suppress();
            insert_before(&parent, new_node.clone(), next.as_ref())
                .map_err(|_| "HierarchyRequestError".to_string())?;
        }
        (parent, Some(new_node))
    } else {
        let reference = range
            .start
            .borrow()
            .children
            .get(range.start_offset)
            .cloned();
        (range.start.clone(), reference)
    };
    let reference = match &reference {
        Some(r) if Rc::ptr_eq(r, &node) => child_index(r)
            .and_then(|i| parent.borrow().children.get(i + 1).cloned()),
        other => other.clone(),
    };
    let count = if matches!(node.borrow().kind, NodeKind::DocumentFragment) {
        node.borrow().children.len()
    } else {
        1
    };
    let collapsed = Rc::ptr_eq(&range.start, &range.end)
        && range.start_offset == range.end_offset;
    insert_before(&parent, node, reference.as_ref())
        .map_err(|_| "HierarchyRequestError".to_string())?;
    if collapsed {
        let index = match &reference {
            Some(r) => child_index(r).unwrap_or(parent.borrow().children.len()),
            None => parent.borrow().children.len(),
        };
        range.start = parent.clone();
        range.start_offset = index.saturating_sub(count);
        range.end = parent;
        range.end_offset = index;
    }
    Ok(())
}

/// `Range.prototype`: the boundary methods + accessors.
/// Stored in `__veyra_refs` as `__range_proto`.
pub(crate) fn build_range_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    // Boundary setters. Setting a boundary past the other one
    // pulls the other along (spec: the range collapses to the
    // new point) — `compare_points` decides the order.
    set_method(&proto, ctx, state, "setStart", 2, |this, args, state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let offset = boundary_offset(args, 1, &node, ctx)?;
        let mut r = range.borrow_mut();
        r.start = node.clone();
        r.start_offset = offset;
        if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
            r.end = r.start.clone();
            r.end_offset = r.start_offset;
        }
        drop(r);
        note_range_changed(state, &range);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "setEnd", 2, |this, args, state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let offset = boundary_offset(args, 1, &node, ctx)?;
        let mut r = range.borrow_mut();
        r.end = node.clone();
        r.end_offset = offset;
        if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
            r.start = r.end.clone();
            r.start_offset = r.end_offset;
        }
        drop(r);
        note_range_changed(state, &range);
        Ok(BoaValue::undefined())
    });

    // `setStartBefore` / `setStartAfter` / `setEndBefore` /
    // `setEndAfter`: the boundary sits at the node's index (or
    // index + 1) in its parent. A node without a parent is a
    // `TypeError` (spec: `InvalidNodeTypeError`).
    set_method(
        &proto,
        ctx,
        state,
        "setStartBefore",
        1,
        |this, args, state, ctx| {
            let range = this_range(this)?;
            let node = arg_node(args, 0)?;
            let Some(parent) = parent_node(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setStartBefore() requires a node with a parent"));
            };
            let Some(index) = child_index(&node) else {
                return Err(type_error("setStartBefore() requires a node with a parent"));
            };
            let mut r = range.borrow_mut();
            r.start = parent;
            r.start_offset = index;
            if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
                r.end = r.start.clone();
                r.end_offset = r.start_offset;
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "setStartAfter",
        1,
        |this, args, state, ctx| {
            let range = this_range(this)?;
            let node = arg_node(args, 0)?;
            let Some(parent) = parent_node(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setStartAfter() requires a node with a parent"));
            };
            let Some(index) = child_index(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setStartAfter() requires a node with a parent"));
            };
            let mut r = range.borrow_mut();
            r.start = parent;
            r.start_offset = index + 1;
            if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
                r.end = r.start.clone();
                r.end_offset = r.start_offset;
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "setEndBefore",
        1,
        |this, args, state, ctx| {
            let range = this_range(this)?;
            let node = arg_node(args, 0)?;
            let Some(parent) = parent_node(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setEndBefore() requires a node with a parent"));
            };
            let Some(index) = child_index(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setEndBefore() requires a node with a parent"));
            };
            let mut r = range.borrow_mut();
            r.end = parent;
            r.end_offset = index;
            if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
                r.start = r.end.clone();
                r.start_offset = r.end_offset;
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "setEndAfter",
        1,
        |this, args, state, ctx| {
            let range = this_range(this)?;
            let node = arg_node(args, 0)?;
            let Some(parent) = parent_node(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setEndAfter() requires a node with a parent"));
            };
            let Some(index) = child_index(&node) else {
                return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "setEndAfter() requires a node with a parent"));
            };
            let mut r = range.borrow_mut();
            r.end = parent;
            r.end_offset = index + 1;
            if compare_points(&r.start, r.start_offset, &r.end, r.end_offset) > 0 {
                r.start = r.end.clone();
                r.start_offset = r.end_offset;
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(&proto, ctx, state, "selectNode", 1, |this, args, state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        // M58: a DocumentType node cannot be selected (the spec
        // throws `InvalidNodeTypeError`; Veyra has no
        // `DOMException`, so the named `TypeError` convention
        // applies).
        if matches!(node.borrow().kind, NodeKind::DocumentType { .. }) {
            return Err(throw_dom_exception(
                ctx,
                "InvalidNodeTypeError",
                "selectNode() cannot be called on a DocumentType node",
            ));
        }
        let Some(parent) = parent_node(&node) else {
            return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "selectNode() requires a node with a parent"));
        };
        let Some(index) = child_index(&node) else {
            return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "selectNode() requires a node with a parent"));
        };
        let mut r = range.borrow_mut();
        r.start = parent.clone();
        r.start_offset = index;
        r.end = parent;
        r.end_offset = index + 1;
        drop(r);
        note_range_changed(state, &range);
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "selectNodeContents",
        1,
        |this, args, state, ctx| {
            let range = this_range(this)?;
            let node = arg_node(args, 0)?;
            // M58: same DocumentType guard as `selectNode`.
            if matches!(node.borrow().kind, NodeKind::DocumentType { .. }) {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidNodeTypeError",
                    "selectNodeContents() cannot be called on a DocumentType node",
                ));
            }
            let len = node_length(&node);
            let mut r = range.borrow_mut();
            r.start = node.clone();
            r.start_offset = 0;
            r.end = node;
            r.end_offset = len;
            Ok(BoaValue::undefined())
        },
    );
    set_method(&proto, ctx, state, "collapse", 0, |this, args, state, _ctx| {
        let range = this_range(this)?;
        let to_start = args.first().and_then(|v| v.as_boolean()).unwrap_or(false);
        let mut r = range.borrow_mut();
        if to_start {
            r.end = r.start.clone();
            r.end_offset = r.start_offset;
        } else {
            r.start = r.end.clone();
            r.start_offset = r.end_offset;
        }
        drop(r);
        note_range_changed(state, &range);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "cloneRange", 0, |this, _args, state, ctx| {
        let range = this_range(this)?;
        let snapshot = range.borrow().clone();
        let cloned = new_live_range(
            snapshot.start,
            snapshot.start_offset,
            snapshot.end,
            snapshot.end_offset,
        );
        Ok(BoaValue::from(range_with_state(cloned, ctx, state)?))
    });


    // M189 mutation methods.
    set_method(&proto, ctx, state, "cloneContents", 0, |this, _args, state, ctx| {
        let range = this_range(this)?;
        let fragment = contents(&range.borrow(), ContentsMode::Clone);
        Ok(BoaValue::from(wrap_node(&fragment, ctx, state)))
    });
    set_method(&proto, ctx, state, "extractContents", 0, |this, _args, state, ctx| {
        let range = this_range(this)?;
        let snapshot = range.borrow().clone();
        let fragment = contents(&snapshot, ContentsMode::Extract);
        let mut r = range.borrow_mut();
        r.end = r.start.clone();
        r.end_offset = r.start_offset;
        drop(r);
        mark_mutated(state);
        Ok(BoaValue::from(wrap_node(&fragment, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteContents", 0, |this, _args, state, _ctx| {
        let range = this_range(this)?;
        let snapshot = range.borrow().clone();
        contents(&snapshot, ContentsMode::Delete);
        let mut r = range.borrow_mut();
        r.end = r.start.clone();
        r.end_offset = r.start_offset;
        drop(r);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "insertNode", 1, |this, args, state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let mut r = range.borrow_mut();
        insert_node_at(&mut r, node)
            .map_err(|name| throw_dom_exception(ctx, &name, "insertNode() hierarchy error"))?;
        drop(r);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "surroundContents", 1, |this, args, state, ctx| {
        let range = this_range(this)?;
        let new_parent = arg_node(args, 0)?;
        if matches!(
            new_parent.borrow().kind,
            NodeKind::Document | NodeKind::DocumentType { .. } | NodeKind::DocumentFragment
        ) {
            return Err(throw_dom_exception(
                ctx,
                "InvalidNodeTypeError",
                "surroundContents() parent must be an element",
            ));
        }
        let snapshot = range.borrow().clone();
        if let Some(common) = common_ancestor(&snapshot.start, &snapshot.end) {
            if has_partial_non_char(&snapshot, &common) {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "surroundContents() range partially contains a non-text node",
                ));
            }
        }
        let fragment = contents(&snapshot, ContentsMode::Extract);
        // Remove newParent's existing children, insert it, move
        // the fragment in, select it.
        for child in new_parent.borrow().children.clone() {
            let _ = remove_child(&new_parent, &child);
        }
        let mut r = range.borrow_mut();
        r.end = r.start.clone();
        r.end_offset = r.start_offset;
        insert_node_at(&mut r, new_parent.clone())
            .map_err(|name| throw_dom_exception(ctx, &name, "surroundContents() hierarchy error"))?;
        let _ = append_child(&new_parent, fragment);
        if let (Some(parent), Some(index)) = (parent_node(&new_parent), child_index(&new_parent)) {
            r.start = parent.clone();
            r.start_offset = index;
            r.end = parent;
            r.end_offset = index + 1;
        }
        drop(r);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });

    // -- M236 queries --
    set_method(&proto, ctx, state, "compareBoundaryPoints", 2, |this, args, _state, ctx| {
        let range = this_range(this)?;
        let how = args.first().and_then(|v| v.as_number()).unwrap_or(0.0) as i32;
        let other = this_range(args.get(1).unwrap_or(&BoaValue::undefined()))?;
        let (a, b) = (range.borrow(), other.borrow());
        // Different roots -> WrongDocumentError (spec).
        let root_of = |n: &NodeRef| {
            let mut cur = n.clone();
            while let Some(parent) = parent_node(&cur) { cur = parent; }
            cur
        };
        if !Rc::ptr_eq(&root_of(&a.start), &root_of(&b.start)) {
            return Err(throw_dom_exception(ctx, "WrongDocumentError", "ranges are in different documents"));
        }
        let result = match how {
            0 => compare_points(&a.start, a.start_offset, &b.start, b.start_offset),
            1 => compare_points(&a.end, a.end_offset, &b.start, b.start_offset),
            2 => compare_points(&a.end, a.end_offset, &b.end, b.end_offset),
            3 => compare_points(&a.start, a.start_offset, &b.end, b.end_offset),
            _ => return Err(throw_dom_exception(ctx, "NotSupportedError", "compareBoundaryPoints() how value not supported")),
        };
        Ok(BoaValue::from(result as f64))
    });
    set_method(&proto, ctx, state, "comparePoint", 2, |this, args, _state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let offset = boundary_offset(args, 1, &node, ctx)?;
        let r = range.borrow();
        let root_of = |n: &NodeRef| { let mut cur = n.clone(); while let Some(parent) = parent_node(&cur) { cur = parent; } cur };
        if !Rc::ptr_eq(&root_of(&r.start), &root_of(&node)) {
            return Err(throw_dom_exception(ctx, "WrongDocumentError", "point is in a different document"));
        }
        if compare_points(&node, offset, &r.start, r.start_offset) < 0 {
            return Ok(BoaValue::from(-1.0));
        }
        if compare_points(&node, offset, &r.end, r.end_offset) > 0 {
            return Ok(BoaValue::from(1.0));
        }
        Ok(BoaValue::from(0.0))
    });
    set_method(&proto, ctx, state, "isPointInRange", 2, |this, args, _state, ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let offset = boundary_offset(args, 1, &node, ctx)?;
        let r = range.borrow();
        Ok(js_bool(
            compare_points(&node, offset, &r.start, r.start_offset) >= 0
                && compare_points(&node, offset, &r.end, r.end_offset) <= 0,
        ))
    });
    set_method(&proto, ctx, state, "intersectsNode", 1, |this, args, _state, _ctx| {
        let range = this_range(this)?;
        let node = arg_node(args, 0)?;
        let Some(parent) = parent_node(&node) else {
            return Ok(js_bool(false));
        };
        let Some(index) = child_index(&node) else {
            return Ok(js_bool(false));
        };
        let r = range.borrow();
        Ok(js_bool(
            compare_points(&r.start, r.start_offset, &parent, index + 1) < 0
                && compare_points(&r.end, r.end_offset, &parent, index) > 0,
        ))
    });
    set_method(&proto, ctx, state, "detach", 0, |this, _args, _state, _ctx| {
        let _ = this_range(this)?;
        Ok(BoaValue::undefined())
    });

    // Rects (see the module docs for the semantics).
    set_method(
        &proto,
        ctx,
        state,
        "getBoundingClientRect",
        0,
        |this, _args, state, ctx| {
            let range = this_range(this)?;
            let rect = range_rect(state, &range.borrow())?;
            let (x, y, width, height) = rect.unwrap_or((0.0, 0.0, 0.0, 0.0));
            // M58: a real `DOMRect` instance (same numbers as
            // the old plain object).
            Ok(BoaValue::from(new_dom_rect(ctx, state, x, y, width, height)?))
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "getClientRects",
        0,
        |this, _args, state, ctx| {
            let range = this_range(this)?;
            let rect = range_rect(state, &range.borrow())?;
            match rect {
                Some((x, y, width, height)) => {
                    // M58: a real `DOMRect` instance (same
                    // numbers as the old plain object).
                    let obj = new_dom_rect(ctx, state, x, y, width, height)?;
                    Ok(BoaValue::from(JsArray::from_iter(
                        [BoaValue::from(obj)],
                        ctx,
                    )))
                }
                None => Ok(BoaValue::from(JsArray::from_iter(
                    Vec::<BoaValue>::new(),
                    ctx,
                ))),
            }
        },
    );
    set_method(&proto, ctx, state, "toString", 0, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        let text = range_text(&range.borrow());
        Ok(js_str(&text))
    });

    // -- accessors --
    let get = native_fn(ctx, "get startContainer", 0, state, |this, _args, state, ctx| {
        let range = this_range(this)?;
        let start = range.borrow().start.clone();
        Ok(BoaValue::from(wrap_node(&start, ctx, state)))
    });
    define_accessor(&proto, "startContainer", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get startOffset", 0, state, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        let offset = range.borrow().start_offset;
        Ok(BoaValue::from(offset as f64))
    });
    define_accessor(&proto, "startOffset", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get endContainer", 0, state, |this, _args, state, ctx| {
        let range = this_range(this)?;
        let end = range.borrow().end.clone();
        Ok(BoaValue::from(wrap_node(&end, ctx, state)))
    });
    define_accessor(&proto, "endContainer", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get endOffset", 0, state, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        let offset = range.borrow().end_offset;
        Ok(BoaValue::from(offset as f64))
    });
    define_accessor(&proto, "endOffset", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get collapsed", 0, state, |this, _args, _state, _ctx| {
        let range = this_range(this)?;
        let r = range.borrow();
        Ok(js_bool(
            Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset,
        ))
    });
    define_accessor(&proto, "collapsed", Some(get), None, ctx)?;
    let get = native_fn(
        ctx,
        "get commonAncestorContainer",
        0,
        state,
        |this, _args, state, ctx| {
            let range = this_range(this)?;
            let r = range.borrow();
            // Boundaries in different trees have no common
            // ancestor in the spec either — fall back to the
            // document root (documented; the driver only ever
            // ranges inside one tree).
            let ancestor = common_ancestor(&r.start, &r.end)
                .unwrap_or_else(|| state.borrow().shared.borrow().document_root.clone());
            Ok(BoaValue::from(wrap_node(&ancestor, ctx, state)))
        },
    );
    define_accessor(&proto, "commonAncestorContainer", Some(get), None, ctx)?;
    for (name, value) in [
        ("START_TO_START", 0.0),
        ("START_TO_END", 1.0),
        ("END_TO_END", 2.0),
        ("END_TO_START", 3.0),
    ] {
        let _ = proto.set(js_string!(name), BoaValue::from(value), false, ctx);
    }

    Ok(proto)
}

/// The `Range` constructor: `new Range()` returns a fresh range
/// at the document root; a plain `Range()` call throws
/// `TypeError` (WebIDL — the `Event` shape, not the abstract
/// `Node` shape).
pub(crate) fn build_range_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    range_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, _args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error("Range constructor requires 'new'"));
        }
        let root = state.borrow().shared.borrow().document_root.clone();
        Ok(BoaValue::from(new_range(&root, ctx, state)?))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Range")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        for (name, value) in [
            ("START_TO_START", 0.0),
            ("START_TO_END", 1.0),
            ("END_TO_END", 2.0),
            ("END_TO_START", 3.0),
        ] {
            let _ = ctor_obj.set(js_string!(name), BoaValue::from(value), false, ctx);
        }
        let _ = ctor_obj.set(js_string!("prototype"), range_proto.clone(), false, ctx);
        let _ = range_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}
