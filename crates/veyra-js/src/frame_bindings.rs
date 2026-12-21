//! Iframe Tier 1 (M179, chain item 23a): the JS surface of nested
//! browsing contexts — `HTMLIFrameElement` IDL (`src` / `srcdoc` /
//! `name` / `contentWindow` / `contentDocument`), the `WindowProxy`
//! object a parent realm sees for a child frame (and a child realm
//! sees for its parent/top), and the window members `parent` /
//! `top` / `frames` / `length` / `frameElement` / `name`.
//!
//! Architecture: every frame owns a separate `BoaRuntime` with its
//! own `SharedDocState` (own DOM, own URL) — frames never share the
//! parent document (unlike M111 sandboxes / M120 workers). The
//! engine owns the runtimes and mirrors them into one
//! `FrameRegistry` per tab, shared (`Rc`) into every runtime of the
//! tab through `SharedDocState::frames`, so a binding in any realm
//! can find a frame's runtime/document by id. Frame id `0` is the
//! top-level window; child ids live in a partitioned space minted
//! by the engine (`FRAME_ID_BASE` in engine-api).
//!
//! Cross-realm access: a `WindowProxy` is a Boa `JsProxy` in the
//! ACCESSING realm. The spec-shaped members (`document`,
//! `location`, `name`, `parent`, `top`, `self`, `window`,
//! `frames`, `length`, `closed`, `frameElement`) are answered
//! natively from the registry; any other property is forwarded to
//! the target realm's global by evaluating in that runtime and
//! marshaling primitives back (objects/functions do not marshal
//! across realms in Tier 1 — they read as `undefined`; recorded in
//! the eval §6). Cross-origin: `document` throws `SecurityError`,
//! `location.href` get throws / set is ignored, and only the
//! spec's cross-origin whitelist (`window`, `self`, `location`,
//! `closed`, `frames`, `length`, `top`, `opener`, `parent`,
//! `blur`, `close`, `focus`, `postMessage`) is reachable.
//! `postMessage` is real since M191 (23c): queued on the frame
//! registry, delivered as a task in the target realm.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsProxy;
use boa_engine::object::ObjectInitializer;
use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use crate::bindings::{
    arg_string, define_accessor, get_from_refs, js_bool, js_str, mark_mutated, native_fn, native_fn_id,
    resolve_url_input, store_in_refs, this_node, throw_dom_exception, type_error, wrap_event_with_proto,
    wrap_node, EventState,
};
use crate::runtime::{FrameRegistry, HostState, JsValue, WindowMessage};

/// M200 A200-C2: same-origin for frame access by frame id.
/// `about:blank`/`about:srcdoc` inherit the CREATOR's origin
/// (parent chain), not same-origin with everyone. Two opaque
/// ("null") origins are same-origin only within one tab tree
/// rooted at the same top frame (initial blank document).
pub(crate) fn frames_same_origin(state: &Rc<RefCell<HostState>>, target: u64) -> bool {
    let own = own_frame_id(state);
    if own == target {
        return true;
    }
    // M201 H2: sandboxed without allow-same-origin = opaque
    // origin, same-origin with nobody else (either side).
    if let Some(reg) = registry_of(state) {
        let reg = reg.borrow();
        let opaque = |id: u64| {
            reg.frames
                .get(&id)
                .and_then(|f| f.sandbox)
                .is_some_and(|flags| !flags.allow_same_origin)
        };
        if opaque(own) || opaque(target) {
            return false;
        }
    }
    let a = frame_origin(state, own);
    let b = frame_origin(state, target);
    if a != "null" || b != "null" {
        return a == b;
    }
    // Both opaque: same tab tree?
    let Some(reg) = registry_of(state) else { return true };
    let reg = reg.borrow();
    let root_of = |mut id: u64| loop {
        if id == 0 { return 0; }
        let parent = reg.parent_of(id);
        if parent == id { return id; }
        id = parent;
    };
    root_of(own) == root_of(target)
}

fn registry_of(state: &Rc<RefCell<HostState>>) -> Option<Rc<RefCell<FrameRegistry>>> {
    state.borrow().shared.borrow().frames.clone()
}

fn own_frame_id(state: &Rc<RefCell<HostState>>) -> u64 {
    state.borrow().shared.borrow().frame_id.unwrap_or(0)
}

fn own_url(state: &Rc<RefCell<HostState>>) -> String {
    state
        .borrow()
        .shared
        .borrow()
        .document_url
        .clone()
        .unwrap_or_else(|| "about:blank".to_string())
}

/// Trap data for one WindowProxy: the accessing realm's host
/// state + the target frame id (plain data — the empty `Trace`
/// is sound on the collection-proxy justification).
pub(crate) struct WindowProxyTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub frame_id: u64,
}

unsafe impl Trace for WindowProxyTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for WindowProxyTrapData {}

impl boa_engine::JsData for WindowProxyTrapData {}

fn trap_data(args: &[BoaValue]) -> Result<(Rc<RefCell<HostState>>, u64), BoaError> {
    let target = args
        .first()
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("window proxy trap called without a target"))?;
    let data = target
        .downcast_ref::<WindowProxyTrapData>()
        .ok_or_else(|| type_error("window proxy trap target has no trap data"))?;
    Ok((data.state.clone(), data.frame_id))
}

/// The WindowProxy for `frame_id` in THIS realm, cached in
/// `__veyra_refs` so identity holds (`f.contentWindow ===
/// f.contentWindow`, `window.parent === window.parent`).
pub(crate) fn window_proxy(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    // M182: the own window in the document realm IS the global
    // object — `frame.contentWindow.parent === window` and
    // `window.top === window` must hold by identity, not via a
    // proxy. (Sandbox realms keep the proxy: their global is
    // not the top window.)
    if frame_id == own_frame_id(state) && state.borrow().is_document_realm {
        return Ok(BoaValue::from(ctx.global_object()));
    }
    let key = format!("__frame_window_{frame_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let target = ObjectInitializer::with_native_data_and_proto(
        WindowProxyTrapData {
            state: state.clone(),
            frame_id,
        },
        JsObject::with_object_proto(ctx.intrinsics()),
        ctx,
    )
    .build();
    let proxy = JsProxy::builder(target)
        .get(window_trap_get)
        .set(window_trap_set)
        .has(window_trap_has)
        .own_keys(window_trap_own_keys)
        .get_own_property_descriptor(window_trap_descriptor)
        .delete_property(window_trap_delete)
        .build(ctx)?;
    let obj = JsObject::from(proxy);
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(BoaValue::from(obj))
}

/// Marshal a host `JsValue` from another realm into this realm.
/// Objects do not marshal (Tier 1) and read as `undefined`.
fn marshal(value: JsValue) -> BoaValue {
    match value {
        JsValue::Undefined | JsValue::Object(_) => BoaValue::undefined(),
        JsValue::Null => BoaValue::null(),
        JsValue::Bool(b) => BoaValue::from(b),
        JsValue::Number(n) => BoaValue::from(n),
        JsValue::String(s) => js_str(&s),
        JsValue::BigInt(s) => boa_engine::JsBigInt::from_string_radix(&s, 10)
            .map(BoaValue::from)
            .unwrap_or_else(BoaValue::undefined),
    }
}

/// Evaluate `globalThis[<prop>]` in the target frame's runtime
/// and marshal the primitive result. `None` = no such frame /
/// evaluation failed (reads as `undefined`).
fn forward_get(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    prop: &str,
) -> Option<BoaValue> {
    let registry = registry_of(state)?;
    let (runtime, _, _) = registry.borrow().resolve(frame_id)?;
    // Same-realm forward would re-borrow the running runtime.
    if frame_id == own_frame_id(state) {
        return None;
    }
    let source = format!(
        "globalThis[{}]",
        serde_json::to_string(prop).unwrap_or_else(|_| "\"\"".to_string())
    );
    let out = runtime.borrow_mut().eval(&source, "<frame-proxy>");
    out.ok().map(marshal)
}

