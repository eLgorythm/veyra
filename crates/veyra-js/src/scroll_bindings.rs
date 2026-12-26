//! Scrolling JS surface (M88): `window.scrollTo` / `scrollBy` /
//! `scroll`, `window.scrollX` / `scrollY` (+ `pageXOffset` /
//! `pageYOffset`), `Element.scrollTo` / `scrollBy` / `scroll`,
//! `Element.scrollIntoView`, `scrollTop` / `scrollLeft` /
//! `scrollHeight` / `scrollWidth`, `document.scrollingElement`.
//!
//! Every member that needs scroll state requires the
//! `ScrollHook` — a bare runtime throws a `TypeError` (the
//! `getBoundingClientRect` precedent: never fake zeros).
//! `window.scrollX/scrollY` read the stored document offset
//! (like `window.innerWidth` reads the stored viewport) and
//! `document.scrollingElement` is pure DOM, so neither needs
//! a hook. `scroll` events are NOT fired (Tier 2 — the engine
//! dispatches no JS events on its own, M80 finding);
//! `behavior: "smooth"` is accepted and IGNORED (instant
//! only). No statics, no `OnceLock` (M41/M42 isolation).

use boa_engine::{Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue};
use veyra_dom::{get_elements_by_tag_name, NodeRef};

use crate::bindings::{
    define_accessor, get_from_refs, native_fn, set_method, this_node, type_error, wrap_node,
};
use crate::runtime::{HostState, ScrollHook};
use crate::scroll::{
    is_document_element, parse_align, scroll_into_view_ancestors, scroll_into_view_offsets, Align,
    ScrollInfo,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Install the scrolling surface. Called from
/// `install_globals` after `css` (M87) and before `xhr`
/// (install-order comment in `bindings.rs` updated
/// accordingly). The element/document protos come from
/// `__veyra_refs` (stored earlier in `install_globals`);
/// the window members go on the global object.
pub(crate) fn install_scroll(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    let element_proto = get_from_refs(state, "__element_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| crate::runtime::JsError::new("scroll install: no __element_proto"))?;
    let document_proto = get_from_refs(state, "__document_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| crate::runtime::JsError::new("scroll install: no __document_proto"))?;
    let global = ctx.global_object();

    install_element_scroll(ctx, state, &element_proto)?;
    install_document_scroll(ctx, state, &document_proto)?;
    install_window_scroll(ctx, state, &global)?;
    Ok(())
}

// ----------------------------------------------------------------
// Shared reads
// ----------------------------------------------------------------

/// The `ScrollHook`, or the bare-runtime `TypeError`.
fn require_scroll_hook(state: &Rc<RefCell<HostState>>) -> Result<ScrollHook, BoaError> {
    state.borrow().shared.borrow().scroll_hook.clone().ok_or_else(|| {
        type_error("scrolling requires a layout engine (no scroll hook installed)")
    })
}

/// The node's current scroll offset `(x, y)`: the document
/// offset for the document element, the `ScrollInfo` offset
/// otherwise (0 when the node has no entry — never laid out).
fn current_offset(state: &Rc<RefCell<HostState>>, node: &NodeRef) -> (f32, f32) {
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    if is_document_element(node, &shared.document_root) {
        return shared.scroll_maps.doc_offset.get();
    }
    let ptr = Rc::as_ptr(node) as usize;
    let info = shared.scroll_maps.info.borrow();
    info.get(&ptr)
        .map(|e| (e.offset_x, e.offset_y))
        .unwrap_or((0.0, 0.0))
}

/// The document scroll offset `(x, y)` (M235: `MouseEvent`
/// pageX/pageY derivation).
pub(crate) fn document_scroll(state: &Rc<RefCell<HostState>>) -> (f64, f64) {
    let (x, y) = state.borrow().shared.borrow().scroll_maps.doc_offset.get();
    (x as f64, y as f64)
}

/// The node's `ScrollInfo`, if it has one.
fn scroll_info(state: &Rc<RefCell<HostState>>, node: &NodeRef) -> Option<ScrollInfo> {
    let ptr = Rc::as_ptr(node) as usize;
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    let info = shared.scroll_maps.info.borrow();
    info.get(&ptr).copied()
}

/// M241: synchronous scroll flush. The M232 layout hook
/// recomputes geometry + scroll info when the DOM mutated;
/// scroll getters/setters never called it, so a dynamically
/// created scroller read `scrollHeight === 0` and a
/// `scrollTop` set right after `appendChild` was clamped
/// away by stale (absent) scroll info (audit M240). Calling
/// the hook here flushes first; no hook (bare runtime) is a
/// no-op and the caller's hook check still throws honestly.
fn flush_scroll_layout(state: &Rc<RefCell<HostState>>, node: &NodeRef) {
    let hook = state.borrow().shared.borrow().layout_hook.clone();
    if let Some(hook) = hook {
        let _ = hook(node);
    }
}

/// The document element (`<html>`), or `None` when the
/// document has none yet (a bare runtime's empty document).
fn document_element(
    state: &Rc<RefCell<HostState>>,
) -> Option<NodeRef> {
    let root = state.borrow().shared.borrow().document_root.clone();
    get_elements_by_tag_name(&root, "html").into_iter().next()
}

/// A numeric property of an options object, `ToNumber`
/// converted; absent / `undefined` / `null` / a throwing
/// conversion → `default` (the `init_number` shape from
/// `bindings.rs`, local because that helper is private).
fn opt_number(obj: &JsObject, name: &str, ctx: &mut Context, default: f64) -> f64 {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v.to_number(ctx).unwrap_or(default),
        _ => default,
    }
}

/// A string property of an options object; absent /
/// `undefined` / `null` / a throwing conversion → `None`.
fn opt_string(obj: &JsObject, name: &str, ctx: &mut Context) -> Option<String> {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() && !v.is_null() => {
            v.to_string(ctx).ok().map(|s| s.to_std_string_lossy())
        }
        _ => None,
    }
}

/// Parse `scrollTo` / `scrollBy` arguments into an absolute
/// `(x, y)`: an options object `{left, top}` (missing
/// members keep `cur` — the `ScrollToOptions` default) or
/// two numbers (missing → 0). `behavior` is accepted and
/// IGNORED — instant only (Tier 1).
fn parse_scroll_xy(
    args: &[BoaValue],
    ctx: &mut Context,
    cur: (f32, f32),
) -> (f32, f32) {
    if let Some(obj) = args.first().and_then(|v| v.as_object()) {
        let left = opt_number(&obj, "left", ctx, cur.0 as f64);
        let top = opt_number(&obj, "top", ctx, cur.1 as f64);
        (left as f32, top as f32)
    } else {
        let x = args
            .first()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0);
        let y = args
            .get(1)
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0);
        (x as f32, y as f32)
    }
}

