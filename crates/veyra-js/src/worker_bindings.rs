//! `Worker` (M120) — Tier 1 dedicated workers, same-thread.
//!
//! Design (plan §3.1, with two corrections recorded in the eval
//! doc): a worker is ONE more `BoaRuntime` per tab, created by
//! the engine from a deferred `WorkerAction` (the M57/M66/M67
//! pattern — a binding never creates a runtime inline, the
//! engine is mid-evaluation when JS runs). The worker runs on
//! the ENGINE thread, ticked by `Engine::tick_js` like a
//! sandbox realm — NOT on its own thread: the plan's "own
//! thread" is wrong for Boa 0.22.0, whose `Context` holds
//! `Rc<dyn HostHooks>` (`boa_engine-0.22.0/src/context/mod.rs`,
//! `host_hooks: Rc<...>`), so a `Context` is `!Send` and cannot
//! move to another thread. A long worker script blocks the
//! engine exactly like a long page script — the honest
//! limitation, same as a sandbox timer.
//!
//! The page side is a host object (`WorkerState`, the WS
//! pattern from `ws_bindings.rs`): the `Worker` object lives in
//! `__veyra_refs` as `__worker_<id>`, listeners + `on*`
//! handlers live in its state, `postMessage` / `terminate`
//! queue into the tab's shared state. The worker side is a
//! separate global scope (`install_worker_globals`): `self` /
//! `postMessage` / `onmessage` (+ `addEventListener("message")`)
//! / `setTimeout` / `setInterval` (+ clear) / `console` /
//! `URL` / `Event` / `CustomEvent` / `MessageEvent` / `crypto`
//! / `navigator` (M172) / `Headers` (M172) / `close()`. NO
//! `window` / `document` / DOM, NO `fetch` /
//! `importScripts` / `XMLHttpRequest` / `WebSocket` / storage /
//! `location` / `performance` — those are Tier 2
//! (see the eval doc §3), and their absence is observable and
//! honest (`typeof fetch === "undefined"` in a worker).
//!
//! `postMessage` transfers structured-clone values (M197)
//! through the shared clone converter (`clone_js_value` /
//! `idb_value_to_boa`, the M196 graph): Date/Map/Set/bigint/
//! circular/Error/DOMException all survive; functions and
//! symbols throw `DataCloneError`. No transfer list.
//! A `postMessage` to a worker that has not been created yet
//! (the create action drains only in `after_js_for`) is
//! QUEUED per host object and moved into the worker's inbound
//! queue on creation, so `new Worker(...); w.postMessage(...)`
//! in one evaluate works.
//!
//! Delivery is asynchronous in both directions, through the
//! shared queues (`SharedDocState::worker_inbound` /
//! `worker_outbound`): the page's `postMessage` lands in the
//! worker's inbound queue and is dispatched by the worker
//! runtime's `tick` (the WS pump point); the worker's
//! `postMessage` lands in the outbound queue and is dispatched
//! at the page's `Worker` object by the engine's
//! `after_js_for` drain. No message ever fires synchronously
//! inside `postMessage`.
//!
//! Lifecycle (spec, corrected — see the eval doc): a worker
//! whose script finishes STAYS alive (its event loop persists
//! for timers and messages); it dies only on `terminate()` /
//! `close()` / navigation of the owning page. A script that
//! throws at load still creates the realm — the throw is
//! recorded in the worker runtime's `script_errors` and
//! surfaces as the page's `pageerror` via the actor's
//! per-realm error diff (the Puppeteer "Match CDP" behavior).
//! A script that cannot be FETCHED never creates a realm: the
//! `Worker` object gets an `error` event instead.
//!
//! Nested workers are NOT in Tier 1: the worker scope has no
//! `Worker` constructor (a `new Worker()` there is a
//! `ReferenceError`), so no nested realm can be created. The
//! owner of every Tier 1 worker is the tab's default window
//! realm (`realm-<tab>`), whatever realm of the tab created it
//! — a sandbox-created worker is owned by the window realm
//! (Tier 2 refines this; see the eval doc §6).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, define_data, delete_from_refs,
    get_from_refs, is_secure_context, js_bool, js_str, make_native, native_fn, next_ref_id,
    parse_listener_options, resolve_url_input, set_method, store_in_refs, syntax_error,
    this_event_state, throw_dom_exception, type_error, wrap_error_event_with_values,
    wrap_event, EventState,
};
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry, TimerKind, WorkerAction};
use veyra_core::VEYRA_USER_AGENT;

/// Mutable state of one `Worker` instance (page side). Plain
/// Rust data only (listener callbacks live in `__veyra_refs`
/// by ref id), so the empty `Trace` on `WorkerData` is sound
/// (the `WsData` pattern).
#[derive(Debug)]
pub(crate) struct WorkerState {
    /// Ref id; the object lives in `__veyra_refs` as
    /// `__worker_<id>`.
    pub id: u64,
    /// Engine-assigned worker id (`None` until the create
    /// action drains in `after_js_for`).
    pub worker_id: Option<u64>,
    /// `addEventListener` listeners + `on*` handlers, by type,
    /// in registration order.
    pub listeners: HashMap<String, Vec<ListenerEntry>>,
    /// Live `on*` handler per type (at most one, like
    /// `window_on_handlers`).
    pub on_handlers: HashMap<String, u64>,
    /// Set by `terminate()` / a failed load: further
    /// `postMessage` calls are dropped, `terminate()` is a
    /// no-op.
    pub terminated: bool,
}

/// JS projection of a `Worker`. Holds only the shared Rust
/// state, so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct WorkerData {
    pub state: Rc<RefCell<WorkerState>>,
}

unsafe impl Trace for WorkerData {
    custom_trace!(this, _mark, {});
}

impl Finalize for WorkerData {}

impl JsData for WorkerData {}

/// `this` must be a `Worker` wrapper.
fn this_worker(this: &BoaValue) -> Result<Rc<RefCell<WorkerState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Worker object"));
    };
    let Some(data) = obj.downcast_ref::<WorkerData>() else {
        return Err(type_error("method called on a non-Worker object"));
    };
    Ok(data.state.clone())
}