fn forward_set(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    prop: &str,
    value: &BoaValue,
    ctx: &mut Context,
) -> bool {
    let Some(registry) = registry_of(state) else {
        return false;
    };
    let resolved = registry.borrow().resolve(frame_id);
    let Some((runtime, _, _)) = resolved else {
        return false;
    };
    if frame_id == own_frame_id(state) {
        return false;
    }
    let literal = if value.is_undefined() {
        "undefined".to_string()
    } else if value.is_null() {
        "null".to_string()
    } else if let Some(b) = value.as_boolean() {
        b.to_string()
    } else if let Some(n) = value.as_number() {
        if n.is_nan() {
            "NaN".to_string()
        } else if n == f64::INFINITY {
            "Infinity".to_string()
        } else if n == f64::NEG_INFINITY {
            "-Infinity".to_string()
        } else {
            n.to_string()
        }
    } else if let Some(s) = value.as_string() {
        serde_json::to_string(&s.to_std_string_escaped())
            .unwrap_or_else(|_| "\"\"".to_string())
    } else {
        // Objects/functions do not marshal across realms (Tier 1).
        return false;
    };
    let _ = ctx;
    let source = format!(
        "globalThis[{}] = {literal}",
        serde_json::to_string(prop).unwrap_or_else(|_| "\"\"".to_string())
    );
    let ok = runtime.borrow_mut().eval(&source, "<frame-proxy>").is_ok();
    ok
}

/// The cross-origin WindowProxy whitelist (HTML §7.2.2): the only
/// properties reachable cross-origin. `postMessage` joined it
/// for real in M191.
const CROSS_ORIGIN_WHITELIST: &[&str] = &[
    "window", "self", "location", "closed", "frames", "length", "top", "opener", "parent",
    "blur", "close", "focus", "postMessage",
];

/// Numeric index from a proxy trap key: Boa delivers array
/// indices as `PropertyKey::Integer`, not strings (M191 —
/// `mid.frames[0]` read `undefined` while `length` was right).
fn trap_index(pkey: &PropertyKey) -> Option<usize> {
    match pkey {
        PropertyKey::Index(i) => Some(i.get() as usize),
        PropertyKey::String(name) => name.to_std_string_escaped().parse().ok(),
        _ => None,
    }
}

fn window_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, frame_id) = trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("window proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(index) = trap_index(&pkey) {
        if let Some(reg) = registry_of(&state) {
            let children = reg.borrow().children_of(frame_id);
            if let Some(child) = children.get(index) {
                return window_proxy(&state, *child, ctx);
            }
        }
        return Ok(BoaValue::undefined());
    }
    let PropertyKey::String(name) = &pkey else {
        return Ok(BoaValue::undefined());
    };
    let name = name.to_std_string_escaped();
    let registry = registry_of(&state);
    let (doc_root, target_url) = match &registry {
        Some(reg) => match reg.borrow().resolve(frame_id) {
            Some((_, root, url)) => (Some(root), url),
            None => (None, String::new()),
        },
        None => (None, String::new()),
    };
    let same_origin = frames_same_origin(&state, frame_id);
    match name.as_str() {
        "window" | "self" | "frames" => window_proxy(&state, frame_id, ctx),
        "parent" => {
            let parent = registry
                .as_ref()
                .map(|reg| reg.borrow().parent_of(frame_id))
                .unwrap_or(0);
            window_proxy(&state, parent, ctx)
        }
        "top" => window_proxy(&state, 0, ctx),
        "opener" => Ok(BoaValue::null()),
        "postMessage" => Ok(BoaValue::from(post_message_fn(&state, frame_id, ctx))),
        "closed" => Ok(js_bool(doc_root.is_none())),
        "length" => {
            let n = registry
                .as_ref()
                .map(|reg| reg.borrow().children_of(frame_id).len())
                .unwrap_or(0);
            Ok(BoaValue::from(n as f64))
        }
        "name" => {
            if !same_origin {
                return Err(throw_dom_exception(
                    ctx,
                    "SecurityError",
                    "Blocked a frame with origin from accessing a cross-origin frame.",
                ));
            }
            let n = registry
                .as_ref()
                .map(|reg| reg.borrow().name_of(frame_id))
                .unwrap_or_default();
            Ok(js_str(&n))
        }
        "document" => {
            if !same_origin {
                return Err(throw_dom_exception(
                    ctx,
                    "SecurityError",
                    "Blocked a frame with origin from accessing a cross-origin frame.",
                ));
            }
            match doc_root {
                Some(root) => Ok(BoaValue::from(wrap_node(&root, ctx, &state))),
                None => Ok(BoaValue::null()),
            }
        }
        "location" => Ok(BoaValue::from(location_proxy(
            &state, frame_id, &target_url, same_origin, ctx,
        )?)),
        "frameElement" => {
            if !same_origin || frame_id == 0 {
                return Ok(BoaValue::null());
            }
            let node = registry.as_ref().and_then(|reg| {
                reg.borrow()
                    .frames
                    .get(&frame_id)
                    .map(|f| f.iframe_node.clone())
            });
            match node {
                Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, &state))),
                None => Ok(BoaValue::null()),
            }
        }
        _ => {
            if !same_origin && !CROSS_ORIGIN_WHITELIST.contains(&name.as_str()) {
                return Err(throw_dom_exception(
                    ctx,
                    "SecurityError",
                    "Blocked a frame with origin from accessing a cross-origin frame.",
                ));
            }
            Ok(forward_get(&state, frame_id, &name).unwrap_or_else(BoaValue::undefined))
        }
    }
}

fn window_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, frame_id) = trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("window proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    let PropertyKey::String(name) = &pkey else {
        return Ok(js_bool(true));
    };
    let name = name.to_std_string_escaped();
    let value = args.get(2).cloned().unwrap_or_default();
    let registry = registry_of(&state);
    let target_url = registry
        .as_ref()
        .and_then(|reg| reg.borrow().resolve(frame_id).map(|(_, _, url)| url))
        .unwrap_or_default();
    let same_origin = frames_same_origin(&state, frame_id);
    if !same_origin {
        // Cross-origin sets are silently ignored (spec: only
        // location navigation is allowed, via location.href).
        return Ok(js_bool(true));
    }
    if name == "name" {
        if let (Some(reg), Some(s)) = (&registry, value.as_string()) {
            if let Some(entry) = reg.borrow_mut().frames.get_mut(&frame_id) {
                entry.name = s.to_std_string_escaped();
            }
        }
        return Ok(js_bool(true));
    }
    Ok(js_bool(forward_set(&state, frame_id, &name, &value, ctx)))
}

fn window_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, frame_id) = trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Ok(js_bool(false));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(index) = trap_index(&pkey) {
        let n = registry_of(&state)
            .map(|reg| reg.borrow().children_of(frame_id).len())
            .unwrap_or(0);
        return Ok(js_bool(index < n));
    }
    let PropertyKey::String(name) = &pkey else {
        return Ok(js_bool(false));
    };
    let name = name.to_std_string_escaped();
    const KNOWN: &[&str] = &[
        "window", "self", "frames", "parent", "top", "opener", "closed", "length", "name",
        "document", "location", "frameElement", "postMessage",
    ];
    if KNOWN.contains(&name.as_str()) {
        return Ok(js_bool(true));
    }
    // M200 A200-M3: no cross-origin existence oracle / getter
    // side effects through the `has` trap.
    if !frames_same_origin(&state, frame_id) {
        return Ok(js_bool(false));
    }
    Ok(js_bool(
        forward_get(&state, frame_id, &name).is_some_and(|v| !v.is_undefined()),
    ))
}