/// Parse `scrollIntoView`'s argument into `(block, inline)`:
/// a boolean (legacy — `true` → `block: "start"`, `false` →
/// `block: "end"`), an options object (unknown values fall
/// back to the defaults, leniently), or nothing (the spec
/// defaults `block: "start"`, `inline: "nearest"`).
fn parse_scroll_into_view_options(
    args: &[BoaValue],
    ctx: &mut Context,
) -> (Align, Align) {
    match args.first() {
        Some(v) if v.is_boolean() => {
            if v.as_boolean().unwrap_or(false) {
                (Align::Start, Align::Nearest)
            } else {
                (Align::End, Align::Nearest)
            }
        }
        Some(v) => match v.as_object() {
            Some(obj) => {
                let block = opt_string(&obj, "block", ctx)
                    .map(|s| parse_align(&s, Align::Start))
                    .unwrap_or(Align::Start);
                let inline = opt_string(&obj, "inline", ctx)
                    .map(|s| parse_align(&s, Align::Nearest))
                    .unwrap_or(Align::Nearest);
                (block, inline)
            }
            None => (Align::Start, Align::Nearest),
        },
        None => (Align::Start, Align::Nearest),
    }
}

// ----------------------------------------------------------------
// `Element` members
// ----------------------------------------------------------------

