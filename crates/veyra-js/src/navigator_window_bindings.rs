//! Navigator batch + window globals / console / performance
//! (M234, audit M231 tier-1 #7+#8): the surfaces standard
//! scripts touch first for feature detection.
//!
//! Honesty rules (the M134/M172 pattern): every value is
//! either measured from the host/engine, a spec legacy
//! constant, or an explicitly documented default. Hardware
//! APIs with no backing (share/canShare, getBattery,
//! mediaDevices, serviceWorker, bluetooth/usb/
//! serial/hid/xr/gpu, wakeLock, credentials, keyboard,
//! getGamepads, requestMIDIAccess, …) stay ABSENT — a
//! script feature-detecting them gets `undefined`, never a
//! fake implementation. (`navigator.geolocation` landed
//! in M250: override coordinates or an honest error,
//! never fabricated.)
//!
//! Notable semantics:
//! - `language`/`languages` come from `LC_ALL`/`LANG`
//!   (`id_ID.UTF-8` → `id-ID`); with no locale in the
//!   environment the engine default is `en-US`.
//! - `appVersion` is `""` (spec getter: the UA does not
//!   start with `Mozilla/5.0 (` — the M172 worker rule).
//! - `sendBeacon` is a real POST through the fetch hook
//!   (synchronous under the hood, like `fetch`'s sync path);
//!   cross-origin beacons with a non-simple content type
//!   are refused (`false`) instead of bypassing CORS.
//! - `alert`/`confirm`/`prompt`/`print`: there is no dialog
//!   UI and no automation dialog interception yet, so the
//!   dialogs are immediately dismissed — the headless
//!   auto-dismiss semantics (`confirm` → `false`,
//!   `prompt` → `null`). Recorded remainder: Playwright
//!   `page.on('dialog')` does not fire.
//! - `connection` values are unmeasured defaults
//!   (`4g`/`10`/`50` online, `0`/`0` offline); only
//!   `saveData: false` and the offline flip are real.
//! - `storage.estimate` counts web-storage bytes for the
//!   origin against the real 5 MiB store cap; IndexedDB /
//!   cache usage is not counted (remainder).
//! - Web Locks are per-realm (cross-tab locking is a
//!   remainder); `requestIdleCallback` fires at the next
//!   engine tick (the idle point), honoring `timeout` only
//!   for the `didTimeout` flag.
//! - `screen` is the viewport (there is one screen: the
//!   viewport — the runtime's existing truth), so
//!   `outerWidth/Height` equal the inner size.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::Node;

use crate::bindings::{
    arg_string, call_listener_callback, call_stored_callback_thrown, define_accessor, define_data,
    deferred_promise, delete_from_refs,
    get_from_refs, js_bool, js_str, native_fn, next_ref_id, parse_listener_options,
    promise_resolve, reject_deferred, reject_dom_exception, resolve_deferred, resolve_url_input,
    set_method, set_to_string_tag, store_in_refs, this_event_state, this_is_constructed,
    throw_dom_exception, type_error, wrap_node, NodeData,
};
use crate::message_channel_bindings::PortListeners;
use crate::runtime::{
    boa_error_to_js, ConsoleEntry, ConsoleLevel, HostState, JsError, ListenerEntry, LockRequest,
    PerfEntry, PerfObserverState,
};
use crate::storage::{origin_of, StorageKind, MAX_STORAGE_BYTES_PER_ORIGIN};
use crate::CredentialsMode;

// ---------------------------------------------------------------------------
// Plain EventTarget (also the base for PermissionStatus /
// NetworkInformation / ScreenOrientation / VisualViewport)
// ---------------------------------------------------------------------------

/// JS projection of a plain `EventTarget`: an id (for the
/// event `target` refs lookup) plus this realm's listeners.
pub(crate) struct EventTargetData {
    pub id: u64,
    pub listeners: Rc<RefCell<PortListeners>>,
}

unsafe impl Trace for EventTargetData {
    custom_trace!(this, _mark, {});
}
impl Finalize for EventTargetData {}
impl JsData for EventTargetData {}

fn this_event_target(
    this: &BoaValue,
) -> Result<(JsObject, u64, Rc<RefCell<PortListeners>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-EventTarget object"));
    };
    let found = obj
        .downcast_ref::<EventTargetData>()
        .map(|data| (data.id, data.listeners.clone()));
    match found {
        Some((id, listeners)) => Ok((obj, id, listeners)),
        None => Err(type_error("method called on a non-EventTarget object")),
    }
}

/// M242 brand delegation: `EventTarget.prototype` methods
/// called with a Node or window receiver (the chain now
/// makes every node an EventTarget) delegate to that
/// receiver's own listener registration — the same storage
/// `el.addEventListener` uses — instead of throwing on the
/// plain-EventTarget brand check. A fake receiver (neither
/// EventTargetData, NodeData, nor the global) still throws
/// TypeError via `this_event_target`. Returns `Some(result)`
/// when delegated.
fn delegate_event_target_method(
    this: &BoaValue,
    name: &str,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Option<Result<BoaValue, BoaError>> {
    let obj = this.as_object()?;
    if obj.downcast_ref::<EventTargetData>().is_some() {
        return None;
    }
    let is_node = obj.downcast_ref::<NodeData>().is_some();
    let is_global = JsObject::equals(&obj, &ctx.global_object());
    if !is_node && !is_global {
        return None;
    }
    // Node: the method on Node.prototype. Window: its own
    // method on the global object.
    let holder = if is_node {
        get_from_refs(state, "__node_proto", ctx).and_then(|v| v.as_object())?
    } else {
        ctx.global_object()
    };
    let method = holder
        .get(boa_engine::JsString::from(name), ctx)
        .ok()?
        .as_object()
        .and_then(JsFunction::from_object)?;
    Some(method.call(this, args, ctx))
}

fn et_add_listener(
    state: &Rc<RefCell<HostState>>,
    listeners: &Rc<RefCell<PortListeners>>,
    event_type: &str,
    callback: &JsObject,
    capture: bool,
    once: bool,
    passive: bool,
    abort_signal: Option<Rc<RefCell<crate::runtime::AbortSignalState>>>,
    ctx: &mut Context,
) {
    let existing: Vec<ListenerEntry> = listeners
        .borrow()
        .listeners
        .get(event_type)
        .cloned()
        .unwrap_or_default();
    for entry in &existing {
        if entry.capture != capture {
            continue;
        }
        if let Some(stored) =
            get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx).and_then(|v| v.as_object())
        {
            if JsObject::equals(&stored, callback) {
                return;
            }
        }
    }
    let ref_id = next_ref_id(state);
    store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback.clone()), ctx);
    listeners
        .borrow_mut()
        .listeners
        .entry(event_type.to_string())
        .or_default()
        .push(ListenerEntry { ref_id, capture, once, passive, abort_signal });
}

fn et_remove_listener(
    state: &Rc<RefCell<HostState>>,
    listeners: &Rc<RefCell<PortListeners>>,
    event_type: &str,
    callback: &JsObject,
    capture: bool,
    ctx: &mut Context,
) {
    let candidates: Vec<ListenerEntry> = listeners
        .borrow()
        .listeners
        .get(event_type)
        .cloned()
        .unwrap_or_default();
    let mut to_remove: Vec<u64> = Vec::new();
    for entry in &candidates {
        if entry.capture != capture {
            continue;
        }
        if let Some(stored) =
            get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx).and_then(|v| v.as_object())
        {
            if JsObject::equals(&stored, callback) {
                to_remove.push(entry.ref_id);
            }
        }
    }
    if !to_remove.is_empty() {
        if let Some(entries) = listeners.borrow_mut().listeners.get_mut(event_type) {
            entries.retain(|e| !to_remove.contains(&e.ref_id));
        }
        for id in &to_remove {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
}

/// The shared `EventTarget.prototype` (M234). Node/window
/// dispatch keeps its own path; this proto serves plain
/// `new EventTarget()` instances and the small singleton
/// objects that chain to it (permission status, connection,
/// screen orientation, visual viewport).
pub(crate) fn event_target_proto(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<JsObject, JsError> {
    if let Some(p) = get_from_refs(state, "__event_target_proto", ctx).and_then(|v| v.as_object()) {
        return Ok(p);
    }
    let proto = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&proto, "EventTarget", ctx);
    set_method(&proto, ctx, state, "addEventListener", 2, |this, args, state, ctx| {
        if let Some(r) = delegate_event_target_method(this, "addEventListener", args, state, ctx) { return r; }
        let (_obj, _id, listeners) = this_event_target(this)?;
        let event_type = arg_string(args, 0, ctx)?;
        // WebIDL: a null callback is a no-op; an object with
        // `handleEvent` is supported by storing the object
        // and calling its method at dispatch (see below).
        let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let (capture, once, passive, abort_signal) = parse_listener_options(args.get(2), ctx)?;
        if abort_signal.as_ref().is_some_and(|s| s.borrow().aborted) {
            return Ok(BoaValue::undefined());
        }
        et_add_listener(state, &listeners, &event_type, &callback, capture, once, passive, abort_signal, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "removeEventListener", 2, |this, args, state, ctx| {
        if let Some(r) = delegate_event_target_method(this, "removeEventListener", args, state, ctx) { return r; }
        let (_obj, _id, listeners) = this_event_target(this)?;
        let event_type = arg_string(args, 0, ctx)?;
        let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
        et_remove_listener(state, &listeners, &event_type, &callback, capture, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "dispatchEvent", 1, |this, args, state, ctx| {
        if let Some(r) = delegate_event_target_method(this, "dispatchEvent", args, state, ctx) { return r; }
        let (obj, id, listeners) = this_event_target(this)?;
        let Some(arg) = args.first() else {
            return Err(type_error("dispatchEvent requires an Event argument"));
        };
        let event_state = this_event_state(arg)?;
        if event_state.borrow().dispatching {
            return Err(throw_dom_exception(
                ctx,
                "InvalidStateError",
                "The event is already being dispatched.",
            ));
        }
        let event_obj = arg.as_object().unwrap_or_else(|| obj.clone());
        let ok = dispatch_to_event_target(ctx, state, &obj, id, &listeners, &event_state, &event_obj);
        Ok(BoaValue::from(ok))
    });
    store_in_refs(state, "__event_target_proto", BoaValue::from(proto.clone()), ctx);
    Ok(proto)
}

/// Dispatch one event to a plain EventTarget's listeners
/// (the MQL dispatch shape; `handleEvent` objects supported).
fn dispatch_to_event_target(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    obj: &JsObject,
    id: u64,
    listeners: &Rc<RefCell<PortListeners>>,
    event_state: &Rc<RefCell<crate::bindings::EventState>>,
    event_obj: &JsObject,
) -> bool {
    {
        let mut es = event_state.borrow_mut();
        es.target_event_target_id = Some(id);
        es.current_target_event_target_id = Some(id);
        es.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = listeners
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let mut once_fired: Vec<u64> = Vec::new();
    for entry in &entries {
        let Some(callback) =
            get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx).and_then(|v| v.as_object())
        else {
            continue;
        };
        if entry.once {
            once_fired.push(entry.ref_id);
        }
        let result = if JsFunction::from_object(callback.clone()).is_some() {
            call_listener_callback(
                ctx,
                state,
                entry,
                event_state,
                &BoaValue::from(obj.clone()),
                &[BoaValue::from(event_obj.clone())],
            )
            .map(|_| ())
        } else {
            // EventListener object: call `handleEvent(event)`
            // with `this` = the object.
            match callback.get(js_string!("handleEvent"), ctx) {
                Ok(method) => match method.as_object().and_then(JsFunction::from_object) {
                    Some(func) => func
                        .call(
                            &BoaValue::from(callback.clone()),
                            &[BoaValue::from(event_obj.clone())],
                            ctx,
                        )
                        .map(|_| ())
                        .map_err(|e| {
                            (
                                JsError::new(e.to_string()),
                                e.into_opaque(ctx).ok(),
                            )
                        }),
                    None => Ok(()),
                },
                Err(_) => Ok(()),
            }
        };
        if let Err((err, thrown)) = result {
            crate::events::record_and_report_callback_error(ctx, state, err, thrown);
        }
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
    }
    if !once_fired.is_empty() {
        if let Some(list) = listeners.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for ref_id in &once_fired {
            delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
        }
    }
    {
        let mut es = event_state.borrow_mut();
        es.current_target_event_target_id = None;
        es.end_target_dispatch();
    }
    !(event_state.borrow().cancelable && event_state.borrow().default_prevented)
}

/// Build one plain EventTarget-shaped object chaining to
/// `proto` (the EventTarget proto or a sub-proto over it),
/// registered in refs under `__event_target_<id>` so event
/// `target` resolves. Returns the object and its listeners.
fn build_event_target_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> (JsObject, Rc<RefCell<PortListeners>>) {
    let id = next_ref_id(state);
    let listeners = Rc::new(RefCell::new(PortListeners::default()));
    let obj = ObjectInitializer::with_native_data_and_proto(
        EventTargetData { id, listeners: listeners.clone() },
        proto.clone(),
        ctx,
    )
    .build();
    store_in_refs(state, &format!("__event_target_{id}"), BoaValue::from(obj.clone()), ctx);
    (obj, listeners)
}

/// A sub-prototype over the EventTarget proto with a
/// toStringTag (PermissionStatus, NetworkInformation, …).
fn event_target_sub_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tag: &str,
) -> Result<JsObject, JsError> {
    let base = event_target_proto(ctx, state)?;
    let proto = JsObject::from_proto_and_data(Some(base), ());
    set_to_string_tag(&proto, tag, ctx);
    Ok(proto)
}

// ---------------------------------------------------------------------------
// navigator batch
// ---------------------------------------------------------------------------

/// Engine locale from the environment (`LC_ALL` then
/// `LANG`): `id_ID.UTF-8` → `id-ID`, `en_US` → `en-US`,
/// `C`/`POSIX`/unset → the engine default `en-US`.
pub(crate) fn engine_language() -> String {
    for var in ["LC_ALL", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            let base = value.split(['.', '@']).next().unwrap_or("").trim();
            if base.is_empty() || base == "C" || base == "POSIX" {
                continue;
            }
            let mut parts = base.splitn(2, '_');
            let lang = parts.next().unwrap_or("").to_ascii_lowercase();
            if lang.len() < 2 || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
                continue;
            }
            return match parts.next() {
                Some(region) if !region.is_empty() => {
                    format!("{lang}-{}", region.to_ascii_uppercase())
                }
                _ => lang,
            };
        }
    }
    "en-US".to_string()
}

fn nav_getter(
    nav: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    f: impl Fn(&Rc<RefCell<HostState>>, &mut Context) -> Result<BoaValue, BoaError> + 'static,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, ctx| {
        f(state, ctx)
    });
    define_accessor(nav, name, Some(get), None, ctx)
}

/// Empty `PluginArray` / `MimeTypeArray` (no plugins exist;
/// length 0, `item`/`namedItem` → null, `refresh` no-op on
/// plugins). Honest empty, not a fake plugin list.
fn build_empty_plugin_array(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tag: &str,
    with_refresh: bool,
) -> Result<JsObject, JsError> {
    let obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&obj, tag, ctx);
    let get = native_fn(ctx, "get length", 0, state, |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(0.0))
    });
    define_accessor(&obj, "length", Some(get), None, ctx)?;
    set_method(&obj, ctx, state, "item", 1, |_this, _args, _state, _ctx| {
        Ok(BoaValue::null())
    });
    set_method(&obj, ctx, state, "namedItem", 1, |_this, _args, _state, _ctx| {
        Ok(BoaValue::null())
    });
    if with_refresh {
        set_method(&obj, ctx, state, "refresh", 0, |_this, _args, _state, _ctx| {
            Ok(BoaValue::undefined())
        });
    }
    Ok(obj)
}