fn window_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    _ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, frame_id) = trap_data(args)?;
    let n = registry_of(&state)
        .map(|reg| reg.borrow().children_of(frame_id).len())
        .unwrap_or(0);
    let keys: Vec<BoaValue> = (0..n)
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
        keys, _ctx,
    )))
}

fn window_trap_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, frame_id) = trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Ok(BoaValue::undefined());
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(index) = trap_index(&pkey) {
        let children = registry_of(&state)
            .map(|reg| reg.borrow().children_of(frame_id))
            .unwrap_or_default();
        if let Some(child) = children.get(index) {
            let value = window_proxy(&state, *child, ctx)?;
            let attr = boa_engine::property::Attribute::ENUMERABLE;
            let desc = ObjectInitializer::new(ctx)
                .property(js_string_key("value"), value, attr)
                .property(js_string_key("writable"), BoaValue::from(false), attr)
                .property(js_string_key("enumerable"), BoaValue::from(true), attr)
                .property(js_string_key("configurable"), BoaValue::from(true), attr)
                .build();
            return Ok(BoaValue::from(desc));
        }
    }
    Ok(BoaValue::undefined())
}

fn js_string_key(s: &str) -> JsString {
    JsString::from(s)
}

fn window_trap_delete(
    _this: &BoaValue,
    _args: &[BoaValue],
    _ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    Ok(js_bool(true))
}

