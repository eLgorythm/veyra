//! `ResizeObserver` Tier 1 (M198).
//!
//! Honest subset (what is real, and what is not):
//! - `new ResizeObserver(callback)`: callback must be callable.
//! - `observe(target, options?)`: target must be an `Element`;
//!   `options.box` is `"content-box"` (default), `"border-box"`
//!   or `"device-pixel-content-box"` (anything else is a
//!   `TypeError`). Re-observing a target updates its box option
//!   and re-arms an initial entry.
//! - The INITIAL entry is delivered ASYNCHRONOUSLY on the next
//!   runtime tick (unlike `IntersectionObserver`'s synchronous
//!   M67 delivery — the plan pins async here), and a new entry
//!   is delivered on a later tick whenever the observed box
//!   size changed since the last delivery. Sizes are real: the
//!   border box from the layout hook, the content box inset by
//!   computed padding + border widths (px lengths; percentage /
//!   em padding reads as 0 — documented limitation).
//!   `devicePixelContentBoxSize` is the content box scaled by
//!   the device pixel ratio (1 in Veyra — no DPR emulation).
//! - Entry: `{ target, contentRect, borderBoxSize,
//!   contentBoxSize, devicePixelContentBoxSize }` where
//!   `contentRect` is a `DOMRectReadOnly` (x/y = padding+border
//!   offset from the border box origin) and each `*BoxSize` is
//!   a frozen one-element array of `{ inlineSize, blockSize }`.
//! - Loop behaviour (spec-shaped): if a callback mutates the
//!   DOM and the next tick finds an undelivered size change for
//!   the same observer, a window `error` event with message
//!   "ResizeObserver loop completed with undelivered
//!   notifications." is dispatched and delivery continues on
//!   that tick (Chrome defers the entry a frame; Veyra's tick
//!   IS the frame). A callback mutation that changes no
//!   observed size fires no error.
//! - `unobserve` / `disconnect` remove targets; a throwing
//!   callback is recorded as a script error, never propagates.
//!
//! NOT implemented: `ResizeObserverEntry` /
//! `ResizeObserverSize` constructors (entries are plain
//! objects, like `IntersectionObserverEntry`), SVG geometry
//! boxes, fractional device-pixel snapping.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::property::Attribute;
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_css::{CssValue, LengthUnit};
use veyra_dom::{NodeKind, NodeRef};

use crate::bindings::{
    arg_node, call_stored_callback_thrown, get_from_refs, make_native, next_ref_id, set_method,
    store_in_refs, type_error, wrap_node,
};
use crate::domrect::new_dom_rect_readonly;
use crate::runtime::HostState;

// ---------------------------------------------------------------------------
// Rust-side registry (Boa-free data, the `intersection.rs` pattern)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResizeBox {
    Content,
    Border,
    DevicePixelContent,
}

#[derive(Debug)]
pub(crate) struct ResizeTarget {
    pub node: NodeRef,
    pub box_: ResizeBox,
    /// Last delivered observed-box size; `None` = initial entry
    /// still owed.
    pub last: Option<(f64, f64)>,
}

#[derive(Debug)]
pub(crate) struct ResizeState {
    pub callback_ref: u64,
    pub targets: Vec<ResizeTarget>,
    /// The last callback mutated the DOM; if the next delivery
    /// finds a size change, it was undelivered at callback time
    /// (the loop error).
    pub mutated_in_callback: bool,
}

pub(crate) type ResizeMap = BTreeMap<u64, ResizeState>;

fn register_observer(state: &Rc<RefCell<HostState>>, callback_ref: u64) -> u64 {
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_resize_id;
    borrowed.next_resize_id += 1;
    borrowed.resize_observers.insert(
        id,
        ResizeState {
            callback_ref,
            targets: Vec::new(),
            mutated_in_callback: false,
        },
    );
    id
}

// ---------------------------------------------------------------------------
// Size computation
// ---------------------------------------------------------------------------