/// `navigator.sendBeacon(url, data?)`: a real POST through
/// the fetch hook. Returns `false` when the URL does not
/// parse, the body exceeds the 64 KiB beacon cap, no fetch
/// hook is installed, or a cross-origin beacon carries a
/// non-simple content type (that would need a CORS
/// preflight — refusing beats bypassing CORS). Credentials
/// are same-origin (documented deviation from the spec's
/// `include`).
fn send_beacon(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(url_arg) = args.first() else {
        return Err(type_error(
            "Failed to execute 'sendBeacon' on 'Navigator': 1 argument required, but only 0 present.",
        ));
    };
    let raw = url_arg.to_string(ctx)?.to_std_string_lossy();
    let Some(url) = resolve_url_input(&raw, None, state) else {
        return Ok(js_bool(false));
    };
    let href = url.to_href();
    if !(href.starts_with("http://") || href.starts_with("https://")) {
        return Ok(js_bool(false));
    }
    let body = match args.get(1) {
        None => None,
        Some(value) => crate::shared_body::extract_request_body(value, ctx, state)?,
    };
    let (bytes, content_type) = match body {
        Some((bytes, content_type)) => (Some(bytes), content_type),
        None => (None, None),
    };
    if bytes.as_ref().is_some_and(|b| b.len() > 64 * 1024) {
        return Ok(js_bool(false));
    }
    // Cross-origin + non-simple content type needs a CORS
    // preflight the beacon path does not run: refuse.
    let doc_url = state.borrow().shared.borrow().document_url.clone();
    let same_origin = match (doc_url.as_deref().and_then(origin_of), origin_of(&href)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !same_origin {
        let simple = match content_type.as_deref() {
            None => true,
            Some(ct) => {
                let essence = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                matches!(
                    essence.as_str(),
                    "text/plain" | "application/x-www-form-urlencoded" | "multipart/form-data"
                )
            }
        };
        if !simple {
            return Ok(js_bool(false));
        }
    }
    let hook = state.borrow().shared.borrow().fetch_hook.clone();
    let Some(hook) = hook else {
        return Ok(js_bool(false));
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    crate::shared_body::apply_default_content_type(
        &mut headers,
        bytes.as_deref(),
        content_type,
        "content-type",
    );
    match hook(
        &href,
        "POST",
        &headers,
        bytes.as_deref(),
        CredentialsMode::SameOrigin,
    ) {
        Ok(_) => Ok(js_bool(true)),
        Err(_) => Ok(js_bool(false)),
    }
}

/// `navigator.connection` (NetworkInformation): unmeasured
/// defaults, real offline flip. Singleton per realm.
fn build_connection(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__connection", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let proto = event_target_sub_proto(ctx, state, "NetworkInformation")?;
    let (obj, _listeners) = build_event_target_object(ctx, state, &proto);
    nav_getter(&obj, ctx, state, "effectiveType", |_state, _ctx| {
        Ok(js_str("4g"))
    })?;
    nav_getter(&obj, ctx, state, "downlink", |state, _ctx| {
        let offline = state.borrow().shared.borrow().offline.get();
        Ok(BoaValue::from(if offline { 0.0 } else { 10.0 }))
    })?;
    nav_getter(&obj, ctx, state, "rtt", |state, _ctx| {
        let offline = state.borrow().shared.borrow().offline.get();
        Ok(BoaValue::from(if offline { 0.0 } else { 50.0 }))
    })?;
    nav_getter(&obj, ctx, state, "saveData", |_state, _ctx| {
        Ok(js_bool(false))
    })?;
    // `onchange` slot: stored, never fired yet (the offline
    // toggle does not notify connection — remainder).
    let get = native_fn(ctx, "get onchange", 0, state, |_this, _args, state, ctx| {
        Ok(get_from_refs(state, "__connection_onchange", ctx).unwrap_or_else(BoaValue::null))
    });
    let set = native_fn(ctx, "set onchange", 1, state, |_this, args, state, ctx| {
        match args.first() {
            Some(value) if value.as_object().is_some() => {
                store_in_refs(state, "__connection_onchange", value.clone(), ctx);
            }
            _ => delete_from_refs(state, "__connection_onchange", ctx),
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&obj, "onchange", Some(get), Some(set), ctx)?;
    store_in_refs(state, "__connection", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// `navigator.storage` (StorageManager): `estimate` counts
/// web-storage bytes for the origin against the real store
/// cap; `persist`/`persisted` are honestly `false`.
fn build_storage_manager(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__storage_manager", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&obj, "StorageManager", ctx);
    set_method(&obj, ctx, state, "estimate", 0, |_this, _args, state, ctx| {
        let (hook, doc_url) = {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            (shared.storage_hook.clone(), shared.document_url.clone())
        };
        let mut usage = 0usize;
        if let (Some(hook), Some(origin)) = (hook, doc_url.as_deref().and_then(origin_of)) {
            for kind in [StorageKind::Local, StorageKind::Session] {
                usage += hook(kind, &origin).borrow().bytes();
            }
        }
        let out = ObjectInitializer::new(ctx).build();
        let _ = out.set(js_string!("usage"), BoaValue::from(usage as f64), false, ctx);
        let _ = out.set(
            js_string!("quota"),
            BoaValue::from(MAX_STORAGE_BYTES_PER_ORIGIN as f64),
            false,
            ctx,
        );
        promise_resolve(ctx, BoaValue::from(out))
    });
    set_method(&obj, ctx, state, "persist", 0, |_this, _args, _state, ctx| {
        promise_resolve(ctx, js_bool(false))
    });
    set_method(&obj, ctx, state, "persisted", 0, |_this, _args, _state, ctx| {
        promise_resolve(ctx, js_bool(false))
    });
    store_in_refs(state, "__storage_manager", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// `navigator.permissions.query({name})`: clipboard names
/// reflect automation grants (`granted`) or `prompt`;
/// capabilities Veyra does not have are `denied`; unknown
/// names reject `TypeError` (Chrome shape).
fn permissions_query(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(desc) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error(
            "Failed to execute 'query' on 'Permissions': parameter 1 is not of type 'PermissionDescriptor'.",
        ));
    };
    let name = desc
        .get(js_string!("name"), ctx)
        .ok()
        .and_then(|v| v.to_string(ctx).ok())
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default();
    // M245: an explicit state set via BiDi
    // `permissions.setPermission` wins over the defaults.
    let explicit: Option<String> = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        let origin = shared
            .document_url
            .as_deref()
            .and_then(origin_of);
        shared
            .clipboard
            .as_ref()
            .and_then(|store| {
                store
                    .borrow()
                    .permission_state(&name, origin.as_deref())
                    .map(|s| s.to_string())
            })
    };
    let state_owned: String;
    let state_str: &str = if let Some(explicit) = explicit {
        state_owned = explicit;
        &state_owned
    } else { match name.as_str() {
        "clipboard-read" | "clipboard-write" => {
            let (store, doc_url) = {
                let borrowed = state.borrow();
                let shared = borrowed.shared.borrow();
                (shared.clipboard.clone(), shared.document_url.clone())
            };
            let origin = doc_url.as_deref().and_then(origin_of);
            let granted = store
                .map(|store| store.borrow().has_grant(&name, origin.as_deref()))
                .unwrap_or(false);
            if granted {
                "granted"
            } else {
                "prompt"
            }
        }
        // M250: geolocation with a coordinates override is
        // granted; without one there is no provider (denied,
        // like the other no-backing capabilities below).
        "geolocation" => {
            let over = state
                .borrow()
                .shared
                .borrow()
                .geolocation_override
                .borrow()
                .clone();
            match over {
                Some(crate::runtime::GeolocationOverride::Coordinates { .. }) => "granted",
                Some(crate::runtime::GeolocationOverride::PositionUnavailable) => "prompt",
                None => "denied",
            }
        }
        // No backing capability: honestly denied.
        "notifications" | "camera" | "microphone" | "persistent-storage"
        | "screen-wake-lock" | "midi" | "background-sync" | "ambient-light-sensor"
        | "accelerometer" | "gyroscope" | "magnetometer" | "payment-handler" => "denied",
        _ => {
            let err = BoaError::from_native(
                boa_engine::JsNativeError::typ()
                    .with_message(format!("'{name}' is not a valid permission name")),
            );
            let value = err.into_opaque(ctx)?;
            return crate::bindings::promise_reject(ctx, value);
        }
    } };
    let proto = event_target_sub_proto(ctx, state, "PermissionStatus")
        .map_err(|e| type_error(e.message))?;
    let (obj, _listeners) = build_event_target_object(ctx, state, &proto);
    let _ = obj.set(js_string!("name"), js_str(&name), false, ctx);
    let _ = obj.set(js_string!("state"), js_str(state_str), false, ctx);
    let _ = obj.set(js_string!("onchange"), BoaValue::null(), false, ctx);
    promise_resolve(ctx, BoaValue::from(obj))
}

/// M245: the dialog message argument as a string.
fn dialog_message(args: &[BoaValue], ctx: &mut Context) -> String {
    match args.first() {
        Some(v) if !v.is_undefined() => {
            v.to_string(ctx).map(|s| s.to_std_string_lossy()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// M245: consult the prompt hook without holding any
/// RefCell borrow across the (possibly blocking) call.
fn run_prompt_hook(
    state: &Rc<RefCell<HostState>>,
    kind: &str,
    message: &str,
    default: Option<&str>,
) -> Option<(bool, Option<String>)> {
    let hook = state.borrow().shared.borrow().prompt_hook.clone()?;
    hook(kind, message, default)
}

fn build_permissions(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__permissions", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&obj, "Permissions", ctx);
    set_method(&obj, ctx, state, "query", 1, |_this, args, state, ctx| {
        permissions_query(args, state, ctx)
    });
    store_in_refs(state, "__permissions", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

// --- Web Locks (per-realm) ---

/// Can `candidate` (already queued) be granted now?
/// Held-empty grants only the queue front (or a shared
/// candidate behind shared requests — a queued exclusive
/// blocks later shared grants, FIFO fairness). Shared
/// candidates may join shared holders when no exclusive
/// request is queued ahead of them.
fn lock_can_grant(
    state: &Rc<RefCell<HostState>>,
    name: &str,
    mode: &str,
    candidate: u64,
) -> bool {
    let borrowed = state.borrow();
    match borrowed.locks.get(name) {
        None => true,
        Some(entry) => {
            // Requests queued ahead of the candidate.
            let ahead: Vec<u64> = entry
                .queue
                .iter()
                .take_while(|id| **id != candidate)
                .copied()
                .collect();
            let ahead_exclusive = ahead.iter().any(|id| {
                borrowed
                    .lock_requests
                    .get(id)
                    .is_some_and(|req| req.mode == "exclusive")
            });
            if entry.held.is_empty() {
                if ahead.is_empty() {
                    true
                } else {
                    mode == "shared" && !ahead_exclusive
                }
            } else if mode == "shared" {
                entry.held.iter().all(|(_, m)| m == "shared") && !ahead_exclusive
            } else {
                false
            }
        }
    }
}

/// Grant every queued request that can now run, in FIFO
/// order. Granted callbacks run synchronously here (the
/// lock is held until the callback's result settles).
fn locks_pump(ctx: &mut Context, state: &Rc<RefCell<HostState>>, name: &str) {
    loop {
        let next: Option<u64> = {
            let borrowed = state.borrow();
            let Some(entry) = borrowed.locks.get(name) else {
                return;
            };
            let Some(front) = entry.queue.front().copied() else {
                return;
            };
            let Some(req) = borrowed.lock_requests.get(&front) else {
                return;
            };
            if lock_can_grant(state, name, &req.mode.clone(), front) {
                Some(front)
            } else {
                None
            }
        };
        let Some(request_id) = next else {
            return;
        };
        // Dequeue + mark held before running the callback:
        // the callback may itself request locks.
        let (mode, callback_ref, deferred_id) = {
            let mut borrowed = state.borrow_mut();
            if let Some(entry) = borrowed.locks.get_mut(name) {
                entry.queue.retain(|id| *id != request_id);
            }
            let Some(req) = borrowed.lock_requests.get(&request_id) else {
                continue;
            };
            let triple = (req.mode.clone(), req.callback_ref, req.deferred_id);
            if let Some(entry) = borrowed.locks.get_mut(name) {
                entry.held.push((request_id, triple.0.clone()));
            }
            triple
        };
        run_lock_callback(ctx, state, request_id, name, &mode, callback_ref, deferred_id);
        // A shared grant may let the next shared request in
        // immediately; an exclusive grant stops the loop via
        // lock_can_grant on the next iteration.
        let held_exclusive = state
            .borrow()
            .locks
            .get(name)
            .is_some_and(|e| e.held.iter().any(|(_, m)| m == "exclusive"));
        if held_exclusive {
            return;
        }
    }
}

fn run_lock_callback(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    request_id: u64,
    name: &str,
    mode: &str,
    callback_ref: u64,
    deferred_id: u64,
) {
    let lock_obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&lock_obj, "Lock", ctx);
    let _ = lock_obj.set(js_string!("name"), js_str(name), false, ctx);
    let _ = lock_obj.set(js_string!("mode"), js_str(mode), false, ctx);
    let callback = get_from_refs(state, &format!("__cb_{callback_ref}"), ctx)
        .and_then(|v| v.as_object())
        .and_then(JsFunction::from_object);
    let Some(callback) = callback else {
        finish_lock(ctx, state, request_id, deferred_id, Err(BoaValue::undefined()));
        return;
    };
    match callback.call(&BoaValue::undefined(), &[BoaValue::from(lock_obj)], ctx) {
        Ok(value) => {
            // Thenable? Attach settle handlers carrying the
            // request id; otherwise finish now.
            let then = value
                .as_object()
                .and_then(|obj| obj.get(js_string!("then"), ctx).ok())
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object);
            match then {
                Some(then_fn) => {
                    let on_ok = crate::bindings::make_native_id(
                        state,
                        request_id,
                        |_this, args, state, request_id, ctx| {
                            let value = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                            settle_lock(ctx, state, request_id, Ok(value));
                            Ok(BoaValue::undefined())
                        },
                    );
                    let on_err = crate::bindings::make_native_id(
                        state,
                        request_id,
                        |_this, args, state, request_id, ctx| {
                            let value = args.first().cloned().unwrap_or_else(BoaValue::undefined);
                            settle_lock(ctx, state, request_id, Err(value));
                            Ok(BoaValue::undefined())
                        },
                    );
                    let on_ok = FunctionObjectBuilder::new(ctx.realm(), on_ok)
                        .name("")
                        .length(1)
                        .build();
                    let on_err = FunctionObjectBuilder::new(ctx.realm(), on_err)
                        .name("")
                        .length(1)
                        .build();
                    let this = value.clone();
                    if then_fn
                        .call(&this, &[BoaValue::from(on_ok), BoaValue::from(on_err)], ctx)
                        .is_err()
                    {
                        settle_lock(ctx, state, request_id, Ok(BoaValue::undefined()));
                    }
                }
                None => finish_lock(ctx, state, request_id, deferred_id, Ok(value)),
            }
        }
        Err(err) => {
            let thrown = err.into_opaque(ctx).unwrap_or_else(|_| BoaValue::undefined());
            finish_lock(ctx, state, request_id, deferred_id, Err(thrown));
        }
    }
}

/// Settle a granted lock whose callback returned a thenable.
fn settle_lock(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    request_id: u64,
    result: Result<BoaValue, BoaValue>,
) {
    let deferred_id = state
        .borrow()
        .lock_requests
        .get(&request_id)
        .map(|req| req.deferred_id);
    if let Some(deferred_id) = deferred_id {
        finish_lock(ctx, state, request_id, deferred_id, result);
    }
}

/// Release the lock, settle the request promise, pump the
/// queue.
fn finish_lock(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    request_id: u64,
    deferred_id: u64,
    result: Result<BoaValue, BoaValue>,
) {
    let (name, callback_ref) = {
        let mut borrowed = state.borrow_mut();
        let req = borrowed.lock_requests.remove(&request_id);
        if let Some(req) = &req {
            if let Some(entry) = borrowed.locks.get_mut(&req.name) {
                entry.held.retain(|(id, _)| *id != request_id);
            }
        }
        match req {
            Some(req) => (Some(req.name), Some(req.callback_ref)),
            None => (None, None),
        }
    };
    if let Some(callback_ref) = callback_ref {
        delete_from_refs(state, &format!("__cb_{callback_ref}"), ctx);
    }
    match result {
        Ok(value) => resolve_deferred(ctx, state, deferred_id, value),
        Err(value) => reject_deferred(ctx, state, deferred_id, value),
    }
    if let Some(name) = name {
        locks_pump(ctx, state, &name);
    }
}

fn locks_request(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(name_arg) = args.first() else {
        return Err(type_error(
            "Failed to execute 'request' on 'LockManager': 2 arguments required, but only 0 present.",
        ));
    };
    let name = name_arg.to_string(ctx)?.to_std_string_lossy();
    if name.starts_with('-') {
        // Spec: names starting with "-" are reserved.
        return reject_dom_exception(
            ctx,
            "NotSupportedError",
            "Lock names starting with '-' are reserved.",
        );
    }
    // (name, callback) or (name, options, callback).
    let (options, callback_arg) = match (args.get(1), args.get(2)) {
        (Some(cb), None) => (None, Some(cb.clone())),
        (Some(opts), Some(cb)) => (Some(opts.clone()), Some(cb.clone())),
        _ => (None, None),
    };
    let Some(callback) = callback_arg
        .as_ref()
        .and_then(|v| v.as_object())
        .filter(|obj| JsFunction::from_object(obj.clone()).is_some())
    else {
        return Err(type_error(
            "Failed to execute 'request' on 'LockManager': parameter 2 is not of type 'Function'.",
        ));
    };
    let mut mode = "exclusive".to_string();
    let mut if_available = false;
    if let Some(opts) = options.and_then(|v| v.as_object()) {
        if let Ok(v) = opts.get(js_string!("mode"), ctx) {
            if !v.is_undefined() {
                mode = v.to_string(ctx)?.to_std_string_lossy();
            }
        }
        if let Ok(v) = opts.get(js_string!("ifAvailable"), ctx) {
            if_available = v.to_boolean();
        }
        // `signal` / `steal` are not implemented (remainder);
        // steal would break mutual exclusion honesty.
        if let Ok(v) = opts.get(js_string!("steal"), ctx) {
            if v.to_boolean() {
                return reject_dom_exception(
                    ctx,
                    "NotSupportedError",
                    "Lock 'steal' is not supported.",
                );
            }
        }
    }
    if mode != "exclusive" && mode != "shared" {
        return Err(type_error(format!(
            "Failed to execute 'request' on 'LockManager': The provided value '{mode}' is not a valid enum value of type LockMode."
        )));
    }
    let (promise, deferred_id) = deferred_promise(ctx, state)?;
    let callback_ref = next_ref_id(state);
    store_in_refs(state, &format!("__cb_{callback_ref}"), BoaValue::from(callback), ctx);
    let request_id = {
        let mut borrowed = state.borrow_mut();
        let id = borrowed.next_lock_id;
        borrowed.next_lock_id += 1;
        borrowed.lock_requests.insert(
            id,
            LockRequest {
                name: name.clone(),
                mode: mode.clone(),
                if_available,
                callback_ref,
                deferred_id,
            },
        );
        borrowed
            .locks
            .entry(name.clone())
            .or_default()
            .queue
            .push_back(id);
        id
    };
    if if_available && !lock_can_grant(state, &name, &mode, request_id) {
        // Not available: callback runs with null, no lock held.
        let req = state.borrow_mut().lock_requests.remove(&request_id);
        if let Some(entry) = state.borrow_mut().locks.get_mut(&name) {
            entry.queue.retain(|id| *id != request_id);
        }
        if let Some(req) = req {
            let callback = get_from_refs(state, &format!("__cb_{}", req.callback_ref), ctx)
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object);
            delete_from_refs(state, &format!("__cb_{}", req.callback_ref), ctx);
            match callback {
                Some(callback) => {
                    match callback.call(&BoaValue::undefined(), &[BoaValue::null()], ctx) {
                        Ok(value) => resolve_deferred(ctx, state, deferred_id, value),
                        Err(err) => {
                            let thrown =
                                err.into_opaque(ctx).unwrap_or_else(|_| BoaValue::undefined());
                            reject_deferred(ctx, state, deferred_id, thrown);
                        }
                    }
                }
                None => resolve_deferred(ctx, state, deferred_id, BoaValue::undefined()),
            }
        }
        return Ok(promise);
    }
    locks_pump(ctx, state, &name);
    Ok(promise)
}

fn build_locks(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__locks", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&obj, "LockManager", ctx);
    set_method(&obj, ctx, state, "request", 2, |_this, args, state, ctx| {
        locks_request(args, state, ctx)
    });
    set_method(&obj, ctx, state, "query", 0, |_this, _args, state, ctx| {
        let borrowed = state.borrow();
        let mut held: Vec<BoaValue> = Vec::new();
        let mut pending: Vec<BoaValue> = Vec::new();
        for (name, entry) in borrowed.locks.iter() {
            for (_id, mode) in &entry.held {
                let item = ObjectInitializer::new(ctx).build();
                let _ = item.set(js_string!("name"), js_str(name), false, ctx);
                let _ = item.set(js_string!("mode"), js_str(mode), false, ctx);
                held.push(BoaValue::from(item));
            }
            for id in &entry.queue {
                if let Some(req) = borrowed.lock_requests.get(id) {
                    let item = ObjectInitializer::new(ctx).build();
                    let _ = item.set(js_string!("name"), js_str(name), false, ctx);
                    let _ = item.set(js_string!("mode"), js_str(&req.mode), false, ctx);
                    pending.push(BoaValue::from(item));
                }
            }
        }
        drop(borrowed);
        let out = ObjectInitializer::new(ctx).build();
        let _ = out.set(
            js_string!("held"),
            BoaValue::from(JsArray::from_iter(held, ctx)),
            false,
            ctx,
        );
        let _ = out.set(
            js_string!("pending"),
            BoaValue::from(JsArray::from_iter(pending, ctx)),
            false,
            ctx,
        );
        promise_resolve(ctx, BoaValue::from(out))
    });
    store_in_refs(state, "__locks", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// Augment the window `navigator` singleton with the M234
/// batch. Existing members (maxTouchPoints/onLine/
/// userAgent/platform/userAgentData/clipboard) are untouched.
fn augment_navigator(
    nav: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    nav_getter(nav, ctx, state, "language", |state, _ctx| {
        // M249: BiDi locale override wins over the env.
        let over = state.borrow().shared.borrow().locale_override.borrow().clone();
        Ok(js_str(&over.unwrap_or_else(engine_language)))
    })?;
    nav_getter(nav, ctx, state, "languages", |state, ctx| {
        let over = state.borrow().shared.borrow().locale_override.borrow().clone();
        let lang = over.unwrap_or_else(engine_language);
        let mut values = vec![js_str(&lang)];
        // The base language as the fallback entry
        // (`id-ID` → [`id-ID`, `id`]), like Chrome's list.
        if let Some((base, _)) = lang.split_once('-') {
            values.push(js_str(base));
        }
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    })?;
    nav_getter(nav, ctx, state, "cookieEnabled", |_state, _ctx| {
        Ok(js_bool(true))
    })?;
    nav_getter(nav, ctx, state, "geolocation", |state, ctx| {
        build_geolocation(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "hardwareConcurrency", |_state, _ctx| {
        Ok(BoaValue::from(
            std::thread::available_parallelism()
                .map(|n| n.get() as f64)
                .unwrap_or(1.0),
        ))
    })?;
    // Legacy identity constants (spec): appCodeName/appName/
    // product are fixed strings; appVersion is "" because
    // the UA does not start with `Mozilla/5.0 (` (M172 rule);
    // vendor/vendorSub are "" and productSub the spec
    // constant.
    for (name, value) in [
        ("appCodeName", "Mozilla"),
        ("appName", "Netscape"),
        ("appVersion", ""),
        ("product", "Gecko"),
        ("productSub", "20030107"),
        ("vendor", ""),
        ("vendorSub", ""),
    ] {
        nav_getter(nav, ctx, state, name, move |_state, _ctx| Ok(js_str(value)))?;
    }
    nav_getter(nav, ctx, state, "doNotTrack", |_state, _ctx| {
        Ok(BoaValue::null())
    })?;
    nav_getter(nav, ctx, state, "pdfViewerEnabled", |_state, _ctx| {
        Ok(js_bool(false))
    })?;
    nav_getter(nav, ctx, state, "webdriver", |_state, _ctx| {
        Ok(js_bool(false))
    })?;
    nav_getter(nav, ctx, state, "plugins", |state, ctx| {
        build_empty_plugin_array(ctx, state, "PluginArray", true)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "mimeTypes", |state, ctx| {
        build_empty_plugin_array(ctx, state, "MimeTypeArray", false)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "userActivation", |state, ctx| {
        let (has_been, last) = {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            (
                shared.user_has_been_active.get(),
                shared.user_last_activation.get(),
            )
        };
        let is_active = last.is_some_and(|t| t.elapsed() < Duration::from_secs(5));
        let obj = ObjectInitializer::new(ctx).build();
        set_to_string_tag(&obj, "UserActivation", ctx);
        let _ = obj.set(js_string!("hasBeenActive"), js_bool(has_been), false, ctx);
        let _ = obj.set(js_string!("isActive"), js_bool(is_active), false, ctx);
        Ok(BoaValue::from(obj))
    })?;
    nav_getter(nav, ctx, state, "connection", |state, ctx| {
        build_connection(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "storage", |state, ctx| {
        build_storage_manager(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "permissions", |state, ctx| {
        build_permissions(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(nav, ctx, state, "locks", |state, ctx| {
        build_locks(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;

    set_method(nav, ctx, state, "sendBeacon", 1, |_this, args, state, ctx| {
        send_beacon(args, state, ctx)
    });
    set_method(nav, ctx, state, "vibrate", 1, |_this, args, _state, ctx| {
        // No vibrator exists: honestly `false` for any
        // pattern (a missing argument is a TypeError).
        if args.is_empty() {
            return Err(type_error(
                "Failed to execute 'vibrate' on 'Navigator': 1 argument required, but only 0 present.",
            ));
        }
        let _ = ctx;
        Ok(js_bool(false))
    });
    set_method(nav, ctx, state, "javaEnabled", 0, |_this, _args, _state, _ctx| {
        Ok(js_bool(false))
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// window globals: self / screen / origin / dialogs / idle
// ---------------------------------------------------------------------------

fn viewport(state: &Rc<RefCell<HostState>>) -> (f64, f64) {
    let (w, h) = state.borrow().shared.borrow().viewport.get();
    (w as f64, h as f64)
}

fn build_screen(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__screen", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let obj = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&obj, "Screen", ctx);
    // One screen: the viewport (the runtime's truth).
    for (name, axis) in [
        ("width", 0usize),
        ("availWidth", 0),
        ("height", 1),
        ("availHeight", 1),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, _ctx| {
            // M249: screenArea override (total = available);
            // else the screen=viewport model.
            if let Some((sw, sh)) = state.borrow().shared.borrow().screen_area_override.get() {
                return Ok(BoaValue::from(if axis == 0 { sw as f64 } else { sh as f64 }));
            }
            let (w, h) = viewport(state);
            Ok(BoaValue::from(if axis == 0 { w } else { h }))
        });
        define_accessor(&obj, name, Some(get), None, ctx)?;
    }
    for name in ["colorDepth", "pixelDepth"] {
        nav_getter(&obj, ctx, state, name, |_state, _ctx| {
            Ok(BoaValue::from(24.0))
        })?;
    }
    for name in ["availLeft", "availTop"] {
        nav_getter(&obj, ctx, state, name, |_state, _ctx| {
            Ok(BoaValue::from(0.0))
        })?;
    }
    nav_getter(&obj, ctx, state, "orientation", |state, ctx| {
        build_screen_orientation(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    store_in_refs(state, "__screen", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

fn build_screen_orientation(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) =
        get_from_refs(state, "__screen_orientation", ctx).and_then(|v| v.as_object())
    {
        return Ok(obj);
    }
    let proto = event_target_sub_proto(ctx, state, "ScreenOrientation")?;
    let (obj, _listeners) = build_event_target_object(ctx, state, &proto);
    nav_getter(&obj, ctx, state, "type", |state, _ctx| {
        // M249: real override state; null reset returns to
        // the viewport-aspect derivation.
        let over = state.borrow().shared.borrow().orientation_override.borrow().clone();
        if let Some(kind) = over {
            return Ok(js_str(&kind));
        }
        let (w, h) = viewport(state);
        Ok(js_str(if w >= h {
            "landscape-primary"
        } else {
            "portrait-primary"
        }))
    })?;
    nav_getter(&obj, ctx, state, "angle", |_state, _ctx| {
        Ok(BoaValue::from(0.0))
    })?;
    let _ = obj.set(js_string!("onchange"), BoaValue::null(), false, ctx);
    set_method(&obj, ctx, state, "lock", 1, |_this, _args, _state, ctx| {
        reject_dom_exception(
            ctx,
            "NotSupportedError",
            "Screen orientation lock is not supported.",
        )
    });
    set_method(&obj, ctx, state, "unlock", 0, |_this, _args, _state, _ctx| {
        Ok(BoaValue::undefined())
    });
    store_in_refs(state, "__screen_orientation", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// M249: fire trusted `change` at screen.orientation (if the
/// object was built) and legacy `orientationchange` at
/// window after an override change.
pub(crate) fn notify_orientation_change(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    if let Some(obj) =
        get_from_refs(state, "__screen_orientation", ctx).and_then(|v| v.as_object())
    {
        if let Some(data) = obj.downcast_ref::<EventTargetData>() {
            let (id, listeners) = (data.id, data.listeners.clone());
            let event_state = Rc::new(RefCell::new(crate::bindings::EventState::new(
                "change".to_string(),
                false,
                false,
                false,
            )));
            event_state.borrow_mut().is_trusted = true;
            let event_obj = crate::bindings::wrap_event(event_state.clone(), ctx, state);
            // onchange handler slot rides the listener list.
            dispatch_to_event_target(ctx, state, &obj, id, &listeners, &event_state, &event_obj);
        }
    }
    let event_state = Rc::new(RefCell::new(crate::bindings::EventState::new(
        "orientationchange".to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = crate::bindings::wrap_event(event_state.clone(), ctx, state);
    crate::events::dispatch_event_at_window(ctx, state, &event_state, &event_obj);
}

fn build_visual_viewport(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__visual_viewport", ctx).and_then(|v| v.as_object())
    {
        return Ok(obj);
    }
    let proto = event_target_sub_proto(ctx, state, "VisualViewport")?;
    let (obj, _listeners) = build_event_target_object(ctx, state, &proto);
    for (name, axis) in [("width", 0usize), ("height", 1)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, _ctx| {
            let (w, h) = viewport(state);
            Ok(BoaValue::from(if axis == 0 { w } else { h }))
        });
        define_accessor(&obj, name, Some(get), None, ctx)?;
    }
    // No pinch zoom: scale is 1, offsets are the document
    // scroll offset (pageLeft/pageTop) and 0 (offsetLeft/Top,
    // visual == layout viewport).
    nav_getter(&obj, ctx, state, "scale", |_state, _ctx| {
        Ok(BoaValue::from(1.0))
    })?;
    for name in ["offsetLeft", "offsetTop"] {
        nav_getter(&obj, ctx, state, name, |_state, _ctx| {
            Ok(BoaValue::from(0.0))
        })?;
    }
    for (name, axis) in [("pageLeft", 0usize), ("pageTop", 1)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, _ctx| {
            let (x, y) = state.borrow().shared.borrow().scroll_maps.doc_offset.get();
            Ok(BoaValue::from(if axis == 0 { x as f64 } else { y as f64 }))
        });
        define_accessor(&obj, name, Some(get), None, ctx)?;
    }
    let _ = obj.set(js_string!("onresize"), BoaValue::null(), false, ctx);
    let _ = obj.set(js_string!("onscroll"), BoaValue::null(), false, ctx);
    store_in_refs(state, "__visual_viewport", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// Fire pending idle callbacks (called from
/// `BoaRuntime::tick`): every callback registered before
/// this tick runs now, in registration order, with an
/// `IdleDeadline` (`didTimeout` when its timeout already
/// elapsed, `timeRemaining()` capped at 50 ms).
pub(crate) fn fire_idle_callbacks(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    now: Instant,
) {
    let pending: Vec<(u64, Instant, Option<Duration>)> = {
        let mut borrowed = state.borrow_mut();
        let pending = borrowed
            .idle_callbacks
            .drain(..)
            .map(|cb| (cb.ref_id, cb.registered, cb.timeout))
            .collect();
        pending
    };
    for (ref_id, registered, timeout) in pending {
        let did_timeout = timeout.is_some_and(|t| now >= registered + t);
        let deadline = ObjectInitializer::new(ctx).build();
        set_to_string_tag(&deadline, "IdleDeadline", ctx);
        let _ = deadline.set(js_string!("didTimeout"), js_bool(did_timeout), false, ctx);
        set_method(&deadline, ctx, state, "timeRemaining", 0, move |_this, _args, _state, _ctx| {
            let remaining = match timeout {
                Some(t) => {
                    let deadline_at = registered + t;
                    if now >= deadline_at {
                        0.0
                    } else {
                        ((deadline_at - now).as_secs_f64() * 1000.0).min(50.0)
                    }
                }
                None => 50.0,
            };
            Ok(BoaValue::from(remaining))
        });
        let this = BoaValue::from(ctx.global_object());
        match crate::bindings::call_stored_callback_thrown(
            ctx,
            state,
            ref_id,
            &this,
            &[BoaValue::from(deadline)],
        ) {
            Ok(_) => {}
            Err((err, thrown)) => {
                crate::events::record_and_report_callback_error(ctx, state, err, thrown);
            }
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
}

// ---------------------------------------------------------------------------
// Constructors: EventTarget / Image / Audio / Option
// ---------------------------------------------------------------------------

pub(crate) fn install_event_target_ctor(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = event_target_proto(ctx, state)?;
    // NOTE: the closure must not capture `proto` (a GC value):
    // make_native's SAFETY invariant is plain-data captures
    // only, and an untraced JsObject capture roots the
    // ctor<->proto cycle forever (old-root leak, M234).
    // The proto is cached in refs; fetch it per construction.
    let native = crate::bindings::make_native(state, |this, _args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'EventTarget': Please use the 'new' operator.",
            ));
        }
        let proto = event_target_proto(ctx, state)
            .map_err(|e| type_error(e.to_string()))?;
        let (obj, _listeners) = build_event_target_object(ctx, state, &proto);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("EventTarget")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "EventTarget", &proto, &ctor_obj)?;
    }
    crate::interface_registry::define_interface_global(ctx, "EventTarget", BoaValue::from(ctor))?;
    Ok(())
}

/// `new Image(width?, height?)` / `new Audio(src?)` /
/// `new Option(text?, value?, defaultSelected?, selected?)`:
/// real element constructors over `wrap_node`, chaining to
/// the existing HTML*Element prototypes.
fn install_element_ctors(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // Image
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'Image': Please use the 'new' operator.",
            ));
        }
        let node = Node::element("img");
        for (i, attr) in [(0usize, "width"), (1usize, "height")] {
            if let Some(value) = args.get(i).and_then(|v| v.as_number()) {
                if value.is_finite() && value >= 0.0 {
                    node.borrow_mut()
                        .set_attribute(attr, &(value as u64).to_string());
                }
            }
        }
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Image")
        .length(0)
        .constructor(true)
        .build();
    if let Some(proto) = global
        .get(js_string!("HTMLImageElement"), ctx)
        .ok()
        .and_then(|v| v.as_object())
        .and_then(|c| c.get(js_string!("prototype"), ctx).ok())
        .and_then(|v| v.as_object())
    {
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
        }
    }
    global
        .set(js_string!("Image"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // Audio
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'Audio': Please use the 'new' operator.",
            ));
        }
        let node = Node::element("audio");
        node.borrow_mut().set_attribute("preload", "auto");
        if let Some(src) = args.first() {
            if !src.is_undefined() {
                let src = src.to_string(ctx)?.to_std_string_lossy();
                node.borrow_mut().set_attribute("src", &src);
            }
        }
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Audio")
        .length(0)
        .constructor(true)
        .build();
    if let Some(proto) = global
        .get(js_string!("HTMLAudioElement"), ctx)
        .ok()
        .and_then(|v| v.as_object())
        .and_then(|c| c.get(js_string!("prototype"), ctx).ok())
        .and_then(|v| v.as_object())
    {
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
        }
    }
    global
        .set(js_string!("Audio"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // Option
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'Option': Please use the 'new' operator.",
            ));
        }
        let node = Node::element("option");
        let text = match args.first() {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => String::new(),
        };
        if !text.is_empty() {
            let text_node = Node::text(&text);
            let _ = veyra_dom::append_child(&node, text_node);
        }
        if let Some(v) = args.get(1) {
            if !v.is_undefined() {
                let value = v.to_string(ctx)?.to_std_string_lossy();
                node.borrow_mut().set_attribute("value", &value);
            }
        }
        if args.get(2).is_some_and(|v| v.to_boolean()) {
            node.borrow_mut().set_attribute("selected", "");
        }
        let obj = wrap_node(&node, ctx, state);
        if args.get(3).is_some_and(|v| v.to_boolean()) {
            // `selected` IDL setter (idl_reflect) — set
            // through the wrapper so select state follows.
            let _ = obj.set(js_string!("selected"), js_bool(true), false, ctx);
        }
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Option")
        .length(0)
        .constructor(true)
        .build();
    if let Some(proto) = global
        .get(js_string!("HTMLOptionElement"), ctx)
        .ok()
        .and_then(|v| v.as_object())
        .and_then(|c| c.get(js_string!("prototype"), ctx).ok())
        .and_then(|v| v.as_object())
    {
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
        }
    }
    global
        .set(js_string!("Option"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// DOMMatrix / DOMPoint (real 2D math; 3D components carried)
// ---------------------------------------------------------------------------

/// Column-major 4x4 as [m11..m44] rows: stored row-major
/// `[a c e; b d f]` for 2D plus the full 16 for 3D input.
#[derive(Clone, Copy)]
pub(crate) struct MatrixData {
    pub m: [f64; 16],
    pub is2d: bool,
}

unsafe impl Trace for MatrixData {
    custom_trace!(this, _mark, {});
}
impl Finalize for MatrixData {}
impl JsData for MatrixData {}

impl MatrixData {
    fn identity() -> Self {
        let mut m = [0.0; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        MatrixData { m, is2d: true }
    }
    /// this * other (apply other first, then this).
    fn multiply(&self, other: &MatrixData) -> MatrixData {
        let mut out = [0.0; 16];
        for row in 0..4 {
            for col in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.m[row * 4 + k] * other.m[k * 4 + col];
                }
                out[row * 4 + col] = sum;
            }
        }
        MatrixData { m: out, is2d: self.is2d && other.is2d }
    }
    fn determinant(&self) -> f64 {
        let m = &self.m;
        let minor = |a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize, i: usize| {
            m[a] * (m[e] * m[i] - m[f] * m[h]) - m[b] * (m[d] * m[i] - m[f] * m[g])
                + m[c] * (m[d] * m[h] - m[e] * m[g])
        };
        m[0] * minor(5, 6, 7, 9, 10, 11, 13, 14, 15)
            - m[1] * minor(4, 6, 7, 8, 10, 11, 12, 14, 15)
            + m[2] * minor(4, 5, 7, 8, 9, 11, 12, 13, 15)
            - m[3] * minor(4, 5, 6, 8, 9, 10, 12, 13, 14)
    }
    fn inverse(&self) -> Option<MatrixData> {
        let det = self.determinant();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        // Gauss-Jordan on [m | I].
        let mut a = [[0.0f64; 8]; 4];
        for row in 0..4 {
            for col in 0..4 {
                a[row][col] = self.m[row * 4 + col];
            }
            a[row][4 + row] = 1.0;
        }
        for col in 0..4 {
            let pivot = (col..4)
                .max_by(|&x, &y| a[x][col].abs().partial_cmp(&a[y][col].abs()).unwrap())?;
            if a[pivot][col] == 0.0 {
                return None;
            }
            a.swap(col, pivot);
            let div = a[col][col];
            for j in 0..8 {
                a[col][j] /= div;
            }
            for row in 0..4 {
                if row != col {
                    let factor = a[row][col];
                    for j in 0..8 {
                        a[row][j] -= factor * a[col][j];
                    }
                }
            }
        }
        let mut m = [0.0; 16];
        for row in 0..4 {
            for col in 0..4 {
                m[row * 4 + col] = a[row][4 + col];
            }
        }
        Some(MatrixData { m, is2d: self.is2d })
    }
}

fn this_matrix(this: &BoaValue) -> Result<(JsObject, MatrixData), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-DOMMatrix object"));
    };
    let data = obj.downcast_ref::<MatrixData>().map(|d| *d);
    match data {
        Some(data) => Ok((obj, data)),
        None => Err(type_error("method called on a non-DOMMatrix object")),
    }
}

fn matrix_from_init(
    value: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<MatrixData, BoaError> {
    let Some(value) = value else {
        return Ok(MatrixData::identity());
    };
    if value.is_undefined() || value.is_null() {
        return Ok(MatrixData::identity());
    }
    if let Some(obj) = value.as_object() {
        if let Some(data) = obj.downcast_ref::<MatrixData>() {
            return Ok(*data);
        }
        // Sequence of 6 (2D) or 16 (3D) numbers, column-major
        // per spec: [a,b,c,d,e,f] / [m11,m12,m13,m14,m21,…].
        if let Ok(len_val) = obj.get(js_string!("length"), ctx) {
            if let Some(len) = len_val.as_number() {
                let len = len as usize;
                if len == 6 || len == 16 {
                    let mut nums = Vec::with_capacity(len);
                    for i in 0..len {
                        let v = obj
                            .get(boa_engine::JsString::from(i.to_string()), ctx)
                            .ok()
                            .and_then(|v| v.as_number())
                            .unwrap_or(f64::NAN);
                        nums.push(v);
                    }
                    let mut out = MatrixData::identity();
                    if len == 6 {
                        // a b c d e f → rows [a c e; b d f]
                        out.m[0] = nums[0];
                        out.m[4] = nums[1];
                        out.m[1] = nums[2];
                        out.m[5] = nums[3];
                        out.m[3] = nums[4];
                        out.m[7] = nums[5];
                        out.is2d = true;
                    } else {
                        for col in 0..4 {
                            for row in 0..4 {
                                out.m[row * 4 + col] = nums[col * 4 + row];
                            }
                        }
                        out.is2d = false;
                    }
                    return Ok(out);
                }
            }
        }
        // DOMMatrixInit dict {a,b,c,d,e,f} / {m11,…}.
        let get_num = |obj: &JsObject, name: &str, ctx: &mut Context| -> Option<f64> {
            obj.get(boa_engine::JsString::from(name), ctx)
                .ok()
                .filter(|v| !v.is_undefined())
                .and_then(|v| v.as_number())
        };
        let mut out = MatrixData::identity();
        let mut any = false;
        for (name, idx) in [
            ("a", 0usize), ("b", 4), ("c", 1), ("d", 5), ("e", 3), ("f", 7),
            ("m11", 0), ("m12", 4), ("m13", 8), ("m14", 12),
            ("m21", 1), ("m22", 5), ("m23", 9), ("m24", 13),
            ("m31", 2), ("m32", 6), ("m33", 10), ("m34", 14),
            ("m41", 3), ("m42", 7), ("m43", 11), ("m44", 15),
        ] {
            if let Some(v) = get_num(&obj, name, ctx) {
                out.m[idx] = v;
                any = true;
                if name.starts_with('m') && !matches!(name, "m11" | "m12" | "m21" | "m22" | "m41" | "m42") {
                    out.is2d = false;
                }
            }
        }
        if let Ok(v) = obj.get(js_string!("is2D"), ctx) {
            if !v.is_undefined() {
                out.is2d = v.to_boolean();
                any = true;
            }
        }
        if any {
            return Ok(out);
        }
        return Err(type_error("Failed to construct 'DOMMatrix': invalid init."));
    }
    if value.is_string() {
        // CSS transform string: support matrix()/matrix3d()/
        // translate()/scale()/rotate() single-function forms
        // (full transform-list parsing is a remainder).
        let text = value.to_string(ctx)?.to_std_string_lossy();
        return parse_matrix_string(&text);
    }
    Err(type_error("Failed to construct 'DOMMatrix': invalid init."))
}

fn parse_matrix_string(text: &str) -> Result<MatrixData, BoaError> {
    let text = text.trim();
    if text == "none" || text.is_empty() {
        return Ok(MatrixData::identity());
    }
    let Some(open) = text.find('(') else {
        return Err(type_error("Failed to construct 'DOMMatrix': invalid transform string."));
    };
    if !text.ends_with(')') {
        return Err(type_error("Failed to construct 'DOMMatrix': invalid transform string."));
    }
    let name = text[..open].trim();
    let args: Vec<f64> = text[open + 1..text.len() - 1]
        .split([',', ' '])
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            s.trim()
                .trim_end_matches("px")
                .trim_end_matches("deg")
                .parse::<f64>()
                .unwrap_or(f64::NAN)
        })
        .collect();
    if args.iter().any(|v| v.is_nan()) {
        return Err(type_error("Failed to construct 'DOMMatrix': invalid transform string."));
    }
    let mut out = MatrixData::identity();
    match (name, args.len()) {
        ("matrix", 6) => {
            out.m[0] = args[0];
            out.m[4] = args[1];
            out.m[1] = args[2];
            out.m[5] = args[3];
            out.m[3] = args[4];
            out.m[7] = args[5];
        }
        ("matrix3d", 16) => {
            for col in 0..4 {
                for row in 0..4 {
                    out.m[row * 4 + col] = args[col * 4 + row];
                }
            }
            out.is2d = false;
        }
        ("translate", 1..=2) => {
            out.m[3] = args[0];
            out.m[7] = if args.len() > 1 { args[1] } else { 0.0 };
        }
        ("translateX", 1) => out.m[3] = args[0],
        ("translateY", 1) => out.m[7] = args[0],
        ("scale", 1..=2) => {
            out.m[0] = args[0];
            out.m[5] = if args.len() > 1 { args[1] } else { args[0] };
        }
        ("scaleX", 1) => out.m[0] = args[0],
        ("scaleY", 1) => out.m[5] = args[0],
        ("rotate", 1) => {
            let rad = args[0].to_radians();
            out.m[0] = rad.cos();
            out.m[4] = rad.sin();
            out.m[1] = -rad.sin();
            out.m[5] = rad.cos();
        }
        _ => {
            return Err(type_error(
                "Failed to construct 'DOMMatrix': unsupported transform string.",
            ))
        }
    }
    Ok(out)
}

pub(crate) fn wrap_matrix(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    data: MatrixData,
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__dom_matrix_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("DOMMatrix prototype not installed"))?;
    Ok(ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build())
}

/// M240: a DOMMatrix from canvas 2D components (a,b,c,d,e,f)
/// for `getTransform()`.
pub(crate) fn matrix_from_2d(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> MatrixData {
    let mut out = MatrixData::identity();
    out.m[0] = a;
    out.m[4] = b;
    out.m[1] = c;
    out.m[5] = d;
    out.m[3] = e;
    out.m[7] = f;
    out
}

/// M240: canvas 2D components from a DOMMatrix / DOMMatrixInit
/// argument (`setTransform(matrix)`), if it is one.
pub(crate) fn matrix_2d_components(
    value: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<Option<(f64, f64, f64, f64, f64, f64)>, BoaError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(obj) = value.as_object() else {
        return Ok(None);
    };
    if obj.downcast_ref::<MatrixData>().is_none()
        && obj.get(js_string!("a"), ctx).ok().and_then(|v| v.as_number()).is_none()
    {
        return Ok(None);
    }
    let data = matrix_from_init(Some(value), ctx)?;
    Ok(Some((data.m[0], data.m[4], data.m[1], data.m[5], data.m[3], data.m[7])))
}

fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn install_dom_matrix_point(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // --- DOMPoint ---
    let point_proto = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&point_proto, "DOMPoint", ctx);
    for (name, idx) in [("x", 0usize), ("y", 1), ("z", 2), ("w", 3)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("getter called on a non-DOMPoint object"));
            };
            let value = obj.downcast_ref::<PointData>().map(|d| d.p[idx]);
            match value {
                Some(value) => Ok(BoaValue::from(value)),
                None => Err(type_error("getter called on a non-DOMPoint object")),
            }
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, _state, _ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("setter called on a non-DOMPoint object"));
            };
            let value = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
            let result = match obj.downcast_mut::<PointData>() {
                Some(mut data) => {
                    data.p[idx] = value;
                    Ok(BoaValue::undefined())
                }
                None => Err(type_error("setter called on a non-DOMPoint object")),
            };
            result
        });
        define_accessor(&point_proto, name, Some(get), Some(set), ctx)?;
    }
    set_method(&point_proto, ctx, state, "matrixTransform", 1, |this, args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-DOMPoint object"));
        };
        let point = match obj.downcast_ref::<PointData>() {
            Some(data) => data.p,
            None => return Err(type_error("method called on a non-DOMPoint object")),
        };
        let matrix = matrix_from_init(args.first(), ctx)?;
        Ok(BoaValue::from(wrap_point(ctx, state, transform_point(&matrix, point))?))
    });
    set_method(&point_proto, ctx, state, "toJSON", 0, |this, _args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-DOMPoint object"));
        };
        let point = match obj.downcast_ref::<PointData>() {
            Some(data) => data.p,
            None => return Err(type_error("method called on a non-DOMPoint object")),
        };
        let out = ObjectInitializer::new(ctx).build();
        for (name, value) in [("x", point[0]), ("y", point[1]), ("z", point[2]), ("w", point[3])] {
            let _ = out.set(boa_engine::JsString::from(name), BoaValue::from(value), false, ctx);
        }
        Ok(BoaValue::from(out))
    });
    store_in_refs(state, "__dom_point_proto", BoaValue::from(point_proto.clone()), ctx);
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'DOMPoint': Please use the 'new' operator.",
            ));
        }
        let mut p = [0.0, 0.0, 0.0, 1.0];
        for (i, slot) in p.iter_mut().enumerate() {
            if let Some(v) = args.get(i).and_then(|v| v.as_number()) {
                *slot = v;
            }
        }
        Ok(BoaValue::from(wrap_point(ctx, state, p)?))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DOMPoint")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), point_proto.clone(), false, ctx);
        let _ = point_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    // DOMPoint.fromPoint(init)
    set_method(
        &BoaValue::from(ctor.clone()).as_object().unwrap(),
        ctx,
        state,
        "fromPoint",
        1,
        |_this, args, state, ctx| {
            let mut p = [0.0, 0.0, 0.0, 1.0];
            if let Some(obj) = args.first().and_then(|v| v.as_object()) {
                if let Some(data) = obj.downcast_ref::<PointData>() {
                    p = data.p;
                } else {
                    for (i, name) in ["x", "y", "z", "w"].iter().enumerate() {
                        if let Ok(v) = obj.get(boa_engine::JsString::from(*name), ctx) {
                            if let Some(n) = v.as_number() {
                                p[i] = n;
                            }
                        }
                    }
                }
            }
            Ok(BoaValue::from(wrap_point(ctx, state, p)?))
        },
    );
    global
        .set(js_string!("DOMPoint"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // --- DOMMatrix ---
    let proto = ObjectInitializer::new(ctx).build();
    set_to_string_tag(&proto, "DOMMatrix", ctx);
    // a..f aliases + m11..m44, get/set (mutable DOMMatrix).
    let components: Vec<(&str, usize)> = vec![
        ("a", 0), ("b", 4), ("c", 1), ("d", 5), ("e", 3), ("f", 7),
        ("m11", 0), ("m12", 4), ("m13", 8), ("m14", 12),
        ("m21", 1), ("m22", 5), ("m23", 9), ("m24", 13),
        ("m31", 2), ("m32", 6), ("m33", 10), ("m34", 14),
        ("m41", 3), ("m42", 7), ("m43", 11), ("m44", 15),
    ];
    for (name, idx) in components {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let (_obj, data) = this_matrix(this)?;
            Ok(BoaValue::from(data.m[idx]))
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, _state, _ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("setter called on a non-DOMMatrix object"));
            };
            let value = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
            let result = match obj.downcast_mut::<MatrixData>() {
                Some(mut data) => {
                    data.m[idx] = value;
                    // Writing a 3D-only component makes it 3D.
                    if !matches!(idx, 0 | 1 | 3 | 4 | 5 | 7 | 10 | 15) && value != 0.0 {
                        data.is2d = false;
                    }
                    Ok(BoaValue::undefined())
                }
                None => Err(type_error("setter called on a non-DOMMatrix object")),
            };
            result
        });
        define_accessor(&proto, name, Some(get), Some(set), ctx)?;
    }
    let get = native_fn(ctx, "get is2D", 0, state, |this, _args, _state, _ctx| {
        let (_obj, data) = this_matrix(this)?;
        Ok(js_bool(data.is2d))
    });
    define_accessor(&proto, "is2D", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get isIdentity", 0, state, |this, _args, _state, _ctx| {
        let (_obj, data) = this_matrix(this)?;
        let identity = MatrixData::identity();
        Ok(js_bool(data.m == identity.m))
    });
    define_accessor(&proto, "isIdentity", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "multiply", 1, |this, args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        let other = matrix_from_init(args.first(), ctx)?;
        Ok(BoaValue::from(wrap_matrix(ctx, state, data.multiply(&other))?))
    });
    set_method(&proto, ctx, state, "translate", 1, |this, args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        let tx = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        let ty = args.get(1).and_then(|v| v.as_number()).unwrap_or(0.0);
        let tz = args.get(2).and_then(|v| v.as_number()).unwrap_or(0.0);
        let mut t = MatrixData::identity();
        t.m[3] = tx;
        t.m[7] = ty;
        t.m[11] = tz;
        t.is2d = tz == 0.0;
        Ok(BoaValue::from(wrap_matrix(ctx, state, data.multiply(&t))?))
    });
    set_method(&proto, ctx, state, "scale", 1, |this, args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        let sx = args.first().and_then(|v| v.as_number()).unwrap_or(1.0);
        let sy = args.get(1).and_then(|v| v.as_number()).unwrap_or(sx);
        let sz = args.get(2).and_then(|v| v.as_number()).unwrap_or(1.0);
        let mut t = MatrixData::identity();
        t.m[0] = sx;
        t.m[5] = sy;
        t.m[10] = sz;
        t.is2d = sz == 1.0;
        Ok(BoaValue::from(wrap_matrix(ctx, state, data.multiply(&t))?))
    });
    set_method(&proto, ctx, state, "rotate", 1, |this, args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        // rotate(rotZ) or rotate(rotX, rotY, rotZ); 2D form
        // is the common one, 3D applies Z*Y*X.
        let (rx, ry, rz) = if args.len() >= 3 {
            (
                args[0].as_number().unwrap_or(0.0),
                args[1].as_number().unwrap_or(0.0),
                args[2].as_number().unwrap_or(0.0),
            )
        } else {
            (0.0, 0.0, args.first().and_then(|v| v.as_number()).unwrap_or(0.0))
        };
        let mut t = MatrixData::identity();
        t.is2d = rx == 0.0 && ry == 0.0;
        let (sx, cx) = rx.to_radians().sin_cos();
        let (sy, cy) = ry.to_radians().sin_cos();
        let (sz, cz) = rz.to_radians().sin_cos();
        let mut rot_x = MatrixData::identity();
        rot_x.m[5] = cx;
        rot_x.m[9] = -sx;
        rot_x.m[6] = sx;
        rot_x.m[10] = cx;
        rot_x.is2d = false;
        let mut rot_y = MatrixData::identity();
        rot_y.m[0] = cy;
        rot_y.m[2] = sy;
        rot_y.m[8] = -sy;
        rot_y.m[10] = cy;
        rot_y.is2d = false;
        let mut rot_z = MatrixData::identity();
        rot_z.m[0] = cz;
        rot_z.m[1] = -sz;
        rot_z.m[4] = sz;
        rot_z.m[5] = cz;
        let mut t = rot_z.multiply(&rot_y).multiply(&rot_x);
        t.is2d = rx == 0.0 && ry == 0.0;
        t.is2d = rx == 0.0 && ry == 0.0;
        Ok(BoaValue::from(wrap_matrix(ctx, state, data.multiply(&t))?))
    });
    set_method(&proto, ctx, state, "inverse", 0, |this, _args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        match data.inverse() {
            Some(inv) => Ok(BoaValue::from(wrap_matrix(ctx, state, inv)?)),
            None => {
                // Spec: non-invertible → matrix with NaN
                // components (is2D preserved).
                let mut nan = MatrixData::identity();
                nan.m = [f64::NAN; 16];
                nan.is2d = data.is2d;
                Ok(BoaValue::from(wrap_matrix(ctx, state, nan)?))
            }
        }
    });
    set_method(&proto, ctx, state, "transformPoint", 1, |this, args, state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        let mut p = [0.0, 0.0, 0.0, 1.0];
        if let Some(obj) = args.first().and_then(|v| v.as_object()) {
            if let Some(point) = obj.downcast_ref::<PointData>() {
                p = point.p;
            } else {
                for (i, name) in ["x", "y", "z", "w"].iter().enumerate() {
                    if let Ok(v) = obj.get(boa_engine::JsString::from(*name), ctx) {
                        if let Some(n) = v.as_number() {
                            p[i] = n;
                        }
                    }
                }
            }
        }
        Ok(BoaValue::from(wrap_point(ctx, state, transform_point(&data, p))?))
    });
    for (name, _is_f32) in [("toFloat32Array", true), ("toFloat64Array", false)] {
        set_method(&proto, ctx, state, name, 0, |this, _args, _state, ctx| {
            let (_obj, data) = this_matrix(this)?;
            // Column-major sequence.
            let mut values: Vec<BoaValue> = Vec::with_capacity(16);
            for col in 0..4 {
                for row in 0..4 {
                    values.push(BoaValue::from(data.m[row * 4 + col]));
                }
            }
            Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
        });
    }
    set_method(&proto, ctx, state, "toString", 0, |this, _args, _state, _ctx| {
        let (_obj, data) = this_matrix(this)?;
        if data.is2d {
            Ok(js_str(&format!(
                "matrix({}, {}, {}, {}, {}, {})",
                fmt_num(data.m[0]),
                fmt_num(data.m[4]),
                fmt_num(data.m[1]),
                fmt_num(data.m[5]),
                fmt_num(data.m[3]),
                fmt_num(data.m[7])
            )))
        } else {
            let mut parts: Vec<String> = Vec::with_capacity(16);
            for col in 0..4 {
                for row in 0..4 {
                    parts.push(fmt_num(data.m[row * 4 + col]));
                }
            }
            Ok(js_str(&format!("matrix3d({})", parts.join(", "))))
        }
    });
    set_method(&proto, ctx, state, "toJSON", 0, |this, _args, _state, ctx| {
        let (_obj, data) = this_matrix(this)?;
        let out = ObjectInitializer::new(ctx).build();
        for (name, idx) in [
            ("a", 0usize), ("b", 4), ("c", 1), ("d", 5), ("e", 3), ("f", 7),
            ("m11", 0), ("m12", 4), ("m13", 8), ("m14", 12),
            ("m21", 1), ("m22", 5), ("m23", 9), ("m24", 13),
            ("m31", 2), ("m32", 6), ("m33", 10), ("m34", 14),
            ("m41", 3), ("m42", 7), ("m43", 11), ("m44", 15),
        ] {
            let _ = out.set(
                boa_engine::JsString::from(name),
                BoaValue::from(data.m[idx]),
                false,
                ctx,
            );
        }
        let _ = out.set(js_string!("is2D"), js_bool(data.is2d), false, ctx);
        let identity = MatrixData::identity();
        let _ = out.set(js_string!("isIdentity"), js_bool(data.m == identity.m), false, ctx);
        Ok(BoaValue::from(out))
    });
    store_in_refs(state, "__dom_matrix_proto", BoaValue::from(proto.clone()), ctx);

    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'DOMMatrix': Please use the 'new' operator.",
            ));
        }
        let data = matrix_from_init(args.first(), ctx)?;
        Ok(BoaValue::from(wrap_matrix(ctx, state, data)?))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DOMMatrix")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    set_method(
        &BoaValue::from(ctor.clone()).as_object().unwrap(),
        ctx,
        state,
        "fromMatrix",
        1,
        |_this, args, state, ctx| {
            let data = matrix_from_init(args.first(), ctx)?;
            Ok(BoaValue::from(wrap_matrix(ctx, state, data)?))
        },
    );
    set_method(
        &BoaValue::from(ctor.clone()).as_object().unwrap(),
        ctx,
        state,
        "fromFloat32Array",
        1,
        |_this, args, state, ctx| {
            let data = matrix_from_init(args.first(), ctx)?;
            Ok(BoaValue::from(wrap_matrix(ctx, state, data)?))
        },
    );
    set_method(
        &BoaValue::from(ctor.clone()).as_object().unwrap(),
        ctx,
        state,
        "fromFloat64Array",
        1,
        |_this, args, state, ctx| {
            let data = matrix_from_init(args.first(), ctx)?;
            Ok(BoaValue::from(wrap_matrix(ctx, state, data)?))
        },
    );
    global
        .set(js_string!("DOMMatrix"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct PointData {
    pub p: [f64; 4],
}

unsafe impl Trace for PointData {
    custom_trace!(this, _mark, {});
}
impl Finalize for PointData {}
impl JsData for PointData {}

fn transform_point(matrix: &MatrixData, p: [f64; 4]) -> [f64; 4] {
    let m = &matrix.m;
    [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3] * p[3],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7] * p[3],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11] * p[3],
        m[12] * p[0] + m[13] * p[1] + m[14] * p[2] + m[15] * p[3],
    ]
}