/// `this` as both the wrapper object (for event dispatch) and
/// the shared state.
fn this_worker_obj(this: &BoaValue) -> Result<(JsObject, Rc<RefCell<WorkerState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Worker object"));
    };
    let state = this_worker(this)?;
    Ok((obj, state))
}

/// Marker native data for a `MessageEvent` object (the
/// `SelectionData` pattern): the event's `data` / `origin`
/// ride as ordinary own properties, never in Rust data, so
/// no GC tracing of a `BoaValue` is needed.
#[derive(Debug)]
pub(crate) struct MessageEventData;

unsafe impl Trace for MessageEventData {
    custom_trace!(this, _mark, {});
}

impl Finalize for MessageEventData {}

impl JsData for MessageEventData {}

/// Build a `MessageEvent` object: a plain object whose
/// prototype is the `MessageEvent` prototype (so `event
/// instanceof MessageEvent` holds) with own `data` / `origin`
/// properties. No native data holds the `BoaValue` — the data
/// rides as an ordinary own property, so no GC tracing is
/// needed. `origin` is the empty string in Tier 1 (same-origin
/// only — there is no other origin to report).
fn make_message_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    data: BoaValue,
) -> Result<JsObject, BoaError> {
    let proto = get_from_refs(state, "__message_event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    let obj = ObjectInitializer::with_native_data_and_proto(MessageEventData, proto, ctx).build();
    obj.set(js_string!("data"), data, false, ctx)?;
    obj.set(js_string!("origin"), js_str(""), false, ctx)?;
    Ok(obj)
}

/// The `MessageEvent` constructor: `new MessageEvent(type[,
/// init])` builds the same plain-object shape as
/// `make_message_event` (`init.data` / `init.origin` when
/// given). Stored in `__veyra_refs` as
/// `__message_event_proto` (the prototype) and installed as
/// the global by `install_message_event`.
fn build_message_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    // M191: chain MessageEvent.prototype -> Event.prototype
    // when the Event prototype is installed (page realm), so
    // `event instanceof Event` holds for delivered messages.
    let proto = match get_from_refs(state, "__event_proto", ctx).and_then(|v| v.as_object()) {
        Some(event_proto) => {
            ObjectInitializer::with_native_data_and_proto(MessageEventData, event_proto, ctx).build()
        }
        None => JsObject::with_object_proto(ctx.intrinsics()),
    };
    store_in_refs(
        state,
        "__message_event_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );
    let native = make_native(state, |_this, args, state, ctx| {
        let init = args.get(1).and_then(|v| v.as_object());
        let data = match &init {
            Some(init) => init
                .get(js_string!("data"), ctx)
                .unwrap_or(BoaValue::undefined()),
            None => BoaValue::undefined(),
        };
        // M191: EventState-backed like a delivered message, so
        // `type`/`target`/`isTrusted` accessors work and
        // `instanceof Event` holds.
        let type_name = args
            .first()
            .and_then(|v| v.as_string())
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default();
        let mut flag = |key: &str| {
            init.as_ref()
                .and_then(|i| i.get(JsString::from(key), ctx).ok())
                .map(|v| v.to_boolean())
                .unwrap_or(false)
        };
        let event_state = Rc::new(RefCell::new(EventState::new(
            type_name,
            flag("bubbles"),
            flag("cancelable"),
            flag("composed"),
        )));
        let proto = get_from_refs(state, "__message_event_proto", ctx)
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
        let obj = crate::bindings::wrap_event_with_proto(event_state, &proto, ctx);
        let _ = obj.set(js_string!("data"), data, false, ctx);
        let _ = obj.set(js_string!("origin"), js_str(""), false, ctx);
        let _ = obj.set(js_string!("source"), BoaValue::null(), false, ctx);
        let _ = obj.set(js_string!("lastEventId"), js_str(""), false, ctx);
        let _ = obj.set(
            js_string!("ports"),
            BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(
                Vec::<BoaValue>::new(),
                ctx,
            )),
            false,
            ctx,
        );
        if let Some(init) = args.get(1).and_then(|v| v.as_object()) {
            for key in ["origin", "lastEventId", "source", "ports"] {
                if let Ok(value) = init.get(JsString::from(key), ctx) {
                    if !value.is_undefined() {
                        let _ = obj.set(JsString::from(key), value, false, ctx);
                    }
                }
            }
        }
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("MessageEvent")
        .length(2)
        .constructor(true)
        .build();
    // M191: link `MessageEvent.prototype` (instanceof was
    // broken — "function has non-object prototype").
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
    }
    Ok(ctor)
}

/// Install the `MessageEvent` constructor on the global
/// object. Called from `install_globals` (the page realm —
/// `MessageEvent` exists on `window` in browsers) and from
/// `install_worker_globals` (the worker scope).
pub(crate) fn install_message_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_message_event_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("MessageEvent"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// Dispatch one event at a `Worker` object: a real `Event`
/// object whose `target` / `currentTarget` are the worker
/// (via the M120 `EventState` fields), with `extra` plain
/// data properties attached. Listeners are snapshotted before
/// invoking (additions during the dispatch do not run in it),
/// `once` listeners removed after, a throwing listener
/// recorded as a script error without stopping the rest (the
/// WS dispatch pattern).
fn dispatch_worker_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    worker_obj: &JsObject,
    worker_state: &Rc<RefCell<WorkerState>>,
    event_type: &str,
    extra: &[(&str, BoaValue)],
) {
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_event(event_state.clone(), ctx, state);
    for (key, value) in extra {
        let _ = event_obj.set(js_string!(*key), value.clone(), false, ctx);
    }
    dispatch_worker_event_state(ctx, state, worker_obj, worker_state, &event_state, &event_obj);
}

/// Dispatch an already-constructed event at a `Worker`
/// object (`dispatchEvent`): the same listener walk as
/// `dispatch_worker_event`, but over the caller's
/// `EventState`. Returns `false` when the event was
/// cancelable and its default was prevented
/// (`dispatchEvent` semantics).
fn dispatch_worker_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    worker_obj: &JsObject,
    worker_state: &Rc<RefCell<WorkerState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = worker_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_worker_id = Some(id);
        borrowed.current_target_worker_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = worker_state
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let mut once_fired: Vec<u64> = Vec::new();
    for entry in &entries {
        // Existence check only: the callback is invoked by
        // ref id below (the WS dispatch pattern).
        let Some(_callback) = get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        if entry.once {
            once_fired.push(entry.ref_id);
        }
        let this = BoaValue::from(worker_obj.clone());
        match call_listener_callback(ctx, state, entry, event_state, &this, &[BoaValue::from(event_obj.clone())]) {
            Ok(_) => {}
            Err((err, thrown)) => {
                crate::events::record_and_report_callback_error(ctx, state, err, thrown);
            }
        }
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
    }
    if !once_fired.is_empty() {
        if let Some(list) = worker_state.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for ref_id in &once_fired {
            delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
        }
    }
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.current_target_worker_id = None;
        borrowed.end_target_dispatch();
    }
    !(event_state.borrow().cancelable && event_state.borrow().default_prevented)
}