/// One computed length as CSS px. Only px (and unitless 0, and
/// the border-width keywords) resolve; percentage / em / rem /
/// viewport units read as 0 (documented Tier 1 limitation —
/// the layout hook's border box stays exact regardless).
fn length_px(value: Option<&CssValue>) -> f64 {
    match value {
        Some(CssValue::Length(v, LengthUnit::Px)) => *v,
        Some(CssValue::Number(v)) => *v,
        Some(CssValue::Keyword(k)) => match k.as_str() {
            "thin" => 1.0,
            "medium" => 3.0,
            "thick" => 5.0,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// Border width for one side from the `border-width` shorthand
/// value (the `inner_text::border_side_width` expansion).
fn border_side(style: Option<&veyra_style::ComputedStyle>, side: usize) -> f64 {
    let Some(value) = style.and_then(|s| s.get(veyra_style::PropertyId::BorderWidth)) else {
        return 0.0;
    };
    let picked = match value {
        CssValue::List(items) => match items.len() {
            0 => None,
            1 => Some(&items[0]),
            2 | 3 => Some(&items[if side % 2 == 1 { 1 } else { 0 }]),
            _ => Some(&items[side]),
        },
        other => Some(other),
    };
    length_px(picked)
}

/// (border w/h, content w/h, content x/y offset) for a node.
/// No layout hook / no box (detached, display:none) reads all
/// zeros — the initial entry still fires, per spec.
fn node_sizes(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> (f64, f64, f64, f64, f64, f64) {
    let (layout_hook, style_hook) = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        (shared.layout_hook.clone(), shared.style_hook.clone())
    };
    let Some((_, _, bw, bh)) = layout_hook.as_ref().and_then(|hook| hook(node)) else {
        return (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    };
    let (bw, bh) = (bw as f64, bh as f64);
    let style = style_hook.as_ref().and_then(|hook| hook(node));
    let style = style.as_deref();
    let pad = |name: &str| length_px(style.and_then(|s| s.get_str(name)));
    let (pl, pr) = (pad("padding-left"), pad("padding-right"));
    let (pt, pb) = (pad("padding-top"), pad("padding-bottom"));
    // Sides: 0 top, 1 right, 2 bottom, 3 left.
    let (bt, br, bb, bl) = (
        border_side(style, 0),
        border_side(style, 1),
        border_side(style, 2),
        border_side(style, 3),
    );
    let cw = (bw - pl - pr - bl - br).max(0.0);
    let ch = (bh - pt - pb - bt - bb).max(0.0);
    (bw, bh, cw, ch, pl + bl, pt + bt)
}

fn observed_size(box_: ResizeBox, sizes: (f64, f64, f64, f64, f64, f64)) -> (f64, f64) {
    match box_ {
        ResizeBox::Border => (sizes.0, sizes.1),
        // DPR is 1 in Veyra, so device-pixel == content.
        ResizeBox::Content | ResizeBox::DevicePixelContent => (sizes.2, sizes.3),
    }
}

// ---------------------------------------------------------------------------
// Boa half: constructor, methods, entry, tick delivery
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub(crate) struct ResizeObserverData {
    pub id: u64,
}

unsafe impl Trace for ResizeObserverData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ResizeObserverData {}

impl JsData for ResizeObserverData {}

fn this_resize_observer(this: &BoaValue) -> Result<u64, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-ResizeObserver object"));
    };
    let Some(data) = obj.downcast_ref::<ResizeObserverData>() else {
        return Err(type_error("method called on a non-ResizeObserver object"));
    };
    Ok(data.id)
}

fn box_size_array(ctx: &mut Context, inline: f64, block: f64) -> BoaValue {
    let mut init = ObjectInitializer::new(ctx);
    init.property(js_string!("inlineSize"), inline, Attribute::ENUMERABLE);
    init.property(js_string!("blockSize"), block, Attribute::ENUMERABLE);
    let size = init.build();
    let array = JsArray::from_iter([BoaValue::from(size)], ctx);
    // Frozen, per spec (the sequence is a frozen array).
    if let Ok(freeze) = ctx
        .global_object()
        .get(js_string!("Object"), ctx)
        .and_then(|o| o.as_object().map(|o| o.get(js_string!("freeze"), ctx)).transpose())
    {
        if let Some(freeze) = freeze.and_then(|v| v.as_object()).and_then(JsFunction::from_object) {
            let _ = freeze.call(
                &BoaValue::undefined(),
                &[BoaValue::from(array.clone())],
                ctx,
            );
        }
    }
    BoaValue::from(array)
}

fn entry_to_js(
    node: &NodeRef,
    sizes: (f64, f64, f64, f64, f64, f64),
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let (bw, bh, cw, ch, cx, cy) = sizes;
    let content_rect = new_dom_rect_readonly(ctx, state, cx as f32, cy as f32, cw as f32, ch as f32)?;
    let target = BoaValue::from(wrap_node(node, ctx, state));
    let border = box_size_array(ctx, bw, bh);
    let content = box_size_array(ctx, cw, ch);
    let device = box_size_array(ctx, cw, ch);
    let mut init = ObjectInitializer::new(ctx);
    init.property(js_string!("target"), target, Attribute::ENUMERABLE);
    init.property(
        js_string!("contentRect"),
        BoaValue::from(content_rect),
        Attribute::ENUMERABLE,
    );
    init.property(js_string!("borderBoxSize"), border, Attribute::ENUMERABLE);
    init.property(js_string!("contentBoxSize"), content, Attribute::ENUMERABLE);
    init.property(
        js_string!("devicePixelContentBoxSize"),
        device,
        Attribute::ENUMERABLE,
    );
    Ok(BoaValue::from(init.build()))
}

/// Tick delivery (called from `BoaRuntime::tick` after rAF):
/// for each observer in id order, entries for targets whose
/// observed size changed (or whose initial entry is owed) are
/// delivered in one callback. Returns callbacks fired.
pub(crate) fn deliver_resize_entries(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> usize {
    // A pending DOM mutation means the geometry map is stale
    // (layout refresh happens engine-side between JS entry
    // points; `await_promise_fast` ticks the runtime directly).
    // Defer delivery to the next tick rather than report a
    // pre-mutation size as the initial entry.
    if state.borrow().shared.borrow().mutated {
        return 0;
    }
    let ids: Vec<u64> = state.borrow().resize_observers.keys().copied().collect();
    let mut fired = 0;
    for id in ids {
        // Snapshot targets (node + box) without holding a borrow
        // across size computation / JS.
        let targets: Vec<(NodeRef, ResizeBox, Option<(f64, f64)>)> = {
            let borrowed = state.borrow();
            match borrowed.resize_observers.get(&id) {
                Some(obs) => obs
                    .targets
                    .iter()
                    .map(|t| (t.node.clone(), t.box_, t.last))
                    .collect(),
                None => continue,
            }
        };
        let mut entries: Vec<(NodeRef, (f64, f64, f64, f64, f64, f64))> = Vec::new();
        for (node, box_, last) in &targets {
            let sizes = node_sizes(node, state);
            let size = observed_size(*box_, sizes);
            let changed = match last {
                None => true,
                Some((lw, lh)) => (size.0 - lw).abs() > 0.001 || (size.1 - lh).abs() > 0.001,
            };
            if changed {
                entries.push((node.clone(), sizes));
            }
        }
        if entries.is_empty() {
            // No undelivered change: a pending loop suspicion
            // from the last callback is cleared silently.
            if let Some(obs) = state.borrow_mut().resize_observers.get_mut(&id) {
                obs.mutated_in_callback = false;
            }
            continue;
        }
        // Record delivered sizes BEFORE the callback (a callback
        // resize is then a fresh change next tick).
        let loop_error = {
            let mut borrowed = state.borrow_mut();
            match borrowed.resize_observers.get_mut(&id) {
                Some(obs) => {
                    for (node, sizes) in &entries {
                        if let Some(t) = obs.targets.iter_mut().find(|t| Rc::ptr_eq(&t.node, node)) {
                            t.last = Some(observed_size(t.box_, *sizes));
                        }
                    }
                    let was = obs.mutated_in_callback;
                    obs.mutated_in_callback = false;
                    was
                }
                None => continue,
            }
        };
        if loop_error {
            crate::events::dispatch_error_event(
                ctx,
                state,
                "ResizeObserver loop completed with undelivered notifications.",
                "",
                0,
                0,
                BoaValue::undefined(),
            );
        }
        let callback_ref = {
            let borrowed = state.borrow();
            match borrowed.resize_observers.get(&id) {
                Some(obs) => obs.callback_ref,
                None => continue,
            }
        };
        let mut entry_values = Vec::new();
        for (node, sizes) in &entries {
            match entry_to_js(node, *sizes, ctx, state) {
                Ok(entry) => entry_values.push(entry),
                Err(err) => state
                    .borrow_mut()
                    .errors_staging
                    .push(crate::runtime::boa_error_to_js(&err, None)),
            }
        }
        if entry_values.is_empty() {
            continue;
        }
        let Some(observer_obj) = get_from_refs(state, &format!("__ro_{id}"), ctx)
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        let observer_value = BoaValue::from(observer_obj);
        let entries_value = BoaValue::from(JsArray::from_iter(entry_values, ctx));
        // Loop detection: clear the shared mutated flag, run the
        // callback, see whether it mutated. The flag is restored
        // (OR) so `after_js` still invalidates layout.
        let mutated_before = {
            let borrowed = state.borrow();
            let mut shared = borrowed.shared.borrow_mut();
            let was = shared.mutated;
            shared.mutated = false;
            was
        };
        let result = call_stored_callback_thrown(
            ctx,
            state,
            callback_ref,
            &observer_value,
            &[entries_value, observer_value.clone()],
        );
        let mutated_in_callback = {
            let borrowed = state.borrow();
            let mut shared = borrowed.shared.borrow_mut();
            let now = shared.mutated;
            shared.mutated = mutated_before || now;
            now
        };
        if mutated_in_callback {
            if let Some(obs) = state.borrow_mut().resize_observers.get_mut(&id) {
                obs.mutated_in_callback = true;
            }
        }
        match result {
            Ok(_) => {}
            Err((err, thrown)) => {
                crate::events::record_and_report_callback_error(ctx, state, err, thrown)
            }
        }
        fired += 1;
    }
    fired
}

/// Build the `ResizeObserver` constructor (M198). Instances
/// carry `ResizeObserverData { id }`; methods live on the
/// shared prototype (`__resize_observer_proto` in refs), the
/// observer object itself under `__ro_<id>`.
pub(crate) fn build_resize_observer_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, crate::runtime::JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "observe", 1, |this, args, state, ctx| {
        let id = this_resize_observer(this)?;
        let target = arg_node(args, 0)?;
        if !matches!(target.borrow().kind, NodeKind::Element(_)) {
            return Err(type_error(
                "ResizeObserver.observe requires an Element target",
            ));
        }
        let mut box_ = ResizeBox::Content;
        if let Some(options) = args.get(1).and_then(|v| v.as_object()) {
            let b = options.get(JsString::from("box"), ctx)?;
            if !b.is_undefined() && !b.is_null() {
                box_ = match b.to_string(ctx)?.to_std_string_lossy().as_str() {
                    "content-box" => ResizeBox::Content,
                    "border-box" => ResizeBox::Border,
                    "device-pixel-content-box" => ResizeBox::DevicePixelContent,
                    other => {
                        return Err(type_error(&format!(
                            "ResizeObserver.observe: '{other}' is not a valid box option"
                        )))
                    }
                };
            }
        }
        let mut borrowed = state.borrow_mut();
        if let Some(obs) = borrowed.resize_observers.get_mut(&id) {
            if let Some(existing) = obs.targets.iter_mut().find(|t| Rc::ptr_eq(&t.node, &target)) {
                existing.box_ = box_;
                existing.last = None;
            } else {
                obs.targets.push(ResizeTarget {
                    node: target,
                    box_,
                    last: None,
                });
            }
        }
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "unobserve", 1, |this, args, state, _ctx| {
        let id = this_resize_observer(this)?;
        let target = arg_node(args, 0)?;
        if let Some(obs) = state.borrow_mut().resize_observers.get_mut(&id) {
            obs.targets.retain(|t| !Rc::ptr_eq(&t.node, &target));
        }
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "disconnect", 0, |this, _args, state, _ctx| {
        let id = this_resize_observer(this)?;
        if let Some(obs) = state.borrow_mut().resize_observers.get_mut(&id) {
            obs.targets.clear();
            obs.mutated_in_callback = false;
        }
        Ok(BoaValue::undefined())
    });
    store_in_refs(
        state,
        "__resize_observer_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error("ResizeObserver requires a callback function"));
        };
        if JsFunction::from_object(callback.clone()).is_none() {
            return Err(type_error("ResizeObserver requires a callback function"));
        }
        let ref_id = next_ref_id(state);
        store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
        let id = register_observer(state, ref_id);
        let proto = match get_from_refs(state, "__resize_observer_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => return Err(type_error("ResizeObserver prototype not installed")),
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(ResizeObserverData { id }, proto, ctx)
                .build();
        store_in_refs(state, &format!("__ro_{id}"), BoaValue::from(obj.clone()), ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("ResizeObserver")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

#[cfg(test)]
mod tests {
    use crate::runtime::{BoaRuntime, JsValue};
    use std::time::Instant;
    use veyra_html::parse_document;

    fn eval_str(rt: &mut BoaRuntime, src: &str) -> String {
        match rt.eval(src, "test").expect("eval succeeds") {
            JsValue::String(s) => s,
            other => panic!("expected a string from {src:?}, got {other:?}"),
        }
    }

    fn ro_runtime() -> BoaRuntime {
        let html = r#"<html><body><div id="a">x</div><div id="b">y</div></body></html>"#;
        let doc = parse_document(html).document;
        let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
        rt.set_layout_hook(std::rc::Rc::new(|node| {
            let id = node.borrow().get_attribute("id").unwrap_or_default().to_string();
            match id.as_str() {
                "a" => Some((0.0, 0.0, 100.0, 50.0)),
                "b" => Some((0.0, 0.0, 10.0, 10.0)),
                _ => None,
            }
        }));
        rt
    }

    #[test]
    fn initial_entry_is_async_and_shapes_are_real() {
        let mut rt = ro_runtime();
        // Not delivered synchronously inside observe().
        assert_eq!(
            eval_str(
                &mut rt,
                r#"(() => { window.__seen = 'none';
                    const o = new ResizeObserver((entries, obs) => {
                        const e = entries[0];
                        window.__seen = [entries.length, e.target.id, e.contentRect.width,
                            e.contentRect.height, e.borderBoxSize[0].inlineSize,
                            e.contentBoxSize[0].blockSize,
                            e.devicePixelContentBoxSize[0].inlineSize,
                            Object.isFrozen(e.borderBoxSize), obs === o].join('|');
                    });
                    o.observe(document.getElementById('a'));
                    return window.__seen; })()"#
            ),
            "none"
        );
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "window.__seen"), "1|a|100|50|100|50|100|true|true");
        // No size change: no second delivery.
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "window.__seen"), "1|a|100|50|100|50|100|true|true");
    }

    #[test]
    fn unobserve_disconnect_and_validation() {
        let mut rt = ro_runtime();
        eval_str(
            &mut rt,
            r#"(() => { window.__n = 0;
                window.__o = new ResizeObserver(() => { window.__n += 1; });
                window.__o.observe(document.getElementById('a'));
                window.__o.unobserve(document.getElementById('a'));
                return 'ok'; })()"#,
        );
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "String(window.__n)"), "0");
        eval_str(
            &mut rt,
            "(() => { window.__o.observe(document.getElementById('b')); window.__o.disconnect(); return 'ok'; })()",
        );
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "String(window.__n)"), "0");
        assert!(rt.eval("new ResizeObserver(42)", "test").is_err());
        assert!(rt
            .eval("new ResizeObserver(() => {}).observe(document)", "test")
            .is_err());
        assert!(rt
            .eval(
                "new ResizeObserver(() => {}).observe(document.getElementById('a'), {box: 'nope'})",
                "test"
            )
            .is_err());
    }
}