fn wrap_point(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    p: [f64; 4],
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__dom_point_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("DOMPoint prototype not installed"))?;
    Ok(ObjectInitializer::with_native_data_and_proto(PointData { p }, proto, ctx).build())
}

// ---------------------------------------------------------------------------
// console batch (M234): trace/dir/dirxml/table/group/count/
// assert/clear over the existing staging sink
// ---------------------------------------------------------------------------

fn console_push(state: &Rc<RefCell<HostState>>, level: ConsoleLevel, message: String) {
    let mut borrowed = state.borrow_mut();
    let indent = "  ".repeat(borrowed.console_group_depth);
    if borrowed.console_staging.len() < crate::runtime::MAX_CONSOLE_ENTRIES {
        borrowed.console_staging.push(ConsoleEntry {
            level,
            message: format!("{indent}{message}"),
        });
    }
}

fn format_value(value: &BoaValue, ctx: &mut Context) -> String {
    if let Some(obj) = value.as_object() {
        if JsFunction::from_object(obj.clone()).is_none() {
            // Shallow own-property dump, `console.dir` shape.
            if let Ok(keys) = obj.own_property_keys(ctx) {
                let mut parts: Vec<String> = Vec::new();
                for key in keys.iter().take(32) {
                    let key_str = key.to_string();
                    let rendered = obj
                        .get(key.clone(), ctx)
                        .map(|v| {
                            if v.as_object().is_some() {
                                "[object]".to_string()
                            } else {
                                v.to_string(ctx)
                                    .map(|s| s.to_std_string_lossy())
                                    .unwrap_or_default()
                            }
                        })
                        .unwrap_or_default();
                    parts.push(format!("{key_str}: {rendered}"));
                }
                if !parts.is_empty() {
                    return format!("{{ {} }}", parts.join(", "));
                }
            }
        }
    }
    value
        .to_string(ctx)
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default()
}