/// The `Worker` prototype: `postMessage` / `terminate` /
/// `addEventListener` / `removeEventListener` /
/// `dispatchEvent` + `onmessage` / `onerror` accessors.
fn build_worker_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "postMessage", 1, |this, args, state, ctx| {
        let worker_state = this_worker(this)?;
        if worker_state.borrow().terminated {
            // A terminated worker drops messages silently
            // (spec: posting to a terminated worker is a no-op).
            return Ok(BoaValue::undefined());
        }
        let Some(value) = args.first() else {
            return Err(type_error("Worker.postMessage requires an argument"));
        };
        // M197: structured clone via the shared converter
        // (functions/symbols throw DataCloneError).
        let payload = crate::indexed_db_bindings::clone_js_value(value, ctx)?;
        let (worker_id, host_ref) = {
            let s = worker_state.borrow();
            (s.worker_id, s.id)
        };
        match worker_id {
            Some(id) => {
                state
                    .borrow()
                    .shared
                    .borrow()
                    .worker_inbound
                    .borrow_mut()
                    .entry(id)
                    .or_default()
                    .push_back(payload);
            }
            // Not created yet (the create action drains only
            // in `after_js_for`): queue per host object; the
            // engine moves these into the worker's inbound
            // queue on creation, preserving send order.
            None => {
                state
                    .borrow()
                    .shared
                    .borrow()
                    .worker_pending_by_host
                    .borrow_mut()
                    .entry(host_ref)
                    .or_default()
                    .push(payload);
            }
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "terminate", 0, |this, _args, state, _ctx| {
        let worker_state = this_worker(this)?;
        let mut borrowed = worker_state.borrow_mut();
        if borrowed.terminated {
            return Ok(BoaValue::undefined());
        }
        borrowed.terminated = true;
        // Realm-blind: the engine resolves the host ref to
        // the live worker (or drops the pending `Create` when
        // the worker never started) — see `WorkerAction`.
        let host_ref = borrowed.id;
        state
            .borrow()
            .shared
            .borrow()
            .worker_actions
            .borrow_mut()
            .push(WorkerAction::TerminateHost { host_ref });
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let worker_state = this_worker(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                // Non-callable listener: ignored per spec.
                return Ok(BoaValue::undefined());
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Ok(BoaValue::undefined());
            }
            let (capture, once, passive, abort_signal) = parse_listener_options(args.get(2), ctx)?;
            if abort_signal.as_ref().is_some_and(|s| s.borrow().aborted) {
                return Ok(BoaValue::undefined());
            }
            // Deduplicate: same listener + type + capture already
            // registered (spec).
            let existing: Vec<ListenerEntry> = worker_state
                .borrow()
                .listeners
                .get(&event_type)
                .cloned()
                .unwrap_or_default();
            for entry in &existing {
                if entry.capture != capture {
                    continue;
                }
                if let Some(stored) =
                    get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
                        .and_then(|v| v.as_object())
                {
                    if JsObject::equals(&stored, &callback) {
                        return Ok(BoaValue::undefined());
                    }
                }
            }
            let ref_id = next_ref_id(state);
            store_in_refs(
                state,
                &format!("__cb_{ref_id}"),
                BoaValue::from(callback),
                ctx,
            );
            worker_state
                .borrow_mut()
                .listeners
                .entry(event_type)
                .or_default()
                .push(ListenerEntry {
                    ref_id,
                    capture,
                    once,
                    passive,
                    abort_signal,
                });
            Ok(BoaValue::undefined())
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "removeEventListener",
        2,
        |this, args, state, ctx| {
            let worker_state = this_worker(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = worker_state
                .borrow()
                .listeners
                .get(&event_type)
                .cloned()
                .unwrap_or_default();
            let mut to_remove: Vec<u64> = Vec::new();
            for entry in &candidates {
                if entry.capture != capture {
                    continue;
                }
                if let Some(stored) =
                    get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
                        .and_then(|v| v.as_object())
                {
                    if JsObject::equals(&stored, &callback) {
                        to_remove.push(entry.ref_id);
                    }
                }
            }
            if !to_remove.is_empty() {
                if let Some(entries) = worker_state.borrow_mut().listeners.get_mut(&event_type) {
                    entries.retain(|e| !to_remove.contains(&e.ref_id));
                }
                for id in &to_remove {
                    delete_from_refs(state, &format!("__cb_{id}"), ctx);
                }
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "dispatchEvent",
        1,
        |this, args, state, ctx| {
            let (worker_obj, worker_state) = this_worker_obj(this)?;
            let Some(arg) = args.first() else {
                return Err(type_error("dispatchEvent requires an Event argument"));
            };
            let event_state = this_event_state(arg)?;
            if event_state.borrow().dispatching {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Event is already being dispatched",
                ));
            }
            let Some(event_obj) = arg.as_object() else {
                return Err(type_error("dispatchEvent requires an Event argument"));
            };
            let result = dispatch_worker_event_state(
                ctx,
                state,
                &worker_obj,
                &worker_state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    // `on*` handler properties.
    for (prop, event_type) in [("onmessage", "message"), ("onerror", "error")] {
        define_worker_on_handler(&proto, ctx, state, prop, event_type)?;
    }
    Ok(proto)
}

/// One `on*` handler property pair (`onmessage`, `onerror`)
/// on the `Worker` prototype (the WS `define_ws_on_handler`
/// pattern).
fn define_worker_on_handler(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &str,
    event_type: &str,
) -> Result<(), JsError> {
    let event_type_owned = event_type.to_string();
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
        let worker_state = this_worker(this)?;
        let handler = worker_state
            .borrow()
            .on_handlers
            .get(&event_type_owned)
            .copied();
        match handler {
            Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    let event_type_owned = event_type.to_string();
    let set = native_fn(
        ctx,
        &format!("set {prop}"),
        1,
        state,
        move |this, args, state, ctx| {
            let worker_state = this_worker(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_worker_on_handler(&worker_state, state, &event_type_owned, &value, ctx);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// Set (or clear) one `on*` handler on a `Worker` object:
/// the handler is a `ListenerEntry` in `listeners` (so it
/// fires in registration order with `addEventListener`
/// listeners) and its ref id is recorded in `on_handlers`
/// (so the getter finds it and a later set replaces it).
fn set_worker_on_handler(
    worker_state: &Rc<RefCell<WorkerState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    // Remove the live handler entry, if any.
    let old = worker_state
        .borrow_mut()
        .on_handlers
        .remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = worker_state.borrow_mut().listeners.get_mut(event_type) {
            list.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let Some(callback) = value.as_object() else {
        // Non-function clears, no throw.
        return;
    };
    if JsFunction::from_object(callback.clone()).is_none() {
        return;
    }
    let ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(callback.clone()),
        ctx,
    );
    worker_state
        .borrow_mut()
        .listeners
        .entry(event_type.to_string())
        .or_default()
        .push(ListenerEntry {
            ref_id,
            capture: false,
            once: false,
            passive: false,
            abort_signal: None,
        });
    worker_state
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
}

/// The `Worker` constructor function: `new Worker(url)`
/// resolves the URL against the document URL, creates the
/// page-side host object, queues a `WorkerAction::Create`
/// for the engine drain, and returns immediately — the
/// worker does not exist yet (no realm, no script fetch)
/// until `after_js_for` drains the action. (A constructor
/// that returns an object uses that object, per spec — the
/// `URL` constructor pattern.)
fn build_worker_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_worker_proto(ctx, state)?;
    store_in_refs(state, "__worker_proto", BoaValue::from(proto.clone()), ctx);

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(url_arg) = args.first() else {
            return Err(type_error("Worker constructor requires a URL"));
        };
        if url_arg.is_undefined() || url_arg.is_null() {
            return Err(type_error("Worker constructor requires a URL"));
        }
        let url_raw = url_arg.to_string(ctx)?.to_std_string_lossy();
        let Some(resolved) = resolve_url_input(&url_raw, None, state) else {
            return Err(syntax_error("Worker: URL cannot be resolved"));
        };
        // Tier 1 is same-origin `http(s)` only. `data:` and
        // other schemes are an honest `TypeError`, not a silent
        // fetch failure (see the eval doc §3).
        let scheme = resolved.scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(type_error(format!(
                "Worker: only http(s) worker scripts are supported (M120 Tier 1), got {scheme}:"
            )));
        }
        let url = resolved.to_display();
        let host_ref = next_ref_id(state);
        let worker_state = Rc::new(RefCell::new(WorkerState {
            id: host_ref,
            worker_id: None,
            listeners: HashMap::new(),
            on_handlers: HashMap::new(),
            terminated: false,
        }));
        // The prototype comes from `__veyra_refs` (the WS
        // pattern): the constructor closure is `'static`, so it
        // cannot capture the local `proto`.
        let proto = match get_from_refs(state, "__worker_proto", ctx).and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("Worker prototype not installed"));
            }
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            WorkerData {
                state: worker_state,
            },
            proto,
            ctx,
        )
        .build();
        store_in_refs(
            state,
            &format!("__worker_{host_ref}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        state
            .borrow()
            .shared
            .borrow()
            .worker_actions
            .borrow_mut()
            .push(WorkerAction::Create {
                url,
                host_ref,
            });
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Worker")
        .length(1)
        .constructor(true)
        .build();
    // Point `Worker.prototype` at the methods object (and its
    // `constructor` back at the constructor), the WS pattern.
    // A failed set is ignored: instances still carry the right
    // prototype; only the `Worker.prototype.*` spelling would
    // miss.
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Install the `Worker` constructor on the global object.
/// Called from `install_globals` (the M82/M83 pattern).
pub(crate) fn install_worker(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_worker_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("Worker"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// One `on*` handler property pair (`onmessage`,
/// `onerror`) on the WORKER global object: the handler is a
/// `ListenerEntry` in `window_listeners` (so it fires in
/// registration order with `addEventListener` listeners) and
/// its ref id is recorded in `window_on_handlers`. The M101
/// window pattern, minus the body-attribute sync (a worker
/// has no body).
fn define_worker_global_on_handler(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &str,
    event_type: &str,
) -> Result<(), JsError> {
    let event_type_owned = event_type.to_string();
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |_this, _args, state, ctx| {
        let idl_ref = {
            let borrowed = state.borrow();
            borrowed.window_on_handlers.get(&event_type_owned).copied()
        };
        match idl_ref {
            Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    let event_type_owned = event_type.to_string();
    let set = native_fn(
        ctx,
        &format!("set {prop}"),
        1,
        state,
        move |_this, args, state, ctx| {
            let old = state
                .borrow_mut()
                .window_on_handlers
                .remove(&event_type_owned);
            if let Some(ref_id) = old {
                if let Some(list) = state
                    .borrow_mut()
                    .window_listeners
                    .get_mut(&event_type_owned)
                {
                    list.retain(|e| e.ref_id != ref_id);
                }
                delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
            }
            if let Some(callback) = args.first().and_then(|v| v.as_object()) {
                if JsFunction::from_object(callback.clone()).is_some() {
                    let ref_id = next_ref_id(state);
                    store_in_refs(
                        state,
                        &format!("__cb_{ref_id}"),
                        BoaValue::from(callback),
                        ctx,
                    );
                    state
                        .borrow_mut()
                        .window_listeners
                        .entry(event_type_owned.clone())
                        .or_default()
                        .push(ListenerEntry {
                            ref_id,
                            capture: false,
                            once: false,
                            passive: false,
                            abort_signal: None,
                        });
                    state
                        .borrow_mut()
                        .window_on_handlers
                        .insert(event_type_owned.clone(), ref_id);
                }
            }
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(global, prop, Some(get), Some(set), ctx)
}

/// `navigator` for the dedicated-worker scope (M172): a plain
/// object with exactly the `WorkerNavigator` members Veyra can
/// truthfully provide — `userAgent` (the ONE shared identity,
/// `VEYRA_USER_AGENT`, byte-identical to the page's), `platform`
/// (the same host-derived `navigator_platform()` as the page),
/// `appVersion` (`""` — the spec getter steps return the empty
/// string when the UA does not start with `Mozilla/5.0 (`, and
/// Veyra's does not), the legacy constants `appCodeName`
/// (`"Mozilla"`) / `appName` (`"Netscape"`) / `product`
/// (`"Gecko"`), `hardwareConcurrency`
/// (`available_parallelism`, fallback 1 per spec) and `onLine`
/// (`true` — Veyra never knows it is definitely offline).
/// Getter-only accessors, the `build_navigator` pattern — NOT
/// a reuse of it: the window navigator drags in `userAgentData`
/// / `clipboard` / `maxTouchPoints`, which are NOT part of
/// `WorkerNavigator` and must stay out of the worker.
/// `language` / `languages` are absent too (no locale source
/// anywhere in Veyra); `productSub` / `vendor` / `vendorSub`
/// are `[Exposed=Window]` only. There is no `WorkerNavigator`
/// constructor or prototype in Veyra (D1), so `instanceof` is
/// false — the gate pins `typeof` + values, never `instanceof`.
fn build_worker_navigator(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let nav = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get userAgent", 0, state, |_this, _args, state, _ctx| {
        let over = state.borrow().shared.borrow().user_agent_override.borrow().clone();
        Ok(js_str(over.as_deref().unwrap_or(VEYRA_USER_AGENT)))
    });
    define_accessor(&nav, "userAgent", Some(get), None, ctx)?;
    // M249: worker language follows the tab locale override
    // (shared doc state); absent override, the engine
    // environment language, same as the window.
    let get = native_fn(ctx, "get language", 0, state, |_this, _args, state, _ctx| {
        let over = state.borrow().shared.borrow().locale_override.borrow().clone();
        Ok(js_str(&over.unwrap_or_else(crate::navigator_window_bindings::engine_language)))
    });
    define_accessor(&nav, "language", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get languages", 0, state, |_this, _args, state, ctx| {
        let over = state.borrow().shared.borrow().locale_override.borrow().clone();
        let lang = over.unwrap_or_else(crate::navigator_window_bindings::engine_language);
        let mut values = vec![js_str(&lang)];
        if let Some((base, _)) = lang.split_once('-') {
            values.push(js_str(base));
        }
        Ok(BoaValue::from(boa_engine::object::builtins::JsArray::from_iter(values, ctx)))
    });
    define_accessor(&nav, "languages", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get platform", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str(&crate::bindings::navigator_platform()))
    });
    define_accessor(&nav, "platform", Some(get), None, ctx)?;
    // `appVersion`: the spec getter steps return the empty
    // string when the UA does not start with `Mozilla/5.0 (` —
    // Veyra's UA is `Veyra/0.1 (...)` — so this is `""`,
    // spec-faithful, not a bug. Do NOT "fix" it to the UA
    // string (the gate pins `""`).
    let get = native_fn(ctx, "get appVersion", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str(""))
    });
    define_accessor(&nav, "appVersion", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get appCodeName", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str("Mozilla"))
    });
    define_accessor(&nav, "appCodeName", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get appName", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str("Netscape"))
    });
    define_accessor(&nav, "appName", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get product", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str("Gecko"))
    });
    define_accessor(&nav, "product", Some(get), None, ctx)?;
    let get = native_fn(
        ctx,
        "get hardwareConcurrency",
        0,
        state,
        |_this, _args, _state, _ctx| {
            // Spec: the number of logical processors
            // potentially available; "If this cannot be
            // determined, the getter must return 1."
            Ok(BoaValue::from(
                std::thread::available_parallelism()
                    .map(|n| n.get() as f64)
                    .unwrap_or(1.0),
            ))
        },
    );
    define_accessor(&nav, "hardwareConcurrency", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get onLine", 0, state, |_this, _args, state, _ctx| {
        // M218: follows the tab offline emulation flag.
        Ok(BoaValue::from(!state.borrow().shared.borrow().offline.get()))
    });
    define_accessor(&nav, "onLine", Some(get), None, ctx)?;
    Ok(nav)
}

/// Install the dedicated-worker global scope (M120): the
/// worker's own global object gets `self`, `postMessage`,
/// `onmessage` / `onerror` (+ `addEventListener` /
/// `removeEventListener` / `dispatchEvent`), timers,
/// `console`, `URL`, `Event` / `CustomEvent` /
/// `MessageEvent`, `crypto`, `navigator` (M172) and `Headers`
/// (M172) and `close()`. Everything else a
/// page global has — `window`, `document`, DOM, `fetch`,
/// `importScripts`, XHR, WebSocket, storage, `location`,
/// `performance` — is ABSENT, honestly: a worker
/// script that reads one gets `undefined` / a
/// `ReferenceError`, never a faked value.
pub(crate) fn install_worker_globals(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let global = ctx.global_object();

    // The refs root: same shape as `install_globals` (the
    // `__veyra_refs` root the helpers below assume exists).
    let refs = ObjectInitializer::new(ctx).build();
    define_data(
        &global,
        "__veyra_refs",
        BoaValue::from(refs.clone()),
        false,
        false,
        false,
        ctx,
    )?;
    state.borrow_mut().refs = Some(refs.clone());

    // `self` is the global object itself.
    global
        .set(js_string!("self"), global.clone(), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // `isSecureContext` (M188): WorkerGlobalScope member,
    // derived from the realm document URL like the window's.
    let get = native_fn(ctx, "get isSecureContext", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(is_secure_context(state)))
    });
    define_accessor(&global, "isSecureContext", Some(get), None, ctx)?;

    let console = crate::bindings::build_console(ctx, state)?;
    global
        .set(js_string!("console"), console, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let url_ctor = crate::bindings::build_url_constructor(ctx, state)?;
    global
        .set(js_string!("URL"), url_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let event_proto = crate::bindings::build_event_proto(ctx, state)?;
    store_in_refs(
        state,
        "__event_proto",
        BoaValue::from(event_proto.clone()),
        ctx,
    );
    let custom_event_proto =
        crate::bindings::build_custom_event_proto(ctx, state, &event_proto)?;
    store_in_refs(
        state,
        "__custom_event_proto",
        BoaValue::from(custom_event_proto.clone()),
        ctx,
    );
    let event_ctor = crate::bindings::build_event_constructor(ctx, state, &event_proto)?;
    global
        .set(js_string!("Event"), event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let custom_event_ctor =
        crate::bindings::build_custom_event_constructor(ctx, state, &custom_event_proto)?;
    global
        .set(js_string!("CustomEvent"), custom_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    install_message_event(ctx, state)?;
    // M193: `structuredClone` + `MessageChannel` in the
    // worker scope (`[Exposed=*]`).
    crate::message_channel_bindings::install_message_channel(ctx, state)?;
    crate::broadcast_bindings::install_broadcast_channel(ctx, state)?;
    crate::rejection_bindings::install_promise_rejection_event(ctx, state)?;

    // M175: `ErrorEvent` + `DOMException` in the worker scope
    // (`[Exposed=*]`) — the same constructors as the page
    // realm (reuse, not a second implementation). The protos
    // must be built and stored in `__veyra_refs` first (the
    // M139 `XMLSerializer` pattern above).
    let error_event_proto =
        crate::bindings::build_error_event_proto(ctx, state, &event_proto)?;
    store_in_refs(
        state,
        "__error_event_proto",
        BoaValue::from(error_event_proto.clone()),
        ctx,
    );
    let error_event_ctor =
        crate::bindings::build_error_event_constructor(ctx, state, &error_event_proto)?;
    global
        .set(js_string!("ErrorEvent"), error_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let dom_exception_proto = crate::bindings::build_dom_exception_proto(ctx, state)?;
    store_in_refs(
        state,
        "__dom_exception_proto",
        BoaValue::from(dom_exception_proto.clone()),
        ctx,
    );
    let dom_exception_ctor =
        crate::bindings::build_dom_exception_constructor(ctx, state, &dom_exception_proto)?;
    global
        .set(js_string!("DOMException"), dom_exception_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M172: `navigator` in the worker scope — the
    // `WorkerNavigator` members Veyra can truthfully provide
    // (see `build_worker_navigator` above). Installed once,
    // the same object on every read.
    let worker_navigator = build_worker_navigator(ctx, state)?;
    global
        .set(js_string!("navigator"), worker_navigator, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M139: `XMLSerializer` in the worker scope — the same
    // constructor as the page realm (reuse, not a second
    // implementation). A worker has no DOM, so
    // `serializeToString` can only ever be called with
    // non-nodes there and throws `TypeError` via `arg_node`;
    // serializing a real node in a worker needs DOM in
    // workers (a separate milestone, not this one). What this
    // installs is presence + construction: `typeof
    // XMLSerializer === 'function'`, `new XMLSerializer()`.
    let xml_serializer_proto = crate::bindings::build_xml_serializer_proto(ctx, state)?;
    store_in_refs(
        state,
        "__xml_serializer_proto",
        BoaValue::from(xml_serializer_proto),
        ctx,
    );
    let xml_serializer_ctor = crate::bindings::build_xml_serializer_constructor(ctx, state)?;
    global
        .set(
            js_string!("XMLSerializer"),
            xml_serializer_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M195: `Blob` + `File` + `FileList` in the worker scope
    // (`[Exposed=(Window,Worker)]`) — Blob was window-only
    // until now; File needs its prototype chain, so both land
    // together (same constructors as the page realm).
    crate::blob_bindings::install_blob(ctx, state)?;
    crate::blob_bindings::install_file(ctx, state)?;
    crate::data_transfer_bindings::install_atob_btoa(ctx, state)?;

    // `crypto` (M84): `getRandomValues` / `randomUUID` /
    // `subtle.digest` — pure, no network, no DOM.
    crate::crypto_bindings::install_crypto(ctx, state)?;
    // M194: `CSS.escape`/`CSS.supports` are [Exposed=Worker] too.
    crate::css_bindings::install_css(ctx, state)?;

    // M177: `TextEncoder` / `TextDecoder` in the worker scope
    // (`[Exposed=*]`) — the same constructors as the page
    // realm (reuse, not a second implementation).
    crate::text_encoding_bindings::install_text_encoding(ctx, state)?;
    crate::streams_bindings::install_streams_lazy(ctx, state)?;
    // M254: EventSource in worker scope ([Exposed=*]).
    crate::eventsource_bindings::install_event_source_lazy(ctx, state)?;

    // M172: `Headers` in the worker scope (the M166
    // follow-up that belongs with item 16) — the same
    // constructor as the page realm (reuse, not a second
    // implementation). Standalone construction + get/set/
    // append/delete + iteration only: there is no `fetch()`
    // in workers to interop with. The proto must be built
    // and stored in `__veyra_refs` first — `install_headers`
    // reads `__headers_proto` from refs (the M139
    // `XMLSerializer` pattern above).
    let headers_proto = crate::headers::build_headers_proto(ctx, state)?;
    store_in_refs(
        state,
        "__headers_proto",
        BoaValue::from(headers_proto),
        ctx,
    );
    crate::headers::install_headers(ctx, state)?;

    // Worker-scope EventTarget: `addEventListener` /
    // `removeEventListener` / `dispatchEvent` on the global
    // object, over `window_listeners` (the window methods'
    // shape, minus the document). `dispatchEvent` dispatches
    // locally — no drain entry (a worker is not a sandbox).
    set_method(
        &global,
        ctx,
        state,
        "addEventListener",
        2,
        |_this, args, state, ctx| {
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                // Non-callable listener: ignored per spec.
                return Ok(BoaValue::undefined());
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Ok(BoaValue::undefined());
            }
            let (capture, once, passive, abort_signal) = parse_listener_options(args.get(2), ctx)?;
            if abort_signal.as_ref().is_some_and(|s| s.borrow().aborted) {
                return Ok(BoaValue::undefined());
            }
            let existing: Vec<ListenerEntry> = state
                .borrow()
                .window_listeners
                .get(&event_type)
                .cloned()
                .unwrap_or_default();
            for entry in &existing {
                if entry.capture != capture {
                    continue;
                }
                if let Some(stored) =
                    get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
                        .and_then(|v| v.as_object())
                {
                    if JsObject::equals(&stored, &callback) {
                        return Ok(BoaValue::undefined());
                    }
                }
            }
            let ref_id = next_ref_id(state);
            store_in_refs(
                state,
                &format!("__cb_{ref_id}"),
                BoaValue::from(callback),
                ctx,
            );
            state
                .borrow_mut()
                .window_listeners
                .entry(event_type)
                .or_default()
                .push(ListenerEntry {
                    ref_id,
                    capture,
                    once,
                    passive,
                    abort_signal,
                });
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &global,
        ctx,
        state,
        "removeEventListener",
        2,
        |_this, args, state, ctx| {
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = state
                .borrow()
                .window_listeners
                .get(&event_type)
                .cloned()
                .unwrap_or_default();
            let mut to_remove: Vec<u64> = Vec::new();
            for entry in &candidates {
                if entry.capture != capture {
                    continue;
                }
                if let Some(stored) =
                    get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
                        .and_then(|v| v.as_object())
                {
                    if JsObject::equals(&stored, &callback) {
                        to_remove.push(entry.ref_id);
                    }
                }
            }
            if !to_remove.is_empty() {
                if let Some(entries) = state.borrow_mut().window_listeners.get_mut(&event_type) {
                    entries.retain(|e| !to_remove.contains(&e.ref_id));
                }
                for id in &to_remove {
                    delete_from_refs(state, &format!("__cb_{id}"), ctx);
                }
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &global,
        ctx,
        state,
        "dispatchEvent",
        1,
        |_this, args, state, ctx| {
            let Some(arg) = args.first() else {
                return Err(type_error("dispatchEvent requires an Event argument"));
            };
            let event_state = this_event_state(arg)?;
            if event_state.borrow().dispatching {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Event is already being dispatched",
                ));
            }
            let Some(event_obj) = arg.as_object() else {
                return Err(type_error("dispatchEvent requires an Event argument"));
            };
            let result = crate::events::dispatch_event_at_window_local(
                ctx,
                state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    // `onmessage` / `onerror` on the worker global.
    define_worker_global_on_handler(&global, ctx, state, "onmessage", "message")?;
    define_worker_global_on_handler(&global, ctx, state, "onerror", "error")?;
    // M194: rejection handler properties on the worker global.
    define_worker_global_on_handler(&global, ctx, state, "onunhandledrejection", "unhandledrejection")?;
    define_worker_global_on_handler(&global, ctx, state, "onrejectionhandled", "rejectionhandled")?;

    // `postMessage` (worker → page): JSON-serialize and queue
    // into the shared outbound queue; the engine dispatches it
    // at the page's `Worker` object in `after_js_for`.
    set_method(&global, ctx, state, "postMessage", 1, |_this, args, state, ctx| {
        let Some(value) = args.first() else {
            return Err(type_error("postMessage requires an argument"));
        };
        let payload = crate::indexed_db_bindings::clone_js_value(value, ctx)?;
        let Some(worker_id) = state.borrow().worker_id.get() else {
            return Err(type_error("postMessage called outside a worker"));
        };
        state
            .borrow()
            .shared
            .borrow()
            .worker_outbound
            .borrow_mut()
            .push((worker_id, payload));
        Ok(BoaValue::undefined())
    });

    // `reportError` (M185, HTML §8.1.4.6): DedicatedWorker-
    // GlobalScope has it too — was absent (ReferenceError,
    // whose recording then panicked on the tick borrow).
    set_method(&global, ctx, state, "reportError", 1, |_this, args, state, ctx| {
        let arg = args.first().cloned().unwrap_or(BoaValue::undefined());
        crate::events::report_error_event(ctx, state, arg);
        Ok(BoaValue::undefined())
    });

    // `close()`: end this worker — queue the terminate action
    // for the engine drain (the runtime dies there, like a
    // page-side `terminate()`).
    set_method(&global, ctx, state, "close", 0, |_this, _args, state, _ctx| {
        if let Some(worker_id) = state.borrow().worker_id.get() {
            state
                .borrow()
                .shared
                .borrow()
                .worker_actions
                .borrow_mut()
                .push(WorkerAction::Terminate { worker_id });
        }
        Ok(BoaValue::undefined())
    });

    set_method(&global, ctx, state, "setTimeout", 2, |_this, args, state, ctx| {
        crate::bindings::set_timer(TimerKind::Timeout, args, state, ctx)
    });
    set_method(&global, ctx, state, "setInterval", 2, |_this, args, state, ctx| {
        crate::bindings::set_timer(TimerKind::Interval, args, state, ctx)
    });
    set_method(&global, ctx, state, "clearTimeout", 1, |_this, args, state, ctx| {
        crate::bindings::clear_timer(args, state, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&global, ctx, state, "clearInterval", 1, |_this, args, state, ctx| {
        crate::bindings::clear_timer(args, state, ctx);
        Ok(BoaValue::undefined())
    });

    // M242: EventTarget interface in the worker scope
    // ([Exposed=*] like Event), then the registry sweep
    // over whatever globals this realm has.
    crate::navigator_window_bindings::install_event_target_ctor(&global, ctx, state)?;
    // M194 (issue 109): Symbol.toStringTag sweep, worker list.
    crate::bindings::install_to_string_tags(ctx, state, true);
    crate::interface_registry::wire_interface_chains(ctx, &[]);

    Ok(())
}

/// Does this runtime hold the page-side `Worker` object
/// `__worker_<host_ref>` (M120)? The engine probes each
/// runtime of a tab with this to find which realm owns a
/// `Worker` (a `Worker` can be constructed in ANY realm of
/// the tab, but its `WorkerAction` carries no realm).
pub(crate) fn has_worker_object(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    host_ref: u64,
) -> bool {
    get_from_refs(state, &format!("__worker_{host_ref}"), ctx)
        .and_then(|v| v.as_object())
        .is_some_and(|obj| obj.downcast_ref::<WorkerData>().is_some())
}

/// Bind a created engine worker back to its page-side
/// `Worker` object (M120): store the engine worker id in
/// the object's state, and move any `postMessage` payloads
/// queued before creation into the worker's inbound queue,
/// preserving send order. No-op when the object is gone.
pub(crate) fn bind_worker(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    host_ref: u64,
    worker_id: u64,
) {
    let Some(obj) = get_from_refs(state, &format!("__worker_{host_ref}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let Some(data) = obj.downcast_ref::<WorkerData>() else {
        return;
    };
    data.state.borrow_mut().worker_id = Some(worker_id);
    let pending: Vec<crate::indexed_db::IdbValue> = state
        .borrow()
        .shared
        .borrow()
        .worker_pending_by_host
        .borrow_mut()
        .remove(&host_ref)
        .unwrap_or_default();
    if !pending.is_empty() {
        state
            .borrow()
            .shared
            .borrow()
            .worker_inbound
            .borrow_mut()
            .entry(worker_id)
            .or_default()
            .extend(pending);
    }
}

/// Fail a `Worker` object whose script could not be loaded
/// (M120): mark it terminated and dispatch an `error` event
/// at it, carrying the failure message as a plain `message`
/// data property (the WS `onclose` pattern — there is no
/// `ErrorEvent` constructor in Tier 1). No-op when the object
/// is gone.
pub(crate) fn fail_worker(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    host_ref: u64,
    message: &str,
) {
    let Some(obj) = get_from_refs(state, &format!("__worker_{host_ref}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let Some(data) = obj.downcast_ref::<WorkerData>() else {
        return;
    };
    let worker_state = data.state.clone();
    worker_state.borrow_mut().terminated = true;
    dispatch_worker_event(
        ctx,
        state,
        &obj,
        &worker_state,
        "error",
        &[("message", js_str(message))],
    );
}

/// Dispatch a runtime worker error at the page-side `Worker`
/// object as a cancelable `ErrorEvent` (M221): `onerror` +
/// `addEventListener('error')` in the parent realm, with
/// message/filename/lineno/colno. The worker stays alive
/// (unlike `fail_worker`); `error` is null — the thrown value
/// lives in the worker realm and cannot cross honestly.
pub(crate) fn dispatch_worker_error(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    host_ref: u64,
    message: &str,
    filename: &str,
    lineno: u32,
    colno: u32,
) {
    let Some(obj) = get_from_refs(state, &format!("__worker_{host_ref}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let worker_state = match obj.downcast_ref::<WorkerData>() {
        Some(data) => data.state.clone(),
        None => return,
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        "error".to_string(),
        false,
        true,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_error_event_with_values(
        event_state.clone(),
        message.to_string(),
        filename.to_string(),
        lineno,
        colno,
        BoaValue::null(),
        ctx,
        state,
    );
    dispatch_worker_event_state(ctx, state, &obj, &worker_state, &event_state, &event_obj);
}

/// Dispatch one worker→page `postMessage` payload at the
/// page's `Worker` object (M120): parse the JSON payload and
/// fire a `MessageEvent` carrying it as `event.data`. A
/// malformed payload is dropped (engine-produced payloads are
/// always valid JSON). No-op when the object is gone or
/// terminated.
pub(crate) fn dispatch_worker_message(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    host_ref: u64,
    payload: &crate::indexed_db::IdbValue,
) {
    let Some(obj) = get_from_refs(state, &format!("__worker_{host_ref}"), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    let Some(data) = obj.downcast_ref::<WorkerData>() else {
        return;
    };
    let worker_state = data.state.clone();
    if worker_state.borrow().terminated {
        return;
    }
    let Ok(value) = crate::indexed_db_bindings::idb_value_to_boa(payload, ctx) else {
        return;
    };
    let Ok(event_obj) = make_message_event(ctx, state, value) else {
        return;
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        "message".to_string(),
        false,
        false,
        false,
    )));
    dispatch_worker_event_state(ctx, state, &obj, &worker_state, &event_state, &event_obj);
}

/// Dispatch one page→worker `postMessage` payload inside the
/// worker runtime (M120): parse the JSON payload and fire a
/// `MessageEvent` at the worker global, carrying it as
/// `event.data`. Called from `BoaRuntime::tick` (the worker's
/// inbound pump). A malformed payload is dropped.
pub(crate) fn dispatch_worker_inbound(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    payload: &crate::indexed_db::IdbValue,
) {
    let Ok(value) = crate::indexed_db_bindings::idb_value_to_boa(payload, ctx) else {
        return;
    };
    let Ok(event_obj) = make_message_event(ctx, state, value) else {
        return;
    };
    let event_state = Rc::new(RefCell::new(EventState::new(
        "message".to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
}

/// Invoke the worker scope's `onerror` handling for one
/// newly recorded worker error (M120): dispatch an `error`
/// event at the worker global, carrying the error message as
/// the `ErrorEvent` `message` attribute (M175 — the other
/// attributes stay defaulted: `filename ""`, `lineno` 0,
/// `colno` 0, `error undefined`; the worker path only
/// propagates the message, plan D4). The dispatch runs both
/// `addEventListener("error")` listeners and the `onerror`
/// IDL handler, in registration order. A throwing handler
/// records a script error and never stops the others.
pub(crate) fn call_worker_onerror(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    message: &str,
) {
    // M185 (issue 111): worker ErrorEvent is cancelable=true
    // per spec (was false).
    let event_state = Rc::new(RefCell::new(EventState::new(
        "error".to_string(),
        false,
        true,
        false,
    )));
    let event_obj = wrap_error_event_with_values(
        event_state.clone(),
        message.to_string(),
        String::new(),
        0,
        0,
        BoaValue::undefined(),
        ctx,
        state,
    );
    event_state.borrow_mut().is_trusted = true;
    crate::events::dispatch_event_at_window_local(ctx, state, &event_state, &event_obj);
}
