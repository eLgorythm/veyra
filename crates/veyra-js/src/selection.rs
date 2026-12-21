//! `window.getSelection()` / `document.getSelection()` +
//! `Selection` (M58).
//!
//! The selection is a SINGLE range per window/document —
//! `window` and `document` return the SAME singleton object
//! (created at runtime setup, stored in `__veyra_refs` as
//! `__selection`), and the current range lives as one
//! `Option<RangeState>` in `HostState` (`HostState::selection`).
//! `Selection` is NOT constructible (`new Selection()` throws
//! `TypeError` — the abstract-constructor shape).
//!
//! `addRange` COPIES the passed range's boundaries (a fresh
//! `RangeState` clone) — it does NOT alias the caller's `Range`
//! object, so mutating that range afterwards does not move the
//! selection. `getRangeAt` likewise returns a FRESH `Range`
//! object each call. `toString()` reuses `range_text` (the same
//! text gathering as `Range.toString()` — no third text walker;
//! whitespace is NOT collapsed, unlike Chrome — documented
//! approximation).
//!
//! A range whose document differs from this document cannot
//! occur: one document per tab (the M54 single-document fact),
//! so `addRange` takes any `Range` from this runtime.
//!
//! Members: `rangeCount`, `anchorNode` / `anchorOffset` /
//! `focusNode` / `focusOffset` / `isCollapsed`, `getRangeAt(i)`
//! (out-of-range index throws a named `TypeError` — the M51
//! convention; Veyra has no `DOMException`), `addRange(range)`,
//! `removeAllRanges()`, `collapse(node, offset)`,
//! `selectAllChildren(node)` (Tier 2), `toString()`.

use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_node, define_accessor, get_from_refs, js_str, native_fn, set_method,
    throw_dom_exception, type_error,
};
use crate::range::{
    clamp_offset, compare_points, node_length, range_text, range_with_state, this_range,
    RangeState,
};
use crate::runtime::{HostState, JsError};

/// `this` must be the `Selection` singleton (a marker check —
/// the object carries no data of its own; the range lives in
/// `HostState`).
fn this_selection(this: &BoaValue) -> Result<(), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Selection object"));
    };
    if obj.downcast_ref::<SelectionData>().is_none() {
        return Err(type_error("method called on a non-Selection object"));
    }
    Ok(())
}

/// The `Selection` singleton object (created at runtime setup,
/// stored in `__veyra_refs` as `__selection`).
pub(crate) fn selection_instance(
    ctx: &mut Context,
    state: &Rc<std::cell::RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    match get_from_refs(state, "__selection", ctx).and_then(|v| v.as_object()) {
        Some(obj) => Ok(obj),
        None => Err(type_error("Selection not installed")),
    }
}

/// Marker data for the singleton — no fields, no GC pointers.
#[derive(Debug)]
pub(crate) struct SelectionData;

unsafe impl Trace for SelectionData {
    custom_trace!(this, _mark, {});
}

impl Finalize for SelectionData {}

impl JsData for SelectionData {}