/// A minimal `Location` object for `contentWindow.location`:
/// `href` get (same-origin only), `href` set / `assign` /
/// `replace` queue a frame navigation through the registry's
/// pending list the engine drains (cross-origin set is allowed
/// by spec; the engine performs the navigation).
fn location_proxy(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    target_url: &str,
    same_origin: bool,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let key = format!("__frame_location_{frame_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    let url = target_url.to_string();
    let get = crate::bindings::native_fn_id(ctx, "get href", 0, state, frame_id, move |_this, _args, state, fid, ctx| {
        let registry = registry_of(state);
        let current = registry
            .as_ref()
            .and_then(|reg| reg.borrow().resolve(fid).map(|(_, _, u)| u))
            .unwrap_or_else(|| url.clone());
        if !frames_same_origin(state, fid) {
            return Err(throw_dom_exception(
                ctx,
                "SecurityError",
                "Blocked a frame with origin from accessing a cross-origin frame.",
            ));
        }
        Ok(js_str(&current))
    });
    let set = crate::bindings::native_fn_id(ctx, "set href", 1, state, frame_id, |_this, args, state, fid, ctx| {
        let value = arg_string(args, 0, ctx)?;
        queue_frame_navigation(state, fid, &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(&obj, "href", Some(get), Some(set), ctx)
        .map_err(|e| type_error(&e.message))?;
    let _ = same_origin;
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// Queue a navigation of frame `frame_id` to `url` (resolved
/// against the accessing document). The engine drains
/// `SharedDocState::frame_navigations` in `after_js`.
pub(crate) fn queue_frame_navigation(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    url: &str,
) {
    let resolved = resolve_url_input(url, None, state)
        .map(|u| u.to_href())
        .unwrap_or_else(|| url.to_string());
    // M203 A200-H7: coalesce per frame — a pending
    // navigation for this frame is replaced by the latest
    // assignment, and the queue is capped overall.
    let shared = state.borrow().shared.clone();
    {
        let shared = shared.borrow();
        let mut queue = shared.frame_navigations.borrow_mut();
        if let Some(slot) = queue.iter_mut().find(|(id, _)| *id == frame_id) {
            slot.1 = resolved;
        } else if queue.len() < crate::runtime::MAX_PENDING_NAVIGATIONS * 8 {
            queue.push((frame_id, resolved));
        }
    }
    mark_mutated(state);
}

/// Install `HTMLIFrameElement` members (M179): `src` / `srcdoc` /
/// `name` reflect their content attributes (`src` resolves to an
/// absolute URL on read, the `img.src` shape; setting either
/// marks the document mutated so the engine's frame sync
/// navigates the child), `contentWindow` / `contentDocument`
/// resolve through the frame registry (`contentDocument` is
/// `null` cross-origin; both are `null` before the engine has
/// created the context — e.g. a detached iframe).
pub(crate) fn install_iframe_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    install_frame_like_members(proto, ctx, state, true)
}

/// Install `HTMLFrameElement` members (M182): same `src` /
/// `name` / `contentWindow` / `contentDocument` as iframe
/// (no `srcdoc` — not in the frame IDL), plus plain reflection
/// for `scrolling` / `frameBorder` / `longDesc` / `noResize` /
/// `marginHeight` / `marginWidth` (behavior beyond reflection
/// is out of Tier 1).
pub(crate) fn install_frame_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    install_frame_like_members(proto, ctx, state, false)?;
    for (attr, prop) in [
        ("scrolling", "scrolling"),
        ("frameborder", "frameBorder"),
        ("longdesc", "longDesc"),
        ("marginheight", "marginHeight"),
        ("marginwidth", "marginWidth"),
    ] {
        install_reflection(proto, ctx, state, attr, prop)?;
    }
    // noResize is a boolean reflection.
    let get = native_fn(ctx, "get noResize", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let present = node.borrow().get_attribute("noresize").is_some();
        Ok(js_bool(present))
    });
    let set = native_fn(ctx, "set noResize", 1, state, |this, args, _state, _ctx| {
        let node = this_node(this)?;
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if value {
            node.borrow_mut().set_attribute("noresize", "");
        } else {
            node.borrow_mut().remove_attribute("noresize");
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "noResize", Some(get), Some(set), ctx)?;
    Ok(())
}

/// Install `HTMLFrameSetElement` members (M182): `cols` /
/// `rows` reflect their content attributes (default `""`).
pub(crate) fn install_frameset_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    install_reflection(proto, ctx, state, "cols", "cols")?;
    install_reflection(proto, ctx, state, "rows", "rows")
}

fn install_reflection(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    attr: &'static str,
    prop: &str,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let value = node
            .borrow()
            .get_attribute(attr)
            .map(|s| s.to_string())
            .unwrap_or_default();
        Ok(js_str(&value))
    });
    let set = native_fn(ctx, &format!("set {prop}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute(attr, &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

fn install_frame_like_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    with_srcdoc: bool,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, "get src", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(src) = node.borrow().get_attribute("src").map(|s| s.to_string()) else {
            return Ok(js_str(""));
        };
        if src.is_empty() {
            return Ok(js_str(""));
        }
        match resolve_url_input(&src, None, state) {
            Some(url) => Ok(js_str(&url.to_href())),
            None => Ok(js_str(&src)),
        }
    });
    let set = native_fn(ctx, "set src", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("src", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "src", Some(get), Some(set), ctx)?;

    let reflected: &[&str] = if with_srcdoc {
        &["srcdoc", "name", "sandbox", "allow"]
    } else {
        &["name"]
    };
    for &attr in reflected {
        let get = native_fn(ctx, &format!("get {attr}"), 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let value = node
                .borrow()
                .get_attribute(attr)
                .map(|s| s.to_string())
                .unwrap_or_default();
            Ok(js_str(&value))
        });
        let set = native_fn(ctx, &format!("set {attr}"), 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(attr, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, attr, Some(get), Some(set), ctx)?;
    }

    let get = native_fn(ctx, "get contentWindow", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let ptr = Rc::as_ptr(&node) as *const () as usize;
        let frame_id = registry_of(state)
            .and_then(|reg| reg.borrow().by_node.get(&ptr).copied());
        match frame_id {
            Some(id) => window_proxy(state, id, ctx),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "contentWindow", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get contentDocument", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let ptr = Rc::as_ptr(&node) as *const () as usize;
        let entry = registry_of(state).and_then(|reg| {
            let reg = reg.borrow();
            let id = reg.by_node.get(&ptr).copied()?;
            reg.frames
                .get(&id)
                .map(|f| (id, f.doc_root.clone(), f.url.clone()))
        });
        match entry {
            Some((fid, root, _url)) => {
                if frames_same_origin(state, fid) {
                    Ok(BoaValue::from(wrap_node(&root, ctx, state)))
                } else {
                    Ok(BoaValue::null())
                }
            }
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "contentDocument", Some(get), None, ctx)?;
    Ok(())
}

/// Install the window frame members on the global object (M179):
/// `parent` / `top` (WindowProxy objects; the top window's parent
/// and top are itself), `frames` (the window itself), `length`
/// (child frame count), `frameElement` (the iframe element in
/// the parent document, `null` at top level / cross-origin), and
/// `name` (the frame's name; setting it renames the frame).
pub(crate) fn install_window_frame_members(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), crate::runtime::JsError> {
    let get = native_fn(ctx, "get parent", 0, state, |_this, _args, state, ctx| {
        let own = own_frame_id(state);
        if own == 0 {
            return Ok(BoaValue::from(ctx.global_object()));
        }
        let parent = registry_of(state)
            .map(|reg| reg.borrow().parent_of(own))
            .unwrap_or(0);
        window_proxy(state, parent, ctx)
    });
    define_accessor(global, "parent", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get top", 0, state, |_this, _args, state, ctx| {
        if own_frame_id(state) == 0 {
            return Ok(BoaValue::from(ctx.global_object()));
        }
        window_proxy(state, 0, ctx)
    });
    define_accessor(global, "top", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get frames", 0, state, |_this, _args, _state, ctx| {
        Ok(BoaValue::from(ctx.global_object()))
    });
    define_accessor(global, "frames", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get length", 0, state, |_this, _args, state, _ctx| {
        let own = own_frame_id(state);
        let n = registry_of(state)
            .map(|reg| reg.borrow().children_of(own).len())
            .unwrap_or(0);
        Ok(BoaValue::from(n as f64))
    });
    define_accessor(global, "length", Some(get), None, ctx)?;

    // Indexed child windows (`window[0]`): the global is not
    // a proxy, so install accessors for the first 32 indices
    // (cap recorded in the evaluation doc).
    for index in 0..32u64 {
        let get = native_fn_id(
            ctx,
            &format!("get {index}"),
            0,
            state,
            index,
            |_this, _args, state, index, ctx| {
                let Some(registry) = registry_of(state) else {
                    return Ok(BoaValue::undefined());
                };
                let children = registry.borrow().children_of(own_frame_id(state));
                match children.get(index as usize) {
                    Some(child_id) => {
                        Ok(BoaValue::from(window_proxy(state, *child_id, ctx)?))
                    }
                    None => Ok(BoaValue::undefined()),
                }
            },
        );
        define_accessor(global, &index.to_string(), Some(get), None, ctx)?;
    }

    let get = native_fn(ctx, "get frameElement", 0, state, |_this, _args, state, ctx| {
        let own = own_frame_id(state);
        if own == 0 {
            return Ok(BoaValue::null());
        }
        let entry = registry_of(state).and_then(|reg| {
            let reg = reg.borrow();
            let frame = reg.frames.get(&own)?;
            Some((frame.iframe_node.clone(), frame.parent.unwrap_or(0)))
        });
        match entry {
            Some((node, parent_id)) => {
                if frames_same_origin(state, parent_id) {
                    Ok(BoaValue::from(wrap_node(&node, ctx, state)))
                } else {
                    Ok(BoaValue::null())
                }
            }
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(global, "frameElement", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get name", 0, state, |_this, _args, state, _ctx| {
        let own = own_frame_id(state);
        // M217: a popup's name lives in the cross-tab
        // registry (named target / opener reads); the frame
        // registry name is the fallback for child frames.
        if own == 0 {
            if let (Some(registry), Some(wid)) = (windows_of(state), own_window_id(state)) {
                if let Some(entry) = registry.borrow().get(wid) {
                    if !entry.name.is_empty() {
                        return Ok(js_str(&entry.name));
                    }
                }
            }
        }
        let n = registry_of(state)
            .map(|reg| reg.borrow().name_of(own))
            .unwrap_or_default();
        Ok(js_str(&n))
    });
    let set = native_fn(ctx, "set name", 1, state, |_this, args, state, ctx| {
        let value = arg_string(args, 0, ctx)?;
        let own = own_frame_id(state);
        if own == 0 {
            if let (Some(registry), Some(wid)) = (windows_of(state), own_window_id(state)) {
                if let Some(entry) = registry.borrow_mut().get_mut(wid) {
                    entry.name = value.clone();
                }
            }
        }
        if let Some(reg) = registry_of(state) {
            if let Some(entry) = reg.borrow_mut().frames.get_mut(&own) {
                entry.name = value;
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(global, "name", Some(get), Some(set), ctx)?;

    // M191: `window.postMessage` on the own window (the
    // WindowProxy trap answers the same for other frames).
    let post = native_fn(ctx, "postMessage", 2, state, |_this, args, state, ctx| {
        do_post_message(state, own_frame_id(state), args, ctx)
    });
    global
        .set(boa_engine::js_string!("postMessage"), post, false, ctx)
        .map_err(|e| crate::runtime::boa_error_to_js(&e, None))?;

    // M217: `window.opener` — the cross-tab proxy of the
    // opener window, `null` for ordinary tabs, `noopener`
    // popups, and child frames (opener belongs to the top
    // browsing context). Assigning `null` severs it (the
    // common `window.opener = null` hardening idiom).
    let get = native_fn(ctx, "get opener", 0, state, |_this, _args, state, ctx| {
        if own_frame_id(state) != 0 {
            return Ok(BoaValue::null());
        }
        let opener = own_window_id(state)
            .and_then(|wid| tab_entry(state, wid))
            .and_then(|entry| entry.opener);
        match opener {
            Some(opener) => tab_window_proxy(state, opener, ctx),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set opener", 1, state, |_this, args, state, _ctx| {
        if args.first().is_some_and(|v| v.is_null()) {
            if let (Some(registry), Some(wid)) = (windows_of(state), own_window_id(state)) {
                if let Some(entry) = registry.borrow_mut().get_mut(wid) {
                    entry.opener = None;
                }
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(global, "opener", Some(get), Some(set), ctx)?;

    // M217: `window.closed` (own window: false while script
    // runs in it; the entry flips at close drain).
    let get = native_fn(ctx, "get closed", 0, state, |_this, _args, state, _ctx| {
        let closed = own_window_id(state)
            .and_then(|wid| tab_entry(state, wid))
            .is_some_and(|entry| entry.closed);
        Ok(js_bool(closed))
    });
    define_accessor(global, "closed", Some(get), None, ctx)?;

    // M217: `window.close()` — script-closable only (opened
    // by script, i.e. has an opener, or history length 1);
    // otherwise a no-op, like a browser refusing to close a
    // user-opened tab. Child frames cannot close the tab.
    let close = native_fn(ctx, "close", 0, state, |_this, _args, state, _ctx| {
        if own_frame_id(state) == 0 {
            if let Some(wid) = own_window_id(state) {
                let script_closable = tab_entry(state, wid)
                    .is_some_and(|entry| entry.opener.is_some())
                    || state.borrow().shared.borrow().history_length.get() <= 1;
                if script_closable {
                    close_tab_window(state, wid);
                }
            }
        }
        Ok(BoaValue::undefined())
    });
    global
        .set(boa_engine::js_string!("close"), close, false, ctx)
        .map_err(|e| crate::runtime::boa_error_to_js(&e, None))?;

    // M217: `window.focus()` / `blur()` on the own window —
    // focus queues the engine switch-to-tab request, blur is
    // a no-op.
    let focus = native_fn(ctx, "focus", 0, state, |_this, _args, state, _ctx| {
        if let (Some(registry), Some(wid)) = (windows_of(state), own_window_id(state)) {
            registry.borrow_mut().queue_request(WindowRequest::Focus(wid));
        }
        Ok(BoaValue::undefined())
    });
    global
        .set(boa_engine::js_string!("focus"), focus, false, ctx)
        .map_err(|e| crate::runtime::boa_error_to_js(&e, None))?;
    let blur = native_fn(ctx, "blur", 0, state, |_this, _args, _state, _ctx| {
        Ok(BoaValue::undefined())
    });
    global
        .set(boa_engine::js_string!("blur"), blur, false, ctx)
        .map_err(|e| crate::runtime::boa_error_to_js(&e, None))?;
    Ok(())
}

/// The URL of the document `node` belongs to (M179):
/// `document.URL` / `documentURI` must answer for a
/// `contentDocument` wrapper minted in the parent realm, so
/// resolve through the frame registry first (top document or
/// a frame document), falling back to this realm's own
/// document URL.
pub(crate) fn document_url_for(
    state: &Rc<RefCell<HostState>>,
    node: &veyra_dom::NodeRef,
) -> String {
    let shared = state.borrow().shared.clone();
    let registry = shared.borrow().frames.clone();
    if let Some(registry) = registry {
        let registry = registry.borrow();
        let ptr = Rc::as_ptr(node) as usize;
        if let Some(root) = &registry.top_doc_root {
            if Rc::as_ptr(root) as usize == ptr {
                return registry.top_url.clone();
            }
        }
        for entry in registry.frames.values() {
            if Rc::as_ptr(&entry.doc_root) as usize == ptr {
                return entry.url.clone();
            }
        }
    }
    let url = shared.borrow().document_url.clone();
    url.unwrap_or_else(|| "about:blank".to_string())
}

// ---------------------------------------------------------------------------
// window.postMessage (M191, chain item 23c)
// ---------------------------------------------------------------------------

/// Serialized origin of a document URL: `scheme://host[:port]`
/// for http/https/ws/wss, `"null"` (opaque) for everything else.
fn serialized_origin(url: &str) -> String {
    match veyra_core::parse_url(url) {
        Ok(parsed)
            if matches!(parsed.scheme.as_str(), "http" | "https" | "ws" | "wss")
                && !parsed.host.is_empty() =>
        {
            parsed.serialize_origin()
        }
        _ => "null".to_string(),
    }
}

/// Serialized origin of frame `frame_id`'s document.
/// `about:blank` / `about:srcdoc` inherit the creator's origin:
/// walk the parent chain until a real URL (or the top window).
fn frame_origin(state: &Rc<RefCell<HostState>>, frame_id: u64) -> String {
    let Some(registry) = registry_of(state) else {
        return serialized_origin(&own_url(state));
    };
    let registry = registry.borrow();
    // M201 H2: opaque sandboxed origin serializes "null".
    if registry
        .frames
        .get(&frame_id)
        .and_then(|f| f.sandbox)
        .is_some_and(|flags| !flags.allow_same_origin)
    {
        return "null".to_string();
    }
    let mut current = frame_id;
    loop {
        let url = match registry.resolve(current) {
            Some((_, _, url)) => url,
            None => return "null".to_string(),
        };
        if url != "about:blank" && url != "about:srcdoc" {
            return serialized_origin(&url);
        }
        if current == 0 {
            return "null".to_string();
        }
        current = registry.parent_of(current);
    }
}

/// The `postMessage` function for a WindowProxy target, cached
/// in `__veyra_refs` so identity holds across reads.
fn post_message_fn(
    state: &Rc<RefCell<HostState>>,
    frame_id: u64,
    ctx: &mut Context,
) -> boa_engine::object::builtins::JsFunction {
    let key = format!("__frame_postmessage_{frame_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(func) = boa_engine::object::builtins::JsFunction::from_object(obj) {
            return func;
        }
    }
    let func = native_fn_id(ctx, "postMessage", 2, state, frame_id, |_this, args, state, target, ctx| {
        do_post_message(state, target, args, ctx)
    });
    store_in_refs(state, &key, BoaValue::from(func.clone()), ctx);
    func
}

/// `window.postMessage(message, targetOrigin[, transfer])` /
/// `postMessage(message, {targetOrigin[, transfer]})` (HTML
/// §7.2.2): clone the payload (the shared structured-clone
/// subset — function/symbol/bigint/cyclic throw
/// `DataCloneError`), validate `targetOrigin` (`"*"` any, `"/"`
/// sender origin, otherwise a URL whose origin must equal the
/// target's; mismatch drops silently, unparseable throws
/// `SyntaxError`, missing throws `TypeError`), and QUEUE the
/// delivery on the tab's frame registry — the target realm's
/// tick dispatches it as a task, never synchronously here.
/// Transfer lists (M193): MessagePorts detach and
/// materialize as `event.ports` in the target realm;
/// ArrayBuffers neuter.
fn do_post_message(
    state: &Rc<RefCell<HostState>>,
    target_frame: u64,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(message) = args.first() else {
        return Err(type_error("postMessage requires a message argument"));
    };
    let mut transfer: Option<BoaValue> = None;
    let target_origin = match args.get(1) {
        None => {
            return Err(type_error(
                "postMessage requires a targetOrigin argument",
            ))
        }
        Some(value) if value.is_string() => {
            transfer = args.get(2).cloned();
            value
                .as_string()
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default()
        }
        Some(value) => match value.as_object() {
            Some(options) => {
                let origin = options.get(boa_engine::js_string!("targetOrigin"), ctx)?;
                if origin.is_undefined() {
                    return Err(type_error(
                        "postMessage options require a targetOrigin member",
                    ));
                }
                let list = options.get(boa_engine::js_string!("transfer"), ctx)?;
                if !list.is_undefined() {
                    transfer = Some(list);
                }
                origin.to_string(ctx)?.to_std_string_lossy()
            }
            None => {
                return Err(type_error(
                    "postMessage targetOrigin must be a string or options object",
                ))
            }
        },
    };
    let sender_frame = own_frame_id(state);
    let sender_origin = frame_origin(state, sender_frame);
    let target_origin_of_frame = frame_origin(state, target_frame);
    let allowed = if target_origin == "*" {
        true
    } else if target_origin == "/" {
        sender_origin == target_origin_of_frame
    } else {
        match veyra_core::parse_url(&target_origin) {
            Ok(parsed) => serialized_origin(&parsed.to_href()) == target_origin_of_frame,
            Err(_) => {
                return Err(throw_dom_exception(
                    ctx,
                    "SyntaxError",
                    "Invalid target origin in postMessage",
                ))
            }
        }
    };
    // Clone BEFORE the drop check outcome matters observably:
    // spec clones first, so an uncloneable payload throws even
    // when the origin check would drop the message.
    let data = crate::indexed_db_bindings::clone_js_value(message, ctx)?;
    // M193: transfer list — ports detach here and materialize
    // in the target realm; ArrayBuffers neuter. On an origin
    // mismatch the message drops and transferred ports are
    // lost with it (already detached — spec serialize-then-
    // check order).
    let ports = crate::message_channel_bindings::extract_transfer(
        state,
        ctx,
        transfer.as_ref(),
        true,
    )?;
    if !allowed {
        return Ok(BoaValue::undefined());
    }
    if let Some(registry) = registry_of(state) {
        registry.borrow_mut().pending_messages.push_back(WindowMessage {
            target_frame,
            source_frame: sender_frame,
            origin: sender_origin,
            data,
            ports,
        });
    }
    Ok(BoaValue::undefined())
}

/// Dispatch one queued `postMessage` delivery in the target
/// realm (called from `BoaRuntime::tick`): a trusted
/// `MessageEvent` (`data` materialized fresh in this realm,
/// `origin` the sender's serialized origin, `source` the
/// sender's WindowProxy IN THIS REALM so identity checks hold,
/// `lastEventId` `""`, `ports` `[]`) at the window — both
/// `addEventListener('message')` and `window.onmessage` run
/// through the standard window walk.
pub(crate) fn dispatch_window_message(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    message: &WindowMessage,
) {
    let Ok(data) = crate::indexed_db_bindings::idb_value_to_boa(&message.data, ctx) else {
        return;
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        "message".to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let proto = get_from_refs(state, "__message_event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    let event_obj = wrap_event_with_proto(event_state.clone(), &proto, ctx);
    let source = window_proxy(state, message.source_frame, ctx)
        .unwrap_or_else(|_| BoaValue::null());
    let _ = event_obj.set(boa_engine::js_string!("data"), data, false, ctx);
    let _ = event_obj.set(
        boa_engine::js_string!("origin"),
        js_str(&message.origin),
        false,
        ctx,
    );
    let _ = event_obj.set(boa_engine::js_string!("source"), source, false, ctx);
    let _ = event_obj.set(
        boa_engine::js_string!("lastEventId"),
        js_str(""),
        false,
        ctx,
    );
    let ports = crate::message_channel_bindings::materialize_ports(state, ctx, &message.ports);
    let _ = event_obj.set(
        boa_engine::js_string!("ports"),
        BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
            ports, ctx,
        )),
        false,
        ctx,
    );
    crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
}

// ---------------------------------------------------------------------------
// Cross-tab WindowProxy, whitelist tier (M217, candidate E)
// ---------------------------------------------------------------------------

use crate::window_registry::{TabWindowMessage, WindowEntry, WindowRegistry, WindowRequest};

fn windows_of(state: &Rc<RefCell<HostState>>) -> Option<Rc<RefCell<WindowRegistry>>> {
    state.borrow().shared.borrow().windows.clone()
}

fn own_window_id(state: &Rc<RefCell<HostState>>) -> Option<u64> {
    state.borrow().shared.borrow().window_id
}

/// Effective origin of a popup URL: `about:blank` inherits
/// the creator's origin (the frame rule), everything else
/// serializes from the URL itself.
fn popup_origin(url: &str, creator_origin: &str) -> String {
    if url == "about:blank" {
        creator_origin.to_string()
    } else {
        serialized_origin(url)
    }
}

/// Same-origin between the accessing realm and a tab-window
/// entry, for whitelist members that are origin-gated
/// (`name`, `location.href` get). Opaque origins are never
/// same-origin across tabs (an `about:blank` popup carries
/// its creator's real origin in the entry, so the common
/// case still answers true).
fn tab_same_origin(state: &Rc<RefCell<HostState>>, entry: &WindowEntry) -> bool {
    entry.origin != "null" && entry.origin == frame_origin(state, own_frame_id(state))
}

fn security_error(ctx: &mut Context) -> BoaError {
    throw_dom_exception(
        ctx,
        "SecurityError",
        "Blocked a frame with origin from accessing a cross-origin frame.",
    )
}

/// Parse the `window.open` features string for the two
/// opener-severing tokens (M217): `noopener` / `noreferrer`
/// (the latter implies the former), bare or `=yes/true/1`;
/// `=no/false/0` explicitly keeps the opener. Every other
/// feature (size, position, `popup`) is accepted and ignored
/// — this engine has no popup window geometry to honour.
fn features_noopener(features: Option<&str>) -> bool {
    let Some(features) = features else { return false };
    let mut noopener = false;
    for token in features.split([',', ' ', '\t']) {
        let token = token.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        let (key, value) = match token.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (token.as_str(), None),
        };
        if key == "noopener" || key == "noreferrer" {
            noopener = !matches!(value, Some("no" | "false" | "0"));
        }
    }
    noopener
}

/// `window.open(url?, target?, features?)` (M214 queue +
/// M217 return value): `_self`/`_parent`/`_top` queue the
/// navigation and return that context's proxy; `_blank` /
/// named mint (or reuse, for a live named context) a
/// cross-tab registry entry, queue the popup with its id so
/// the engine drain binds the same entry, and return its
/// whitelist WindowProxy — or `null` when `noopener` severs
/// the opener (spec), the URL cannot resolve, sandbox
/// `allow-popups` is missing, or there is no registry (bare
/// runtime: the navigation still queues, honestly proxyless).
pub(crate) fn window_open(
    state: &Rc<RefCell<HostState>>,
    url: Option<&str>,
    target: Option<&str>,
    features: Option<&str>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let target = target
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("_blank");
    let Some(resolved) = crate::form::resolve_popup_url(state, url) else {
        return Ok(BoaValue::null());
    };
    if matches!(target, "_self" | "_parent" | "_top") {
        crate::form::queue_window_open(state, &resolved, Some(target), None, false);
        let own = own_frame_id(state);
        let frame_id = match target {
            "_self" => own,
            "_parent" => registry_of(state)
                .map(|reg| reg.borrow().parent_of(own))
                .unwrap_or(0),
            _ => 0,
        };
        return window_proxy(state, frame_id, ctx);
    }
    // Sandbox: a popup without allow-popups is blocked
    // (the frame drain enforces the same at queue drain;
    // answering null here is the observable half).
    let sandboxed_no_popups = state
        .borrow()
        .shared
        .borrow()
        .sandbox
        .is_some_and(|flags| !flags.allow_popups);
    if sandboxed_no_popups {
        return Ok(BoaValue::null());
    }
    let noopener = features_noopener(features);
    let Some(registry) = windows_of(state) else {
        crate::form::queue_window_open(state, &resolved, Some(target), None, noopener);
        return Ok(BoaValue::null());
    };
    let own_window = own_window_id(state);
    let context_id = state.borrow().shared.borrow().browser_context_id.clone();
    let creator_origin = frame_origin(state, own_frame_id(state));
    let named = if target.starts_with('_') {
        None
    } else {
        Some(target.to_string())
    };
    let window_id = {
        let mut registry = registry.borrow_mut();
        let reused = named
            .as_deref()
            .and_then(|name| registry.find_named(context_id.as_deref(), name));
        match reused {
            Some(id) => {
                if let Some(entry) = registry.get_mut(id) {
                    entry.opener = if noopener { None } else { own_window };
                    if resolved != "about:blank" {
                        entry.url = resolved.clone();
                        entry.origin = popup_origin(&resolved, &creator_origin);
                    }
                }
                id
            }
            None => registry.mint(WindowEntry {
                tab_id: None,
                context_id: context_id.clone(),
                name: named.clone().unwrap_or_default(),
                url: resolved.clone(),
                origin: popup_origin(&resolved, &creator_origin),
                closed: false,
                opener: if noopener { None } else { own_window },
            }),
        }
    };
    crate::form::queue_window_open(
        state,
        &resolved,
        Some(target),
        Some(window_id),
        noopener,
    );
    if noopener {
        return Ok(BoaValue::null());
    }
    tab_window_proxy(state, window_id, ctx)
}

/// Trap data for one cross-tab WindowProxy: accessing realm
/// state + registry window id (plain data, empty `Trace`).
pub(crate) struct TabWindowTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub window_id: u64,
}

unsafe impl Trace for TabWindowTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for TabWindowTrapData {}

impl boa_engine::JsData for TabWindowTrapData {}

fn tab_trap_data(args: &[BoaValue]) -> Result<(Rc<RefCell<HostState>>, u64), BoaError> {
    let target = args
        .first()
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("tab window proxy trap called without a target"))?;
    let data = target
        .downcast_ref::<TabWindowTrapData>()
        .ok_or_else(|| type_error("tab window proxy trap target has no trap data"))?;
    Ok((data.state.clone(), data.window_id))
}

/// The cross-tab WindowProxy for `window_id` in THIS realm,
/// cached in `__veyra_refs` so identity holds
/// (`window.open(...) === event.source` in the opener,
/// `window.opener === event.source` in the popup).
pub(crate) fn tab_window_proxy(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    // Own tab in its top document realm IS the global.
    if Some(window_id) == own_window_id(state)
        && own_frame_id(state) == 0
        && state.borrow().is_document_realm
    {
        return Ok(BoaValue::from(ctx.global_object()));
    }
    let key = format!("__tab_window_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let target = ObjectInitializer::with_native_data_and_proto(
        TabWindowTrapData {
            state: state.clone(),
            window_id,
        },
        JsObject::with_object_proto(ctx.intrinsics()),
        ctx,
    )
    .build();
    let proxy = JsProxy::builder(target)
        .get(tab_window_trap_get)
        .set(tab_window_trap_set)
        .has(tab_window_trap_has)
        .own_keys(tab_window_trap_own_keys)
        .get_own_property_descriptor(tab_window_trap_descriptor)
        .delete_property(window_trap_delete)
        .build(ctx)?;
    let obj = JsObject::from(proxy);
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(BoaValue::from(obj))
}

fn tab_entry(state: &Rc<RefCell<HostState>>, window_id: u64) -> Option<WindowEntry> {
    windows_of(state)?.borrow().get(window_id).cloned()
}

const TAB_WHITELIST: &[&str] = &[
    "window", "self", "frames", "parent", "top", "opener", "closed", "length", "name",
    "location", "frameElement", "postMessage", "close", "focus", "blur",
];

fn tab_window_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, window_id) = tab_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("tab window proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if trap_index(&pkey).is_some() {
        // Child-frame indexing across tabs is not modelled
        // (length answers 0 in this tier).
        return Ok(BoaValue::undefined());
    }
    let PropertyKey::String(name) = &pkey else {
        return Ok(BoaValue::undefined());
    };
    let name = name.to_std_string_escaped();
    let entry = tab_entry(&state, window_id);
    match name.as_str() {
        "window" | "self" | "frames" | "parent" | "top" => {
            tab_window_proxy(&state, window_id, ctx)
        }
        "opener" => match entry.and_then(|e| e.opener) {
            Some(opener) => tab_window_proxy(&state, opener, ctx),
            None => Ok(BoaValue::null()),
        },
        "closed" => Ok(js_bool(entry.is_none_or(|e| e.closed))),
        "length" => Ok(BoaValue::from(0.0)),
        "frameElement" => Ok(BoaValue::null()),
        "name" => {
            let Some(entry) = entry else {
                return Ok(js_str(""));
            };
            if !tab_same_origin(&state, &entry) {
                return Err(security_error(ctx));
            }
            Ok(js_str(&entry.name))
        }
        "location" => Ok(BoaValue::from(tab_location_proxy(&state, window_id, ctx)?)),
        "postMessage" => Ok(BoaValue::from(tab_post_message_fn(&state, window_id, ctx))),
        "close" => Ok(BoaValue::from(tab_close_fn(&state, window_id, ctx))),
        "focus" => Ok(BoaValue::from(tab_focus_fn(&state, window_id, ctx))),
        "blur" => Ok(BoaValue::from(tab_blur_fn(&state, window_id, ctx))),
        // Whitelist tier: `document` and every non-whitelist
        // member throw, same-origin included — same-origin
        // document access is the separate tier that must not
        // weaken context isolation (recorded in the eval).
        _ => Err(security_error(ctx)),
    }
}

fn tab_window_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (state, window_id) = tab_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("tab window proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    let PropertyKey::String(name) = &pkey else {
        return Ok(js_bool(true));
    };
    let name = name.to_std_string_escaped();
    let value = args.get(2).cloned().unwrap_or_default();
    match name.as_str() {
        "location" => {
            let url = value.to_string(ctx)?.to_std_string_lossy();
            queue_tab_navigation(&state, window_id, &url);
            Ok(js_bool(true))
        }
        "name" => {
            if let Some(entry) = tab_entry(&state, window_id) {
                if tab_same_origin(&state, &entry) {
                    if let (Some(registry), Some(s)) = (windows_of(&state), value.as_string()) {
                        if let Some(entry) = registry.borrow_mut().get_mut(window_id) {
                            entry.name = s.to_std_string_escaped();
                        }
                    }
                }
            }
            Ok(js_bool(true))
        }
        "opener" => {
            if value.is_null() {
                if let Some(registry) = windows_of(&state) {
                    if let Some(entry) = registry.borrow_mut().get_mut(window_id) {
                        entry.opener = None;
                    }
                }
            }
            Ok(js_bool(true))
        }
        _ => Err(security_error(ctx)),
    }
}

fn tab_window_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_state, _window_id) = tab_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Ok(js_bool(false));
    };
    let pkey = key.to_property_key(ctx)?;
    let PropertyKey::String(name) = &pkey else {
        return Ok(js_bool(false));
    };
    Ok(js_bool(TAB_WHITELIST.contains(&name.to_std_string_escaped().as_str())))
}

fn tab_window_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let _ = tab_trap_data(args)?;
    Ok(BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
        Vec::<BoaValue>::new(),
        ctx,
    )))
}

