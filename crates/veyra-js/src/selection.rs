//! `window.getSelection()` / `document.getSelection()` +
//! `Selection` (M58, completed M236 Tier 1).
//!
//! Single-range selection (multi-range never — research
//! 2026-12-24). The stored range is a live-range state
//! (`veyra_dom::live_range::LiveRangeRef`) shared across
//! realms; `addRange` stores the caller's range ITSELF (no
//! clone — script mutations of it move the selection, per
//! spec) and silently aborts when a range is already present
//! or the range's root is not this document. `getRangeAt(0)`
//! returns the same JS object every call (per-realm identity
//! cache; `===` the `addRange` argument in that realm).
//! Anchor/focus derive from range + direction flag.
//!
//! `selectionchange`: coalesced queued task (flag in shared
//! state, drained in `tick`); queued by every selection
//! mutation, by boundary setters on the selection range
//! (identity check in `range::note_range_changed`), and by
//! mutation hooks moving it (`changed` flag). `selectstart`
//! is fired by the keyboard select-all path (cancelable,
//! bubbles) — mouse-drag selection does not exist yet.
//!
//! Shadow DOM (M180 trees, M236 decision): `anchorNode` /
//! `focusNode` (+offsets) are MASKED — a boundary inside a
//! shadow tree retargets to the host (start: host index in
//! its parent, end: index+1). `getRangeAt` returns the real
//! stored range unmasked (identity with `addRange` wins);
//! `getComposedRanges` is the honest remainder (Tier 2).
//!
//! Members: `rangeCount`, `anchorNode/Offset`,
//! `focusNode/Offset`, `isCollapsed`, `type`, `direction`,
//! `getRangeAt`, `addRange`, `removeRange`,
//! `removeAllRanges`, `collapse`, `collapseToStart/End`,
//! `extend`, `setBaseAndExtent`, `selectAllChildren`,
//! `deleteFromDocument`, `containsNode`, `toString`
//! (whitespace NOT collapsed — documented approximation).
//! modify (M268: character/word/line/paragraph/documentboundary
//! over document text). Out (Tier 2): `getComposedRanges`.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::live_range::{new_live_range, LiveRangeRef};
use veyra_dom::{parent_node, NodeKind, NodeRef};

use crate::bindings::{
    arg_node, define_accessor, get_from_refs, js_bool, js_str, native_fn, set_method,
    throw_dom_exception, type_error, wrap_node,
};
use crate::range::{
    boundary_offset, compare_points, node_length, range_text, range_with_state, this_range,
};
use crate::runtime::{HostState, JsError};

/// Queue the coalesced `selectionchange` task.
pub(crate) fn queue_selectionchange(state: &Rc<RefCell<HostState>>) {
    state.borrow().selectionchange_pending.set(true);
}

/// Current selection range state, if any.
pub(crate) fn current_range(state: &Rc<RefCell<HostState>>) -> Option<LiveRangeRef> {
    state.borrow().selection.borrow().clone()
}

/// Replace the selection range (None clears), set direction,
/// drop the identity cache, queue selectionchange. The one
/// choke point every Selection mutation goes through.
pub(crate) fn set_selection(
    state: &Rc<RefCell<HostState>>,
    range: Option<LiveRangeRef>,
    backward: bool,
) {
    {
        let borrowed = state.borrow();
        *borrowed.selection.borrow_mut() = range;
        borrowed.selection_backward.set(backward);
    }
    state.borrow_mut().selection_range_cache = None;
    queue_selectionchange(state);
}

/// Delete a range's contents through the Range method path
/// (one code path for partial-text handling); collapses the
/// range to its start. Used by deleteFromDocument and the
/// contenteditable editing keys.
pub(crate) fn delete_range_contents(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    range: &LiveRangeRef,
) {
    if let Ok(object) = range_with_state(range.clone(), ctx, state) {
        if let Ok(delete) = object.get(boa_engine::js_string!("deleteContents"), ctx) {
            if let Some(function) = delete.as_callable() {
                let _ = function.call(&BoaValue::from(object), &[], ctx);
            }
        }
    }
    queue_selectionchange(state);
}

fn root_of(node: &NodeRef) -> NodeRef {
    veyra_dom::root_of(node, true)
}