fn install_element_scroll(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<(), crate::runtime::JsError> {
    // `Element.scrollTo(x, y)` / `scrollTo({left, top})`
    // (M88): absolute scroll via the hook. `scroll` is the
    // same method under its spec alias.
    for name in ["scrollTo", "scroll"] {
        set_method(proto, ctx, state, name, 1, |this, args, state, ctx| {
            let node = this_node(this)?;
            let hook = require_scroll_hook(state)?;
            flush_scroll_layout(state, &node);
            let cur = current_offset(state, &node);
            let (x, y) = parse_scroll_xy(args, ctx, cur);
            hook(&node, x, y);
            Ok(BoaValue::undefined())
        });
    }
    // `Element.scrollBy(x, y)` / `scrollBy({left, top})`
    // (M88): relative scroll — the parsed values are DELTAS
    // (missing members → 0), added to the current offset.
    set_method(proto, ctx, state, "scrollBy", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let hook = require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        let cur = current_offset(state, &node);
        let (dx, dy) = parse_scroll_xy(args, ctx, (0.0, 0.0));
        hook(&node, cur.0 + dx, cur.1 + dy);
        Ok(BoaValue::undefined())
    });

    // `Element.scrollIntoView(...)` (M88): scroll every
    // scrollable ancestor (nearest first, the document last)
    // so the target's rect lands inside its scrollport, per
    // the shared `scroll_into_view_offsets` math. Needs the
    // layout hook for the target rect as well as the scroll
    // hook. A node with no layout box (`display:none`,
    // detached) is a silent no-op, like Chrome.
    set_method(proto, ctx, state, "scrollIntoView", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let hook = require_scroll_hook(state)?;
        let layout_hook = state.borrow().shared.borrow().layout_hook.clone().ok_or_else(|| {
            type_error("scrollIntoView requires a layout engine (no layout hook installed)")
        })?;
        let Some((x, y, w, h)) = layout_hook(&node) else {
            return Ok(BoaValue::undefined());
        };
        let (block, inline) = parse_scroll_into_view_options(args, ctx);
        let (maps, root, viewport) = {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            (
                shared.scroll_maps.clone(),
                shared.document_root.clone(),
                shared.viewport.get(),
            )
        };
        let ancestors = scroll_into_view_ancestors(&maps, &root, &node, viewport);
        let siv: Vec<crate::scroll::SivAncestor> =
            ancestors.iter().map(|(_, a)| *a).collect();
        for (i, nx, ny) in scroll_into_view_offsets((x, y, w, h), &siv, block, inline) {
            hook(&ancestors[i].0, nx, ny);
        }
        Ok(BoaValue::undefined())
    });

    // `Element.scrollTop` / `scrollLeft` (M88): get/set,
    // clamped by the hook. Setting one axis keeps the other
    // (read the current offset first). The document
    // element's getters read the document offset.
    let get_top = native_fn(ctx, "get scrollTop", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        Ok(BoaValue::from(current_offset(state, &node).1 as f64))
    });
    let set_top = native_fn(ctx, "set scrollTop", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let hook = require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        let value = args
            .first()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0) as f32;
        let cur = current_offset(state, &node);
        hook(&node, cur.0, value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "scrollTop", Some(get_top), Some(set_top), ctx)?;
    let get_left = native_fn(ctx, "get scrollLeft", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        Ok(BoaValue::from(current_offset(state, &node).0 as f64))
    });
    let set_left = native_fn(ctx, "set scrollLeft", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let hook = require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        let value = args
            .first()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0) as f32;
        let cur = current_offset(state, &node);
        hook(&node, value, cur.1);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "scrollLeft", Some(get_left), Some(set_left), ctx)?;

    // `Element.scrollHeight` / `scrollWidth` (M88): read,
    // = the overflow size. No entry (never laid out,
    // detached) → 0, like Chrome.
    let get_height = native_fn(ctx, "get scrollHeight", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        Ok(BoaValue::from(
            scroll_info(state, &node).map(|e| e.content_h as f64).unwrap_or(0.0),
        ))
    });
    define_accessor(proto, "scrollHeight", Some(get_height), None, ctx)?;
    let get_width = native_fn(ctx, "get scrollWidth", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        require_scroll_hook(state)?;
        flush_scroll_layout(state, &node);
        Ok(BoaValue::from(
            scroll_info(state, &node).map(|e| e.content_w as f64).unwrap_or(0.0),
        ))
    });
    define_accessor(proto, "scrollWidth", Some(get_width), None, ctx)?;
    Ok(())
}

// ----------------------------------------------------------------
// `document` members
// ----------------------------------------------------------------