fn format_args(args: &[BoaValue], ctx: &mut Context) -> String {
    args.iter()
        .map(|arg| format_value(arg, ctx))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Augment a console object (window + worker share
/// `build_console`) with the M234 batch. Existing
/// log/info/warn/error/debug/time* are untouched; grouped
/// output is indented by depth.
pub(crate) fn augment_console(
    console: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(console, ctx, state, "trace", 0, |_this, args, state, ctx| {
        let label = format_args(args, ctx);
        console_push(
            state,
            ConsoleLevel::Log,
            if label.is_empty() {
                "console.trace".to_string()
            } else {
                format!("console.trace: {label}")
            },
        );
        Ok(BoaValue::undefined())
    });
    for name in ["dir", "dirxml"] {
        set_method(console, ctx, state, name, 1, |_this, args, state, ctx| {
            let rendered = args
                .first()
                .map(|v| format_value(v, ctx))
                .unwrap_or_default();
            console_push(state, ConsoleLevel::Log, rendered);
            Ok(BoaValue::undefined())
        });
    }
    set_method(console, ctx, state, "table", 1, |_this, args, state, ctx| {
        // Rows: array of objects/arrays rendered one per
        // line as `index | cell | cell`; anything else
        // falls back to the dir rendering.
        let mut lines: Vec<String> = Vec::new();
        if let Some(obj) = args.first().and_then(|v| v.as_object()) {
            let len = obj
                .get(js_string!("length"), ctx)
                .ok()
                .and_then(|v| v.as_number())
                .unwrap_or(0.0)
                .clamp(0.0, 256.0) as usize;
            for i in 0..len {
                if let Ok(row) = obj.get(boa_engine::JsString::from(i.to_string()), ctx) {
                    lines.push(format!("{i} | {}", format_value(&row, ctx)));
                }
            }
        }
        if lines.is_empty() {
            lines.push(
                args.first()
                    .map(|v| format_value(v, ctx))
                    .unwrap_or_default(),
            );
        }
        for line in lines {
            console_push(state, ConsoleLevel::Log, line);
        }
        Ok(BoaValue::undefined())
    });
    for name in ["group", "groupCollapsed"] {
        set_method(console, ctx, state, name, 0, |_this, args, state, ctx| {
            let label = format_args(args, ctx);
            console_push(state, ConsoleLevel::Log, label);
            state.borrow_mut().console_group_depth += 1;
            Ok(BoaValue::undefined())
        });
    }
    set_method(console, ctx, state, "groupEnd", 0, |_this, _args, state, _ctx| {
        let mut borrowed = state.borrow_mut();
        borrowed.console_group_depth = borrowed.console_group_depth.saturating_sub(1);
        Ok(BoaValue::undefined())
    });
    set_method(console, ctx, state, "count", 0, |_this, args, state, ctx| {
        let label = match args.first() {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => "default".to_string(),
        };
        let n = {
            let mut borrowed = state.borrow_mut();
            let entry = borrowed.console_counts.entry(label.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        console_push(state, ConsoleLevel::Log, format!("{label}: {n}"));
        Ok(BoaValue::undefined())
    });
    set_method(console, ctx, state, "countReset", 0, |_this, args, state, ctx| {
        let label = match args.first() {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => "default".to_string(),
        };
        state.borrow_mut().console_counts.remove(&label);
        Ok(BoaValue::undefined())
    });
    set_method(console, ctx, state, "assert", 1, |_this, args, state, ctx| {
        let condition = args.first().is_some_and(|v| v.to_boolean());
        if !condition {
            let rest = if args.len() > 1 {
                format_args(&args[1..], ctx)
            } else {
                String::new()
            };
            console_push(
                state,
                ConsoleLevel::Error,
                if rest.is_empty() {
                    "Assertion failed".to_string()
                } else {
                    format!("Assertion failed: {rest}")
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    set_method(console, ctx, state, "clear", 0, |_this, _args, state, _ctx| {
        let mut borrowed = state.borrow_mut();
        borrowed.console_staging.clear();
        borrowed.console_group_depth = 0;
        Ok(BoaValue::undefined())
    });
}

// ---------------------------------------------------------------------------
// performance entries (M234): mark/measure/getEntries*/clear*
// ---------------------------------------------------------------------------

fn perf_now(state: &Rc<RefCell<HostState>>) -> f64 {
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    (borrowed.now - shared.time_origin).as_secs_f64() * 1000.0
}

fn perf_entry_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    entry: &PerfEntry,
) -> JsObject {
    ensure_perf_protos(ctx, state);
    let proto_key = match entry.entry_type {
        "mark" => "__perf_mark_proto",
        "measure" => "__perf_measure_proto",
        _ => "__perf_nav_proto",
    };
    let proto = get_from_refs(state, proto_key, ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let obj = JsObject::from_proto_and_data(Some(proto), ());
    set_to_string_tag(
        &obj,
        match entry.entry_type {
            "mark" => "PerformanceMark",
            "measure" => "PerformanceMeasure",
            _ => "PerformanceNavigationTiming",
        },
        ctx,
    );
    let _ = obj.set(js_string!("name"), js_str(&entry.name), false, ctx);
    let _ = obj.set(js_string!("entryType"), js_str(entry.entry_type), false, ctx);
    let _ = obj.set(js_string!("startTime"), BoaValue::from(entry.start_time), false, ctx);
    let _ = obj.set(js_string!("duration"), BoaValue::from(entry.duration), false, ctx);
    let detail = entry
        .detail_ref
        .and_then(|id| get_from_refs(state, &format!("__cb_{id}"), ctx))
        .unwrap_or_else(BoaValue::null);
    let _ = obj.set(js_string!("detail"), detail, false, ctx);
    if entry.entry_type == "navigation" {
        let _ = obj.set(js_string!("type"), js_str("navigate"), false, ctx);
        let _ = obj.set(js_string!("redirectCount"), BoaValue::from(0.0), false, ctx);
    }
    let name = entry.name.clone();
    let entry_type = entry.entry_type;
    let start_time = entry.start_time;
    let duration = entry.duration;
    set_method(&obj, ctx, state, "toJSON", 0, move |_this, _args, _state, ctx| {
        let out = ObjectInitializer::new(ctx).build();
        let _ = out.set(js_string!("name"), js_str(&name), false, ctx);
        let _ = out.set(js_string!("entryType"), js_str(entry_type), false, ctx);
        let _ = out.set(js_string!("startTime"), BoaValue::from(start_time), false, ctx);
        let _ = out.set(js_string!("duration"), BoaValue::from(duration), false, ctx);
        Ok(BoaValue::from(out))
    });
    obj
}

fn navigation_entry(state: &Rc<RefCell<HostState>>) -> PerfEntry {
    let name = state
        .borrow()
        .shared
        .borrow()
        .document_url
        .clone()
        .unwrap_or_else(|| "about:blank".to_string());
    // M259: duration freezes at first synthesis (no
    // loadEventEnd signal in state); it no longer grows
    // with every read. Labelled approximation.
    let duration = {
        let mut borrowed = state.borrow_mut();
        match borrowed.perf_nav_duration {
            Some(d) => d,
            None => {
                let d = {
                    let shared = borrowed.shared.borrow();
                    (borrowed.now - shared.time_origin).as_secs_f64() * 1000.0
                };
                borrowed.perf_nav_duration = Some(d);
                d
            }
        }
    };
    PerfEntry {
        name,
        entry_type: "navigation",
        start_time: 0.0,
        duration,
        detail_ref: None,
    }
}


// ---------------------------------------------------------------------------
// PerformanceObserver (M259 Tier 1)
// ---------------------------------------------------------------------------

/// Entry types this engine actually produces. Honest list:
/// no resource/paint/longtask source exists yet.
const PERF_SUPPORTED: [&str; 3] = ["mark", "measure", "navigation"];

pub(crate) struct PerfObserverData {
    pub id: u64,
}
unsafe impl Trace for PerfObserverData {
    custom_trace!(this, _mark, {});
}
impl Finalize for PerfObserverData {}
impl JsData for PerfObserverData {}

pub(crate) struct PerfEntryListData {
    pub entries: Vec<PerfEntry>,
}
unsafe impl Trace for PerfEntryListData {
    custom_trace!(this, _mark, {});
}
impl Finalize for PerfEntryListData {}
impl JsData for PerfEntryListData {}

fn perf_proto(state: &Rc<RefCell<HostState>>, key: &str, ctx: &mut Context) -> Option<JsObject> {
    get_from_refs(state, key, ctx).and_then(|v| v.as_object())
}

fn ensure_perf_protos(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    if perf_proto(state, "__perf_entry_proto", ctx).is_some() {
        return;
    }
    let object_proto = ctx.intrinsics().constructors().object().prototype();
    let entry_proto = JsObject::from_proto_and_data(Some(object_proto), ());
    set_to_string_tag(&entry_proto, "PerformanceEntry", ctx);
    store_in_refs(state, "__perf_entry_proto", BoaValue::from(entry_proto.clone()), ctx);
    for (key, name) in [
        ("__perf_mark_proto", "PerformanceMark"),
        ("__perf_measure_proto", "PerformanceMeasure"),
        ("__perf_nav_proto", "PerformanceNavigationTiming"),
        ("__perf_resource_proto", "PerformanceResourceTiming"),
    ] {
        let proto = JsObject::from_proto_and_data(Some(entry_proto.clone()), ());
        set_to_string_tag(&proto, name, ctx);
        store_in_refs(state, key, BoaValue::from(proto), ctx);
    }
    // PerformanceObserverEntryList
    let list_proto = JsObject::from_proto_and_data(
        Some(ctx.intrinsics().constructors().object().prototype()),
        (),
    );
    set_to_string_tag(&list_proto, "PerformanceObserverEntryList", ctx);
    for name in ["getEntries", "getEntriesByType", "getEntriesByName"] {
        set_method(&list_proto, ctx, state, name, 0, move |this, args, state, ctx| {
            let entries = this_perf_entry_list(this)?;
            let wanted = match args.first() {
                Some(v) if !v.is_undefined() => Some(v.to_string(ctx)?.to_std_string_lossy()),
                _ => None,
            };
            let wanted_type = match args.get(1) {
                Some(v) if !v.is_undefined() => Some(v.to_string(ctx)?.to_std_string_lossy()),
                _ => None,
            };
            let values: Vec<BoaValue> = entries
                .iter()
                .filter(|e| match name {
                    "getEntriesByType" => wanted.as_deref() == Some(e.entry_type),
                    "getEntriesByName" => {
                        wanted.as_deref() == Some(e.name.as_str())
                            && wanted_type.as_deref().is_none_or(|t| e.entry_type == t)
                    }
                    _ => true,
                })
                .map(|e| BoaValue::from(perf_entry_object(ctx, state, e)))
                .collect();
            Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
        });
    }
    store_in_refs(state, "__perf_entry_list_proto", BoaValue::from(list_proto), ctx);
    // PerformanceObserver
    let observer_proto = JsObject::from_proto_and_data(
        Some(ctx.intrinsics().constructors().object().prototype()),
        (),
    );
    set_to_string_tag(&observer_proto, "PerformanceObserver", ctx);
    set_method(&observer_proto, ctx, state, "observe", 1, |this, args, state, ctx| {
        let id = this_perf_observer(this)?;
        perf_observe(id, args, state, ctx)
    });
    set_method(&observer_proto, ctx, state, "disconnect", 0, |this, _args, state, _ctx| {
        let id = this_perf_observer(this)?;
        if let Some(o) = state.borrow_mut().perf_observers.iter_mut().find(|o| o.id == id) {
            o.types.clear();
            o.queue.clear();
        }
        Ok(BoaValue::undefined())
    });
    set_method(&observer_proto, ctx, state, "takeRecords", 0, |this, _args, state, ctx| {
        let id = this_perf_observer(this)?;
        let drained: Vec<PerfEntry> = match state
            .borrow_mut()
            .perf_observers
            .iter_mut()
            .find(|o| o.id == id)
        {
            Some(o) => std::mem::take(&mut o.queue),
            None => Vec::new(),
        };
        let values: Vec<BoaValue> = drained
            .iter()
            .map(|e| BoaValue::from(perf_entry_object(ctx, state, e)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    store_in_refs(state, "__perf_observer_proto", BoaValue::from(observer_proto), ctx);
}

fn this_perf_observer(this: &BoaValue) -> Result<u64, boa_engine::JsError> {
    this.as_object()
        .and_then(|o| o.downcast_ref::<PerfObserverData>().map(|d| d.id))
        .ok_or_else(|| type_error("Illegal invocation"))
}

fn this_perf_entry_list(this: &BoaValue) -> Result<Vec<PerfEntry>, boa_engine::JsError> {
    this.as_object()
        .and_then(|o| {
            o.downcast_ref::<PerfEntryListData>()
                .map(|d| d.entries.clone())
        })
        .ok_or_else(|| type_error("Illegal invocation"))
}

fn schedule_perf_delivery(ctx: &mut Context, state: &Rc<RefCell<HostState>>, id: u64) {
    let should = {
        let mut borrowed = state.borrow_mut();
        match borrowed.perf_observers.iter_mut().find(|o| o.id == id) {
            Some(o) if !o.scheduled && !o.queue.is_empty() => {
                o.scheduled = true;
                true
            }
            _ => false,
        }
    };
    if !should {
        return;
    }
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                deliver_perf_entries(ctx, &state2, id);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

fn deliver_perf_entries(ctx: &mut Context, state: &Rc<RefCell<HostState>>, id: u64) {
    let taken = {
        let mut borrowed = state.borrow_mut();
        match borrowed.perf_observers.iter_mut().find(|o| o.id == id) {
            Some(o) => {
                o.scheduled = false;
                if o.queue.is_empty() {
                    None
                } else {
                    Some((std::mem::take(&mut o.queue), o.callback_ref))
                }
            }
            None => None,
        }
    };
    let Some((entries, callback_ref)) = taken else { return };
    ensure_perf_protos(ctx, state);
    let list_proto = perf_proto(state, "__perf_entry_list_proto", ctx)
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let list = ObjectInitializer::with_native_data_and_proto(
        PerfEntryListData { entries },
        list_proto,
        ctx,
    )
    .build();
    let observer = get_from_refs(state, &format!("__perf_observer_{id}"), ctx)
        .unwrap_or_else(BoaValue::undefined);
    if let Err((err, thrown)) = call_stored_callback_thrown(
        ctx,
        state,
        callback_ref,
        &observer,
        &[BoaValue::from(list), observer.clone()],
    ) {
        crate::events::record_and_report_callback_error(ctx, state, err, thrown);
    }
}

/// Queue a freshly created mark/measure to observing
/// PerformanceObservers; delivery is a microtask, never
/// synchronous from mark()/measure().
fn queue_perf_entry(ctx: &mut Context, state: &Rc<RefCell<HostState>>, entry: &PerfEntry) {
    let ids: Vec<u64> = {
        let mut borrowed = state.borrow_mut();
        let mut ids = Vec::new();
        for o in borrowed.perf_observers.iter_mut() {
            if o.types.contains(&entry.entry_type) {
                o.queue.push(entry.clone());
                ids.push(o.id);
            }
        }
        ids
    };
    for id in ids {
        schedule_perf_delivery(ctx, state, id);
    }
}

fn perf_observe(
    id: u64,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, boa_engine::JsError> {
    let Some(opts) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error(
            "Failed to execute 'observe' on 'PerformanceObserver': 1 argument required.",
        ));
    };
    let mut get = |key: &str| opts.get(js_string!(key), ctx).ok().filter(|v| !v.is_undefined());
    let entry_types = get("entryTypes");
    let single_type = get("type");
    let buffered = get("buffered").map(|v| v.to_boolean()).unwrap_or(false);
    let mut types: Vec<&'static str> = Vec::new();
    if let Some(list) = entry_types {
        if single_type.is_some() || get("buffered").is_some() {
            return Err(type_error(
                "Failed to execute 'observe' on 'PerformanceObserver': entryTypes cannot be combined with type or buffered.",
            ));
        }
        let Some(arr) = list.as_object() else {
            return Err(type_error(
                "Failed to execute 'observe' on 'PerformanceObserver': entryTypes must be a sequence.",
            ));
        };
        let len = arr
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.as_number())
            .unwrap_or(0.0) as usize;
        if len == 0 {
            return Err(type_error(
                "Failed to execute 'observe' on 'PerformanceObserver': entryTypes must not be empty.",
            ));
        }
        for i in 0..len {
            let v = arr.get(i as u32, ctx).unwrap_or_else(|_| BoaValue::undefined());
            let name = v.to_string(ctx)?.to_std_string_lossy();
            match PERF_SUPPORTED.iter().find(|t| **t == name) {
                Some(t) => {
                    if !types.contains(t) {
                        types.push(t);
                    }
                }
                None => {
                    return Err(type_error(format!(
                        "Failed to execute 'observe' on 'PerformanceObserver': unsupported entry type '{name}'."
                    )))
                }
            }
        }
    } else if let Some(t) = single_type {
        let name = t.to_string(ctx)?.to_std_string_lossy();
        match PERF_SUPPORTED.iter().find(|x| **x == name) {
            Some(x) => types.push(x),
            None => {
                return Err(type_error(format!(
                    "Failed to execute 'observe' on 'PerformanceObserver': unsupported entry type '{name}'."
                )))
            }
        }
    } else {
        return Err(type_error(
            "Failed to execute 'observe' on 'PerformanceObserver': either entryTypes or type must be specified.",
        ));
    }
    {
        let mut borrowed = state.borrow_mut();
        if let Some(o) = borrowed.perf_observers.iter_mut().find(|o| o.id == id) {
            for t in &types {
                if !o.types.contains(t) {
                    o.types.push(t);
                }
            }
        }
    }
    if buffered {
        let mut existing: Vec<PerfEntry> = Vec::new();
        if types.contains(&"navigation") {
            existing.push(navigation_entry(state));
        }
        existing.extend(
            state
                .borrow()
                .perf_entries
                .iter()
                .filter(|e| types.contains(&e.entry_type))
                .cloned(),
        );
        existing.sort_by(|a, b| a.start_time.partial_cmp(&b.start_time).unwrap());
        if !existing.is_empty() {
            let mut borrowed = state.borrow_mut();
            if let Some(o) = borrowed.perf_observers.iter_mut().find(|o| o.id == id) {
                o.queue.extend(existing);
            }
            drop(borrowed);
            schedule_perf_delivery(ctx, state, id);
        }
    }
    Ok(BoaValue::undefined())
}

/// Install PerformanceObserver + entry interfaces (M259).
pub(crate) fn install_perf_observer(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ensure_perf_protos(ctx, state);
    // Illegal-constructor entry interfaces.
    for (name, key) in [
        ("PerformanceEntry", "__perf_entry_proto"),
        ("PerformanceMark", "__perf_mark_proto"),
        ("PerformanceMeasure", "__perf_measure_proto"),
        ("PerformanceNavigationTiming", "__perf_nav_proto"),
        ("PerformanceResourceTiming", "__perf_resource_proto"),
        ("PerformanceObserverEntryList", "__perf_entry_list_proto"),
    ] {
        let proto = perf_proto(state, key, ctx)
            .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
        let ctor = crate::interface_registry::build_illegal_constructor(ctx, state, name, &proto)?;
        crate::interface_registry::define_interface_global(ctx, name, BoaValue::from(ctor))?;
    }
    // PerformanceObserver(callback)
    let proto = perf_proto(state, "__perf_observer_proto", ctx)
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'PerformanceObserver': Please use the 'new' operator.",
            ));
        }
        let Some(cb) = args.first().filter(|v| v.as_object().is_some_and(|o| o.is_callable())) else {
            return Err(type_error(
                "Failed to construct 'PerformanceObserver': callback must be a function.",
            ));
        };
        let callback_ref = next_ref_id(state);
        store_in_refs(state, &format!("__cb_{callback_ref}"), cb.clone(), ctx);
        let id = next_ref_id(state);
        state.borrow_mut().perf_observers.push(PerfObserverState {
            id,
            callback_ref,
            types: Vec::new(),
            queue: Vec::new(),
            scheduled: false,
        });
        ensure_perf_protos(ctx, state);
        let proto = perf_proto(state, "__perf_observer_proto", ctx)
            .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
        let obj = ObjectInitializer::with_native_data_and_proto(
            PerfObserverData { id },
            proto,
            ctx,
        )
        .build();
        store_in_refs(state, &format!("__perf_observer_{id}"), BoaValue::from(obj.clone()), ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = boa_engine::object::FunctionObjectBuilder::new(ctx.realm(), native)
        .name("PerformanceObserver")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "PerformanceObserver", &proto, &ctor_obj)?;
        let supported: Vec<BoaValue> = PERF_SUPPORTED.iter().map(|t| js_str(t)).collect();
        let arr = JsArray::from_iter(supported, ctx);
        let _ = arr.set(js_string!("length"), BoaValue::from(3.0), false, ctx);
        // Freeze: supportedEntryTypes is a frozen array.
        let freeze = ctx
            .global_object()
            .get(js_string!("Object"), ctx)
            .ok()
            .and_then(|v| v.as_object())
            .and_then(|o| o.get(js_string!("freeze"), ctx).ok())
            .and_then(|v| v.as_object())
            .and_then(JsFunction::from_object);
        if let Some(freeze) = freeze {
            let _ = freeze.call(&BoaValue::undefined(), &[BoaValue::from(arr.clone())], ctx);
        }
        define_data(
            &ctor_obj,
            "supportedEntryTypes",
            BoaValue::from(arr),
            false,
            true,
            true,
            ctx,
        )?;
    }
    crate::interface_registry::define_interface_global(
        ctx,
        "PerformanceObserver",
        BoaValue::from(ctor),
    )?;
    let _ = global;
    Ok(())
}

fn augment_performance(
    performance: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(performance, ctx, state, "mark", 1, |_this, args, state, ctx| {
        let Some(name_arg) = args.first() else {
            return Err(type_error(
                "Failed to execute 'mark' on 'Performance': 1 argument required, but only 0 present.",
            ));
        };
        let name = name_arg.to_string(ctx)?.to_std_string_lossy();
        let mut start_time = perf_now(state);
        let mut detail_ref = None;
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            if let Ok(v) = opts.get(js_string!("startTime"), ctx) {
                if let Some(n) = v.as_number() {
                    if n < 0.0 {
                        return Err(type_error(
                            "Failed to execute 'mark' on 'Performance': startTime cannot be negative.",
                        ));
                    }
                    start_time = n;
                }
            }
            if let Ok(detail) = opts.get(js_string!("detail"), ctx) {
                if !detail.is_undefined() && !detail.is_null() {
                    let id = next_ref_id(state);
                    store_in_refs(state, &format!("__cb_{id}"), detail, ctx);
                    detail_ref = Some(id);
                }
            }
        }
        let entry = PerfEntry {
            name,
            entry_type: "mark",
            start_time,
            duration: 0.0,
            detail_ref,
        };
        state.borrow_mut().perf_entries.push(entry.clone());
        queue_perf_entry(ctx, state, &entry);
        Ok(BoaValue::from(perf_entry_object(ctx, state, &entry)))
    });
    set_method(performance, ctx, state, "measure", 1, |_this, args, state, ctx| {
        let Some(name_arg) = args.first() else {
            return Err(type_error(
                "Failed to execute 'measure' on 'Performance': 1 argument required, but only 0 present.",
            ));
        };
        let name = name_arg.to_string(ctx)?.to_std_string_lossy();
        let now = perf_now(state);
        let mark_time = |state: &Rc<RefCell<HostState>>, mark: &str| -> Option<f64> {
            state
                .borrow()
                .perf_entries
                .iter()
                .rev()
                .find(|e| e.entry_type == "mark" && e.name == mark)
                .map(|e| e.start_time)
        };
        let mut start = 0.0;
        let mut end = now;
        let mut detail_ref = None;
        match args.get(1) {
            None => {}
            Some(v) if v.is_string() => {
                let mark = v.to_string(ctx)?.to_std_string_lossy();
                start = mark_time(state, &mark).ok_or_else(|| {
                    throw_dom_exception(
                        ctx,
                        "SyntaxError",
                        &format!("Failed to execute 'measure' on 'Performance': The mark '{mark}' does not exist."),
                    )
                })?;
                if let Some(end_arg) = args.get(2) {
                    if end_arg.is_string() {
                        let mark = end_arg.to_string(ctx)?.to_std_string_lossy();
                        end = mark_time(state, &mark).ok_or_else(|| {
                            throw_dom_exception(
                                ctx,
                                "SyntaxError",
                                &format!("Failed to execute 'measure' on 'Performance': The mark '{mark}' does not exist."),
                            )
                        })?;
                    }
                }
            }
            Some(v) => {
                if let Some(opts) = v.as_object() {
                    let read_time = |opts: &JsObject,
                                     key: &str,
                                     ctx: &mut Context|
                     -> Result<Option<f64>, BoaError> {
                        match opts.get(boa_engine::JsString::from(key), ctx) {
                            Ok(value) if value.is_string() => {
                                let mark = value.to_string(ctx)?.to_std_string_lossy();
                                match mark_time(state, &mark) {
                                    Some(t) => Ok(Some(t)),
                                    None => Err(throw_dom_exception(
                                        ctx,
                                        "SyntaxError",
                                        &format!("Failed to execute 'measure' on 'Performance': The mark '{mark}' does not exist."),
                                    )),
                                }
                            }
                            Ok(value) => Ok(value.as_number()),
                            Err(_) => Ok(None),
                        }
                    };
                    let opt_start = read_time(&opts, "start", ctx)?;
                    let opt_end = read_time(&opts, "end", ctx)?;
                    let opt_duration = opts
                        .get(js_string!("duration"), ctx)
                        .ok()
                        .and_then(|v| v.as_number());
                    match (opt_start, opt_end, opt_duration) {
                        (Some(s), Some(e), _) => {
                            start = s;
                            end = e;
                        }
                        (Some(s), None, Some(d)) => {
                            start = s;
                            end = s + d;
                        }
                        (None, Some(e), Some(d)) => {
                            start = e - d;
                            end = e;
                        }
                        (Some(s), None, None) => {
                            start = s;
                            end = now;
                        }
                        (None, Some(e), None) => {
                            start = 0.0;
                            end = e;
                        }
                        _ => {}
                    }
                    if let Ok(detail) = opts.get(js_string!("detail"), ctx) {
                        if !detail.is_undefined() && !detail.is_null() {
                            let id = next_ref_id(state);
                            store_in_refs(state, &format!("__cb_{id}"), detail, ctx);
                            detail_ref = Some(id);
                        }
                    }
                }
            }
        }
        if end < start {
            return Err(type_error(
                "Failed to execute 'measure' on 'Performance': end time cannot be before start time.",
            ));
        }
        let entry = PerfEntry {
            name,
            entry_type: "measure",
            start_time: start,
            duration: end - start,
            detail_ref,
        };
        state.borrow_mut().perf_entries.push(entry.clone());
        queue_perf_entry(ctx, state, &entry);
        Ok(BoaValue::from(perf_entry_object(ctx, state, &entry)))
    });
    set_method(performance, ctx, state, "getEntries", 0, |_this, _args, state, ctx| {
        let mut entries = vec![navigation_entry(state)];
        entries.extend(state.borrow().perf_entries.iter().cloned());
        entries.sort_by(|a, b| a.start_time.partial_cmp(&b.start_time).unwrap());
        let values: Vec<BoaValue> = entries
            .iter()
            .map(|e| BoaValue::from(perf_entry_object(ctx, state, e)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    set_method(performance, ctx, state, "getEntriesByType", 1, |_this, args, state, ctx| {
        let wanted = arg_string(args, 0, ctx)?;
        let mut entries: Vec<PerfEntry> = Vec::new();
        if wanted == "navigation" {
            entries.push(navigation_entry(state));
        }
        entries.extend(
            state
                .borrow()
                .perf_entries
                .iter()
                .filter(|e| e.entry_type == wanted)
                .cloned(),
        );
        let values: Vec<BoaValue> = entries
            .iter()
            .map(|e| BoaValue::from(perf_entry_object(ctx, state, e)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    set_method(performance, ctx, state, "getEntriesByName", 1, |_this, args, state, ctx| {
        let wanted = arg_string(args, 0, ctx)?;
        let wanted_type = match args.get(1) {
            Some(v) if !v.is_undefined() => Some(v.to_string(ctx)?.to_std_string_lossy()),
            _ => None,
        };
        let entries: Vec<PerfEntry> = state
            .borrow()
            .perf_entries
            .iter()
            .filter(|e| {
                e.name == wanted
                    && wanted_type
                        .as_deref()
                        .is_none_or(|t| e.entry_type == t)
            })
            .cloned()
            .collect();
        let values: Vec<BoaValue> = entries
            .iter()
            .map(|e| BoaValue::from(perf_entry_object(ctx, state, e)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    for (name, entry_type) in [("clearMarks", "mark"), ("clearMeasures", "measure")] {
        set_method(performance, ctx, state, name, 0, move |_this, args, state, ctx| {
            let wanted = match args.first() {
                Some(v) if !v.is_undefined() => {
                    Some(v.to_string(ctx)?.to_std_string_lossy())
                }
                _ => None,
            };
            let removed: Vec<Option<u64>> = {
                let mut borrowed = state.borrow_mut();
                let mut removed = Vec::new();
                borrowed.perf_entries.retain(|e| {
                    let drop = e.entry_type == entry_type
                        && wanted.as_deref().is_none_or(|w| e.name == w);
                    if drop {
                        removed.push(e.detail_ref);
                    }
                    !drop
                });
                removed
            };
            for detail_ref in removed.into_iter().flatten() {
                delete_from_refs(state, &format!("__cb_{detail_ref}"), ctx);
            }
            Ok(BoaValue::undefined())
        });
    }
    set_method(
        performance,
        ctx,
        state,
        "clearResourceTimings",
        0,
        |_this, _args, _state, _ctx| Ok(BoaValue::undefined()),
    );
    // M241: performance.toJSON() -> { timeOrigin } (spec).
    set_method(performance, ctx, state, "toJSON", 0, |_this, _args, state, ctx| {
        let obj = ObjectInitializer::new(ctx).build();
        let time_origin = state.borrow().shared.borrow().time_origin_epoch_ms;
        let _ = obj.set(
            js_string!("timeOrigin"),
            BoaValue::from(time_origin),
            false,
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    // Legacy `performance.navigation` (type 0 = navigate;
    // redirect count is not tracked — reported 0).
    let navigation = ObjectInitializer::new(ctx).build();
    let _ = navigation.set(js_string!("type"), BoaValue::from(0.0), false, ctx);
    let _ = navigation.set(js_string!("redirectCount"), BoaValue::from(0.0), false, ctx);
    let _ = performance.set(js_string!("navigation"), navigation, false, ctx);
}


// ---------------------------------------------------------------------------
// navigator.geolocation (M250)
// ---------------------------------------------------------------------------

/// Coordinates payload (plain Rust data; empty Trace sound).
#[derive(Debug, Clone)]
struct GeoCoordsData {
    latitude: f64,
    longitude: f64,
    accuracy: f64,
    altitude: Option<f64>,
    altitude_accuracy: Option<f64>,
    heading: Option<f64>,
    speed: Option<f64>,
}
unsafe impl Trace for GeoCoordsData {
    custom_trace!(this, _mark, {});
}
impl Finalize for GeoCoordsData {}
impl JsData for GeoCoordsData {}

#[derive(Debug)]
struct GeoPositionData {
    coords: GeoCoordsData,
    timestamp: f64,
}
unsafe impl Trace for GeoPositionData {
    custom_trace!(this, _mark, {});
}
impl Finalize for GeoPositionData {}
impl JsData for GeoPositionData {}

#[derive(Debug)]
struct GeoErrorData {
    code: u8,
    message: String,
}
unsafe impl Trace for GeoErrorData {
    custom_trace!(this, _mark, {});
}
impl Finalize for GeoErrorData {}
impl JsData for GeoErrorData {}

#[derive(Debug, Default)]
struct GeolocationData {
    watches: RefCell<std::collections::HashMap<i64, ()>>,
    next_watch: std::cell::Cell<i64>,
}
unsafe impl Trace for GeolocationData {
    custom_trace!(this, _mark, {});
}
impl Finalize for GeolocationData {}
impl JsData for GeolocationData {}

fn geo_proto(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    key: &str,
) -> Result<JsObject, BoaError> {
    get_from_refs(state, key, ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("geolocation prototype not installed"))
}

fn make_geo_position(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    coords: GeoCoordsData,
) -> Result<JsObject, BoaError> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0);
    let proto = geo_proto(state, ctx, "__geolocation_position_proto")?;
    Ok(ObjectInitializer::with_native_data_and_proto(
        GeoPositionData { coords, timestamp },
        proto,
        ctx,
    )
    .build())
}

fn make_geo_error(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    code: u8,
    message: &str,
) -> Result<JsObject, BoaError> {
    let proto = geo_proto(state, ctx, "__geolocation_position_error_proto")?;
    Ok(ObjectInitializer::with_native_data_and_proto(
        GeoErrorData {
            code,
            message: message.to_string(),
        },
        proto,
        ctx,
    )
    .build())
}

/// Resolve one geolocation request against permission state
/// + override. Honest outcomes only: explicit denied (or an
/// insecure context) is PERMISSION_DENIED; an error override
/// or no override/provider is POSITION_UNAVAILABLE; only an
/// override's coordinates ever succeed — coordinates are
/// never fabricated.
fn geo_outcome(
    state: &Rc<RefCell<HostState>>,
) -> Result<GeoCoordsData, (u8, &'static str)> {
    use crate::runtime::GeolocationOverride;
    if !crate::bindings::is_secure_context(state) {
        return Err((1, "geolocation requires a secure context"));
    }
    let shared_rc = state.borrow().shared.clone();
    let explicit: Option<String> = {
        let shared = shared_rc.borrow();
        let origin = shared.document_url.as_deref().and_then(origin_of);
        shared.clipboard.as_ref().and_then(|store| {
            store
                .borrow()
                .permission_state("geolocation", origin.as_deref())
                .map(|s| s.to_string())
        })
    };
    let over = shared_rc
        .borrow()
        .geolocation_override
        .borrow()
        .clone();
    if explicit.as_deref() == Some("denied") {
        return Err((1, "geolocation permission denied"));
    }
    match over {
        Some(GeolocationOverride::Coordinates {
            latitude,
            longitude,
            accuracy,
            altitude,
            altitude_accuracy,
            heading,
            speed,
        }) => Ok(GeoCoordsData {
            latitude,
            longitude,
            accuracy,
            altitude,
            altitude_accuracy,
            heading,
            speed,
        }),
        Some(GeolocationOverride::PositionUnavailable) => {
            Err((2, "position unavailable (emulated error)"))
        }
        None => Err((2, "position unavailable: no geolocation provider")),
    }
}

/// Deliver a geolocation callback asynchronously (GenericJob,
/// the queueMicrotask vehicle — callbacks never fire
/// synchronously inside getCurrentPosition/watchPosition).
fn schedule_geo_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    success: JsObject,
    error: Option<JsObject>,
    outcome: Result<GeoCoordsData, (u8, &'static str)>,
) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                match &outcome {
                    Ok(coords) => {
                        if let Ok(pos) =
                            make_geo_position(&state2, ctx, coords.clone())
                        {
                            if let Some(f) = JsFunction::from_object(success.clone()) {
                                let _ = f.call(
                                    &BoaValue::undefined(),
                                    &[BoaValue::from(pos)],
                                    ctx,
                                );
                            }
                        }
                    }
                    Err((code, message)) => {
                        if let Some(error) = &error {
                            if let Ok(err) =
                                make_geo_error(&state2, ctx, *code, message)
                            {
                                if let Some(f) = JsFunction::from_object(error.clone()) {
                                    let _ = f.call(
                                        &BoaValue::undefined(),
                                        &[BoaValue::from(err)],
                                        ctx,
                                    );
                                }
                            }
                        }
                    }
                }
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

fn geo_callbacks(
    args: &[BoaValue],
    method: &str,
) -> Result<(JsObject, Option<JsObject>), BoaError> {
    let success = args
        .first()
        .and_then(|v| v.as_object())
        .filter(|o| JsFunction::from_object(o.clone()).is_some())
        .ok_or_else(|| {
            type_error(format!(
                "Failed to execute '{method}' on 'Geolocation': parameter 1 is not of type 'Function'."
            ))
        })?;
    let error = match args.get(1) {
        None => None,
        Some(v) if v.is_null() || v.is_undefined() => None,
        Some(v) => Some(
            v.as_object()
                .filter(|o| JsFunction::from_object(o.clone()).is_some())
                .ok_or_else(|| {
                    type_error(format!(
                        "Failed to execute '{method}' on 'Geolocation': parameter 2 is not of type 'Function'."
                    ))
                })?,
        ),
    };
    Ok((success, error))
}

fn build_geolocation(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    if let Some(obj) = get_from_refs(state, "__geolocation", ctx).and_then(|v| v.as_object()) {
        return Ok(obj);
    }
    let proto = geo_proto(state, ctx, "__geolocation_proto")
        .map_err(|e| crate::runtime::JsError::new(e.to_string()))?;
    let obj = ObjectInitializer::with_native_data_and_proto(
        GeolocationData::default(),
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, "__geolocation", BoaValue::from(obj.clone()), ctx);
    Ok(obj)
}

/// Install Geolocation interface globals through the
/// registry (all illegal constructors) + protos.
fn install_geolocation_interfaces(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // GeolocationCoordinates proto: getters over native data.
    let coords_proto = JsObject::with_object_proto(ctx.intrinsics());
    for (name, pick) in [
        ("latitude", 0usize),
        ("longitude", 1),
        ("accuracy", 2),
        ("altitude", 3),
        ("altitudeAccuracy", 4),
        ("heading", 5),
        ("speed", 6),
    ] {
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, _state, _ctx| {
                let Some(obj) = this.as_object() else {
                    return Err(type_error("called on a non-GeolocationCoordinates object"));
                };
                let Some(data) = obj.downcast_ref::<GeoCoordsData>() else {
                    return Err(type_error("called on a non-GeolocationCoordinates object"));
                };
                let value = match pick {
                    0 => Some(data.latitude),
                    1 => Some(data.longitude),
                    2 => Some(data.accuracy),
                    3 => data.altitude,
                    4 => data.altitude_accuracy,
                    5 => data.heading,
                    _ => data.speed,
                };
                Ok(match value {
                    Some(v) => BoaValue::from(v),
                    None => BoaValue::null(),
                })
            },
        );
        define_accessor(&coords_proto, name, Some(get), None, ctx)?;
    }
    store_in_refs(
        state,
        "__geolocation_coordinates_proto",
        BoaValue::from(coords_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "GeolocationCoordinates",
        &coords_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "GeolocationCoordinates",
        BoaValue::from(ctor),
    )?;

    // GeolocationPosition proto.
    let position_proto = JsObject::with_object_proto(ctx.intrinsics());
    let get = native_fn(ctx, "get coords", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("called on a non-GeolocationPosition object"));
        };
        let coords = {
            let Some(data) = obj.downcast_ref::<GeoPositionData>() else {
                return Err(type_error("called on a non-GeolocationPosition object"));
            };
            data.coords.clone()
        };
        let proto = geo_proto(state, ctx, "__geolocation_coordinates_proto")?;
        Ok(BoaValue::from(
            ObjectInitializer::with_native_data_and_proto(coords, proto, ctx).build(),
        ))
    });
    define_accessor(&position_proto, "coords", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get timestamp", 0, state, |this, _args, _state, _ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("called on a non-GeolocationPosition object"));
        };
        let Some(data) = obj.downcast_ref::<GeoPositionData>() else {
            return Err(type_error("called on a non-GeolocationPosition object"));
        };
        Ok(BoaValue::from(data.timestamp))
    });
    define_accessor(&position_proto, "timestamp", Some(get), None, ctx)?;
    store_in_refs(
        state,
        "__geolocation_position_proto",
        BoaValue::from(position_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "GeolocationPosition",
        &position_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "GeolocationPosition",
        BoaValue::from(ctor),
    )?;

    // GeolocationPositionError proto + constants.
    let error_proto = JsObject::with_object_proto(ctx.intrinsics());
    for (name, code) in [
        ("PERMISSION_DENIED", 1.0),
        ("POSITION_UNAVAILABLE", 2.0),
        ("TIMEOUT", 3.0),
    ] {
        crate::bindings::define_data(
            &error_proto,
            name,
            BoaValue::from(code),
            false,
            true,
            false,
            ctx,
        )?;
    }
    let get = native_fn(ctx, "get code", 0, state, |this, _args, _state, _ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("called on a non-GeolocationPositionError object"));
        };
        let Some(data) = obj.downcast_ref::<GeoErrorData>() else {
            return Err(type_error("called on a non-GeolocationPositionError object"));
        };
        Ok(BoaValue::from(f64::from(data.code)))
    });
    define_accessor(&error_proto, "code", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get message", 0, state, |this, _args, _state, _ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("called on a non-GeolocationPositionError object"));
        };
        let Some(data) = obj.downcast_ref::<GeoErrorData>() else {
            return Err(type_error("called on a non-GeolocationPositionError object"));
        };
        Ok(js_str(&data.message))
    });
    define_accessor(&error_proto, "message", Some(get), None, ctx)?;
    store_in_refs(
        state,
        "__geolocation_position_error_proto",
        BoaValue::from(error_proto.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "GeolocationPositionError",
        &error_proto,
    )?;
    // Constants also on the constructor (spec).
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        for (name, code) in [
            ("PERMISSION_DENIED", 1.0),
            ("POSITION_UNAVAILABLE", 2.0),
            ("TIMEOUT", 3.0),
        ] {
            crate::bindings::define_data(
                &ctor_obj,
                name,
                BoaValue::from(code),
                false,
                true,
                false,
                ctx,
            )?;
        }
    }
    crate::interface_registry::define_interface_global(
        ctx,
        "GeolocationPositionError",
        BoaValue::from(ctor),
    )?;

    // Geolocation proto: the three methods.
    let geo_proto_obj = JsObject::with_object_proto(ctx.intrinsics());
    set_method(
        &geo_proto_obj,
        ctx,
        state,
        "getCurrentPosition",
        1,
        |_this, args, state, ctx| {
            let (success, error) = geo_callbacks(args, "getCurrentPosition")?;
            let outcome = geo_outcome(state);
            schedule_geo_delivery(ctx, state, success, error, outcome);
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &geo_proto_obj,
        ctx,
        state,
        "watchPosition",
        1,
        |this, args, state, ctx| {
            let (success, error) = geo_callbacks(args, "watchPosition")?;
            let id = {
                let Some(obj) = this.as_object() else {
                    return Err(type_error("called on a non-Geolocation object"));
                };
                let Some(data) = obj.downcast_ref::<GeolocationData>() else {
                    return Err(type_error("called on a non-Geolocation object"));
                };
                let id = data.next_watch.get() + 1;
                data.next_watch.set(id);
                data.watches.borrow_mut().insert(id, ());
                id
            };
            // One delivery per watch registration; override
            // changes do not re-notify existing watches
            // (recorded remainder).
            let outcome = geo_outcome(state);
            schedule_geo_delivery(ctx, state, success, error, outcome);
            Ok(BoaValue::from(id as f64))
        },
    );
    set_method(
        &geo_proto_obj,
        ctx,
        state,
        "clearWatch",
        1,
        |this, args, _state, ctx| {
            let id = args
                .first()
                .and_then(|v| v.to_number(ctx).ok())
                .unwrap_or(0.0) as i64;
            if let Some(obj) = this.as_object() {
                if let Some(data) = obj.downcast_ref::<GeolocationData>() {
                    data.watches.borrow_mut().remove(&id);
                }
            }
            Ok(BoaValue::undefined())
        },
    );
    store_in_refs(
        state,
        "__geolocation_proto",
        BoaValue::from(geo_proto_obj.clone()),
        ctx,
    );
    let ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "Geolocation",
        &geo_proto_obj,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "Geolocation",
        BoaValue::from(ctor),
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// install
// ---------------------------------------------------------------------------

/// Install the M234 batch on the window global. Called at
/// the end of `install_globals` (navigator/performance
/// singletons already exist and are augmented in place).
pub(crate) fn install_navigator_window(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    install_geolocation_interfaces(ctx, state)?;
    install_perf_observer(global, ctx, state)?;
    // navigator + performance augmentation.
    if let Some(nav) = global
        .get(js_string!("navigator"), ctx)
        .ok()
        .and_then(|v| v.as_object())
    {
        augment_navigator(&nav, ctx, state)?;
        crate::service_worker::install_container(&nav, ctx, state)?;
    }
    if let Some(performance) = global
        .get(js_string!("performance"), ctx)
        .ok()
        .and_then(|v| v.as_object())
    {
        augment_performance(&performance, ctx, state);
    }

    // self === window === global.
    global
        .set(js_string!("self"), global.clone(), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    nav_getter(global, ctx, state, "screen", |state, ctx| {
        build_screen(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(global, ctx, state, "visualViewport", |state, ctx| {
        build_visual_viewport(ctx, state)
            .map(BoaValue::from)
            .map_err(|e| type_error(e.message))
    })?;
    nav_getter(global, ctx, state, "origin", |state, _ctx| {
        let doc_url = state.borrow().shared.borrow().document_url.clone();
        Ok(js_str(
            doc_url
                .as_deref()
                .and_then(origin_of)
                .as_deref()
                .unwrap_or("null"),
        ))
    })?;
    for (name, axis) in [("outerWidth", 0usize), ("outerHeight", 1)] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, state, _ctx| {
            let (w, h) = viewport(state);
            Ok(BoaValue::from(if axis == 0 { w } else { h }))
        });
        define_accessor(global, name, Some(get), None, ctx)?;
    }
    for name in ["screenX", "screenY", "screenLeft", "screenTop"] {
        nav_getter(global, ctx, state, name, |_state, _ctx| {
            Ok(BoaValue::from(0.0))
        })?;
    }
    nav_getter(global, ctx, state, "crossOriginIsolated", |_state, _ctx| {
        Ok(js_bool(false))
    })?;
    // Legacy window.status (read/write string).
    let get = native_fn(ctx, "get status", 0, state, |_this, _args, state, _ctx| {
        Ok(js_str(&state.borrow().window_status))
    });
    let set = native_fn(ctx, "set status", 1, state, |_this, args, state, ctx| {
        let value = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        state.borrow_mut().window_status = value;
        Ok(BoaValue::undefined())
    });
    define_accessor(global, "status", Some(get), Some(set), ctx)?;

    // Dialogs (M245): when a BiDi session is handling user
    // prompts, the prompt hook blocks this thread until
    // `browsingContext.handleUserPrompt` (or its bound)
    // decides; with no handler the hook returns `None` and
    // the dialog auto-dismisses exactly as before
    // (confirm -> false, prompt -> null).
    set_method(global, ctx, state, "alert", 0, |_this, args, state, ctx| {
        let message = dialog_message(args, ctx);
        let _ = run_prompt_hook(state, "alert", &message, None);
        Ok(BoaValue::undefined())
    });
    set_method(global, ctx, state, "confirm", 0, |_this, args, state, ctx| {
        let message = dialog_message(args, ctx);
        let accepted = run_prompt_hook(state, "confirm", &message, None)
            .map(|(accepted, _)| accepted)
            .unwrap_or(false);
        Ok(js_bool(accepted))
    });
    set_method(global, ctx, state, "prompt", 0, |_this, args, state, ctx| {
        let message = dialog_message(args, ctx);
        let default = match args.get(1) {
            Some(v) if !v.is_undefined() => {
                Some(v.to_string(ctx).map(|s| s.to_std_string_lossy()).unwrap_or_default())
            }
            _ => None,
        };
        match run_prompt_hook(state, "prompt", &message, default.as_deref()) {
            Some((true, user_text)) => Ok(js_str(
                user_text.as_deref().or(default.as_deref()).unwrap_or(""),
            )),
            Some((false, _)) => Ok(BoaValue::null()),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(global, ctx, state, "print", 0, |_this, _args, _state, _ctx| {
        Ok(BoaValue::undefined())
    });
    // M241: window.stop/find/moveTo/resizeTo/event (audit
    // M240: all absent). Honest headless semantics:
    // - stop(): loading is engine-driven outside bindings;
    //   nothing in flight is cancellable from here — no-op.
    // - find(text): real case-insensitive search over the
    //   document text; returns whether found. It does not
    //   move the selection (recorded remainder).
    // - moveTo/resizeTo: the window cannot be moved/resized
    //   by script (spec no-op for non-window-opened contexts
    //   in practice; headless viewport is host-owned).
    // - event: the event currently being dispatched
    //   (events.rs maintains __current_event), else undefined.
    set_method(global, ctx, state, "stop", 0, |_this, _args, _state, _ctx| {
        Ok(BoaValue::undefined())
    });
    set_method(global, ctx, state, "find", 0, |_this, args, state, ctx| {
        let needle = match args.first() {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => return Ok(js_bool(false)),
        };
        if needle.is_empty() {
            return Ok(js_bool(false));
        }
        let case_sensitive = args
            .get(1)
            .is_some_and(|v| v.to_boolean());
        let root = state.borrow().shared.borrow().document_root.clone();
        let text = veyra_dom::text_content(&root);
        let found = if case_sensitive {
            text.contains(&needle)
        } else {
            text.to_lowercase().contains(&needle.to_lowercase())
        };
        Ok(js_bool(found))
    });
    for name in ["moveTo", "resizeTo"] {
        set_method(global, ctx, state, name, 2, |_this, _args, _state, _ctx| {
            Ok(BoaValue::undefined())
        });
    }
    let get_event = native_fn(ctx, "get event", 0, state, |_this, _args, state, ctx| {
        Ok(get_from_refs(state, "__current_event", ctx).unwrap_or(BoaValue::undefined()))
    });
    define_accessor(global, "event", Some(get_event), None, ctx)?;

    set_method(
        global,
        ctx,
        state,
        "requestIdleCallback",
        1,
        |_this, args, state, ctx| {
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error(
                    "requestIdleCallback requires a function argument",
                ));
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Err(type_error(
                    "requestIdleCallback requires a function argument",
                ));
            }
            let timeout = args
                .get(1)
                .and_then(|v| v.as_object())
                .and_then(|opts| opts.get(js_string!("timeout"), ctx).ok())
                .and_then(|v| v.as_number())
                .filter(|n| *n >= 0.0)
                .map(|n| Duration::from_secs_f64(n / 1000.0));
            let ref_id = next_ref_id(state);
            store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
            let id = {
                let mut borrowed = state.borrow_mut();
                let id = borrowed.next_idle_id;
                borrowed.next_idle_id += 1;
                borrowed.idle_callbacks.push(crate::runtime::IdleCallback {
                    id,
                    ref_id,
                    registered: Instant::now(),
                    timeout,
                });
                id
            };
            Ok(BoaValue::from(id as f64))
        },
    );
    set_method(
        global,
        ctx,
        state,
        "cancelIdleCallback",
        1,
        |_this, args, state, ctx| {
            if let Some(id) = args.first().and_then(|v| v.as_number()) {
                let removed: Vec<u64> = {
                    let mut borrowed = state.borrow_mut();
                    let mut removed = Vec::new();
                    borrowed.idle_callbacks.retain(|cb| {
                        if cb.id == id as u64 {
                            removed.push(cb.ref_id);
                            false
                        } else {
                            true
                        }
                    });
                    removed
                };
                for ref_id in removed {
                    delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
                }
            }
            Ok(BoaValue::undefined())
        },
    );

    install_event_target_ctor(global, ctx, state)?;
    install_element_ctors(global, ctx, state)?;
    install_dom_matrix_point(global, ctx, state)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_multiply_translate_scale() {
        let t = parse_matrix_string("translate(10px, 20px)").unwrap();
        let s = parse_matrix_string("scale(2, 3)").unwrap();
        let m = t.multiply(&s);
        // (1,1) → scale (2,3) → translate (12,23)
        assert_eq!(transform_point(&m, [1.0, 1.0, 0.0, 1.0]), [12.0, 23.0, 0.0, 1.0]);
        assert!(m.is2d);
    }

    #[test]
    fn matrix_inverse_round_trip() {
        let m = parse_matrix_string("matrix(2, 0.5, -1, 3, 10, 20)").unwrap();
        let inv = m.inverse().unwrap();
        let product = m.multiply(&inv);
        for (i, v) in product.m.iter().enumerate() {
            let expected = if matches!(i, 0 | 5 | 10 | 15) { 1.0 } else { 0.0 };
            assert!((v - expected).abs() < 1e-9, "m[{i}]={v}");
        }
        let singular = parse_matrix_string("scale(0)").unwrap();
        assert!(singular.inverse().is_none());
    }

    #[test]
    fn matrix_rotate_quarter_turn() {
        let m = parse_matrix_string("rotate(90deg)").unwrap();
        let p = transform_point(&m, [1.0, 0.0, 0.0, 1.0]);
        assert!(p[0].abs() < 1e-9 && (p[1] - 1.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn language_from_env_shape() {
        // Whatever the host env, the shape is a BCP47-ish tag.
        let lang = engine_language();
        assert!(lang.len() >= 2, "{lang}");
        assert!(lang.bytes().next().unwrap().is_ascii_alphabetic());
    }
}