/// Mask a boundary for anchor/focus exposure: crossing a
/// shadow root retargets to the host.
fn masked_boundary(node: &NodeRef, offset: usize, is_end: bool) -> (NodeRef, usize) {
    let mut current = node.clone();
    let mut offset = offset;
    loop {
        // Find shadow root ancestor (or self).
        let mut walk = Some(current.clone());
        let mut shadow = None;
        while let Some(candidate) = walk {
            if matches!(candidate.borrow().kind, NodeKind::ShadowRoot { .. }) {
                shadow = Some(candidate);
                break;
            }
            walk = parent_node(&candidate);
        }
        let Some(shadow) = shadow else {
            return (current, offset);
        };
        let Some(host) = veyra_dom::shadow_host(&shadow) else {
            return (current, offset);
        };
        let index = parent_node(&host)
            .and_then(|parent| {
                parent
                    .borrow()
                    .children
                    .iter()
                    .position(|c| Rc::ptr_eq(c, &host))
            })
            .unwrap_or(0);
        offset = index + if is_end { 1 } else { 0 };
        current = host;
    }
}

fn this_selection(this: &BoaValue) -> Result<(), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Selection object"));
    };
    if obj.downcast_ref::<SelectionData>().is_none() {
        return Err(type_error("method called on a non-Selection object"));
    }
    Ok(())
}

pub(crate) fn selection_instance(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    match get_from_refs(state, "__selection", ctx).and_then(|v| v.as_object()) {
        Some(obj) => Ok(obj),
        None => Err(type_error("Selection not installed")),
    }
}

#[derive(Debug)]
pub(crate) struct SelectionData;

unsafe impl Trace for SelectionData {
    custom_trace!(this, _mark, {});
}

impl Finalize for SelectionData {}

impl JsData for SelectionData {}