fn tab_window_trap_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    _ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let _ = tab_trap_data(args)?;
    Ok(BoaValue::undefined())
}

/// Queue a navigation of the popup tab (engine drain:
/// switch, navigate, switch back). Resolved against the
/// accessing document like `contentWindow.location` sets.
fn queue_tab_navigation(state: &Rc<RefCell<HostState>>, window_id: u64, url: &str) {
    let resolved = resolve_url_input(url, None, state)
        .map(|u| u.to_href())
        .unwrap_or_else(|| url.to_string());
    if let Some(registry) = windows_of(state) {
        let mut registry = registry.borrow_mut();
        if let Some(entry) = registry.get_mut(window_id) {
            if entry.closed {
                return;
            }
            entry.url = resolved.clone();
            entry.origin = serialized_origin(&resolved);
        }
        registry.queue_request(WindowRequest::Navigate(window_id, resolved));
    }
    mark_mutated(state);
}

/// Minimal `Location` for a cross-tab proxy: `href` get
/// (same-origin only), `href` set / `assign` / `replace`
/// queue the popup navigation (cross-origin set allowed by
/// spec; the engine performs it).
fn tab_location_proxy(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let key = format!("__tab_window_location_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    let get = native_fn_id(ctx, "get href", 0, state, window_id, |_this, _args, state, wid, ctx| {
        let entry = tab_entry(state, wid);
        match entry {
            Some(entry) if tab_same_origin(state, &entry) => Ok(js_str(&entry.url)),
            _ => Err(security_error(ctx)),
        }
    });
    let set = native_fn_id(ctx, "set href", 1, state, window_id, |_this, args, state, wid, ctx| {
        let value = arg_string(args, 0, ctx)?;
        queue_tab_navigation(state, wid, &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(&obj, "href", Some(get), Some(set), ctx)
        .map_err(|e| type_error(&e.message))?;
    for method in ["assign", "replace"] {
        let func = native_fn_id(ctx, method, 1, state, window_id, |_this, args, state, wid, ctx| {
            let value = arg_string(args, 0, ctx)?;
            queue_tab_navigation(state, wid, &value);
            Ok(BoaValue::undefined())
        });
        obj.set(js_string_key(method), func, false, ctx)
            .map_err(|_| type_error("cannot define location method"))?;
    }
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

fn tab_post_message_fn(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> boa_engine::object::builtins::JsFunction {
    let key = format!("__tab_window_postmessage_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(func) = boa_engine::object::builtins::JsFunction::from_object(obj) {
            return func;
        }
    }
    let func = native_fn_id(ctx, "postMessage", 2, state, window_id, |_this, args, state, target, ctx| {
        do_tab_post_message(state, target, args, ctx)
    });
    store_in_refs(state, &key, BoaValue::from(func.clone()), ctx);
    func
}

fn tab_close_fn(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> boa_engine::object::builtins::JsFunction {
    let key = format!("__tab_window_close_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(func) = boa_engine::object::builtins::JsFunction::from_object(obj) {
            return func;
        }
    }
    let func = native_fn_id(ctx, "close", 0, state, window_id, |_this, _args, state, wid, _ctx| {
        close_tab_window(state, wid);
        Ok(BoaValue::undefined())
    });
    store_in_refs(state, &key, BoaValue::from(func.clone()), ctx);
    func
}

/// `w.close()`: `closed` flips synchronously (spec-observable
/// in the same task); the tab itself closes at the engine
/// drain.
pub(crate) fn close_tab_window(state: &Rc<RefCell<HostState>>, window_id: u64) {
    if let Some(registry) = windows_of(state) {
        let mut registry = registry.borrow_mut();
        if let Some(entry) = registry.get_mut(window_id) {
            if entry.closed {
                return;
            }
            entry.closed = true;
        } else {
            return;
        }
        registry.queue_request(WindowRequest::Close(window_id));
    }
    mark_mutated(state);
}

fn tab_focus_fn(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> boa_engine::object::builtins::JsFunction {
    let key = format!("__tab_window_focus_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(func) = boa_engine::object::builtins::JsFunction::from_object(obj) {
            return func;
        }
    }
    let func = native_fn_id(ctx, "focus", 0, state, window_id, |_this, _args, state, wid, _ctx| {
        if let Some(registry) = windows_of(state) {
            registry.borrow_mut().queue_request(WindowRequest::Focus(wid));
        }
        Ok(BoaValue::undefined())
    });
    store_in_refs(state, &key, BoaValue::from(func.clone()), ctx);
    func
}

fn tab_blur_fn(
    state: &Rc<RefCell<HostState>>,
    window_id: u64,
    ctx: &mut Context,
) -> boa_engine::object::builtins::JsFunction {
    let key = format!("__tab_window_blur_{window_id}");
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if let Some(func) = boa_engine::object::builtins::JsFunction::from_object(obj) {
            return func;
        }
    }
    // blur() on another window is a no-op in every engine
    // that matters (focus cannot be surrendered remotely).
    let func = native_fn_id(ctx, "blur", 0, state, window_id, |_this, _args, _state, _wid, _ctx| {
        Ok(BoaValue::undefined())
    });
    store_in_refs(state, &key, BoaValue::from(func.clone()), ctx);
    func
}

/// Cross-tab `postMessage`: same validation/clone contract
/// as the frame path (`do_post_message`), queued on the
/// window registry for the target tab's tick. Transferred
/// ports detach here; materializing them in another tab is
/// not modelled (port state is per-tab — recorded).
fn do_tab_post_message(
    state: &Rc<RefCell<HostState>>,
    target_window: u64,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(message) = args.first() else {
        return Err(type_error("postMessage requires a message argument"));
    };
    let mut transfer: Option<BoaValue> = None;
    let target_origin = match args.get(1) {
        None => {
            return Err(type_error(
                "postMessage requires a targetOrigin argument",
            ))
        }
        Some(value) if value.is_string() => {
            transfer = args.get(2).cloned();
            value
                .as_string()
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default()
        }
        Some(value) => match value.as_object() {
            Some(options) => {
                let origin = options.get(boa_engine::js_string!("targetOrigin"), ctx)?;
                if origin.is_undefined() {
                    return Err(type_error(
                        "postMessage options require a targetOrigin member",
                    ));
                }
                let list = options.get(boa_engine::js_string!("transfer"), ctx)?;
                if !list.is_undefined() {
                    transfer = Some(list);
                }
                origin.to_string(ctx)?.to_std_string_lossy()
            }
            None => {
                return Err(type_error(
                    "postMessage targetOrigin must be a string or options object",
                ))
            }
        },
    };
    let sender_origin = frame_origin(state, own_frame_id(state));
    let target_origin_of_window = tab_entry(state, target_window)
        .map(|e| e.origin)
        .unwrap_or_else(|| "null".to_string());
    let allowed = if target_origin == "*" {
        true
    } else if target_origin == "/" {
        sender_origin == target_origin_of_window
    } else {
        match veyra_core::parse_url(&target_origin) {
            Ok(parsed) => serialized_origin(&parsed.to_href()) == target_origin_of_window,
            Err(_) => {
                return Err(throw_dom_exception(
                    ctx,
                    "SyntaxError",
                    "Invalid target origin in postMessage",
                ))
            }
        }
    };
    let data = crate::indexed_db_bindings::clone_js_value(message, ctx)?;
    let ports = crate::message_channel_bindings::extract_transfer(
        state,
        ctx,
        transfer.as_ref(),
        true,
    )?;
    if !allowed {
        return Ok(BoaValue::undefined());
    }
    let Some(source_window) = own_window_id(state) else {
        return Ok(BoaValue::undefined());
    };
    if let Some(registry) = windows_of(state) {
        registry.borrow_mut().queue_message(TabWindowMessage {
            target_window,
            source_window,
            origin: sender_origin,
            data,
            ports,
        });
    }
    Ok(BoaValue::undefined())
}

/// Dispatch one queued cross-tab `postMessage` in the target
/// tab's top realm (called from `BoaRuntime::tick`): trusted
/// `MessageEvent`, `source` the sender's cross-tab proxy IN
/// THIS REALM (identity with `window.opener` / the stored
/// `window.open` return holds through the refs cache).
pub(crate) fn dispatch_tab_window_message(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    message: &TabWindowMessage,
) {
    let Ok(data) = crate::indexed_db_bindings::idb_value_to_boa(&message.data, ctx) else {
        return;
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        "message".to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let proto = get_from_refs(state, "__message_event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    let event_obj = wrap_event_with_proto(event_state.clone(), &proto, ctx);
    let source = tab_window_proxy(state, message.source_window, ctx)
        .unwrap_or_else(|_| BoaValue::null());
    let _ = event_obj.set(boa_engine::js_string!("data"), data, false, ctx);
    let _ = event_obj.set(
        boa_engine::js_string!("origin"),
        js_str(&message.origin),
        false,
        ctx,
    );
    let _ = event_obj.set(boa_engine::js_string!("source"), source, false, ctx);
    let _ = event_obj.set(
        boa_engine::js_string!("lastEventId"),
        js_str(""),
        false,
        ctx,
    );
    let ports = crate::message_channel_bindings::materialize_ports(state, ctx, &message.ports);
    let _ = event_obj.set(
        boa_engine::js_string!("ports"),
        BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
            ports, ctx,
        )),
        false,
        ctx,
    );
    crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
}
