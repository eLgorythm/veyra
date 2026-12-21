//! `IntersectionObserver` Tier 2 (M67 initial entries; M210
//! rootMargin / threshold / re-delivery).
//!
//! Honest subset (what is real, and what is not):
//! - `new IntersectionObserver(callback, options?)`: callback
//!   must be callable; `root` may be absent / `null` /
//!   `undefined` (viewport), an Element (M216: its border box,
//!   rootMargin-expanded, is the root rect; a target that is
//!   not a descendant of the root never intersects), or the
//!   Document (viewport). Anything else is a `TypeError`. `rootMargin` is parsed (1-4
//!   `px` / `%` components, shorthand expansion; anything else
//!   is a `SyntaxError`) and applied to the viewport rect —
//!   percentages resolve against the root WIDTH on all sides
//!   (the spec's rule). `threshold` is a number or sequence of
//!   numbers in [0, 1] (else `RangeError`), sorted ascending,
//!   default `[0]`. `root` / `rootMargin` / `thresholds` are
//!   readable instance properties (rootMargin serialized as
//!   four components, thresholds a frozen array).
//! - `observe(target)`: Element only. Entries are delivered
//!   ASYNCHRONOUSLY on the next runtime tick (the M198
//!   ResizeObserver pattern; M67 delivered synchronously —
//!   changed in M210, gate-pinned): the initial entry always
//!   fires, and a new entry fires on a later tick whenever the
//!   threshold index or `isIntersecting` changed since the
//!   last delivery (scroll, layout, viewport). Numbers are
//!   real: border box from the layout hook (viewport space,
//!   scroll already subtracted) intersected with the
//!   rootMargin-expanded viewport. Edge-adjacent targets are
//!   intersecting with ratio 0; zero-area targets read ratio
//!   1 iff intersecting. Re-observing is a no-op (spec).
//! - `unobserve` / `disconnect` remove targets (a later
//!   `observe()` delivers a fresh initial entry).
//!   `takeRecords()` (M216) computes any owed entries now,
//!   returns the queued records and empties the queue, so
//!   the callback does not re-fire for them. Ancestor
//!   clipping (M216): the intersection rect is clipped by
//!   every clipping ancestor (`overflow: hidden|scroll|auto`)
//!   between target and root.
//! - A throwing callback is recorded as a script error, never
//!   propagates out of `observe()` / the tick.
//!
//! NOT implemented: `IntersectionObserverEntry` constructor
//! (entries are plain objects); `overflow: clip` ancestors do
//! not clip (layout gives them no clip rect); a root in
//! another document/frame is not special-cased.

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

use veyra_dom::{parent_node, NodeKind, NodeRef};

use crate::bindings::{
    arg_node, call_stored_callback_thrown, get_from_refs, make_native, next_ref_id, set_method,
    store_in_refs, type_error, wrap_node,
};
use crate::domrect::new_dom_rect;
use crate::runtime::HostState;

// ---------------------------------------------------------------------------
// Rust-side registry (Boa-free, the `observer.rs` pattern)
// ---------------------------------------------------------------------------

/// One `rootMargin` component (M210).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Margin {
    Px(f64),
    Percent(f64),
}

impl Margin {
    /// Resolve against the root width (spec: percentages on
    /// ALL sides resolve against the width of the undilated
    /// root rectangle).
    fn resolve(self, root_width: f64) -> f64 {
        match self {
            Margin::Px(v) => v,
            Margin::Percent(v) => v / 100.0 * root_width,
        }
    }

    fn serialize(self) -> String {
        let (v, unit) = match self {
            Margin::Px(v) => (v, "px"),
            Margin::Percent(v) => (v, "%"),
        };
        if v == v.trunc() && v.abs() < 1e15 {
            format!("{}{unit}", v as i64)
        } else {
            format!("{v}{unit}")
        }
    }
}

/// One observed target: last delivered (threshold index,
/// isIntersecting); `None` = initial entry still owed.
#[derive(Debug)]
pub(crate) struct IoTarget {
    pub node: NodeRef,
    pub prev: Option<(usize, bool)>,
}

/// One computed-but-undelivered entry (M216 `takeRecords`).
#[derive(Debug, Clone)]
pub(crate) struct QueuedEntry {
    pub node: NodeRef,
    pub rect: (f64, f64, f64, f64),
    pub root: (f64, f64, f64, f64),
    pub inter: (f64, f64, f64, f64),
    pub ratio: f64,
    pub intersecting: bool,
}

/// One live `IntersectionObserver`.
#[derive(Debug)]
pub(crate) struct IntersectionState {
    pub callback_ref: u64,
    /// Element root (M216); `None` = viewport (also for a
    /// Document root).
    pub root: Option<NodeRef>,
    /// [top, right, bottom, left].
    pub root_margin: [Margin; 4],
    pub thresholds: Vec<f64>,
    pub targets: Vec<IoTarget>,
    /// Computed entries awaiting callback / `takeRecords`.
    pub queue: Vec<QueuedEntry>,
}