fn install_document_scroll(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<(), crate::runtime::JsError> {
    // `document.scrollingElement` (M88): the document
    // element (`<html>`), or `null` when there is none. Pure
    // DOM — no hook needed. (Quirks mode would return
    // `<body>`; Veyra is always standards mode.)
    let get = native_fn(ctx, "get scrollingElement", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        match get_elements_by_tag_name(&root, "html").into_iter().next() {
            Some(html) => Ok(BoaValue::from(wrap_node(&html, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "scrollingElement", Some(get), None, ctx)?;
    Ok(())
}

// ----------------------------------------------------------------
// `window` members
// ----------------------------------------------------------------

fn install_window_scroll(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    global: &JsObject,
) -> Result<(), crate::runtime::JsError> {
    // `window.scrollTo(x, y)` / `scrollTo({left, top})`
    // (M88): document scroll, via the hook on the document
    // element (the hook routes it to the document offset).
    // No `<html>` yet → nothing to scroll.
    for name in ["scrollTo", "scroll"] {
        set_method(global, ctx, state, name, 1, |_this, args, state, ctx| {
            let hook = require_scroll_hook(state)?;
            let Some(doc_el) = document_element(state) else {
                return Ok(BoaValue::undefined());
            };
            // M248: flush layout first (audit M246: scrollTo
            // after a dynamic spacer clamped to 0 — window
            // scroll never took the M241 element flush).
            flush_scroll_layout(state, &doc_el);
            let cur = state.borrow().shared.borrow().scroll_maps.doc_offset.get();
            let (x, y) = parse_scroll_xy(args, ctx, cur);
            hook(&doc_el, x, y);
            Ok(BoaValue::undefined())
        });
    }
    // `window.scrollBy(x, y)` / `scrollBy({left, top})`
    // (M88): relative document scroll.
    set_method(global, ctx, state, "scrollBy", 1, |_this, args, state, ctx| {
        let hook = require_scroll_hook(state)?;
        let Some(doc_el) = document_element(state) else {
            return Ok(BoaValue::undefined());
        };
        flush_scroll_layout(state, &doc_el);
        let cur = state.borrow().shared.borrow().scroll_maps.doc_offset.get();
        let (dx, dy) = parse_scroll_xy(args, ctx, (0.0, 0.0));
        hook(&doc_el, cur.0 + dx, cur.1 + dy);
        Ok(BoaValue::undefined())
    });

    // `window.scrollX` / `scrollY` + `pageXOffset` /
    // `pageYOffset` (M88): the stored document offset. Like
    // `window.innerWidth` (stored viewport), no hook is
    // needed — a bare runtime reads 0, honestly.
    for (name, axis) in [
        ("scrollX", 0usize),
        ("pageXOffset", 0usize),
        ("scrollY", 1usize),
        ("pageYOffset", 1usize),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, _ctx| {
            let (x, y) = state.borrow().shared.borrow().scroll_maps.doc_offset.get();
            Ok(BoaValue::from(if axis == 0 { x as f64 } else { y as f64 }))
        });
        define_accessor(global, name, Some(get), None, ctx)?;
    }
    Ok(())
}

/// Drain queued scroll events and dispatch them (M210, called
/// from `BoaRuntime::tick`): element scroll at the element
/// (capture path runs, no bubble — spec), document scroll at
/// the document (bubbles to window). Returns events fired.
pub(crate) fn dispatch_scroll_events(
    ctx: &mut boa_engine::Context,
    state: &Rc<RefCell<HostState>>,
) -> usize {
    let shared = state.borrow().shared.clone();
    let (events, document_root) = {
        let shared = shared.borrow();
        let events = std::mem::take(&mut *shared.scroll_maps.events.borrow_mut());
        let root = shared.document_root.clone();
        (events, root)
    };
    // `scrollend` (M216): a scrolled target becomes owed one
    // 120ms after its last scroll dispatch; scrolling again
    // refreshes the deadline, so continuous scrolling defers
    // scrollend until scrolling actually ends.
    let same = |a: &crate::scroll::ScrollEventTarget,
                b: &crate::scroll::ScrollEventTarget| match (a, b) {
        (
            crate::scroll::ScrollEventTarget::Document,
            crate::scroll::ScrollEventTarget::Document,
        ) => true,
        (
            crate::scroll::ScrollEventTarget::Node(x),
            crate::scroll::ScrollEventTarget::Node(y),
        ) => Rc::ptr_eq(x, y),
        _ => false,
    };
    let ended: Vec<crate::scroll::ScrollEventTarget> = {
        let now = std::time::Instant::now();
        let shared = shared.borrow();
        let mut pending = shared.scroll_maps.scrollend_pending.borrow_mut();
        // Refresh deadlines for targets that scrolled again;
        // fire owed targets whose deadline passed quietly.
        for event in &events {
            match pending.iter_mut().find(|(t, _)| same(t, event)) {
                Some(slot) => slot.1 = now + std::time::Duration::from_millis(120),
                None => pending.push((
                    event.clone(),
                    now + std::time::Duration::from_millis(120),
                )),
            }
        }
        let ended: Vec<_> = pending
            .iter()
            .filter(|(t, due)| *due <= now && !events.iter().any(|e| same(e, t)))
            .map(|(t, _)| t.clone())
            .collect();
        pending.retain(|(t, due)| *due > now || events.iter().any(|e| same(e, t)));
        ended
    };
    let mut fired = 0;
    for event in &events {
        match event {
            crate::scroll::ScrollEventTarget::Node(node) => {
                crate::events::dispatch_js_event(ctx, state, node, "scroll", false, false);
            }
            crate::scroll::ScrollEventTarget::Document => {
                crate::events::dispatch_js_event(ctx, state, &document_root, "scroll", true, false);
            }
        }
        fired += 1;
    }
    for event in &ended {
        match event {
            crate::scroll::ScrollEventTarget::Node(node) => {
                crate::events::dispatch_js_event(ctx, state, node, "scrollend", false, false);
            }
            crate::scroll::ScrollEventTarget::Document => {
                crate::events::dispatch_js_event(ctx, state, &document_root, "scrollend", true, false);
            }
        }
        fired += 1;
    }
    fired
}