/// `Selection.prototype`: the accessors + methods.
pub(crate) fn build_selection_proto(
    ctx: &mut Context,
    state: &Rc<std::cell::RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    // `rangeCount`: 0 (no selection) or 1.
    let get = native_fn(ctx, "rangeCount", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(if state.borrow().selection.borrow().is_some() {
            1.0
        } else {
            0.0
        }))
    });
    define_accessor(&proto, "rangeCount", Some(get), None, ctx)?;

    // `anchorNode` / `anchorOffset` / `focusNode` /
    // `focusOffset`: the range's start / end (a single-range
    // selection has no separate focus — anchor and focus are the
    // same range's start and end). Empty: `null` / 0.
    let get = native_fn(ctx, "anchorNode", 0, state, |_this, _args, state, ctx| {
        match state.borrow().selection.borrow().as_ref() {
            Some(range) => Ok(BoaValue::from(crate::bindings::wrap_node(
                if state.borrow().selection_backward.get() { &range.end } else { &range.start },
                ctx,
                state,
            ))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "anchorNode", Some(get), None, ctx)?;
    let get = native_fn(ctx, "anchorOffset", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(
            state
                .borrow()
                .selection
                .borrow()
                .as_ref()
                .map(|r| if state.borrow().selection_backward.get() { r.end_offset } else { r.start_offset } as f64)
                .unwrap_or(0.0),
        ))
    });
    define_accessor(&proto, "anchorOffset", Some(get), None, ctx)?;
    let get = native_fn(ctx, "focusNode", 0, state, |_this, _args, state, ctx| {
        match state.borrow().selection.borrow().as_ref() {
            Some(range) => Ok(BoaValue::from(crate::bindings::wrap_node(
                if state.borrow().selection_backward.get() { &range.start } else { &range.end },
                ctx,
                state,
            ))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "focusNode", Some(get), None, ctx)?;
    let get = native_fn(ctx, "focusOffset", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(
            state
                .borrow()
                .selection
                .borrow()
                .as_ref()
                .map(|r| if state.borrow().selection_backward.get() { r.start_offset } else { r.end_offset } as f64)
                .unwrap_or(0.0),
        ))
    });
    define_accessor(&proto, "focusOffset", Some(get), None, ctx)?;

    // `isCollapsed`: no selection, or start == end with equal
    // offsets.
    let get = native_fn(ctx, "isCollapsed", 0, state, |_this, _args, state, _ctx| {
        let collapsed = match state.borrow().selection.borrow().as_ref() {
            None => true,
            Some(range) => {
                std::rc::Rc::ptr_eq(&range.start, &range.end)
                    && range.start_offset == range.end_offset
            }
        };
        Ok(BoaValue::from(collapsed))
    });
    define_accessor(&proto, "isCollapsed", Some(get), None, ctx)?;

    // `getRangeAt(i)`: only index 0 exists (single-range
    // selection); anything else throws an IndexSizeError DOMException (M175).
    set_method(&proto, ctx, state, "getRangeAt", 1, |this, args, state, ctx| {
        this_selection(this)?;
        let index = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        if index != 0.0 {
            return Err(throw_dom_exception(
                ctx,
                "IndexSizeError",
                "getRangeAt() index out of range",
            ));
        }
        let Some(range) = state.borrow().selection.borrow().clone() else {
            return Err(throw_dom_exception(
                ctx,
                "IndexSizeError",
                "getRangeAt() index out of range",
            ));
        };
        Ok(BoaValue::from(range_with_state(range, ctx, state)?))
    });

    // `addRange(range)`: COPY the boundaries — never alias the
    // caller's `Range` object.
    set_method(&proto, ctx, state, "addRange", 1, |this, args, state, _ctx| {
        this_selection(this)?;
        let Some(arg) = args.first() else {
            return Err(type_error("addRange() requires a Range argument"));
        };
        let range = this_range(arg)?;
        let snapshot = range.borrow().clone();
        *state.borrow().selection.borrow_mut() = Some(snapshot);
        state.borrow().selection_backward.set(false);
        Ok(BoaValue::undefined())
    });

    // `removeAllRanges()`.
    set_method(
        &proto,
        ctx,
        state,
        "removeAllRanges",
        0,
        |this, _args, state, _ctx| {
            this_selection(this)?;
            *state.borrow().selection.borrow_mut() = None;
            state.borrow().selection_backward.set(false);
            Ok(BoaValue::undefined())
        },
    );

    // `collapse(node, offset)`: a collapsed range at the given
    // boundary (offset clamped to the node's length, the Range
    // rule).
    set_method(&proto, ctx, state, "collapse", 2, |this, args, state, _ctx| {
        this_selection(this)?;
        let node = arg_node(args, 0)?;
        let offset = clamp_offset(args, 1, &node);
        *state.borrow().selection.borrow_mut() = Some(RangeState {
            start: node.clone(),
            start_offset: offset,
            end: node,
            end_offset: offset,
        });
        state.borrow().selection_backward.set(false);
        Ok(BoaValue::undefined())
    });

    // `selectAllChildren(node)` (Tier 2): the range covering
    // the whole node.
    set_method(
        &proto,
        ctx,
        state,
        "selectAllChildren",
        1,
        |this, args, state, _ctx| {
            this_selection(this)?;
            let node = arg_node(args, 0)?;
            let len = node_length(&node);
            *state.borrow().selection.borrow_mut() = Some(RangeState {
                start: node.clone(),
                start_offset: 0,
                end: node,
                end_offset: len,
            });
            Ok(BoaValue::undefined())
        },
    );


    // `setBaseAndExtent(anchorNode, anchorOffset, focusNode,
    // focusOffset)` (M189): direction preserved — anchor/focus
    // accessors report the given ends even when backward.
    set_method(
        &proto,
        ctx,
        state,
        "setBaseAndExtent",
        4,
        |this, args, state, ctx| {
            this_selection(this)?;
            let anchor = arg_node(args, 0)?;
            let focus = arg_node(args, 2)?;
            for node in [&anchor, &focus] {
                if matches!(node.borrow().kind, veyra_dom::NodeKind::DocumentType { .. }) {
                    return Err(throw_dom_exception(
                        ctx,
                        "InvalidNodeTypeError",
                        "setBaseAndExtent() node is a DocumentType",
                    ));
                }
            }
            let anchor_offset = args.get(1).and_then(|v| v.as_number()).unwrap_or(0.0);
            let focus_offset = args.get(3).and_then(|v| v.as_number()).unwrap_or(0.0);
            if anchor_offset < 0.0
                || anchor_offset as usize > node_length(&anchor)
                || focus_offset < 0.0
                || focus_offset as usize > node_length(&focus)
            {
                return Err(throw_dom_exception(
                    ctx,
                    "IndexSizeError",
                    "setBaseAndExtent() offset out of range",
                ));
            }
            let (anchor_offset, focus_offset) =
                (anchor_offset as usize, focus_offset as usize);
            let backward =
                compare_points(&anchor, anchor_offset, &focus, focus_offset) > 0;
            let range = if backward {
                RangeState {
                    start: focus,
                    start_offset: focus_offset,
                    end: anchor,
                    end_offset: anchor_offset,
                }
            } else {
                RangeState {
                    start: anchor,
                    start_offset: anchor_offset,
                    end: focus,
                    end_offset: focus_offset,
                }
            };
            *state.borrow().selection.borrow_mut() = Some(range);
            state.borrow().selection_backward.set(backward);
            Ok(BoaValue::undefined())
        },
    );

    // `toString()`: the selected text (same gathering as
    // `Range.toString()`; whitespace NOT collapsed — Chrome
    // uses rendered text, this is the documented approximation).
    set_method(&proto, ctx, state, "toString", 0, |this, _args, state, _ctx| {
        this_selection(this)?;
        let text = match state.borrow().selection.borrow().as_ref() {
            Some(range) => range_text(range),
            None => String::new(),
        };
        Ok(js_str(&text))
    });

    Ok(proto)
}