pub(crate) type IntersectionMap = BTreeMap<u64, IntersectionState>;

pub(crate) fn register_observer(
    state: &Rc<RefCell<HostState>>,
    callback_ref: u64,
    root: Option<NodeRef>,
    root_margin: [Margin; 4],
    thresholds: Vec<f64>,
) -> u64 {
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_intersection_id;
    borrowed.next_intersection_id += 1;
    borrowed.intersection_observers.insert(
        id,
        IntersectionState {
            callback_ref,
            root,
            root_margin,
            thresholds,
            targets: Vec::new(),
            queue: Vec::new(),
        },
    );
    id
}

/// Add `target`; `false` when unknown observer / already
/// observed (no second initial entry, spec).
pub(crate) fn observe_target(state: &Rc<RefCell<HostState>>, id: u64, target: &NodeRef) -> bool {
    let mut borrowed = state.borrow_mut();
    let Some(obs) = borrowed.intersection_observers.get_mut(&id) else {
        return false;
    };
    if obs.targets.iter().any(|t| Rc::ptr_eq(&t.node, target)) {
        return false;
    }
    obs.targets.push(IoTarget {
        node: target.clone(),
        prev: None,
    });
    true
}

pub(crate) fn unobserve_target(state: &Rc<RefCell<HostState>>, id: u64, target: &NodeRef) {
    if let Some(obs) = state.borrow_mut().intersection_observers.get_mut(&id) {
        obs.targets.retain(|t| !Rc::ptr_eq(&t.node, target));
    }
}

pub(crate) fn disconnect_observer(state: &Rc<RefCell<HostState>>, id: u64) {
    if let Some(obs) = state.borrow_mut().intersection_observers.get_mut(&id) {
        obs.targets.clear();
        // Spec: disconnect also empties the record queue.
        obs.queue.clear();
    }
}

// ---------------------------------------------------------------------------
// Intersection computation
// ---------------------------------------------------------------------------

struct Computed {
    rect: (f64, f64, f64, f64),
    root: (f64, f64, f64, f64),
    inter: (f64, f64, f64, f64),
    ratio: f64,
    intersecting: bool,
    index: usize,
}

fn compute(
    target: &NodeRef,
    root_node: Option<&NodeRef>,
    root_margin: [Margin; 4],
    thresholds: &[f64],
    state: &Rc<RefCell<HostState>>,
) -> Computed {
    let (hook, vw, vh, scroll_maps, document_root) = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        (
            shared.layout_hook.clone(),
            shared.viewport.get().0 as f64,
            shared.viewport.get().1 as f64,
            shared.scroll_maps.clone(),
            shared.document_root.clone(),
        )
    };
    let rect_of = |node: &NodeRef| -> (f64, f64, f64, f64) {
        match &hook {
            Some(hook) => {
                let (x, y, w, h) = hook(node).unwrap_or((0.0, 0.0, 0.0, 0.0));
                (x as f64, y as f64, w as f64, h as f64)
            }
            None => (0.0, 0.0, 0.0, 0.0),
        }
    };
    let (x, y, w, h) = rect_of(target);
    // Root rect (M216): the element root's border box, else
    // the viewport; rootMargin dilates it (% against the
    // undilated root WIDTH on all sides, spec).
    let (bx, by, bw, bh) = match root_node {
        Some(root) => rect_of(root),
        None => (0.0, 0.0, vw, vh),
    };
    let (mt, mr, mb, ml) = (
        root_margin[0].resolve(bw),
        root_margin[1].resolve(bw),
        root_margin[2].resolve(bw),
        root_margin[3].resolve(bw),
    );
    let root = (bx - ml, by - mt, (bw + ml + mr).max(0.0), (bh + mt + mb).max(0.0));
    // A target outside the root's subtree never intersects.
    let in_root = match root_node {
        None => true,
        Some(root) => {
            let mut cur = Some(target.clone());
            let mut found = false;
            while let Some(node) = cur {
                if Rc::ptr_eq(&node, root) {
                    found = true;
                    break;
                }
                cur = parent_node(&node);
            }
            found
        }
    };
    // Intersect target with the root, then clip by every
    // clipping ancestor between target and root (M216).
    let (mut ix, mut iy) = (x.max(root.0), y.max(root.1));
    let (mut ix2, mut iy2) = ((x + w).min(root.0 + root.2), (y + h).min(root.1 + root.3));
    if in_root {
        let (doc_x, doc_y) = scroll_maps.doc_offset.get();
        let info = scroll_maps.info.borrow();
        let adjust = scroll_maps.adjust.borrow();
        let mut cur = parent_node(target);
        while let Some(anc) = cur {
            if root_node.is_some_and(|r| Rc::ptr_eq(&anc, r)) {
                break;
            }
            // Stop at the document element: its clip is the
            // viewport's business, already the root's job.
            if parent_node(&anc).is_some_and(|p| Rc::ptr_eq(&p, &document_root)) {
                break;
            }
            let ptr = Rc::as_ptr(&anc) as usize;
            if let Some(e) = info.get(&ptr) {
                if e.clips {
                    let (ax, ay) = adjust.get(&ptr).copied().unwrap_or((0.0, 0.0));
                    let cx = (e.clip_x - ax - doc_x) as f64;
                    let cy = (e.clip_y - ay - doc_y) as f64;
                    ix = ix.max(cx);
                    iy = iy.max(cy);
                    ix2 = ix2.min(cx + e.clip_w as f64);
                    iy2 = iy2.min(cy + e.clip_h as f64);
                }
            }
            cur = parent_node(&anc);
        }
    }
    let iw_raw = ix2 - ix;
    let ih_raw = iy2 - iy;
    // Edge-adjacent (touching) counts as intersecting.
    let intersecting = in_root && iw_raw >= 0.0 && ih_raw >= 0.0;
    let iw = iw_raw.max(0.0);
    let ih = ih_raw.max(0.0);
    let target_area = w * h;
    let ratio = if target_area > 0.0 {
        (iw * ih) / target_area
    } else if intersecting {
        1.0
    } else {
        0.0
    };
    let index = thresholds
        .iter()
        .position(|t| *t > ratio)
        .unwrap_or(thresholds.len());
    let inter = if intersecting {
        (ix, iy, iw, ih)
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };
    Computed {
        rect: (x, y, w, h),
        root,
        inter,
        ratio,
        intersecting,
        index,
    }
}