pub(crate) fn build_selection_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "rangeCount", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(if current_range(state).is_some() {
            1.0
        } else {
            0.0
        }))
    });
    define_accessor(&proto, "rangeCount", Some(get), None, ctx)?;

    // anchor = range start (end when backward); focus = other.
    let get = native_fn(ctx, "anchorNode", 0, state, |_this, _args, state, ctx| {
        match current_range(state) {
            Some(range) => {
                let backward = state.borrow().selection_backward.get();
                let (node, offset) = {
                    let r = range.borrow();
                    if backward {
                        (r.end.clone(), r.end_offset)
                    } else {
                        (r.start.clone(), r.start_offset)
                    }
                };
                let (node, _) = masked_boundary(&node, offset, backward);
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "anchorNode", Some(get), None, ctx)?;
    let get = native_fn(ctx, "anchorOffset", 0, state, |_this, _args, state, _ctx| {
        let backward = state.borrow().selection_backward.get();
        Ok(BoaValue::from(
            current_range(state)
                .map(|r| {
                    let r = r.borrow();
                    let (node, offset) = if backward {
                        (r.end.clone(), r.end_offset)
                    } else {
                        (r.start.clone(), r.start_offset)
                    };
                    masked_boundary(&node, offset, backward).1
                })
                .unwrap_or(0) as f64,
        ))
    });
    define_accessor(&proto, "anchorOffset", Some(get), None, ctx)?;
    let get = native_fn(ctx, "focusNode", 0, state, |_this, _args, state, ctx| {
        match current_range(state) {
            Some(range) => {
                let backward = state.borrow().selection_backward.get();
                let (node, offset) = {
                    let r = range.borrow();
                    if backward {
                        (r.start.clone(), r.start_offset)
                    } else {
                        (r.end.clone(), r.end_offset)
                    }
                };
                let (node, _) = masked_boundary(&node, offset, !backward);
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "focusNode", Some(get), None, ctx)?;
    let get = native_fn(ctx, "focusOffset", 0, state, |_this, _args, state, _ctx| {
        let backward = state.borrow().selection_backward.get();
        Ok(BoaValue::from(
            current_range(state)
                .map(|r| {
                    let r = r.borrow();
                    let (node, offset) = if backward {
                        (r.start.clone(), r.start_offset)
                    } else {
                        (r.end.clone(), r.end_offset)
                    };
                    masked_boundary(&node, offset, !backward).1
                })
                .unwrap_or(0) as f64,
        ))
    });
    define_accessor(&proto, "focusOffset", Some(get), None, ctx)?;

    let get = native_fn(ctx, "isCollapsed", 0, state, |_this, _args, state, _ctx| {
        let collapsed = match current_range(state) {
            None => true,
            Some(range) => {
                let r = range.borrow();
                Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
            }
        };
        Ok(js_bool(collapsed))
    });
    define_accessor(&proto, "isCollapsed", Some(get), None, ctx)?;

    let get = native_fn(ctx, "type", 0, state, |_this, _args, state, _ctx| {
        let kind = match current_range(state) {
            None => "None",
            Some(range) => {
                let r = range.borrow();
                if Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset {
                    "Caret"
                } else {
                    "Range"
                }
            }
        };
        Ok(js_str(kind))
    });
    define_accessor(&proto, "type", Some(get), None, ctx)?;

    let get = native_fn(ctx, "direction", 0, state, |_this, _args, state, _ctx| {
        let direction = if current_range(state).is_none() {
            "none"
        } else if state.borrow().selection_backward.get() {
            "backward"
        } else {
            "forward"
        };
        Ok(js_str(direction))
    });
    define_accessor(&proto, "direction", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "getRangeAt", 1, |this, args, state, ctx| {
        this_selection(this)?;
        let index = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        let Some(range) = current_range(state) else {
            return Err(throw_dom_exception(ctx, "IndexSizeError", "getRangeAt() index out of range"));
        };
        if index != 0.0 {
            return Err(throw_dom_exception(ctx, "IndexSizeError", "getRangeAt() index out of range"));
        }
        let ptr = Rc::as_ptr(&range) as usize;
        if let Some((cached_ptr, object)) = &state.borrow().selection_range_cache {
            if *cached_ptr == ptr {
                return Ok(BoaValue::from(object.clone()));
            }
        }
        let object = range_with_state(range, ctx, state)?;
        state.borrow_mut().selection_range_cache = Some((ptr, object.clone()));
        Ok(BoaValue::from(object))
    });

    // addRange: store the caller's range itself; silent abort
    // when occupied or foreign-root (spec).
    set_method(&proto, ctx, state, "addRange", 1, |this, args, state, _ctx| {
        this_selection(this)?;
        let Some(arg) = args.first() else {
            return Err(type_error("addRange() requires a Range argument"));
        };
        let range = this_range(arg)?;
        if current_range(state).is_some() {
            return Ok(BoaValue::undefined());
        }
        let document_root = state.borrow().shared.borrow().document_root.clone();
        if !Rc::ptr_eq(&root_of(&range.borrow().start), &document_root) {
            return Ok(BoaValue::undefined());
        }
        let object = arg.as_object();
        set_selection(state, Some(range.clone()), false);
        if let Some(object) = object {
            state.borrow_mut().selection_range_cache =
                Some((Rc::as_ptr(&range) as usize, object));
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "removeRange", 1, |this, args, state, _ctx| {
        this_selection(this)?;
        let Some(arg) = args.first() else {
            return Err(type_error("removeRange() requires a Range argument"));
        };
        let range = this_range(arg)?;
        if let Some(current) = current_range(state) {
            if Rc::ptr_eq(&current, &range) {
                set_selection(state, None, false);
            }
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "removeAllRanges", 0, |this, _args, state, _ctx| {
        this_selection(this)?;
        if current_range(state).is_some() {
            set_selection(state, None, false);
        }
        Ok(BoaValue::undefined())
    });

    // collapse(node, offset); collapse(null) empties (spec).
    set_method(&proto, ctx, state, "collapse", 1, |this, args, state, ctx| {
        this_selection(this)?;
        match args.first() {
            None => {
                set_selection(state, None, false);
                Ok(BoaValue::undefined())
            }
            Some(v) if v.is_null() || v.is_undefined() => {
                set_selection(state, None, false);
                Ok(BoaValue::undefined())
            }
            Some(_) => {
                let node = arg_node(args, 0)?;
                let offset = boundary_offset(args, 1, &node, ctx)?;
                set_selection(
                    state,
                    Some(new_live_range(node.clone(), offset, node, offset)),
                    false,
                );
                Ok(BoaValue::undefined())
            }
        }
    });

    set_method(&proto, ctx, state, "collapseToStart", 0, |this, _args, state, ctx| {
        this_selection(this)?;
        let Some(range) = current_range(state) else {
            return Err(throw_dom_exception(ctx, "InvalidStateError", "collapseToStart() with no selection"));
        };
        let (node, offset) = {
            let r = range.borrow();
            (r.start.clone(), r.start_offset)
        };
        set_selection(state, Some(new_live_range(node.clone(), offset, node, offset)), false);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "collapseToEnd", 0, |this, _args, state, ctx| {
        this_selection(this)?;
        let Some(range) = current_range(state) else {
            return Err(throw_dom_exception(ctx, "InvalidStateError", "collapseToEnd() with no selection"));
        };
        let (node, offset) = {
            let r = range.borrow();
            (r.end.clone(), r.end_offset)
        };
        set_selection(state, Some(new_live_range(node.clone(), offset, node, offset)), false);
        Ok(BoaValue::undefined())
    });

    // extend(node, offset): move the focus, anchor stays.
    set_method(&proto, ctx, state, "extend", 2, |this, args, state, ctx| {
        this_selection(this)?;
        let Some(range) = current_range(state) else {
            return Err(throw_dom_exception(ctx, "InvalidStateError", "extend() with no selection"));
        };
        let node = arg_node(args, 0)?;
        let offset = boundary_offset(args, 1, &node, ctx)?;
        let backward = state.borrow().selection_backward.get();
        let (anchor, anchor_offset) = {
            let r = range.borrow();
            if backward {
                (r.end.clone(), r.end_offset)
            } else {
                (r.start.clone(), r.start_offset)
            }
        };
        let new_backward = compare_points(&anchor, anchor_offset, &node, offset) > 0;
        let new_range = if new_backward {
            new_live_range(node, offset, anchor, anchor_offset)
        } else {
            new_live_range(anchor, anchor_offset, node, offset)
        };
        set_selection(state, Some(new_range), new_backward);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "selectAllChildren", 1, |this, args, state, ctx| {
        this_selection(this)?;
        let node = arg_node(args, 0)?;
        if matches!(node.borrow().kind, NodeKind::DocumentType { .. }) {
            return Err(throw_dom_exception(ctx, "InvalidNodeTypeError", "selectAllChildren() node is a DocumentType"));
        }
        let len = node_length(&node);
        set_selection(state, Some(new_live_range(node.clone(), 0, node, len)), false);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "setBaseAndExtent", 4, |this, args, state, ctx| {
        this_selection(this)?;
        let anchor = arg_node(args, 0)?;
        let focus = arg_node(args, 2)?;
        let anchor_offset = boundary_offset(args, 1, &anchor, ctx)?;
        let focus_offset = boundary_offset(args, 3, &focus, ctx)?;
        let backward = compare_points(&anchor, anchor_offset, &focus, focus_offset) > 0;
        let range = if backward {
            new_live_range(focus, focus_offset, anchor, anchor_offset)
        } else {
            new_live_range(anchor, anchor_offset, focus, focus_offset)
        };
        set_selection(state, Some(range), backward);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "deleteFromDocument", 0, |this, _args, state, ctx| {
        this_selection(this)?;
        if let Some(range) = current_range(state) {
            delete_range_contents(ctx, state, &range);
            crate::bindings::mark_mutated(state);
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "containsNode", 2, |this, args, state, _ctx| {
        this_selection(this)?;
        let node = arg_node(args, 0)?;
        let allow_partial = args.get(1).and_then(|v| v.as_boolean()).unwrap_or(false);
        let Some(range) = current_range(state) else {
            return Ok(js_bool(false));
        };
        let Some(parent) = parent_node(&node) else {
            return Ok(js_bool(false));
        };
        let Some(index) = parent
            .borrow()
            .children
            .iter()
            .position(|c| Rc::ptr_eq(c, &node))
        else {
            return Ok(js_bool(false));
        };
        let r = range.borrow();
        let contained = if allow_partial {
            compare_points(&r.start, r.start_offset, &parent, index + 1) < 0
                && compare_points(&r.end, r.end_offset, &parent, index) > 0
        } else {
            compare_points(&r.start, r.start_offset, &parent, index) <= 0
                && compare_points(&r.end, r.end_offset, &parent, index + 1) >= 0
        };
        Ok(js_bool(contained))
    });

    // M268: Selection.modify(alter, direction, granularity).
    // Tier 1 over document text nodes: character steps one
    // char (crossing text nodes), word to the next word
    // boundary, line/paragraph to the focus text node's
    // start/end, documentboundary to document text start/end.
    set_method(&proto, ctx, state, "modify", 3, |this, args, state, ctx| {
        this_selection(this)?;
        let Some(range) = current_range(state) else {
            return Ok(BoaValue::undefined());
        };
        let mut arg = |i: usize| -> String {
            args.get(i)
                .and_then(|v| v.to_string(ctx).ok())
                .map(|s| s.to_std_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        let alter = arg(0);
        let direction = arg(1);
        let granularity = arg(2);
        let forward = matches!(direction.as_str(), "forward" | "right");
        let backward_flag = state.borrow().selection_backward.get();
        let (anchor, anchor_offset, focus, focus_offset) = {
            let r = range.borrow();
            if backward_flag {
                (r.end.clone(), r.end_offset, r.start.clone(), r.start_offset)
            } else {
                (r.start.clone(), r.start_offset, r.end.clone(), r.end_offset)
            }
        };
        // Document text nodes in order.
        fn collect(node: &NodeRef, out: &mut Vec<NodeRef>) {
            if matches!(node.borrow().kind, NodeKind::Text(_)) {
                out.push(node.clone());
            }
            for child in node.borrow().children.clone() {
                collect(&child, out);
            }
        }
        let root = root_of(&focus);
        let mut texts = Vec::new();
        collect(&root, &mut texts);
        if texts.is_empty() {
            return Ok(BoaValue::undefined());
        }
        let text_of = |n: &NodeRef| -> String {
            match &n.borrow().kind {
                NodeKind::Text(t) => t.clone(),
                _ => String::new(),
            }
        };
        // Locate focus in the text list (element focus maps to
        // the nearest following/preceding text node).
        let mut idx = texts.iter().position(|n| Rc::ptr_eq(n, &focus));
        let mut offset = focus_offset;
        if idx.is_none() {
            // Element boundary: first text at/after focus when
            // forward, last text before when backward.
            idx = Some(if forward { 0 } else { texts.len() - 1 });
            offset = if forward { 0 } else { text_of(&texts[idx.unwrap()]).chars().count() };
        }
        let mut idx = idx.unwrap();
        let char_len = |i: usize| text_of(&texts[i]).chars().count();
        match granularity.as_str() {
            "word" => {
                let text = text_of(&texts[idx]);
                let chars: Vec<char> = text.chars().collect();
                if forward {
                    let mut i = offset.min(chars.len());
                    while i < chars.len() && !chars[i].is_alphanumeric() { i += 1; }
                    while i < chars.len() && chars[i].is_alphanumeric() { i += 1; }
                    offset = i;
                } else {
                    let mut i = offset.min(chars.len());
                    while i > 0 && !chars[i - 1].is_alphanumeric() { i -= 1; }
                    while i > 0 && chars[i - 1].is_alphanumeric() { i -= 1; }
                    offset = i;
                }
            }
            "line" | "paragraph" | "lineboundary" | "paragraphboundary"
            | "sentence" | "sentenceboundary" => {
                offset = if forward { char_len(idx) } else { 0 };
            }
            "documentboundary" => {
                if forward {
                    idx = texts.len() - 1;
                    offset = char_len(idx);
                } else {
                    idx = 0;
                    offset = 0;
                }
            }
            _ => {
                // character (default)
                if forward {
                    if offset < char_len(idx) {
                        offset += 1;
                    } else if idx + 1 < texts.len() {
                        idx += 1;
                        offset = usize::min(1, char_len(idx));
                    }
                } else if offset > 0 {
                    offset -= 1;
                } else if idx > 0 {
                    idx -= 1;
                    offset = char_len(idx).saturating_sub(1);
                }
            }
        }
        let new_focus = texts[idx].clone();
        if alter == "extend" {
            let new_backward =
                compare_points(&anchor, anchor_offset, &new_focus, offset) > 0;
            let new_range = if new_backward {
                new_live_range(new_focus, offset, anchor, anchor_offset)
            } else {
                new_live_range(anchor, anchor_offset, new_focus, offset)
            };
            set_selection(state, Some(new_range), new_backward);
        } else {
            // move: collapse at the new focus.
            set_selection(
                state,
                Some(new_live_range(new_focus.clone(), offset, new_focus, offset)),
                false,
            );
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "toString", 0, |this, _args, state, _ctx| {
        this_selection(this)?;
        let text = match current_range(state) {
            Some(range) => range_text(&range.borrow()),
            None => String::new(),
        };
        Ok(js_str(&text))
    });

    Ok(proto)
}