/// Compute owed entries for observer `id` and queue them
/// (M216): initial entries + threshold/isIntersecting
/// changes since the last queued/delivered state. Shared by
/// tick delivery and `takeRecords()`.
fn queue_changed_entries(state: &Rc<RefCell<HostState>>, id: u64) {
    let (root, margin, thresholds, targets) = {
        let borrowed = state.borrow();
        match borrowed.intersection_observers.get(&id) {
            Some(obs) => (
                obs.root.clone(),
                obs.root_margin,
                obs.thresholds.clone(),
                obs.targets
                    .iter()
                    .map(|t| (t.node.clone(), t.prev))
                    .collect::<Vec<_>>(),
            ),
            None => return,
        }
    };
    let mut fresh: Vec<(NodeRef, Computed)> = Vec::new();
    for (node, prev) in &targets {
        let c = compute(node, root.as_ref(), margin, &thresholds, state);
        let changed = match prev {
            None => true,
            Some((pi, pint)) => *pi != c.index || *pint != c.intersecting,
        };
        if changed {
            fresh.push((node.clone(), c));
        }
    }
    if fresh.is_empty() {
        return;
    }
    let mut borrowed = state.borrow_mut();
    if let Some(obs) = borrowed.intersection_observers.get_mut(&id) {
        for (node, c) in fresh {
            if let Some(t) = obs.targets.iter_mut().find(|t| Rc::ptr_eq(&t.node, &node)) {
                t.prev = Some((c.index, c.intersecting));
            }
            obs.queue.push(QueuedEntry {
                node,
                rect: c.rect,
                root: c.root,
                inter: c.inter,
                ratio: c.ratio,
                intersecting: c.intersecting,
            });
        }
    }
}

fn drain_queue(state: &Rc<RefCell<HostState>>, id: u64) -> Vec<QueuedEntry> {
    match state.borrow_mut().intersection_observers.get_mut(&id) {
        Some(obs) => std::mem::take(&mut obs.queue),
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Boa half: constructor, methods, entry
// ---------------------------------------------------------------------------

/// JS projection of an `IntersectionObserver` (M67). Holds only
/// the Rust observer id; the callback lives in `__veyra_refs`
/// under `__cb_<ref>` and the observer object itself under
/// `__io_<id>`, so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct IntersectionObserverData {
    pub id: u64,
}

unsafe impl Trace for IntersectionObserverData {
    custom_trace!(this, _mark, {});
}

impl Finalize for IntersectionObserverData {}

impl JsData for IntersectionObserverData {}

/// `this` must be an `IntersectionObserver` wrapper; returns
/// the Rust observer id.
fn this_intersection_observer(this: &BoaValue) -> Result<u64, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-IntersectionObserver object",
        ));
    };
    let Some(data) = obj.downcast_ref::<IntersectionObserverData>() else {
        return Err(type_error(
            "method called on a non-IntersectionObserver object",
        ));
    };
    Ok(data.id)
}

/// The `options` argument's `root` (M216): absent / `null` /
/// `undefined` is the viewport; an Element is the root; the
/// Document means the viewport but reads back as `root`.
/// Returns `(root element, root node for the property)`.
/// Anything else is a `TypeError` (WebIDL: `Element or
/// Document`).
fn parse_root_option(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<(Option<NodeRef>, Option<NodeRef>), BoaError> {
    let Some(arg) = arg else {
        return Ok((None, None));
    };
    if arg.is_null() || arg.is_undefined() {
        return Ok((None, None));
    }
    let Some(obj) = arg.as_object() else {
        return Ok((None, None));
    };
    let value = obj.get(JsString::from("root"), ctx)?;
    if value.is_null() || value.is_undefined() {
        return Ok((None, None));
    }
    let node = crate::bindings::arg_node(std::slice::from_ref(&value), 0).map_err(|_| {
        type_error("IntersectionObserver root must be an Element or Document")
    })?;
    let is_element = matches!(node.borrow().kind, NodeKind::Element(_));
    let is_document = matches!(node.borrow().kind, NodeKind::Document);
    if is_element {
        Ok((Some(node.clone()), Some(node)))
    } else if is_document {
        Ok((None, Some(node)))
    } else {
        Err(type_error(
            "IntersectionObserver root must be an Element or Document",
        ))
    }
}

fn entry_to_js(
    c: &QueuedEntry,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let target = &c.node;
    let time = {
        let (now, shared) = {
            let borrowed = state.borrow();
            (borrowed.now, borrowed.shared.clone())
        };
        let origin = shared.borrow().time_origin;
        (now - origin).as_secs_f64() * 1000.0
    };
    let bounding = new_dom_rect(ctx, state, c.rect.0 as f32, c.rect.1 as f32, c.rect.2 as f32, c.rect.3 as f32)?;
    let intersection = new_dom_rect(ctx, state, c.inter.0 as f32, c.inter.1 as f32, c.inter.2 as f32, c.inter.3 as f32)?;
    let root_bounds = new_dom_rect(ctx, state, c.root.0 as f32, c.root.1 as f32, c.root.2 as f32, c.root.3 as f32)?;
    let target_value = BoaValue::from(wrap_node(target, ctx, state));
    let mut init = ObjectInitializer::new(ctx);
    init.property(js_string!("time"), time, Attribute::ENUMERABLE);
    init.property(js_string!("rootBounds"), BoaValue::from(root_bounds), Attribute::ENUMERABLE);
    init.property(js_string!("boundingClientRect"), BoaValue::from(bounding), Attribute::ENUMERABLE);
    init.property(js_string!("intersectionRect"), BoaValue::from(intersection), Attribute::ENUMERABLE);
    init.property(js_string!("isIntersecting"), c.intersecting, Attribute::ENUMERABLE);
    init.property(js_string!("intersectionRatio"), c.ratio, Attribute::ENUMERABLE);
    init.property(js_string!("target"), target_value, Attribute::ENUMERABLE);
    Ok(BoaValue::from(init.build()))
}

/// Tick delivery (M210, called from `BoaRuntime::tick` after
/// scroll dispatch): initial entries + threshold/isIntersecting
/// changes, one callback per observer in id order.
pub(crate) fn deliver_intersection_entries(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> usize {
    // Geometry stale while a mutation is pending (RO pattern).
    if state.borrow().shared.borrow().mutated {
        return 0;
    }
    let ids: Vec<u64> = state.borrow().intersection_observers.keys().copied().collect();
    let mut fired = 0;
    for id in ids {
        queue_changed_entries(state, id);
        let entries = drain_queue(state, id);
        if entries.is_empty() {
            continue;
        }
        let callback_ref = match state.borrow().intersection_observers.get(&id) {
            Some(obs) => obs.callback_ref,
            None => continue,
        };
        let mut entry_values = Vec::new();
        for c in &entries {
            match entry_to_js(c, ctx, state) {
                Ok(e) => entry_values.push(e),
                Err(err) => state.borrow_mut().errors_staging.push(crate::runtime::boa_error_to_js(&err, None)),
            }
        }
        if entry_values.is_empty() {
            continue;
        }
        let Some(observer_obj) = get_from_refs(state, &format!("__io_{id}"), ctx).and_then(|v| v.as_object()) else {
            continue;
        };
        let observer_value = BoaValue::from(observer_obj);
        let entries_value = BoaValue::from(JsArray::from_iter(entry_values, ctx));
        match call_stored_callback_thrown(ctx, state, callback_ref, &observer_value, &[entries_value, observer_value.clone()]) {
            Ok(_) => {}
            Err((err, thrown)) => crate::events::record_and_report_callback_error(ctx, state, err, thrown),
        }
        fired += 1;
    }
    fired
}

/// Parse `rootMargin` (M210): 1-4 `px`/`%` components (bare
/// `0` allowed), shorthand expansion to [top,right,bottom,left].
fn parse_root_margin(arg: Option<&BoaValue>, ctx: &mut Context) -> Result<[Margin; 4], BoaError> {
    let zero = [Margin::Px(0.0); 4];
    let Some(arg) = arg else { return Ok(zero) };
    if arg.is_null() || arg.is_undefined() {
        return Ok(zero);
    }
    let Some(obj) = arg.as_object() else { return Ok(zero) };
    let value = obj.get(JsString::from("rootMargin"), ctx)?;
    if value.is_null() || value.is_undefined() {
        return Ok(zero);
    }
    let text = value.to_string(ctx)?.to_std_string_lossy();
    let mut parts: Vec<Margin> = Vec::new();
    for tok in text.split_whitespace() {
        let parsed = if let Some(num) = tok.strip_suffix("px") {
            num.parse::<f64>().ok().map(Margin::Px)
        } else if let Some(num) = tok.strip_suffix('%') {
            num.parse::<f64>().ok().map(Margin::Percent)
        } else if tok == "0" {
            Some(Margin::Px(0.0))
        } else {
            None
        };
        match parsed {
            Some(m) if matches!(m, Margin::Px(v) | Margin::Percent(v) if v.is_finite()) => parts.push(m),
            _ => {
                return Err(crate::bindings::syntax_error(
                    "Failed to construct 'IntersectionObserver': rootMargin must be specified in pixels or percent.",
                ))
            }
        }
    }
    match parts.len() {
        1 => Ok([parts[0]; 4]),
        2 => Ok([parts[0], parts[1], parts[0], parts[1]]),
        3 => Ok([parts[0], parts[1], parts[2], parts[1]]),
        4 => Ok([parts[0], parts[1], parts[2], parts[3]]),
        _ => Err(crate::bindings::syntax_error(
            "Failed to construct 'IntersectionObserver': rootMargin must be specified in pixels or percent.",
        )),
    }
}

/// Parse `threshold` (M210): number or sequence, each in
/// [0, 1] else RangeError; sorted; empty/absent = [0].
fn parse_thresholds(arg: Option<&BoaValue>, ctx: &mut Context) -> Result<Vec<f64>, BoaError> {
    let Some(arg) = arg else { return Ok(vec![0.0]) };
    if arg.is_null() || arg.is_undefined() {
        return Ok(vec![0.0]);
    }
    let Some(obj) = arg.as_object() else { return Ok(vec![0.0]) };
    let value = obj.get(JsString::from("threshold"), ctx)?;
    if value.is_null() || value.is_undefined() {
        return Ok(vec![0.0]);
    }
    let mut out: Vec<f64> = Vec::new();
    if let Some(arr) = value.as_object().and_then(|o| JsArray::from_object(o.clone()).ok()) {
        let len = arr.length(ctx)?;
        for i in 0..len {
            out.push(arr.get(i, ctx)?.to_number(ctx)?);
        }
    } else {
        out.push(value.to_number(ctx)?);
    }
    for v in &out {
        if !v.is_finite() || *v < 0.0 || *v > 1.0 {
            return Err(crate::bindings::range_error(
                "Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1",
            ));
        }
    }
    if out.is_empty() {
        out.push(0.0);
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

/// Build the `IntersectionObserver` constructor (M67).
/// Instances carry `IntersectionObserverData { id }` and the
/// methods live on a shared prototype
/// (`__intersection_observer_proto` in `__veyra_refs`), which
/// is also installed as `IntersectionObserver.prototype`.
/// (Like `build_mutation_observer_constructor`: the outer
/// function returns the runtime `JsError` and never constructs
/// an error itself — every `Err` lives inside a binding
/// closure, whose error type is Boa's.)
pub(crate) fn build_intersection_observer_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, crate::runtime::JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "observe", 1, |this, args, state, _ctx| {
        let id = this_intersection_observer(this)?;
        let target = arg_node(args, 0)?;
        // The target must be an Element (a Document / text
        // node is a TypeError, not a silent no-op).
        let is_element = matches!(target.borrow().kind, NodeKind::Element(_));
        if !is_element {
            return Err(type_error(
                "IntersectionObserver.observe requires an Element target",
            ));
        }
        // M210: delivery is async on the next runtime tick
        // (initial entry + threshold changes).
        let _ = observe_target(state, id, &target);
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "unobserve",
        1,
        |this, args, state, _ctx| {
            let id = this_intersection_observer(this)?;
            let target = arg_node(args, 0)?;
            unobserve_target(state, id, &target);
            Ok(BoaValue::undefined())
        },
    );
    set_method(&proto, ctx, state, "disconnect", 0, |this, _args, state, _ctx| {
        let id = this_intersection_observer(this)?;
        disconnect_observer(state, id);
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "takeRecords",
        0,
        |this, _args, state, ctx| {
            let id = this_intersection_observer(this)?;
            // M216: compute owed entries now, drain the
            // queue; the callback will not re-fire for them.
            queue_changed_entries(state, id);
            let entries = drain_queue(state, id);
            let mut values = Vec::new();
            for c in &entries {
                values.push(entry_to_js(c, ctx, state)?);
            }
            Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
        },
    );
    store_in_refs(
        state,
        "__intersection_observer_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error(
                "IntersectionObserver requires a callback function",
            ));
        };
        if JsFunction::from_object(callback.clone()).is_none() {
            return Err(type_error(
                "IntersectionObserver requires a callback function",
            ));
        }
        let (root_element, root_prop) = parse_root_option(args.get(1), ctx)?;
        let root_margin = parse_root_margin(args.get(1), ctx)?;
        let thresholds = parse_thresholds(args.get(1), ctx)?;
        let ref_id = next_ref_id(state);
        store_in_refs(
            state,
            &format!("__cb_{ref_id}"),
            BoaValue::from(callback),
            ctx,
        );
        let id = register_observer(state, ref_id, root_element, root_margin, thresholds.clone());
        let proto = match get_from_refs(state, "__intersection_observer_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error(
                    "IntersectionObserver prototype not installed",
                ))
            }
        };
        let margin_text = root_margin.iter().map(|m| m.serialize()).collect::<Vec<_>>().join(" ");
        let thresholds_arr = JsArray::from_iter(thresholds.iter().map(|v| BoaValue::from(*v)), ctx);
        if let Ok(freeze) = ctx.global_object().get(js_string!("Object"), ctx)
            .and_then(|o| o.as_object().map(|o| o.get(js_string!("freeze"), ctx)).transpose())
        {
            if let Some(freeze) = freeze.and_then(|v| v.as_object()).and_then(JsFunction::from_object) {
                let _ = freeze.call(&BoaValue::undefined(), &[BoaValue::from(thresholds_arr.clone())], ctx);
            }
        }
        let root_value = match &root_prop {
            Some(node) => BoaValue::from(wrap_node(node, ctx, state)),
            None => BoaValue::null(),
        };
        let mut init = ObjectInitializer::with_native_data_and_proto(IntersectionObserverData { id }, proto, ctx);
        init.property(js_string!("root"), root_value, Attribute::ENUMERABLE);
        init.property(js_string!("rootMargin"), BoaValue::from(JsString::from(margin_text.as_str())), Attribute::ENUMERABLE);
        init.property(js_string!("thresholds"), BoaValue::from(thresholds_arr), Attribute::ENUMERABLE);
        let obj = init.build();
        store_in_refs(state, &format!("__io_{id}"), BoaValue::from(obj.clone()), ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("IntersectionObserver")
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
    use super::*;
    use crate::runtime::{BoaRuntime, JsValue};
    use std::time::Instant;

    fn tick(rt: &mut BoaRuntime) {
        rt.tick(Instant::now());
    }
    use veyra_html::parse_document;

    fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
        rt.eval(src, "test").expect("eval succeeds")
    }

    fn eval_num(rt: &mut BoaRuntime, src: &str) -> f64 {
        match eval(rt, src) {
            JsValue::Number(n) => n,
            other => panic!("expected a number from {src:?}, got {other:?}"),
        }
    }

    fn eval_bool(rt: &mut BoaRuntime, src: &str) -> bool {
        match eval(rt, src) {
            JsValue::Bool(b) => b,
            other => panic!("expected a bool from {src:?}, got {other:?}"),
        }
    }

    fn eval_str(rt: &mut BoaRuntime, src: &str) -> String {
        match eval(rt, src) {
            JsValue::String(s) => s,
            other => panic!("expected a string from {src:?}, got {other:?}"),
        }
    }

    /// A runtime with a viewport and a layout hook that places
    /// `#in` fully inside the viewport and `#out` fully below
    /// it — the Puppeteer `isIntersectingViewport` shape.
    fn io_runtime() -> BoaRuntime {
        let html = r#"<html><body>
          <div id="in">inside</div>
          <div id="out">outside</div>
        </body></html>"#;
        let doc = parse_document(html).document;
        let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
        rt.set_viewport(800.0, 600.0);
        rt.set_layout_hook(std::rc::Rc::new(|node| {
            let id = node
                .borrow()
                .get_attribute("id")
                .unwrap_or_default()
                .to_string();
            match id.as_str() {
                "in" => Some((10.0, 10.0, 100.0, 20.0)),
                "out" => Some((10.0, 700.0, 100.0, 20.0)),
                _ => None,
            }
        }));
        rt
    }

    #[test]
    fn initial_entry_ratio_for_in_and_out_of_viewport() {
        let mut rt = io_runtime();
        // M210: delivery is async — nothing inside observe(),
        // the entry lands on the next tick.
        eval(&mut rt, r#"(() => {
            window.__seen = [];
            const o = new IntersectionObserver((entries) => {
                for (const e of entries) window.__seen.push([e.isIntersecting, e.intersectionRatio, e.boundingClientRect.width, e.intersectionRect.width, e.rootBounds.width, e.target.id].join(','));
            });
            o.observe(document.getElementById('in'));
            o.observe(document.getElementById('out'));
        })()"#);
        assert_eq!(eval_num(&mut rt, "window.__seen.length"), 0.0);
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join('|')"), "true,1,100,100,800,in|false,0,100,0,800,out");
        // No change, no re-delivery.
        tick(&mut rt);
        assert_eq!(eval_num(&mut rt, "window.__seen.length"), 2.0);
    }

    #[test]
    fn observe_twice_delivers_once_and_disconnect_rearms() {
        let mut rt = io_runtime();
        eval(&mut rt, r#"(() => {
            window.__n = 0;
            window.__o = new IntersectionObserver(() => { window.__n += 1; });
            const el = document.getElementById('in');
            window.__o.observe(el);
            window.__o.observe(el);
        })()"#);
        tick(&mut rt);
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
        eval(&mut rt, "window.__o.disconnect(); window.__o.observe(document.getElementById('in'))");
        tick(&mut rt);
        assert_eq!(eval_num(&mut rt, "window.__n"), 2.0);
        assert!(eval_bool(&mut rt, "window.__o.takeRecords().length === 0"));
    }

    #[test]
    fn client_width_height_come_from_the_layout_hook() {
        // M67: Puppeteer's `#clickableBox` intersects the
        // element's rects with
        // `document.documentElement.clientWidth/clientHeight` —
        // `undefined` there NaNs the box and every `page.click`
        // dies with "Node is either not clickable".
        let mut rt = io_runtime();
        assert_eq!(
            eval_num(&mut rt, "document.getElementById('in').clientWidth"),
            100.0
        );
        assert_eq!(
            eval_num(&mut rt, "document.getElementById('in').clientHeight"),
            20.0
        );
    }

    #[test]
    fn svg_element_instanceof_resolves() {
        // M67: Puppeteer's `isIntersectingViewport` (hence
        // every `page.click`) evaluates `element instanceof
        // SVGElement`. Veyra parses no SVG, so no element is
        // ever an instance — but the global must exist, or the
        // `instanceof` throws a TypeError and the click dies.
        let mut rt = io_runtime();
        assert_eq!(
            eval_str(&mut rt, "typeof SVGElement"),
            "function"
        );
        assert!(!eval_bool(
            &mut rt,
            "document.getElementById('in') instanceof SVGElement"
        ));
        assert!(eval_bool(
            &mut rt,
            "document.getElementById('in') instanceof Element"
        ));
        assert!(rt.eval("new SVGElement()", "test").is_err());
    }

    #[test]
    fn constructor_and_target_validation() {
        let mut rt = io_runtime();
        // Non-callable callback is a TypeError.
        assert!(rt.eval("new IntersectionObserver(42)", "test").is_err());
        // M216: an Element root is accepted and reads back;
        // a non-Element/Document root is a TypeError.
        assert!(eval_bool(
            &mut rt,
            "new IntersectionObserver(() => {}, { root: document.body }).root === document.body"
        ));
        assert!(rt
            .eval(
                "new IntersectionObserver(() => {}, { root: 42 })",
                "test"
            )
            .is_err());
        // A non-Element target is a TypeError.
        assert!(rt
            .eval(
                "new IntersectionObserver(() => {}).observe(document)",
                "test"
            )
            .is_err());
        // A throwing callback is a script error at tick
        // delivery, not a throw out of observe().
        let threw = eval_bool(
            &mut rt,
            r#"(() => {
                const o = new IntersectionObserver(() => { throw new Error('boom'); });
                try {
                    o.observe(document.getElementById('in'));
                    return false;
                } catch (e) {
                    return true;
                }
            })()"#,
        );
        assert!(!threw);
        tick(&mut rt);
    }
    #[test]
    fn root_margin_threshold_and_props() {
        let mut rt = io_runtime();
        // #out at y=700 h=20, viewport 800x600: bottom margin
        // 200px expands root to y<800 -> fully intersecting.
        eval(&mut rt, r#"(() => {
            window.__seen = [];
            window.__o = new IntersectionObserver((es) => { for (const e of es) window.__seen.push(e.isIntersecting + ':' + e.intersectionRatio + ':' + e.rootBounds.height); }, { rootMargin: '0px 0px 200px 0px', threshold: [0.5, 0.25] });
            window.__o.observe(document.getElementById('out'));
        })()"#);
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join('|')"), "true:1:800");
        assert_eq!(eval_str(&mut rt, "window.__o.rootMargin"), "0px 0px 200px 0px");
        assert_eq!(eval_str(&mut rt, "window.__o.thresholds.join(',')"), "0.25,0.5");
        assert!(eval_bool(&mut rt, "window.__o.root === null && Object.isFrozen(window.__o.thresholds)"));
        // Percent resolves against root WIDTH (800): 25% = 200.
        assert_eq!(eval_str(&mut rt, "new IntersectionObserver(() => {}, { rootMargin: '25%' }).rootMargin"), "25% 25% 25% 25%");
        // Validation.
        assert!(rt.eval("new IntersectionObserver(() => {}, { rootMargin: '10em' })", "test").is_err());
        assert!(rt.eval("new IntersectionObserver(() => {}, { threshold: 1.5 })", "test").is_err());
        assert!(rt.eval("new IntersectionObserver(() => {}, { threshold: [0, -0.1] })", "test").is_err());
    }

    #[test]
    fn redelivery_on_geometry_change() {
        // Layout hook reads a mutable offset: moving #out into
        // the viewport re-delivers; moving within the same
        // threshold band does not.
        let html = "<html><body><div id=\"m\">m</div></body></html>";
        let doc = parse_document(html).document;
        let mut rt = BoaRuntime::new(&doc).expect("runtime");
        rt.set_viewport(800.0, 600.0);
        let y = std::rc::Rc::new(std::cell::Cell::new(700.0f32));
        let y2 = y.clone();
        rt.set_layout_hook(std::rc::Rc::new(move |_node| Some((10.0, y2.get(), 100.0, 100.0))));
        eval(&mut rt, r#"(() => {
            window.__seen = [];
            const o = new IntersectionObserver((es) => { for (const e of es) window.__seen.push(e.intersectionRatio); }, { threshold: [0, 0.5, 1] });
            o.observe(document.getElementById('m'));
        })()"#);
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join(',')"), "0");
        y.set(550.0); // half visible -> ratio 0.5 crosses
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join(',')"), "0,0.5");
        y.set(560.0); // ratio 0.4: crosses back below 0.5
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join(',')"), "0,0.5,0.4");
        y.set(570.0); // ratio 0.3, same band: no entry
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join(',')"), "0,0.5,0.4");
        y.set(700.0); // out again
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join(',')"), "0,0.5,0.4,0");
    }

    #[test]
    fn element_root_and_take_records() {
        // M216: root = #box (0,0,200,100); #in inside it,
        // #out below the box but inside the viewport — with
        // an element root #out does not intersect.
        let html = r#"<html><body><div id="box"><div id="in"></div><div id="out"></div></div></body></html>"#;
        let doc = parse_document(html).document;
        let mut rt = BoaRuntime::new(&doc).expect("runtime");
        rt.set_viewport(800.0, 600.0);
        rt.set_layout_hook(std::rc::Rc::new(|node| {
            match node.borrow().get_attribute("id").unwrap_or_default() {
                "box" => Some((0.0, 0.0, 200.0, 100.0)),
                "in" => Some((10.0, 10.0, 100.0, 20.0)),
                "out" => Some((10.0, 150.0, 100.0, 20.0)),
                _ => None,
            }
        }));
        eval(&mut rt, r#"(() => {
            window.__seen = [];
            window.__o = new IntersectionObserver((es) => {
                for (const e of es) window.__seen.push(e.target.id + ':' + e.isIntersecting + ':' + e.rootBounds.width + 'x' + e.rootBounds.height);
            }, { root: document.getElementById('box') });
            window.__o.observe(document.getElementById('in'));
            window.__o.observe(document.getElementById('out'));
        })()"#);
        // takeRecords computes + drains synchronously; the
        // callback must not re-fire for the same entries.
        assert_eq!(
            eval_str(&mut rt, "window.__o.takeRecords().map(e => e.target.id + ':' + e.isIntersecting).join('|')"),
            "in:true|out:false"
        );
        tick(&mut rt);
        assert_eq!(eval_num(&mut rt, "window.__seen.length"), 0.0);
        assert!(eval_bool(&mut rt, "window.__o.takeRecords().length === 0"));
        // Document root = viewport, reads back as document.
        assert!(eval_bool(&mut rt, "new IntersectionObserver(() => {}, { root: document }).root === document"));
    }

    #[test]
    fn ancestor_clipping_shrinks_intersection() {
        // M216: #kid is half below its clipping ancestor
        // #clip (0,0,200,100) but inside the viewport: ratio
        // 0.5, not 1.
        let html = r#"<html><body><div id="clip"><div id="kid"></div></div></body></html>"#;
        let doc = parse_document(html).document;
        let clip_node = veyra_dom::traversal::get_element_by_id(&doc.root, "clip").expect("clip");
        let mut rt = BoaRuntime::new(&doc).expect("runtime");
        rt.set_viewport(800.0, 600.0);
        rt.set_layout_hook(std::rc::Rc::new(|node| {
            match node.borrow().get_attribute("id").unwrap_or_default() {
                "clip" => Some((0.0, 0.0, 200.0, 100.0)),
                "kid" => Some((0.0, 50.0, 100.0, 100.0)),
                _ => None,
            }
        }));
        let maps = rt.scroll_maps();
        let mut info = crate::scroll::ScrollInfo::new(0.0, 0.0, 200.0, 100.0, (0.0, 0.0, 200.0, 100.0));
        info.clips = true;
        maps.info.borrow_mut().insert(Rc::as_ptr(&clip_node) as usize, info);
        eval(&mut rt, r#"(() => {
            window.__seen = [];
            const o = new IntersectionObserver((es) => {
                for (const e of es) window.__seen.push(e.intersectionRatio + ':' + e.intersectionRect.height);
            });
            o.observe(document.getElementById('kid'));
        })()"#);
        tick(&mut rt);
        assert_eq!(eval_str(&mut rt, "window.__seen.join('|')"), "0.5:50");
    }
}
